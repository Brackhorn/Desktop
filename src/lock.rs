//! Locking the screen: the login screen's own page over the running session, until the person's password is right.

use std::time::Duration;

use smithay::{
    input::pointer::MotionEvent,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::SERIAL_COUNTER,
};
use tracing::{info, warn};

use crate::{state::Brackhorn, ui::greeter::Greeter};

impl Brackhorn {
    /// Locks the screen. When the password couldn't be checked here, an installed locker is used, else it stays open:
    /// a person is never locked out of their own PC.
    pub fn lock_screen(&mut self) {
        if self.locked || self.greeter.is_some() {
            return;
        }
        let Some(greeter) = Greeter::locked() else {
            match crate::config::first_installed(&["swaylock", "hyprlock", "gtklock"]) {
                Some(locker) => crate::session::spawn(&locker),
                None => warn!("the screen can't be locked: there is nothing to check the password with"),
            }
            return;
        };
        let focused = self.focused_window();
        let serial = SERIAL_COUNTER.next_serial();
        self.release_window_input(serial);
        self.ui.close_all();
        self.super_tap = false;
        self.greeter = Some(greeter);
        // An administrator's question isn't left open over the lock. The next one waits (auth_next).
        self.auth_cancel();
        let keyboard = self.keyboard.clone();
        keyboard.unset_grab(self);
        keyboard.set_focus(self, None, serial);
        // The window under the pointer gets nothing more either.
        let pointer = self.pointer.clone();
        let location = pointer.current_location();
        pointer.motion(self, None, &MotionEvent { location, serial, time: smithay::backend::input::InputTime::now() });
        pointer.frame(self);
        info!("screen locked");
        let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(30)), move |_, _, state| {
            let Some(g) = state.greeter.as_mut().filter(|g| g.is_lock()) else { return TimeoutAction::Drop };
            if g.poll() {
                state.greeter = None;
                info!("screen unlocked");
                state.focus_window(focused.as_ref());
                state.auth_next();
                state.queue_redraw_all();
                return TimeoutAction::Drop;
            }
            let wait = if g.animating() { 16 } else { 100 };
            if wait == 16 {
                state.queue_redraw_all();
            }
            TimeoutAction::ToDuration(Duration::from_millis(wait))
        });
        self.queue_redraw_all();
    }
}
