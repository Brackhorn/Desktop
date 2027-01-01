//! What an AI may do on this desktop, and what the person sees while it does. Asked over the same socket as Settings (`desk_link`), by the
//! PC's own helper: the open windows, the pointer, keys and typing. While one is at it there's a frame round the screen, a bar with what it's
//! doing, Pause and Stop, and its own pointer. It never acts on the lock screen or where a password is asked for, and only the person can
//! press what's on the bar or answer what it asks.

use std::{collections::HashMap, os::unix::net::UnixStream, time::{Duration, Instant}};

use brackhorn_ui::{Color, canvas::{Align, Canvas, Fonts, Weight}};
use serde_json::{Value, json};
use smithay::{
    backend::{
        allocator::Fourcc,
        input::{Axis, AxisSource, ButtonState, InputTime, KeyState},
        renderer::element::{Kind, memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement}},
    },
    desktop::Window,
    input::{keyboard::{Keysym, xkb}, pointer::{AxisFrame, MotionEvent}},
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Transform},
};

use crate::{desk_link::say, handlers::xdg::{window_app_id, window_title}, render::BrackhornElement, state::{Brackhorn, WindowMode, wstate}};

/// How long it still counts as being at it after the last thing it did.
const LASTS: Duration = Duration::from_secs(20);
const ASKS: Duration = Duration::from_secs(90);

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Is { #[default] Going, Paused, Stopped }

#[derive(Debug, Clone, Copy, PartialEq)]
enum On { Pause, Stop, Yes, No, Bar }

struct Ask { who: String, what: String, why: String, yes: String, until: Instant, app: UnixStream }

type Pictures = Vec<(MemoryRenderBuffer, Rectangle<f64, Logical>)>;

#[derive(Default)]
pub struct AiControl {
    who: String,
    doing: String,
    until: Option<Instant>,
    is: Is,
    /// The pointer is where the AI put it, until the person moves it.
    pointer: bool,
    /// What happens now comes from the AI, not from the person's own mouse and keyboard.
    acting: bool,
    hover: Option<On>,
    ask: Option<Ask>,
    ticking: bool,
    drawn: HashMap<String, (String, Pictures)>,
}

impl AiControl {
    pub fn shown(&self) -> bool { self.until.is_some_and(|t| Instant::now() < t) || (self.is == Is::Paused && self.until.is_some()) }
    /// Its own pointer is drawn, so the usual one isn't.
    pub fn has_pointer(&self) -> bool { self.pointer && self.shown() }
}

fn accent(p: &crate::theme::Palette) -> (Color, Color) { (p.primary, p.on_primary) }

fn width(f: &Fonts, t: &str, size: f32, w: Weight) -> f32 { Canvas::text_width(f, t, size, w) }

struct Bar { w: f32, doing_x: f32, pause: (f32, f32), stop: (f32, f32) }

const BAR_H: f32 = 52.0;
const CARD: (f32, f32) = (400.0, 148.0);

fn bar(f: &Fonts, who: &str, doing: &str, paused: bool) -> Bar {
    let doing_x = 58.0 + width(f, &says(who, paused), 14.5, Weight::Medium) + 14.0;
    let mut x = doing_x + width(f, doing, 13.5, Weight::Regular).min(320.0) + if doing.is_empty() { 0.0 } else { 16.0 };
    let pw = width(f, if paused { "Go on" } else { "Pause" }, 13.5, Weight::Medium) + 36.0;
    let pause = (x, pw);
    x += pw + 8.0;
    let sw = width(f, "Stop", 13.5, Weight::Medium) + 36.0;
    Bar { w: x + sw + 8.0, doing_x, pause, stop: (x, sw) }
}

fn says(who: &str, paused: bool) -> String { let who = if who.is_empty() { "An AI" } else { who }; if paused { format!("{who} is paused") } else { format!("{who} is using this PC") } }

/// The buttons of the question: No, then the one that does it. From, and how wide.
fn answers(f: &Fonts, yes: &str) -> [(f32, f32); 2] {
    let (y, n) = (width(f, yes, 13.5, Weight::Medium) + 36.0, width(f, "Not now", 13.5, Weight::Medium) + 36.0);
    let x = CARD.0 - 20.0 - y;
    [(x - 10.0 - n, n), (x, y)]
}

fn picture(c: &Canvas) -> MemoryRenderBuffer {
    MemoryRenderBuffer::from_slice(c.pixmap.data(), Fourcc::Abgr8888, c.physical_size(), 1, Transform::Normal, None)
}

fn button(c: &mut Canvas, f: &Fonts, (x, y, w): (f32, f32, f32), text: &str, bg: Color, fg: Color, lit: bool) {
    c.rounded_rect(x, y, w, 36.0, 18.0, bg);
    if lit { c.rounded_rect(x, y, w, 36.0, 18.0, fg.with_alpha(0.12)); }
    c.text(f, text, x + w / 2.0, y + 18.0, 13.5, Weight::Medium, Align::Center, fg);
}

/// "ctrl+shift+t" as what's held and what's pressed.
fn combo(keys: &str) -> Option<(Vec<u32>, Keysym)> {
    let mut parts: Vec<&str> = keys.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    // ("ctrl++" is the plus itself)
    if keys.trim_end().ends_with('+') { parts.push("plus"); }
    let key = parts.pop()?;
    let held = parts.iter().map(|m| Some(match m.to_lowercase().as_str() {
        "ctrl" | "control" => 29, "shift" => 42, "alt" => 56, "super" | "win" | "windows" | "meta" | "logo" => 125,
        _ => return None,
    })).collect::<Option<Vec<u32>>>()?;
    let name = match key.to_lowercase().as_str() {
        "enter" => "Return".into(), "esc" => "Escape".into(), "space" => "space".into(), "backspace" => "BackSpace".into(), "del" => "Delete".into(),
        "pageup" | "pgup" => "Prior".into(), "pagedown" | "pgdn" => "Next".into(), "printscreen" => "Print".into(),
        _ => key.to_string(),
    };
    // ("ctrl+S" is written for ctrl and s: Shift is held only when it's said)
    let name = if name.chars().count() == 1 && !held.is_empty() { name.to_lowercase() } else { name };
    let one = (name.chars().count() == 1).then(|| name.chars().next().map(Keysym::from_char)).flatten();
    let sym = one.unwrap_or_else(|| xkb::keysym_from_name(&name, xkb::KEYSYM_CASE_INSENSITIVE));
    (sym != Keysym::NoSymbol).then_some((held, sym))
}

/// Keys that would end the session or leave it are never pressed for an AI.
fn never(held: &[u32], sym: Keysym) -> bool {
    held.contains(&29) && held.contains(&56) && (matches!(sym, Keysym::BackSpace | Keysym::Delete) || (Keysym::F1.raw()..=Keysym::F12.raw()).contains(&sym.raw()))
}

impl Brackhorn {
    /// One thing an AI's helper asked. `None` when it's something else (Settings').
    pub fn ai_asked(&mut self, asked: &Value, app: &UnixStream) -> Option<()> {
        let mut back = app.try_clone().ok()?;
        let result: Result<Value, String> = if asked["windows"].as_bool() == Some(true) {
            Ok(json!({ "windows": self.ai_windows() }))
        } else if asked["ai"].is_object() {
            self.ai_begins(&asked["ai"])
        } else if asked["ask"].is_object() {
            match self.ai_asks(&asked["ask"], app) { Ok(()) => return Some(()), Err(e) => Err(e) }
        } else if asked["window"].is_u64() {
            self.ai_may().and_then(|()| self.ai_window(asked["window"].as_u64().unwrap_or_default() as usize, asked["do"].as_str().unwrap_or_default()))
        } else if let Some(text) = asked["type"].as_str() {
            self.ai_may().and_then(|()| self.ai_acts(|s| s.ai_types(text)))
        } else if let Some(keys) = asked["keys"].as_str() {
            self.ai_may().and_then(|()| self.ai_acts(|s| s.ai_presses(keys)))
        } else if asked["point"].is_array() {
            self.ai_may().and_then(|()| self.ai_acts(|s| s.ai_points(asked)))
        } else {
            return None;
        };
        let answer = match result {
            Ok(mut v) => { v["is"] = json!("done"); v }
            Err(why) => json!({ "is": "no", "error": why }),
        };
        say(&mut back, &answer.to_string());
        Some(())
    }

    fn ai_acts<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        self.somebody_here();
        self.ai.acting = true;
        let r = f(self);
        self.ai.acting = false;
        self.ai.until = Some(Instant::now() + LASTS);
        self.queue_redraw_all();
        r
    }

    fn ai_may(&self) -> Result<(), String> {
        if self.locked || self.greeter.is_some() { return Err("The PC is locked. Only the person can unlock it.".into()) }
        if self.auth.is_some() { return Err("A password is being asked for. Only the person answers that.".into()) }
        if self.ai.ask.is_some() { return Err("The person is being asked something. Only they answer it.".into()) }
        match self.ai.is {
            Is::Going => Ok(()),
            Is::Paused => Err("The person paused this. Wait until they press Go on.".into()),
            Is::Stopped => Err("The person pressed Stop. It's theirs to turn on again, in Settings, AI.".into()),
        }
    }

    fn ai_begins(&mut self, v: &Value) -> Result<Value, String> {
        // Turned on again in Settings: what was stopped may go on.
        if v["on"].as_bool() == Some(true) { self.ai.is = Is::Going; return Ok(json!({})) }
        if v["on"].as_bool() == Some(false) { self.ai.is = Is::Stopped; self.ai.until = None; self.queue_redraw_all(); return Ok(json!({})) }
        self.ai_may()?;
        let short = |k: &str, n: usize| v[k].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(n).collect::<String>();
        self.ai.who = Some(short("who", 24)).filter(|w| !w.is_empty()).unwrap_or_else(|| "An AI".into());
        self.ai.doing = short("doing", 80);
        self.ai.until = Some(Instant::now() + LASTS);
        self.ai_tick();
        self.queue_redraw_all();
        Ok(json!({}))
    }

    fn ai_asks(&mut self, v: &Value, app: &UnixStream) -> Result<(), String> {
        if self.locked || self.greeter.is_some() { return Err("The PC is locked, so nobody can be asked.".into()) }
        if self.ai.ask.is_some() { return Err("The person is being asked something already.".into()) }
        let app = app.try_clone().map_err(|e| e.to_string())?;
        let short = |k: &str, n: usize| v[k].as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(n).collect::<String>();
        self.ai.ask = Some(Ask { who: short("who", 24), what: short("what", 60), why: short("why", 200), yes: Some(short("yes", 24)).filter(|y| !y.is_empty()).unwrap_or_else(|| "Yes".into()), until: Instant::now() + ASKS, app });
        self.ai_tick();
        self.queue_redraw_all();
        Ok(())
    }

    fn ai_answered(&mut self, yes: bool) {
        let Some(mut a) = self.ai.ask.take() else { return };
        say(&mut a.app, &json!({ "is": "answer", "yes": yes }).to_string());
        self.queue_redraw_all();
    }

    /// While there's something on the screen: it goes away by itself, and nobody answering is a no.
    fn ai_tick(&mut self) {
        if std::mem::replace(&mut self.ai.ticking, true) { return }
        let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, state| {
            if state.ai.ask.as_ref().is_some_and(|a| Instant::now() > a.until || state.locked) { state.ai_answered(false); }
            if state.ai.shown() || state.ai.ask.is_some() { return TimeoutAction::ToDuration(Duration::from_secs(1)) }
            state.ai.ticking = false;
            state.ai.pointer = false;
            state.ai.until = None;
            state.ai.drawn.clear();
            state.queue_redraw_all();
            TimeoutAction::Drop
        });
    }

    fn ai_windows(&self) -> Vec<Value> {
        let front = self.focused_window();
        self.window_list().iter().map(|w| {
            let mode = wstate(w).mode.get();
            let r = self.frame_rect(w).map(|r| json!([r.loc.x, r.loc.y, r.size.w, r.size.h]));
            json!({ "id": w.id(), "title": window_title(w), "app": window_app_id(w), "front": front.as_ref() == Some(w), "minimized": self.minimized.iter().any(|(_, m)| m == w),
                "maximized": mode == WindowMode::Maximized, "fullscreen": mode == WindowMode::Fullscreen, "rect": r })
        }).collect()
    }

    fn ai_window(&mut self, id: usize, what: &str) -> Result<Value, String> {
        let w: Window = self.window_list().into_iter().find(|w| w.id() == id).ok_or("That window isn't open any more.")?;
        match what {
            "front" => self.activate_window(&w),
            "close" => self.close_window(&w),
            "minimize" => self.minimize_window(&w),
            "maximize" => { self.activate_window(&w); self.set_window_mode(&w, WindowMode::Maximized); }
            "restore" => { self.activate_window(&w); self.set_window_mode(&w, WindowMode::Floating); }
            _ => return Err("That can't be done with a window.".into()),
        }
        self.ai.until = Some(Instant::now() + LASTS);
        self.queue_redraw_all();
        Ok(json!({ "title": window_title(&w) }))
    }

    /// Where on the keyboard as it's set now a sign is: its key, and whether Shift and AltGr go with it.
    fn ai_keys(&mut self, wanted: &[Keysym]) -> HashMap<Keysym, (u32, bool, bool)> {
        let keyboard = self.keyboard.clone();
        keyboard.with_xkb_state(self, |ctx| {
            let xkb = ctx.xkb().lock().unwrap();
            let layout = xkb.active_layout().0;
            // SAFETY: the keymap is only read here, while its lock is held.
            let map = unsafe { xkb.keymap() };
            let mut found = HashMap::new();
            for level in 0..4u32 {
                for code in map.min_keycode().raw()..=map.max_keycode().raw() {
                    let layouts = map.num_layouts_for_key(code.into());
                    if layouts == 0 || level >= map.num_levels_for_key(code.into(), layout.min(layouts - 1)) { continue }
                    for sym in map.key_get_syms_by_level(code.into(), layout.min(layouts - 1), level) {
                        // (never the number pad: what it types depends on Num Lock)
                        if wanted.contains(sym) && !(79..=91).contains(&code) { found.entry(*sym).or_insert((code, level & 1 == 1, level & 2 == 2)); }
                    }
                }
            }
            found
        })
    }

    fn ai_key(&mut self, code: u32, down: bool) {
        self.dispatch_keyboard(code.into(), if down { KeyState::Pressed } else { KeyState::Released }, InputTime::now());
    }

    pub fn ai_tap(&mut self, held: &[u32], (code, shift, altgr): (u32, bool, bool)) {
        // (the numbers of keys the kernel uses, which are 8 less than the keyboard's own)
        let mut with: Vec<u32> = held.iter().map(|k| k + 8).collect();
        if shift && !with.contains(&50) { with.push(50); }
        if altgr { with.push(108); }
        for k in &with { self.ai_key(*k, true); }
        self.ai_key(code, true);
        self.ai_key(code, false);
        for k in with.iter().rev() { self.ai_key(*k, false); }
    }

    /// Paste, where the person is typing.
    pub fn press_paste(&mut self, terminal: bool) {
        let Some(v) = self.ai_keys(&[Keysym::v]).get(&Keysym::v).copied() else { return };
        self.ai_tap(if terminal { &[29, 42] } else { &[29] }, v);
    }

    pub fn ai_types(&mut self, text: &str) -> Result<Value, String> {
        if text.chars().count() > 4000 { return Err("That's more than 4,000 characters; type it in parts.".into()) }
        let sym = |c: char| match c { '\n' => Keysym::Return, '\t' => Keysym::Tab, c => Keysym::from_char(c) };
        let mut wanted: Vec<Keysym> = text.chars().map(sym).collect();
        wanted.sort_by_key(|s| s.raw());
        wanted.dedup();
        let keys = self.ai_keys(&wanted);
        // Everything or nothing: half a sentence helps nobody.
        let missing: String = text.chars().filter(|c| !keys.contains_key(&sym(*c))).take(8).collect();
        if !missing.is_empty() { return Err(format!("This keyboard has no key for {missing}. Copy it and paste it instead.")) }
        let caps = self.keyboard.modifier_state().caps_lock;
        for c in text.chars() {
            let (code, shift, altgr) = keys[&sym(c)];
            self.ai_tap(&[], (code, shift != (caps && c.is_alphabetic()), altgr));
        }
        Ok(json!({ "typed": text.chars().count() }))
    }

    fn ai_presses(&mut self, keys: &str) -> Result<Value, String> {
        let (held, sym) = combo(keys).ok_or("That isn't a key (like Enter, ctrl+s or alt+F4).")?;
        if never(&held, sym) { return Err("That would leave or end the desktop, so it isn't pressed.".into()) }
        let at = *self.ai_keys(&[sym]).get(&sym).ok_or("This keyboard has no such key.")?;
        self.ai_tap(&held, at);
        Ok(json!({ "pressed": keys }))
    }

    /// `point` is a place in a picture of all the screens, each way from 0 to 1.
    fn ai_points(&mut self, asked: &Value) -> Result<Value, String> {
        let at = |i: usize| asked["point"][i].as_f64().filter(|v| (0.0..=1.0).contains(v)).ok_or("That place isn't on the screen.");
        let (x, y) = (at(0)?, at(1)?);
        let all = self.outputs.iter().filter_map(|o| self.output_geometry(o)).reduce(|a, b| a.merge(b)).ok_or("There's no screen.")?;
        let pos: Point<f64, Logical> = (all.loc.x as f64 + x * all.size.w as f64, all.loc.y as f64 + y * all.size.h as f64).into();
        if self.output_under(pos).is_none() { return Err("There's no screen at that place.".into()) }
        if self.ai_hit(pos).is_some() { return Err("That's the person's own bar. Only they press it.".into()) }
        self.ai_moves(pos);
        self.ai.pointer = true;
        let button = match asked["click"].as_str() { None => None, Some("left") => Some(0x110), Some("right") => Some(0x111), Some("middle") => Some(0x112), Some(_) => return Err("There's no such button.".into()) };
        if let Some(b) = button {
            for _ in 0..asked["times"].as_u64().unwrap_or(1).clamp(1, 3) {
                self.dispatch_pointer_button(b, ButtonState::Pressed, InputTime::now());
                self.dispatch_pointer_button(b, ButtonState::Released, InputTime::now());
            }
        }
        // Held from here to another place.
        if asked["to"].is_array() {
            let to = |i: usize, from: i32, size: i32| asked["to"][i].as_f64().map(|v| from as f64 + v.clamp(0.0, 1.0) * size as f64).ok_or("That place isn't on the screen.");
            let end: Point<f64, Logical> = (to(0, all.loc.x, all.size.w)?, to(1, all.loc.y, all.size.h)?).into();
            self.dispatch_pointer_button(0x110, ButtonState::Pressed, InputTime::now());
            for i in 1..=12 { self.ai_moves(pos + (end - pos).upscale(i as f64 / 12.0)); }
            self.dispatch_pointer_button(0x110, ButtonState::Released, InputTime::now());
        }
        if let Some(by) = asked["scroll"].as_i64() {
            let axis = if asked["side"].as_bool() == Some(true) { Axis::Horizontal } else { Axis::Vertical };
            for _ in 0..by.unsigned_abs().min(50) {
                let frame = AxisFrame::new(InputTime::now()).source(AxisSource::Wheel).value(axis, 15.0 * by.signum() as f64).v120(axis, 120 * by.signum() as i32);
                let pointer = self.pointer.clone();
                pointer.axis(self, frame);
                pointer.frame(self);
            }
        }
        Ok(json!({}))
    }

    fn ai_moves(&mut self, pos: Point<f64, Logical>) {
        self.pointer_hidden_until_motion = false;
        let under = self.focus_under(pos);
        let pointer = self.pointer.clone();
        pointer.motion(self, under, &MotionEvent { location: pos, serial: SERIAL_COUNTER.next_serial(), time: InputTime::now() });
        pointer.frame(self);
        self.fly_moved(pos);
        self.slide_moved(pos);
    }

    // ---- the person's side

    fn ai_places(&self, output: &Output) -> Option<(Rectangle<i32, Logical>, Bar, Point<f64, Logical>, Point<f64, Logical>)> {
        let (geo, area) = (self.output_geometry(output)?, self.work_area(output));
        let b = bar(&self.ui.fonts, &self.ai.who, &self.ai.doing, self.ai.is == Is::Paused);
        let at = Point::from((area.loc.x as f64 + (area.size.w as f64 - b.w as f64) / 2.0, area.loc.y as f64 + 16.0));
        let card = Point::from(((area.loc.x + area.size.w) as f64 - CARD.0 as f64 - 18.0, (area.loc.y + area.size.h) as f64 - CARD.1 as f64 - 18.0));
        // (an app across the whole screen covers the bar, so the frame goes around all of it)
        let frame = if self.fullscreen_window(output).is_some() { Rectangle::from_size(geo.size) } else { Rectangle::new(area.loc - geo.loc, area.size) };
        Some((frame, b, at, card))
    }

    pub fn ai_has(&self, pos: Point<f64, Logical>) -> bool { !self.ai.acting && (self.ai.shown() || self.ai.ask.is_some()) && self.ai_hit(pos).is_some() }

    fn ai_hit(&self, pos: Point<f64, Logical>) -> Option<On> {
        if self.locked { return None }
        let main = self.outputs.first()?;
        let (_, b, at, card) = self.ai_places(main)?;
        let within = |x: f32, (from, w): (f32, f32)| x >= from && x < from + w;
        if let Some(a) = &self.ai.ask {
            let (x, y) = ((pos.x - card.x) as f32, (pos.y - card.y) as f32);
            if within(x, (0.0, CARD.0)) && within(y, (0.0, CARD.1)) {
                let [no, yes] = answers(&self.ui.fonts, &a.yes);
                return Some(if !within(y, (CARD.1 - 54.0, 36.0)) { On::Bar } else if within(x, yes) { On::Yes } else if within(x, no) { On::No } else { On::Bar });
            }
        }
        if self.ai.shown() {
            let (x, y) = ((pos.x - at.x) as f32, (pos.y - at.y) as f32);
            if within(x, (0.0, b.w)) && within(y, (0.0, BAR_H)) { return Some(if within(x, b.pause) { On::Pause } else if within(x, b.stop) { On::Stop } else { On::Bar }) }
        }
        None
    }

    /// The person's own mouse moved: the pointer is theirs again.
    pub fn ai_person_moved(&mut self, pos: Point<f64, Logical>) {
        if self.ai.acting || !(self.ai.shown() || self.ai.ask.is_some()) { return }
        self.ai.pointer = false;
        self.ai.hover = self.ai_hit(pos);
    }

    /// A press on the bar or the question. True when it was one, and goes nowhere else.
    pub fn ai_pressed(&mut self, state: ButtonState) -> bool {
        if self.ai.acting || !(self.ai.shown() || self.ai.ask.is_some()) { return false }
        let Some(on) = self.ai_hit(self.pointer.current_location()) else { return false };
        if state == ButtonState::Pressed {
            match on {
                On::Pause => {
                    self.ai.is = if self.ai.is == Is::Paused { Is::Going } else { Is::Paused };
                    self.ai.until = Some(Instant::now() + LASTS);
                }
                On::Stop => {
                    self.ai.is = Is::Stopped;
                    self.ai.until = None;
                    self.ai.pointer = false;
                    // Off for good, in the one place that says so, until the person turns it on again.
                    crate::session::spawn("hearth-helper allow off");
                }
                On::Yes => self.ai_answered(true),
                On::No => self.ai_answered(false),
                On::Bar => {}
            }
            self.queue_redraw_all();
        }
        true
    }

    /// What's shown over everything while an AI is at it.
    pub fn ai_overlay(&mut self, output: &Output) -> Vec<BrackhornElement> {
        if self.locked || self.greeter.is_some() || !(self.ai.shown() || self.ai.ask.is_some()) { return Vec::new() }
        let Some(geo) = self.output_geometry(output) else { return Vec::new() };
        let Some((area, b, at, card)) = self.ai_places(output) else { return Vec::new() };
        let scale = output.current_scale().fractional_scale();
        let main = self.outputs.first() == Some(output);
        let pos = self.pointer.current_location() - geo.loc.to_f64();
        let has_pointer = self.ai.has_pointer() && Rectangle::from_size(geo.size).to_f64().contains(pos);
        let key = format!("{scale} {area:?} {} {} {:?} {:?} {} {:?} {}", self.ai.who, self.ai.doing, self.ai.is, self.ai.hover, self.ai.shown(), self.ai.ask.as_ref().map(|a| (&a.what, &a.why)), self.ui.palette.primary.hex());
        if self.ai.drawn.get(&output.name()).is_none_or(|(k, _)| *k != key) {
            let (f, p) = (self.ui.fonts.clone(), self.ui.palette.clone());
            let (acc, on_acc) = accent(&p);
            let gray = p.surface.layer(p.on_surface, 0.16);
            let mut v: Pictures = Vec::new();
            let s = scale as f32;
            // Its pointer first, so it's on top; its place is worked out when it's shown.
            let who_w = width(&f, &self.ai.who, 12.5, Weight::Medium) + 20.0;
            let mut c = Canvas::new(34.0 + who_w, 52.0, s);
            c.polygon(&[(2.0, 2.0), (25.0, 14.0), (15.0, 17.5), (11.0, 27.0)], acc, 1.6, Color::rgba(1.0, 1.0, 1.0, 1.0));
            c.rounded_rect(28.0, 26.0, who_w, 22.0, 11.0, acc);
            c.text(&f, &self.ai.who, 28.0 + who_w / 2.0, 37.0, 12.5, Weight::Medium, Align::Center, on_acc);
            v.push((picture(&c), Rectangle::from_size((34.0 + who_w as f64, 52.0).into())));
            if let Some(a) = self.ai.ask.as_ref().filter(|_| main) {
                let mut c = Canvas::new(CARD.0, CARD.1, s);
                c.rounded_rect(0.0, 0.0, CARD.0, CARD.1, 14.0, p.surface);
                c.rounded_rect_outline(0.0, 0.0, CARD.0, CARD.1, 14.0, 1.0, p.outline_variant);
                let title = Canvas::ellipsize(&f, &format!("{} wants to {}", a.who, a.what), 15.0, Weight::Medium, CARD.0 - 40.0);
                c.text(&f, &title, 20.0, 26.0, 15.0, Weight::Medium, Align::Start, p.on_surface);
                for (i, line) in Canvas::wrap(&f, &a.why, 13.0, Weight::Regular, CARD.0 - 40.0, 2).iter().enumerate() {
                    c.text(&f, line, 20.0, 50.0 + i as f32 * 19.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
                }
                let [no, yes] = answers(&f, &a.yes);
                button(&mut c, &f, (no.0, CARD.1 - 54.0, no.1), "Not now", gray, p.on_surface, self.ai.hover == Some(On::No));
                button(&mut c, &f, (yes.0, CARD.1 - 54.0, yes.1), &a.yes, acc, on_acc, self.ai.hover == Some(On::Yes));
                v.push((picture(&c), Rectangle::new(card - geo.loc.to_f64(), (CARD.0 as f64, CARD.1 as f64).into())));
            }
            if self.ai.shown() {
                if main {
                    let mut c = Canvas::new(b.w, BAR_H, s);
                    c.rounded_rect(0.0, 0.0, b.w, BAR_H, 26.0, p.surface);
                    c.rounded_rect_outline(0.0, 0.0, b.w, BAR_H, 26.0, 1.5, acc);
                    c.circle(34.0, 26.0, 9.0, acc);
                    c.circle(38.5, 22.5, 8.0, p.surface);
                    let paused = self.ai.is == Is::Paused;
                    c.text(&f, &says(&self.ai.who, paused), 58.0, 26.0, 14.5, Weight::Medium, Align::Start, p.on_surface);
                    c.text(&f, &Canvas::ellipsize(&f, &self.ai.doing, 13.5, Weight::Regular, 320.0), b.doing_x, 26.0, 13.5, Weight::Regular, Align::Start, p.on_surface_variant);
                    button(&mut c, &f, (b.pause.0, 8.0, b.pause.1), if paused { "Go on" } else { "Pause" }, gray, p.on_surface, self.ai.hover == Some(On::Pause));
                    button(&mut c, &f, (b.stop.0, 8.0, b.stop.1), "Stop", acc, on_acc, self.ai.hover == Some(On::Stop));
                    v.push((picture(&c), Rectangle::new(at - geo.loc.to_f64(), (b.w as f64, BAR_H as f64).into())));
                }
                // The frame: a line in the accent that fades inwards, one dot wide and stretched along each edge.
                const GLOW: usize = 40;
                let strip = |across: bool, flip: bool| {
                    let (w, h) = if across { (1.0, GLOW as f32) } else { (GLOW as f32, 1.0) };
                    let mut c = Canvas::new(w, h, 1.0);
                    for i in 0..GLOW {
                        let a = if i < 4 { 1.0 } else { 0.30 * (1.0 - i as f32 / GLOW as f32).powi(2) };
                        let at = if flip { GLOW - 1 - i } else { i } as f32;
                        if across { c.rounded_rect(0.0, at, 1.0, 1.0, 0.0, acc.with_alpha(a)); } else { c.rounded_rect(at, 0.0, 1.0, 1.0, 0.0, acc.with_alpha(a)); }
                    }
                    picture(&c)
                };
                let (l, g) = (area.to_f64(), GLOW as f64);
                v.push((strip(true, false), Rectangle::new(l.loc, (l.size.w, g).into())));
                v.push((strip(true, true), Rectangle::new((l.loc.x, l.loc.y + l.size.h - g).into(), (l.size.w, g).into())));
                v.push((strip(false, false), Rectangle::new(l.loc, (g, l.size.h).into())));
                v.push((strip(false, true), Rectangle::new((l.loc.x + l.size.w - g, l.loc.y).into(), (g, l.size.h).into())));
            }
            self.ai.drawn.insert(output.name(), (key, v));
        }
        let renderer = self.backend.renderer();
        let Some((_, pictures)) = self.ai.drawn.get(&output.name()) else { return Vec::new() };
        pictures.iter().enumerate().filter(|(i, _)| *i > 0 || has_pointer).filter_map(|(i, (buffer, r))| {
            let loc = if i == 0 { pos - Point::from((2.0, 2.0)) } else { r.loc };
            MemoryRenderBufferRenderElement::from_buffer(renderer, loc.to_physical(scale), buffer, None, None, Some(r.size.to_i32_round()), Kind::Unspecified).ok().map(BrackhornElement::Memory)
        }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read_as_people_write_them() {
        assert_eq!(combo("Enter"), Some((vec![], Keysym::Return)));
        assert_eq!(combo("ctrl+shift+t"), Some((vec![29, 42], Keysym::t)));
        assert_eq!(combo("alt+F4"), Some((vec![56], Keysym::F4)));
        assert_eq!(combo("ctrl+S"), Some((vec![29], Keysym::s)));
        assert_eq!(combo("ctrl++"), Some((vec![29], Keysym::plus)));
        assert_eq!(combo("super+pageup"), Some((vec![125], Keysym::Prior)));
        assert_eq!(combo("hyper+x"), None);
        assert_eq!(combo("notakey"), None);
    }

    #[test]
    fn nothing_that_ends_the_desktop_is_pressed() {
        for keys in ["ctrl+alt+backspace", "ctrl+alt+Delete", "ctrl+alt+F2"] {
            let (held, sym) = combo(keys).unwrap();
            assert!(never(&held, sym), "{keys}");
        }
        for keys in ["alt+F4", "ctrl+alt+t", "Delete"] {
            let (held, sym) = combo(keys).unwrap();
            assert!(!never(&held, sym), "{keys}");
        }
    }

    #[test]
    fn the_buttons_are_apart_and_on_the_bar() {
        let f = Fonts::load(None);
        for (who, doing, paused) in [("Robin", "Opening Steam", false), ("Sam", "", true), ("An AI with a long name", &"x".repeat(80), false)] {
            let b = bar(&f, who, doing, paused);
            assert!(b.pause.0 > 58.0 && b.pause.0 + b.pause.1 < b.stop.0 && b.stop.0 + b.stop.1 < b.w, "{who}");
        }
        let [no, yes] = answers(&f, "Restart");
        assert!(no.0 > 0.0 && no.0 + no.1 < yes.0 && yes.0 + yes.1 < CARD.0);
    }
}
