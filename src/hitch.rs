//! What kept the desktop from answering. Everything it does is done one after the other, so a part that takes long is a pointer that
//! stands still: the log says which part it was, and how long the mouse waited.

use std::{
    cell::{Cell, RefCell},
    time::{Duration, Instant},
};

use tracing::warn;

/// Longer than this for one part and the pointer is seen to hang.
pub const HITCH: Duration = Duration::from_millis(50);
/// The mouse moved this long before anybody looked.
const WAITED: Duration = Duration::from_millis(100);

thread_local! {
    static SAID: RefCell<Vec<Instant>> = const { RefCell::new(Vec::new()) };
    /// The last part that took long: what the mouse waited for, most likely.
    static LAST: Cell<Option<(&'static str, Duration, Instant)>> = const { Cell::new(None) };
}

/// Whether one more may be said: 20 in any minute.
pub fn may_say() -> bool { SAID.with(|h| allowed(&mut h.borrow_mut(), Instant::now())) }

fn allowed(said: &mut Vec<Instant>, now: Instant) -> bool {
    said.retain(|t| now.saturating_duration_since(*t) < Duration::from_secs(60));
    let ok = said.len() < 20;
    if ok { said.push(now); }
    ok
}

/// Does one part, and says so when it took long.
pub fn piece<R>(what: &'static str, f: impl FnOnce() -> R) -> R {
    let start = Instant::now();
    let r = f();
    let long = start.elapsed();
    if took(what, long) && may_say() { warn!(took = ?long, what, "the desktop stood still for a moment"); }
    r
}

/// Remembers a part that took long, for the mouse that waited for it.
pub fn took(what: &'static str, long: Duration) -> bool {
    let hitch = long > HITCH;
    if hitch { LAST.set(Some((what, long, Instant::now()))); }
    hitch
}

/// How long the mouse's last move lay there. More than an hour isn't a wait: the PC slept, or the clocks differ.
pub fn waited(long: Duration) {
    if long < WAITED || long > Duration::from_secs(3600) || !may_say() { return }
    let (what, took) = LAST.get().filter(|(_, _, at)| at.elapsed() < long).map_or(("not known", Duration::ZERO), |(w, t, _)| (w, t));
    warn!(waited = ?long, what, ?took, "the mouse had to wait");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_isnt_filled_with_it() {
        let (mut said, start) = (Vec::new(), Instant::now());
        assert_eq!((0..100).filter(|_| allowed(&mut said, start)).count(), 20);
        assert!(!allowed(&mut said, start + Duration::from_secs(59)) && allowed(&mut said, start + Duration::from_secs(61)));
    }

    #[test]
    fn a_long_part_is_remembered_and_a_short_one_isnt() {
        LAST.set(None);
        assert_eq!(piece("short", || 1), 1);
        assert!(LAST.get().is_none());
        piece("long", || std::thread::sleep(HITCH + Duration::from_millis(10)));
        assert!(LAST.get().is_some_and(|(w, t, _)| w == "long" && t > HITCH));
    }
}
