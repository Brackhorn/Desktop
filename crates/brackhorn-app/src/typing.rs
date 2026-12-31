//! Tells the desktop when text can go into a window, so the keyboard on the screen comes up under a finger, and takes text that comes
//! from somewhere else than keys (what's said out loud).

use std::cell::RefCell;

use smithay_client_toolkit::{
    dispatch2::Dispatch2,
    reexports::{
        client::{Connection, Dispatch, QueueHandle, globals::GlobalList, protocol::wl_seat::WlSeat},
        protocols::wp::text_input::zv3::client::{
            zwp_text_input_manager_v3::ZwpTextInputManagerV3,
            zwp_text_input_v3::{self, ZwpTextInputV3},
        },
    },
};

use crate::NoEvents;

thread_local! { static FIELDS: RefCell<Vec<[f32; 4]>> = const { RefCell::new(Vec::new()) }; }

/// Text goes in here: said while drawing it. ([`crate::Editor`] says so itself.)
pub fn text_goes(x: f32, y: f32, w: f32, h: f32) { FIELDS.with_borrow_mut(|f| f.push([x, y, w, h])); }

/// Before a window is drawn again.
pub fn fields_anew() { FIELDS.with_borrow_mut(Vec::clear); }

fn goes_at(x: f32, y: f32) -> bool { FIELDS.with_borrow(|f| f.iter().any(|r| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3])) }
fn any() -> bool { FIELDS.with_borrow(|f| !f.is_empty()) }

/// A window text can be put into.
pub trait TypingHandler: Sized {
    fn typing(&mut self) -> &mut Typing;
    fn text_came(&mut self, text: String, qh: &QueueHandle<Self>);
}

pub struct TypingData;

#[derive(Default)]
pub struct Typing {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    /// The window has the keyboard: only then may it say anything.
    here: bool,
    on: bool,
    coming: String,
}

impl Typing {
    pub fn new<S>(globals: &GlobalList, qh: &QueueHandle<S>) -> Typing where S: Dispatch<ZwpTextInputManagerV3, NoEvents> + 'static {
        Typing { manager: globals.bind::<ZwpTextInputManagerV3, S, NoEvents>(qh, 1..=1, NoEvents).ok(), ..Default::default() }
    }

    /// There's a keyboard at this seat.
    pub fn seat<S>(&mut self, seat: &WlSeat, qh: &QueueHandle<S>) where S: Dispatch<ZwpTextInputV3, TypingData> + 'static {
        if self.input.is_none() { self.input = self.manager.as_ref().map(|m| m.get_text_input(seat, qh, TypingData)); }
    }

    fn say(&mut self, on: bool) {
        let Some(i) = self.input.as_ref().filter(|_| self.here) else { return };
        if !on && !self.on { return }
        if on { i.enable(); i.set_cursor_rectangle(0, 0, 0, 0); } else { i.disable(); }
        i.commit();
        self.on = on;
    }

    /// The window was pressed there. Said every time: somebody who put the keyboard away and taps again wants it back.
    pub fn pressed(&mut self, x: f32, y: f32) { self.say(goes_at(x, y)); }
    /// A field that isn't part of the window's own picture was pressed.
    pub fn pressed_field(&mut self) { self.say(true); }
    /// The window knows by itself whether something is written in now.
    pub fn written(&mut self, on: bool) { self.say(on); }
    /// After drawing: what was written in may be gone.
    pub fn drawn(&mut self, elsewhere: bool) { if self.on && !any() && !elsewhere { self.say(false); } }
}

impl<S: TypingHandler> Dispatch2<ZwpTextInputV3, S> for TypingData {
    fn event(&self, state: &mut S, _: &ZwpTextInputV3, event: zwp_text_input_v3::Event, _: &Connection, qh: &QueueHandle<S>) {
        let t = state.typing();
        match event {
            zwp_text_input_v3::Event::Enter { .. } => { t.here = true; t.on = false; }
            zwp_text_input_v3::Event::Leave { .. } => { t.here = false; t.on = false; t.coming.clear(); }
            zwp_text_input_v3::Event::CommitString { text } => t.coming = text.unwrap_or_default(),
            zwp_text_input_v3::Event::Done { .. } => {
                let text = std::mem::take(&mut t.coming);
                if !text.is_empty() { state.text_came(text, qh); }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_where_text_goes() {
        fields_anew();
        assert!(!any() && !goes_at(5.0, 5.0));
        text_goes(10.0, 10.0, 100.0, 36.0);
        assert!(any() && goes_at(10.0, 45.0) && !goes_at(9.0, 20.0) && !goes_at(50.0, 46.0));
        fields_anew();
        assert!(!any());
    }
}
