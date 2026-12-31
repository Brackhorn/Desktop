//! Easier to see, hear and touch: colors somebody can't tell apart are moved to where they can, the screen lights up when a sound calls,
//! and the keyboard on the screen comes up when a finger taps where text goes.

use std::{io::{BufRead, BufReader}, process::{Child, Command, Stdio}, time::{Duration, Instant}};

use smithay::{
    backend::{allocator::Fourcc, renderer::{element::{Id, Kind, solid::SolidColorRenderElement}, gles::{GlesTexProgram, Uniform}, utils::CommitCounter}},
    output::Output,
    reexports::{calloop::{channel, timer::{TimeoutAction, Timer}}, wayland_server::protocol::wl_surface::WlSurface},
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::{text_input::{TextInputActivation, TextInputManagerState, TextInputSeat}, xdg_system_bell::{XdgSystemBellHandler, XdgSystemBellState}},
};

use crate::{config::Colors, hdr::HdrPipeline, render::{BrackhornElement, SceneResult}, state::{Brackhorn, ostate}};

/// How long it's lit, and how long until it may be again: flashing quickly can hurt people.
const LIT: Duration = Duration::from_millis(450);
const APART: Duration = Duration::from_millis(1200);
/// A program says where its text goes a moment after the tap.
const TAPPED: Duration = Duration::from_millis(1500);

struct Shifted { colors: Colors, output: String, size: Size<i32, Physical>, scale: f64, hdr: bool, through: HdrPipeline }

#[derive(Default)]
pub struct Easier {
    program: Option<GlesTexProgram>,
    /// It didn't work on this graphics card: not tried again every frame.
    cannot: bool,
    screens: Vec<Shifted>,
    lit: Option<Instant>,
    flash_id: Option<Id>,
    ears: Option<Child>,
    /// A finger's last tap, and where.
    tap: Option<(Instant, Point<f64, Logical>)>,
    /// Text goes into the program in front.
    pub writing: bool,
    /// Counts the times it changed, so an old wish to put the keyboard away is dropped.
    turn: u64,
}

/// How much of red, green and blue goes into each. What the eye misses is moved into what it sees (Fidaner's way, on Viénot's model of
/// the eye); white, black and every gray stay as they are.
fn shift(c: Colors) -> Option<[[f32; 3]; 3]> {
    Some(match c {
        Colors::None => return None,
        Colors::Red => [[1.0, 0.0, 0.0], [0.41005, 0.58995, 0.0], [0.58513, -0.58513, 1.0]],
        Colors::Green => [[1.0, 0.0, 0.0], [0.13788, 0.86212, 0.0], [0.49639, -0.49639, 1.0]],
        Colors::Blue => [[1.0, 0.0, 0.0], [0.0, 1.03691, -0.03691], [0.0, -0.96309, 1.96309]],
        Colors::Gray => [[0.2126, 0.7152, 0.0722]; 3],
    })
}

/// The number of the sound that just began, in a line of `pactl subscribe`.
fn began(line: &str) -> Option<u64> { line.strip_prefix("Event 'new' on sink-input #")?.trim().parse().ok() }

/// Whether that sound calls somebody, and isn't music, a game or a film.
fn calls(list: &str, number: u64) -> bool {
    let Ok(list) = serde_json::from_str::<serde_json::Value>(list) else { return false };
    list.as_array().into_iter().flatten().filter(|s| s["index"].as_u64() == Some(number))
        .any(|s| matches!(s["properties"]["media.role"].as_str().unwrap_or("").to_lowercase().as_str(), "event" | "notification" | "alert" | "phone"))
}

pub fn install(state: &mut Brackhorn) {
    XdgSystemBellState::new::<Brackhorn>(&state.display_handle);
    TextInputManagerState::new::<Brackhorn>(&state.display_handle);
    // (programs only say where text goes when somebody wants to know)
    state.seat.text_input().set_compositor_input_method(true);
    state.tend_flash();
}

impl XdgSystemBellHandler for Brackhorn { fn ring(&mut self, _: Option<WlSurface>) { self.flash_now(); } }

impl TextInputActivation for Brackhorn {
    fn activated(&mut self, _: Option<(smithay::reexports::wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::ContentHint, smithay::reexports::wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::ContentPurpose)>) {
        self.easier.writing = true;
        self.easier.turn += 1;
        if self.easier.tap.take_if(|t| t.0.elapsed() < TAPPED).is_some() { self.osk_comes(); }
    }

    fn deactivated(&mut self) { self.writing_ended(); }
}

impl Brackhorn {
    pub fn shift_colors(&mut self, output: &Output, scene: &mut SceneResult) {
        let Some(m) = shift(self.config.access.colors) else { self.easier.screens.clear(); return };
        if self.easier.cannot { return }
        let Some(geo) = self.output_geometry(output) else { return };
        let scale = output.current_scale().fractional_scale();
        let size: Size<i32, Physical> = geo.size.to_f64().to_physical(scale).to_i32_round();
        let (name, hdr) = (output.name(), ostate(output).hdr_enabled.get());
        let renderer = self.backend.renderer();
        let e = &mut self.easier;
        if e.program.is_none() {
            match crate::color::shift_program(renderer) {
                Ok(p) => e.program = Some(p),
                Err(err) => { tracing::warn!("the colors can't be moved on this graphics card: {err}"); e.cannot = true; return }
            }
        }
        if e.screens.iter().all(|s| s.colors != self.config.access.colors || s.output != name || s.size != size || s.scale != scale || s.hdr != hdr) {
            e.screens.retain(|s| s.output != name);
            let format = if hdr { Fourcc::Abgr16161616f } else { Fourcc::Abgr8888 };
            let Some(p) = e.program.clone() else { return };
            match HdrPipeline::through(renderer, p, format, size, scale) {
                Ok(through) => e.screens.push(Shifted { colors: self.config.access.colors, output: name.clone(), size, scale, hdr, through }),
                Err(err) => { tracing::warn!("no room for moving the colors: {err}"); return }
            }
        }
        let Some(s) = e.screens.iter_mut().find(|s| s.output == name) else { return };
        let uniforms = ["red", "green", "blue"].into_iter().zip(m).map(|(n, v)| Uniform::new(n, v)).collect();
        // (what's behind stays in the scene: that's how each program learns that it's seen)
        match s.through.render_with(renderer, &scene.elements, uniforms, false) {
            Ok((e, _)) => scene.elements.insert(0, BrackhornElement::Through(e)),
            Err(err) => tracing::warn!("moving the colors failed: {err}"),
        }
    }

    /// A sound called.
    pub fn flash_now(&mut self) {
        if !self.config.access.flash || self.easier.lit.is_some_and(|t| t.elapsed() < APART) { return }
        self.easier.lit = Some(Instant::now());
        let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(16)), |_, _, state| {
            state.queue_redraw_all();
            if state.easier.lit.is_some_and(|t| t.elapsed() < LIT + Duration::from_millis(60)) { TimeoutAction::ToDuration(Duration::from_millis(16)) } else { TimeoutAction::Drop }
        });
        self.queue_redraw_all();
    }

    pub fn flash(&mut self, output: &Output) -> Vec<BrackhornElement> {
        let Some(at) = self.easier.lit.map(|t| t.elapsed()).filter(|t| *t < LIT) else { return Vec::new() };
        let Some(geo) = self.output_geometry(output) else { return Vec::new() };
        let a = 0.6 * (1.0 - at.as_secs_f32() / LIT.as_secs_f32());
        let id = self.easier.flash_id.get_or_insert_with(Id::new).clone();
        let place = Rectangle::from_size(geo.size.to_f64().to_physical(output.current_scale().fractional_scale()).to_i32_round());
        vec![BrackhornElement::Solid(SolidColorRenderElement::new(id, place, CommitCounter::from(at.as_millis() as usize), [a, a, a, a], Kind::Unspecified))]
    }

    /// Listens for sounds that call only while that's wanted.
    pub fn tend_flash(&mut self) {
        if !self.config.access.flash {
            if let Some(mut c) = self.easier.ears.take() { let _ = c.kill(); let _ = c.wait(); }
            return;
        }
        if self.easier.ears.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) { return }
        let Ok(mut child) = Command::new("pactl").arg("subscribe").env("LC_ALL", "C").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return };
        let Some(out) = child.stdout.take() else { return };
        self.easier.ears = Some(child);
        let (tx, rx) = channel::channel::<()>();
        let _ = self.loop_handle.insert_source(rx, |event, _, state| if let channel::Event::Msg(()) = event { state.flash_now(); });
        let _ = std::thread::Builder::new().name("brackhorn-ears".into()).spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let Some(n) = began(&line) else { continue };
                let list = Command::new("pactl").args(["--format=json", "list", "sink-inputs"]).stderr(Stdio::null()).output();
                if list.is_ok_and(|l| calls(&String::from_utf8_lossy(&l.stdout), n)) && tx.send(()).is_err() { break }
            }
        });
    }

    /// A finger came down on something that isn't the keyboard, or went on and drew over it (`None`).
    pub fn tapped(&mut self, at: Option<Point<f64, Logical>>) { self.easier.tap = at.map(|p| (Instant::now(), p)); }
    pub fn tap_moved(&mut self, to: Point<f64, Logical>, far: f64) {
        if self.easier.tap.is_some_and(|(_, p)| (to - p).x.hypot((to - p).y) > far) { self.easier.tap = None; }
    }

    fn osk_comes(&mut self) {
        if !self.config.access.keyboard || self.osk_on() { return }
        self.osk_show();
        self.osk_came_by_itself();
    }

    /// The text field was left. (going from one to the next, the keyboard stays)
    pub fn writing_ended(&mut self) {
        self.easier.writing = false;
        self.easier.turn += 1;
        let turn = self.easier.turn;
        if !self.osk_by_itself() { return }
        let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(300)), move |_, _, state| {
            if state.easier.turn == turn && state.osk_by_itself() { state.osk_hide(); }
            TimeoutAction::Drop
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn through(c: Colors, v: [f32; 3]) -> [f32; 3] { shift(c).unwrap().map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2]) }

    #[test]
    fn grays_stay_and_red_and_green_come_apart() {
        for c in [Colors::Red, Colors::Green, Colors::Blue, Colors::Gray] {
            for g in [0.0, 0.2, 1.0] { for v in through(c, [g; 3]) { assert!((v - g).abs() < 0.001, "{c:?} {g} {v}"); } }
        }
        assert!(shift(Colors::None).is_none());
        // A red and a green as bright as each other get different amounts of blue, which these eyes do see.
        for c in [Colors::Red, Colors::Green] { assert!(through(c, [0.5, 0.0, 0.2])[2] - through(c, [0.0, 0.3, 0.2])[2] > 0.3); }
        let g = through(Colors::Gray, [0.9, 0.1, 0.4]);
        assert!(g[0] == g[1] && g[1] == g[2]);
    }

    #[test]
    fn only_sounds_that_call_light_it_up() {
        assert_eq!(began("Event 'new' on sink-input #71"), Some(71));
        assert_eq!(began("Event 'remove' on sink-input #71"), None);
        assert_eq!(began("Event 'new' on sink #3"), None);
        let list = r#"[{"index":71,"properties":{"media.role":"event"}},{"index":72,"properties":{"media.role":"Music"}},{"index":73,"properties":{}}]"#;
        assert!(calls(list, 71) && !calls(list, 72) && !calls(list, 73) && !calls("", 71));
    }
}
