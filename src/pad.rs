//! The desktop with a controller. `devices` listens to the pads on a thread of its own and says which buttons are down and whether a stick is
//! tilted; `Pad` here makes pointer, clicks, keys and the desktop's own actions of that. While a game is in front it all belongs to the game.

mod devices;

use std::{sync::Arc, time::{Duration, Instant}};

use smithay::{
    backend::input::{Axis, AxisSource, ButtonState, InputTime, KeyState},
    reexports::calloop::{channel, timer::{TimeoutAction, Timer}},
};

use crate::{flyouts::Fly, input::Action, state::{Brackhorn, WindowMode, wstate}};
pub use devices::{News, Sticks};

/// What the sticks say before this is a thumb that rests on them.
pub const DEAD: f64 = 0.14;
/// At full tilt: this far a second, and this many notches of a wheel.
const POINTER: f64 = 1500.0;
const NOTCHES: f64 = 16.0;
const SLOWER: f64 = 0.3;
/// Slowest and fastest in Settings.
pub const SPEED: (f64, f64) = (0.2, 3.0);
/// How long the switcher waits for the next press.
const SWITCHES: Duration = Duration::from_millis(900);
/// A thumb that presses a button moves the stick a little: for this long a click stays where it went down.
const SETTLES: Duration = Duration::from_millis(200);
const TICK: Duration = Duration::from_millis(5);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum B { A, B, X, Y, Lb, Rb, Lt, Rt, View, Menu, Guide, L3, R3, Up, Down, Left, Right }
impl B {
    const ALL: [B; 17] = [B::A, B::B, B::X, B::Y, B::Lb, B::Rb, B::Lt, B::Rt, B::View, B::Menu, B::Guide, B::L3, B::R3, B::Up, B::Down, B::Left, B::Right];
    pub const fn bit(self) -> u32 { 1 << self as u8 }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum What { Mouse(u32), Key(u32) }
const LEFT: What = What::Mouse(0x110);
const RIGHT: What = What::Mouse(0x111);
const MIDDLE: What = What::Mouse(0x112);
const ESC: What = What::Key(1);
const ENTER: What = What::Key(28);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act { Start, Overview, Close, SnapLeft, SnapRight, Maximize, Minimize, Next, Previous, Quick, Keyboard }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Do { Down(What), Up(What), Act(Act) }

/// Whose the controller is now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    Desk,
    /// Locked, or a password is asked for: pointer, clicks, arrows, Enter, Esc and the keyboard, and nothing else.
    Lock,
    /// A game, or an app that reads the controller itself, is in front.
    Theirs,
    /// Switched off, or somebody else is at the screen.
    Nobodys,
}

#[derive(Default)]
pub struct Pad {
    before: u32,
    /// The ones that went down while the controller was ours. One that was held in a game does nothing here when it's let go.
    ours: u32,
    held: Vec<(B, What)>,
    /// The arrows were used last: A is Enter.
    arrows: bool,
    /// Something was pressed along with View or Guide, so they aren't meant alone.
    view_used: bool,
    guide_used: bool,
    slower: bool,
    /// The pointer was taken back in an app that has the controller.
    taken: bool,
    clicked: Option<Instant>,
    switches: Option<Instant>,
    wheel: [f64; 2],

    here: usize,
    sticks: Option<Arc<Sticks>>,
    tilted: bool,
    ticks: Option<Instant>,
    /// The last app that was asked about, and whether it reads the controller.
    reads: Option<(String, bool)>,
}

impl Pad {
    /// Some controller is connected.
    pub fn here(&self) -> bool { self.here > 0 }

    fn has_it(&self, place: Place) -> bool { match place { Place::Desk | Place::Lock => true, Place::Theirs => self.taken, Place::Nobodys => false } }

    fn down(&mut self, b: B, what: What, out: &mut Vec<Do>) {
        if !self.held.iter().any(|h| h.1 == what) { out.push(Do::Down(what)); }
        self.held.push((b, what));
    }

    fn up(&mut self, b: B, out: &mut Vec<Do>) {
        let Some(i) = self.held.iter().position(|h| h.0 == b) else { return };
        let what = self.held.remove(i).1;
        // (A and RT are both the left button: it's up when neither is held)
        if !self.held.iter().any(|h| h.1 == what) { out.push(Do::Up(what)); }
    }

    fn let_go(&mut self) -> Vec<Do> {
        let mut out = Vec::new();
        while let Some(&(b, _)) = self.held.first() { self.up(b, &mut out); }
        self.ours = 0;
        out
    }

    /// The buttons that are down now.
    fn heard(&mut self, buttons: u32, tilted: bool, place: Place, now: Instant) -> Vec<Do> {
        let (new, gone) = (buttons & !self.before, self.before & !buttons);
        self.before = buttons;
        if tilted { self.arrows = false; }
        if place != Place::Theirs { self.taken = false; }
        let is = |b: B| buttons & b.bit() != 0;
        // Guide and R3, whichever comes first.
        if place == Place::Theirs && is(B::Guide) && is(B::R3) && new & (B::Guide.bit() | B::R3.bit()) != 0 {
            self.taken = !self.taken;
            self.guide_used = true;
            return self.let_go();
        }
        if !self.has_it(place) { return self.let_go(); }
        let (desk, mut out) = (place != Place::Lock, Vec::new());
        for b in B::ALL.into_iter().filter(|b| gone & b.bit() != 0) {
            self.up(b, &mut out);
            if self.ours & b.bit() == 0 { continue }
            self.ours &= !b.bit();
            match b {
                B::View if desk && !self.view_used => out.push(Do::Act(Act::Overview)),
                B::Guide if desk && !self.guide_used => out.push(Do::Act(Act::Quick)),
                _ => {}
            }
        }
        for b in B::ALL.into_iter().filter(|b| new & b.bit() != 0) {
            self.ours |= b.bit();
            let with_view = desk && b != B::View && self.ours & B::View.bit() != 0;
            self.view_used = b != B::View && (self.view_used || with_view);
            self.guide_used = b != B::Guide && (self.guide_used || is(B::Guide));
            let arrow = |pad: &mut Self, key: u32, act: Act, out: &mut Vec<Do>| if with_view { out.push(Do::Act(act)); } else { pad.arrows = true; pad.down(b, What::Key(key), out); };
            match b {
                B::A if self.arrows => self.down(b, ENTER, &mut out),
                B::A | B::Rt => { self.clicked = Some(now); self.down(b, LEFT, &mut out); }
                B::X | B::Lt => { self.clicked = Some(now); self.down(b, RIGHT, &mut out); }
                B::L3 => { self.clicked = Some(now); self.down(b, MIDDLE, &mut out); }
                B::B if with_view => out.push(Do::Act(Act::Close)),
                B::B => self.down(b, ESC, &mut out),
                B::Y => out.push(Do::Act(Act::Keyboard)),
                B::Up => arrow(self, 103, Act::Maximize, &mut out),
                B::Down => arrow(self, 108, Act::Minimize, &mut out),
                B::Left => arrow(self, 105, Act::SnapLeft, &mut out),
                B::Right => arrow(self, 106, Act::SnapRight, &mut out),
                B::R3 if !is(B::Guide) => self.slower = !self.slower,
                B::Lb | B::Rb if desk => { self.switches = Some(now + SWITCHES); out.push(Do::Act(if b == B::Rb { Act::Next } else { Act::Previous })); }
                B::Menu if desk => out.push(Do::Act(Act::Start)),
                _ => {}
            }
        }
        out
    }

    /// How far the pointer goes, and how far the wheel turns (in parts of 120 a notch, sideways and down), in this much time.
    fn moves(&mut self, left: [f64; 2], right: [f64; 2], speed: f64, dt: f64, now: Instant) -> ([f64; 2], [i32; 2]) {
        let settles = self.clicked.is_some_and(|t| now.saturating_duration_since(t) < SETTLES) && self.held.iter().any(|h| matches!(h.1, What::Mouse(_)));
        let far = if settles { 0.0 } else { POINTER * speed * if self.slower { SLOWER } else { 1.0 } * dt };
        let (l, r) = (curve(left), curve(right));
        let wheel = [0, 1].map(|i| {
            self.wheel[i] += l[i] * NOTCHES * 120.0 * dt;
            let whole = self.wheel[i].trunc();
            self.wheel[i] -= whole;
            whole as i32
        });
        (r.map(|v| v * far), wheel)
    }
}

/// Nothing while the thumb only rests on it, then slow at first. The same whichever way it's tilted.
fn curve(at: [f64; 2]) -> [f64; 2] {
    let m = at[0].hypot(at[1]);
    if m < DEAD { return [0.0; 2] }
    let f = ((m.min(1.0) - DEAD) / (1.0 - DEAD)).powi(2);
    at.map(|v| v / m * f)
}

pub fn speed(set: f64) -> f64 { if set.is_finite() { set.clamp(SPEED.0, SPEED.1) } else { 1.0 } }

/// Whether the window in front has the controller for itself: a game, a Windows program, or whatever fills the screen and isn't ours.
fn theirs(app: &str, fullscreen: bool, reads: bool) -> bool {
    if reads { return true }
    let app = app.to_lowercase();
    if ["brackhorn", "hearth", "io.github.dragongamer9."].iter().any(|p| app.starts_with(p)) { return false }
    fullscreen || app.starts_with("steam_app_") || app.ends_with(".exe") || app.starts_with("wine") || ["proton", "steam_proton", "umu-run", "gamescope"].contains(&app.as_str())
}

/// The list of apps that read the controller themselves: `{"apps": [{"id": …} or "…"]}`.
fn in_list(text: &str, app: &str) -> bool {
    let Ok(list) = serde_json::from_str::<serde_json::Value>(text) else { return false };
    list["apps"].as_array().into_iter().flatten().filter_map(|a| a["id"].as_str().or(a.as_str())).any(|id| id.eq_ignore_ascii_case(app))
}
const LIST: &str = "/usr/share/nimbus/desktop/shell/controller-apps.json";

/// Starts listening. In a window inside another desktop that one has the controller, unless it's asked for.
pub fn start(state: &mut Brackhorn) {
    if !crate::session::is_session() && !crate::session::is_greeter() && std::env::var_os("BRACKHORN_TEST_PAD").is_none() { return }
    let (tx, rx) = channel::channel::<News>();
    let _ = state.loop_handle.insert_source(rx, |event, _, state| if let channel::Event::Msg(news) = event { state.pad_news(news) });
    state.pad.sticks = Some(devices::listen(tx));
}

impl Brackhorn {
    fn pad_place(&mut self) -> Place {
        if !self.config.input.controller || !self.backend.at_the_screen() { return Place::Nobodys }
        if self.locked || self.greeter.is_some() || self.auth.is_some() || self.screenshot_active() { return Place::Lock }
        // (what the desktop opened over a game is used with the controller too)
        if self.overview_on() || self.ui.launcher.is_open() { return Place::Desk }
        let Some(front) = self.focused_window() else { return Place::Desk };
        let app = crate::handlers::xdg::window_app_id(&front);
        let app = app.strip_suffix(".desktop").unwrap_or(&app);
        // (the list is read again when another app is in front: an update may have changed it)
        let reads = match &self.pad.reads {
            Some((last, reads)) if last == app => *reads,
            _ => { let reads = std::fs::read_to_string(LIST).is_ok_and(|t| in_list(&t, app)); self.pad.reads = Some((app.to_string(), reads)); reads }
        };
        if theirs(app, wstate(&front).mode.get() == WindowMode::Fullscreen, reads) { Place::Theirs } else { Place::Desk }
    }

    fn pad_news(&mut self, news: News) {
        match news {
            News::Here(n) => { self.pad.here = n; self.tell_settings(true); }
            News::Is { buttons, tilted } => {
                let place = self.pad_place();
                // (somebody who plays with it is here as well)
                if self.backend.at_the_screen() { self.somebody_here(); }
                self.pad.tilted = tilted;
                let all = self.pad.heard(buttons, tilted, place, Instant::now());
                for what in all { self.pad_does(what); }
                self.pad_ticks();
            }
        }
    }

    /// Switched off while something is held, it's let go of.
    pub fn pad_switched(&mut self) {
        if self.config.input.controller { return }
        for what in self.pad.let_go() { self.pad_does(what); }
    }

    fn pad_does(&mut self, what: Do) {
        let time = InputTime::now();
        match what {
            Do::Down(What::Mouse(b)) => self.any_button(b, ButtonState::Pressed, time),
            Do::Up(What::Mouse(b)) => self.any_button(b, ButtonState::Released, time),
            Do::Down(What::Key(k)) => self.dispatch_keyboard((k + 8).into(), KeyState::Pressed, time),
            Do::Up(What::Key(k)) => self.dispatch_keyboard((k + 8).into(), KeyState::Released, time),
            Do::Act(act) => match act {
                Act::Start => self.do_action(Action::ToggleLauncher),
                Act::Overview => self.overview_toggle(),
                Act::Close => self.do_action(Action::Close),
                Act::SnapLeft => self.do_action(Action::TileLeft),
                Act::SnapRight => self.do_action(Action::TileRight),
                Act::Maximize => self.do_action(Action::ToggleMaximize),
                Act::Minimize => if let Some(w) = self.focused_window() { self.minimize_window(&w); },
                Act::Quick => self.fly_toggle(Fly::Quick),
                Act::Keyboard => self.osk_toggle(),
                Act::Next | Act::Previous => {
                    self.do_action(if act == Act::Next { Action::SwitcherNext } else { Action::SwitcherPrev });
                    let _ = self.loop_handle.insert_source(Timer::from_duration(SWITCHES), |_, _, state| {
                        // (each press has its own: only the last one's time is up)
                        if state.pad.switches.is_some_and(|t| t <= Instant::now()) { state.pad.switches = None; state.finish_switcher(); state.queue_redraw_all(); }
                        TimeoutAction::Drop
                    });
                }
            },
        }
        self.queue_redraw_all();
    }

    /// Moves the pointer and scrolls for as long as a stick is tilted.
    fn pad_ticks(&mut self) {
        if !self.pad.tilted || self.pad.ticks.is_some() { return }
        let place = self.pad_place();
        if !self.pad.has_it(place) { return }
        self.pad.ticks = Some(Instant::now());
        let _ = self.loop_handle.insert_source(Timer::from_duration(TICK), |_, _, state| {
            if state.pad_tick() { TimeoutAction::ToDuration(TICK) } else { state.pad.ticks = None; TimeoutAction::Drop }
        });
    }

    fn pad_tick(&mut self) -> bool {
        let place = self.pad_place();
        if !self.pad.tilted || !self.pad.has_it(place) { return false }
        let Some(sticks) = self.pad.sticks.clone() else { return false };
        let now = Instant::now();
        // (after a hitch the pointer goes on from where it was instead of leaping)
        let dt = self.pad.ticks.replace(now).map_or(0.0, |t| (now - t).as_secs_f64().min(0.05));
        let speed = speed(self.config.input.controller_speed);
        let ([x, y], [h, v]) = self.pad.moves(sticks.left(), sticks.right(), speed, dt, now);
        self.somebody_here();
        if x != 0.0 || y != 0.0 { self.pointer_by((x, y).into(), (x, y).into(), InputTime::now()); }
        if h != 0 || v != 0 {
            let (h, v) = (h as f64, v as f64);
            self.scroll_by(AxisSource::Wheel, |axis| { let d = if axis == Axis::Horizontal { h } else { v }; (Some(d * 15.0 / 120.0), Some(d)) }, InputTime::now());
        }
        true
    }

    /// How things are, for trying it out where no controller is.
    pub fn pad_view(&mut self) -> serde_json::Value {
        let at = self.pointer.current_location();
        let place = self.pad_place();
        serde_json::json!({ "here": self.pad.here(), "pointer": [at.x, at.y], "place": format!("{place:?}"), "has_it": self.pad.has_it(place), "start": self.ui.launcher.is_open(), "overview": self.overview_on(),
            "quick": self.fly_quick(), "switcher": self.ui.switcher.is_some(), "keyboard": self.osk_on(), "locked": self.locked, "ticks": self.pad.ticks.is_some(), "x": self.xdisplay })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Try { pad: Pad, now: Instant, place: Place, down: u32 }
    impl Try {
        fn new(place: Place) -> Try { Try { pad: Pad::default(), now: Instant::now(), place, down: 0 } }
        fn press(&mut self, b: B) -> Vec<Do> { self.down |= b.bit(); self.pad.heard(self.down, false, self.place, self.now) }
        fn lift(&mut self, b: B) -> Vec<Do> { self.down &= !b.bit(); self.pad.heard(self.down, false, self.place, self.now) }
        fn tap(&mut self, b: B) -> Vec<Do> { let mut v = self.press(b); v.extend(self.lift(b)); v }
        fn tilt(&mut self) { assert_eq!(self.pad.heard(self.down, true, self.place, self.now), []); }
    }
    fn whole(w: What) -> Vec<Do> { vec![Do::Down(w), Do::Up(w)] }
    fn act(a: Act) -> Vec<Do> { vec![Do::Act(a)] }

    #[test]
    fn each_button_does_its_own() {
        let mut t = Try::new(Place::Desk);
        for (b, w) in [(B::A, LEFT), (B::Rt, LEFT), (B::X, RIGHT), (B::Lt, RIGHT), (B::L3, MIDDLE), (B::B, ESC)] { assert_eq!(t.tap(b), whole(w), "{b:?}"); }
        for (b, a) in [(B::Y, Act::Keyboard), (B::Menu, Act::Start), (B::View, Act::Overview), (B::Guide, Act::Quick), (B::Lb, Act::Previous), (B::Rb, Act::Next)] { assert_eq!(t.tap(b), act(a), "{b:?}"); }
        for (b, k) in [(B::Up, 103), (B::Down, 108), (B::Left, 105), (B::Right, 106)] { assert_eq!(t.tap(b), whole(What::Key(k)), "{b:?}"); }
    }

    #[test]
    fn a_is_enter_after_the_arrows_until_a_stick_is_used() {
        let mut t = Try::new(Place::Desk);
        t.tap(B::Down);
        assert_eq!(t.tap(B::A), whole(ENTER));
        assert_eq!(t.tap(B::Rt), whole(LEFT));
        assert_eq!(t.tap(B::A), whole(ENTER));
        t.tilt();
        assert_eq!(t.tap(B::A), whole(LEFT));
        // (held while the stick is used: the key that went down is the one that comes up)
        t.tap(B::Up); t.press(B::A); t.tilt();
        assert_eq!(t.lift(B::A), [Do::Up(ENTER)]);
    }

    #[test]
    fn the_left_button_is_up_when_neither_is_held() {
        let mut t = Try::new(Place::Desk);
        assert_eq!(t.press(B::A), [Do::Down(LEFT)]);
        assert_eq!(t.press(B::Rt), []);
        assert_eq!(t.lift(B::A), []);
        assert_eq!(t.lift(B::Rt), [Do::Up(LEFT)]);
    }

    #[test]
    fn view_with_another_button_isnt_view_alone() {
        let mut t = Try::new(Place::Desk);
        for (b, a) in [(B::B, Act::Close), (B::Left, Act::SnapLeft), (B::Right, Act::SnapRight), (B::Up, Act::Maximize), (B::Down, Act::Minimize)] {
            assert_eq!(t.press(B::View), []);
            assert_eq!(t.tap(b), act(a));
            assert_eq!(t.lift(B::View), []);
        }
        assert_eq!(t.tap(B::A), whole(LEFT), "those weren't arrows");
        assert_eq!(t.tap(B::View), act(Act::Overview));
    }

    #[test]
    fn locked_it_does_only_what_unlocking_takes() {
        let mut t = Try::new(Place::Lock);
        for b in [B::View, B::Menu, B::Guide, B::Lb, B::Rb] { assert_eq!(t.tap(b), [], "{b:?}"); }
        assert_eq!(t.tap(B::A), whole(LEFT));
        assert_eq!(t.tap(B::Y), act(Act::Keyboard));
        t.press(B::View);
        assert_eq!(t.tap(B::B), whole(ESC));
        assert_eq!(t.tap(B::Left), whole(What::Key(105)));
        t.lift(B::View);
        assert_eq!(t.tap(B::A), whole(ENTER));
    }

    #[test]
    fn a_game_has_it_and_gets_nothing_half_done() {
        let mut t = Try::new(Place::Desk);
        t.press(B::A);
        t.place = Place::Theirs;
        assert_eq!(t.press(B::X), [Do::Up(LEFT)], "what was held is let go");
        t.lift(B::A); t.lift(B::X);
        for b in B::ALL { assert_eq!(t.tap(b), [], "{b:?}"); }
        // Held in the game, and the game closes: letting go means nothing here.
        t.press(B::View); t.press(B::A);
        t.place = Place::Desk;
        assert_eq!(t.lift(B::A), []);
        assert_eq!(t.lift(B::View), []);
    }

    #[test]
    fn guide_and_r3_take_the_pointer_back_and_give_it_back() {
        let mut t = Try::new(Place::Theirs);
        t.press(B::Guide);
        assert_eq!(t.tap(B::R3), []);
        assert_eq!(t.lift(B::Guide), []);
        assert!(t.pad.has_it(Place::Theirs) && !t.pad.slower);
        assert_eq!(t.tap(B::A), whole(LEFT));
        assert_eq!(t.press(B::A), [Do::Down(LEFT)]);
        t.press(B::R3);
        assert_eq!(t.press(B::Guide), [Do::Up(LEFT)]);
        assert!(!t.pad.has_it(Place::Theirs));
        for b in [B::R3, B::Guide, B::A] { assert_eq!(t.lift(b), []); }
        // It's for the app that was in front, not for the next one.
        t.press(B::Guide); t.tap(B::R3); t.lift(B::Guide);
        t.place = Place::Desk; t.tap(B::A);
        t.place = Place::Theirs;
        assert_eq!(t.tap(B::A), []);
    }

    #[test]
    fn switched_off_it_lets_go() {
        let mut t = Try::new(Place::Desk);
        t.press(B::Rt);
        t.place = Place::Nobodys;
        assert_eq!(t.press(B::Guide), [Do::Up(LEFT)]);
        assert_eq!(t.tap(B::R3), []);
        assert!(!t.pad.has_it(Place::Nobodys));
    }

    #[test]
    fn the_sticks_move_as_fast_as_they_should() {
        let mut p = Pad::default();
        let now = Instant::now();
        assert_eq!(p.moves([0.1, -0.05], [0.09, 0.09], 1.0, 0.1, now), ([0.0; 2], [0; 2]));
        let (by, wheel) = p.moves([0.0, 1.0], [1.0, 0.0], 1.0, 0.1, now);
        assert!((by[0] - 150.0).abs() < 1e-6 && by[1] == 0.0);
        assert_eq!(wheel, [0, 192]);
        // (into a corner it isn't faster)
        let (by, _) = p.moves([0.0; 2], [1.0, 1.0], 2.0, 0.1, now);
        assert!((by[0].hypot(by[1]) - 300.0).abs() < 1e-6);
        let (by, _) = p.moves([0.0; 2], [0.57, 0.0], 1.0, 1.0, now);
        assert!((by[0] - 375.0).abs() < 1.0, "half way is a quarter as fast: {by:?}");
        p.slower = true;
        let (by, _) = p.moves([0.0; 2], [1.0, 0.0], 1.0, 0.1, now);
        assert!((by[0] - 45.0).abs() < 1e-6);
        // Small turns of the wheel aren't lost.
        let mut p = Pad::default();
        assert_eq!((0..1000).map(|_| p.moves([0.0, 0.3], [0.0; 2], 1.0, 0.001, now).1[1]).sum::<i32>(), (((0.3 - DEAD) / (1.0 - DEAD)).powi(2) * 1920.0) as i32);
    }

    #[test]
    fn a_click_stays_where_it_went_down() {
        let mut t = Try::new(Place::Desk);
        t.press(B::A);
        assert_eq!(t.pad.moves([0.0; 2], [1.0, 0.0], 1.0, 0.1, t.now + Duration::from_millis(150)).0, [0.0; 2]);
        assert!(t.pad.moves([0.0; 2], [1.0, 0.0], 1.0, 0.1, t.now + Duration::from_millis(210)).0[0] > 0.0, "then it drags");
        t.lift(B::A); t.tap(B::A);
        assert!(t.pad.moves([0.0; 2], [1.0, 0.0], 1.0, 0.1, t.now).0[0] > 0.0, "let go, it moves at once");
    }

    #[test]
    fn games_are_known_by_their_windows() {
        for a in ["steam_app_70", "Steam_app_70", "Notepad.exe", "wine", "winecfg", "gamescope"] { assert!(theirs(a, false, false), "{a}"); }
        for a in ["steam", "firefox", "brackhorn-files", "xterm", ""] { assert!(!theirs(a, false, false), "{a}"); }
        assert!(theirs("firefox", true, false));
        assert!(!theirs("brackhorn-videos", true, false));
        assert!(theirs("hearth-photos", false, true));
    }

    #[test]
    fn the_list_of_apps_is_read_and_a_broken_one_is_none() {
        let list = r#"{"about":"x","apps":[{"id":"hearth-mods","name":"Mods"},"beacon-app"]}"#;
        assert!(in_list(list, "hearth-mods") && in_list(list, "Beacon-App") && !in_list(list, "firefox"));
        assert!(!in_list("{", "hearth-mods"));
    }

    #[test]
    fn a_speed_thats_nonsense_is_the_normal_one() {
        assert_eq!((speed(f64::NAN), speed(9.0), speed(0.0), speed(1.4)), (1.0, 3.0, 0.2, 1.4));
    }
}
