//! Fingers on the screen. Programs that know touch get it as touch. The desktop itself, and Brackhorn's own apps, get what a mouse would do:
//! a tap is a click, held down is the other button, and a finger drawn over an app scrolls it.

use std::time::{Duration, Instant};

use smithay::{
    backend::input::{AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputTime, TouchEvent, TouchSlot},
    input::{pointer::AxisFrame, touch::{DownEvent, MotionEvent, UpEvent}},
    output::Output,
    utils::{Logical, Point, SERIAL_COUNTER},
};

use crate::{input::Under, state::Brackhorn};

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
/// This far is a stroke and not a tap any more.
const STROKE: f64 = 12.0;
const HELD: Duration = Duration::from_millis(550);

enum Is { Key, App, Mouse { from: Point<f64, Logical>, at: Point<f64, Logical>, since: Instant, scrolls: bool, moving: bool }, Nothing }

#[derive(Default)]
pub struct Touches { now: Vec<(TouchSlot, Is)> }

impl Brackhorn {
    /// The screen that's touched: the one built in, or the main one.
    fn touched_screen(&self) -> Option<Output> {
        self.outputs.iter().find(|o| ["eDP", "DSI", "LVDS"].iter().any(|n| o.name().starts_with(n))).or(self.outputs.first()).cloned()
    }

    /// Where on all the screens. A panel that's built in sideways is touched sideways too.
    pub fn touch_at<B: InputBackend>(&self, e: &impl AbsolutePositionEvent<B>) -> Option<Point<f64, Logical>> {
        let o = self.touched_screen()?;
        let geo = self.output_geometry(&o)?;
        let t = o.current_transform();
        let size = t.invert().transform_size(geo.size);
        Some(t.transform_point_in(e.position_transformed(size), &size.to_f64()) + geo.loc.to_f64())
    }

    pub fn on_touch_down<B: InputBackend>(&mut self, e: B::TouchDownEvent) { if let Some(p) = self.touch_at(&e) { self.finger_down(e.slot(), p, e.time()); } }
    pub fn on_touch_motion<B: InputBackend>(&mut self, e: B::TouchMotionEvent) { if let Some(p) = self.touch_at(&e) { self.finger_moved(e.slot(), p, e.time()); } }

    pub fn finger_down(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: InputTime) {
        if !std::mem::replace(&mut self.ui.touched, true) { self.ui.mark_dirty(); }
        if self.osk_down(Some(slot), pos) { self.touches.now.push((slot, Is::Key)); return }
        self.tapped(Some(pos));
        // (one finger is the mouse at a time)
        if self.touches.now.iter().any(|t| matches!(t.1, Is::Mouse { .. })) { self.touches.now.push((slot, Is::Nothing)); return }
        let ours = self.greeter.is_some() || self.auth.is_some() || self.locked || self.screenshot_active() || self.magnifier_has(pos) || self.ai_has(pos);
        let mut scrolls = false;
        if !ours && let Under::Surface(target, loc) = self.under(pos) {
            let window = self.window_for_target(&target);
            let known = window.as_ref().is_some_and(|w| !crate::handlers::xdg::window_app_id(w).starts_with("brackhorn"));
            if known && let Some(touch) = self.seat.get_touch() {
                if self.fly_open() { self.fly_close(); }
                if self.focused_window() != window && window.as_ref().is_some_and(crate::shell::is_managed) { self.focus_window(window.as_ref()); }
                touch.down(self, Some((target, loc)), &DownEvent { slot, location: pos, serial: SERIAL_COUNTER.next_serial(), time });
                touch.frame(self);
                self.touches.now.push((slot, Is::App));
                self.queue_redraw_all();
                return;
            }
            scrolls = window.is_some();
        }
        self.pointer_to(pos, time);
        self.touches.now.push((slot, Is::Mouse { from: pos, at: pos, since: Instant::now(), scrolls, moving: false }));
    }

    pub fn finger_moved(&mut self, slot: TouchSlot, pos: Point<f64, Logical>, time: InputTime) {
        self.tap_moved(pos, STROKE);
        let Some(t) = self.touches.now.iter_mut().find(|t| t.0 == slot) else { return };
        match &mut t.1 {
            Is::Key | Is::Nothing => {}
            Is::App => {
                let focus = match self.under(pos) { Under::Surface(t, l) => Some((t, l)), _ => None };
                if let Some(touch) = self.seat.get_touch() { touch.motion(self, focus, &MotionEvent { slot, location: pos, time }); touch.frame(self); }
            }
            Is::Mouse { from, at, scrolls, moving, .. } => {
                let (start, before) = (*from, *at);
                let begins = !*moving;
                if begins && (pos - start).x.hypot((pos - start).y) < STROKE { return }
                *moving = true;
                *at = pos;
                if *scrolls {
                    let by = before - pos;
                    let frame = AxisFrame::new(time).source(AxisSource::Finger).value(Axis::Vertical, by.y).value(Axis::Horizontal, by.x);
                    let pointer = self.pointer.clone();
                    pointer.axis(self, frame);
                    pointer.frame(self);
                    self.queue_redraw_all();
                } else {
                    if begins { self.press(LEFT, ButtonState::Pressed, time); }
                    self.pointer_to(pos, time);
                }
            }
        }
    }

    pub fn finger_up(&mut self, slot: TouchSlot, time: InputTime) {
        let Some(i) = self.touches.now.iter().position(|t| t.0 == slot) else { return };
        match self.touches.now.remove(i).1 {
            Is::Key => { self.osk_up(Some(slot)); }
            Is::Nothing => {}
            Is::App => if let Some(touch) = self.seat.get_touch() { touch.up(self, &UpEvent { slot, serial: SERIAL_COUNTER.next_serial(), time }); touch.frame(self); },
            Is::Mouse { scrolls: true, moving: true, .. } => {
                let pointer = self.pointer.clone();
                pointer.axis(self, AxisFrame::new(time).source(AxisSource::Finger).stop(Axis::Vertical).stop(Axis::Horizontal));
                pointer.frame(self);
            }
            Is::Mouse { moving: true, .. } => self.press(LEFT, ButtonState::Released, time),
            Is::Mouse { since, .. } => {
                let button = if since.elapsed() > HELD { RIGHT } else { LEFT };
                self.press(button, ButtonState::Pressed, time);
                self.press(button, ButtonState::Released, time);
            }
        }
        // There's no arrow where a finger was.
        self.pointer_hidden_until_motion = true;
        self.queue_redraw_all();
    }

    pub fn touch_stopped(&mut self) {
        if let Some(touch) = self.seat.get_touch() { touch.cancel(self); }
        for (slot, is) in std::mem::take(&mut self.touches.now) {
            match is { Is::Key => { self.osk_up(Some(slot)); } Is::Mouse { moving: true, scrolls: false, .. } => self.press(LEFT, ButtonState::Released, InputTime::now()), _ => {} }
        }
    }

    fn press(&mut self, button: u32, state: ButtonState, time: InputTime) { self.any_button(button, state, time); }
}
