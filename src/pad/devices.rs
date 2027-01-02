//! The controllers themselves, read where the kernel has them (/dev/input). The thread sleeps until one is plugged in, moved or pressed.
//! Only reading: whoever takes a pad for itself (Steam, a game) simply has it, and nothing comes here.

use std::{
    collections::HashMap,
    os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
    sync::{Arc, atomic::{AtomicU64, Ordering}},
    time::{Duration, Instant},
};

use smithay::reexports::calloop::channel::Sender;
use tracing::{info, warn};

use super::{B, DEAD};

pub enum News {
    /// So many controllers are connected.
    Here(usize),
    Is { buttons: u32, tilted: bool },
}

/// Where the sticks are. They move a thousand times a second: the desktop looks when it needs to instead of being told.
#[derive(Default)]
pub struct Sticks([AtomicU64; 2]);
impl Sticks {
    fn set(&self, i: usize, at: [f32; 2]) { self.0[i].store((at[0].to_bits() as u64) << 32 | at[1].to_bits() as u64, Ordering::Relaxed); }
    fn get(&self, i: usize) -> [f64; 2] { let v = self.0[i].load(Ordering::Relaxed); [f32::from_bits((v >> 32) as u32) as f64, f32::from_bits(v as u32) as f64] }
    pub fn left(&self) -> [f64; 2] { self.get(0) }
    pub fn right(&self) -> [f64; 2] { self.get(1) }
}

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const SYN_DROPPED: u16 = 3;
const SOUTH: u16 = 0x130;
const KEYS: usize = 0x300 / 8;

/// Whose letters are on the buttons, and how its driver names them.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Make { Xbox, Sony, Nintendo }

impl Make {
    fn of(vendor: u16) -> Make { match vendor { 0x054c => Make::Sony, 0x057e => Make::Nintendo, _ => Make::Xbox } }

    fn button(self, code: u16) -> Option<B> {
        use Make::*;
        Some(match (code, self) {
            // (Nintendo's A is on the right and its B at the bottom: the letters count)
            (0x130, Nintendo) | (0x131, Xbox | Sony) => B::B,
            (0x130, _) | (0x131, _) => B::A,
            // (the Xbox driver says north for X, which is on the left; the others mean the place)
            (0x133, Sony) | (0x134, Xbox | Nintendo) => B::Y,
            (0x133, _) | (0x134, _) => B::X,
            (0x136, _) => B::Lb, (0x137, _) => B::Rb, (0x138, _) => B::Lt, (0x139, _) => B::Rt,
            (0x13a, _) => B::View, (0x13b, _) => B::Menu,
            // (an Xbox pad over Bluetooth has its Guide button as a keyboard's Home page key)
            (0x13c | 172, _) => B::Guide,
            (0x13d, _) => B::L3, (0x13e, _) => B::R3,
            (0x220 | 0x2c2, _) => B::Up, (0x221 | 0x2c3, _) => B::Down, (0x222 | 0x2c0, _) => B::Left, (0x223 | 0x2c1, _) => B::Right,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Is { Stick(usize, usize), Trigger(B), Hat(B, B) }

/// What the axes are. Xbox pads over Bluetooth have the right stick on Z and RZ, where others have the triggers.
fn axes(has: impl Fn(u16) -> bool) -> Vec<(u16, Is)> {
    let bluetooth = !has(3) && !has(4) && has(2) && has(5);
    let (rx, ry) = if bluetooth { (2, 5) } else { (3, 4) };
    let mut all = vec![(0, Is::Stick(0, 0)), (1, Is::Stick(0, 1)), (rx, Is::Stick(1, 0)), (ry, Is::Stick(1, 1)), (16, Is::Hat(B::Left, B::Right)), (17, Is::Hat(B::Up, B::Down)), (10, Is::Trigger(B::Lt)), (9, Is::Trigger(B::Rt))];
    if !bluetooth { all.extend([(2, Is::Trigger(B::Lt)), (5, Is::Trigger(B::Rt))]); }
    all.retain(|a| has(a.0));
    all
}

struct Axis { code: u16, is: Is, min: i32, max: i32 }

/// One controller, as far as it has said anything.
struct Made { make: Make, axes: Vec<Axis>, keys: u32, turned: u32, sticks: [[f32; 2]; 2], heard: u64 }

impl Made {
    fn key(&mut self, code: u16, down: bool) {
        let Some(b) = self.make.button(code) else { return };
        if down { self.keys |= b.bit() } else { self.keys &= !b.bit() }
    }

    fn axis(&mut self, code: u16, value: i32) {
        let Some(a) = self.axes.iter().find(|a| a.code == code) else { return };
        if code < 64 { self.heard |= 1 << code; }
        let whole = (a.max as f64 - a.min as f64).max(1.0);
        let along = ((value as f64 - a.min as f64) / whole).clamp(0.0, 1.0);
        let (turned, mut set) = (self.turned, |b: B, on: bool| if on { self.turned |= b.bit() } else { self.turned &= !b.bit() });
        match a.is {
            Is::Stick(i, j) => self.sticks[i][j] = (along * 2.0 - 1.0) as f32,
            // (a finger that trembles half way doesn't click over and over)
            Is::Trigger(b) => set(b, along > if turned & b.bit() != 0 { 0.4 } else { 0.55 }),
            Is::Hat(less, more) => { set(less, along < 0.25); set(more, along > 0.75); }
        }
    }

    fn buttons(&self) -> u32 { self.keys | self.turned }
    fn busy(&self) -> bool { self.buttons() != 0 || self.sticks.iter().any(|s| tilt(*s) >= DEAD) }
}

fn tilt(at: [f32; 2]) -> f64 { (at[0] as f64).hypot(at[1] as f64) }

/// All of them are one: every button that's down on any, and of each stick the one that's tilted most.
fn together<'a>(pads: impl Iterator<Item = &'a Made>) -> (u32, [[f32; 2]; 2]) {
    let mut all = (0, [[0.0; 2]; 2]);
    for p in pads {
        all.0 |= p.buttons();
        for (have, is) in all.1.iter_mut().zip(p.sticks) { if tilt(is) > tilt(*have) { *have = is; } }
    }
    for s in &mut all.1 { if tilt(*s) < DEAD { *s = [0.0; 2]; } }
    all
}

// ---- the kernel's side -----------------------------------------------------

/// Asks a device something; the answer's length is part of the question.
fn ask(fd: RawFd, what: u32, into: &mut [u8]) -> bool {
    let q = 2u32 << 30 | (into.len() as u32) << 16 | (b'E' as u32) << 8 | what;
    // SAFETY: the kernel writes at most the length that's in the question, which is the buffer's own.
    unsafe { libc::ioctl(fd, q as _, into.as_mut_ptr()) >= 0 }
}

fn bit(bits: &[u8], n: u16) -> bool { bits.get(n as usize / 8).is_some_and(|b| b >> (n % 8) & 1 == 1) }

/// An axis as it is: value, least, most.
fn axis_now(fd: RawFd, code: u16) -> Option<(i32, i32, i32)> {
    let mut b = [0u8; 24];
    if !ask(fd, 0x40 + code as u32, &mut b) { return None }
    let n = |i: usize| i32::from_ne_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
    Some((n(0), n(1), n(2)))
}

/// The pad behind this file, if it is one. Not being allowed to (yet) is quiet: it's tried again when the rights change.
fn open(name: &str) -> Option<(OwnedFd, Made)> {
    use std::os::unix::fs::OpenOptionsExt;
    let file = std::fs::OpenOptions::new().read(true).custom_flags(libc::O_NONBLOCK | libc::O_CLOEXEC).open(format!("/dev/input/{name}")).ok()?;
    let fd = file.as_raw_fd();
    let (mut keys, mut abs, mut id, mut called) = ([0u8; KEYS], [0u8; 8], [0u8; 8], [0u8; 128]);
    if !ask(fd, 0x20 + EV_KEY as u32, &mut keys) || !ask(fd, 0x20 + EV_ABS as u32, &mut abs) || !ask(fd, 2, &mut id) { return None }
    if !bit(&keys, SOUTH) || !bit(&abs, 0) || !bit(&abs, 1) { return None }
    let (vendor, product) = (u16::from_ne_bytes([id[2], id[3]]), u16::from_ne_bytes([id[4], id[5]]));
    ask(fd, 6, &mut called);
    let called = String::from_utf8_lossy(&called).trim_end_matches('\0').to_string();
    if !wanted(vendor, product, &called) { return None }
    let axes: Vec<Axis> = axes(|c| bit(&abs, c)).into_iter().filter_map(|(code, is)| { let (_, min, max) = axis_now(fd, code)?; Some(Axis { code, is, min, max }) }).collect();
    let make = Make::of(vendor);
    info!("a controller: {called} ({vendor:04x}:{product:04x}, {make:?}, {name})");
    Some((file.into(), Made { make, axes, keys: 0, turned: 0, sticks: [[0.0; 2]; 2], heard: 0 }))
}

/// Not the pads that Steam makes up for its games, nor the ones our own helpers do: they say again what a real one says.
fn wanted(vendor: u16, product: u16, called: &str) -> bool { (vendor, product) != (0x28de, 0x11ff) && !called.starts_with("Hearth ") }

/// How it really is. Who takes a pad away while a button is down leaves us without the word that it came up, and a pointer that drifts forever.
/// `all` also takes buttons that are down and weren't heard of (after words were lost).
fn look(fd: RawFd, m: &mut Made, all: bool) {
    let mut keys = [0u8; KEYS];
    if ask(fd, 0x18, &mut keys) {
        let down = (0..KEYS as u16 * 8).filter(|c| bit(&keys, *c)).filter_map(|c| m.make.button(c)).fold(0, |a, b| a | b.bit());
        m.keys = if all { down } else { m.keys & down };
    }
    // (an axis that never said anything may stand at nonsense until it does)
    for code in m.axes.iter().map(|a| a.code).filter(|c| m.heard >> c & 1 == 1).collect::<Vec<_>>() { if let Some((v, ..)) = axis_now(fd, code) { m.axis(code, v); } }
}

/// Reads what it says. False when it's gone.
fn read(fd: RawFd, m: &mut Made, mut pressed: impl FnMut(&Made)) -> bool {
    const ONE: usize = size_of::<libc::input_event>();
    let mut b = [0u8; ONE * 64];
    let mut lost = false;
    loop {
        // SAFETY: into our own buffer, as long as it is.
        let n = unsafe { libc::read(fd, b.as_mut_ptr().cast(), b.len()) };
        if n < 0 {
            match std::io::Error::last_os_error().raw_os_error() { Some(libc::EAGAIN) => return true, Some(libc::EINTR) => continue, _ => return false }
        }
        if n == 0 { return false }
        for e in b[..n as usize].chunks_exact(ONE) {
            let e = &e[ONE - 8..];
            let (kind, code, value) = (u16::from_ne_bytes([e[0], e[1]]), u16::from_ne_bytes([e[2], e[3]]), i32::from_ne_bytes([e[4], e[5], e[6], e[7]]));
            match (kind, code) {
                (EV_SYN, SYN_DROPPED) => lost = true,
                // (each word by itself: a button that went down and up between two looks was still pressed)
                (EV_SYN, _) => { if std::mem::take(&mut lost) { look(fd, m, true); } pressed(m); }
                _ if lost => {}
                (EV_KEY, _) if value != 2 => m.key(code, value != 0),
                (EV_ABS, _) => m.axis(code, value),
                _ => {}
            }
        }
    }
}

/// Listens from now on, on a thread of its own.
pub fn listen(tell: Sender<News>) -> Arc<Sticks> {
    let sticks = Arc::new(Sticks::default());
    let theirs = sticks.clone();
    if let Err(err) = std::thread::Builder::new().name("brackhorn-pads".into()).spawn(move || if let Err(err) = listens(&tell, &theirs) { warn!("controllers can't be used: {err}"); }) { warn!("controllers can't be used: {err}"); }
    sticks
}

fn listens(tell: &Sender<News>, sticks: &Sticks) -> std::io::Result<()> {
    // SAFETY: a new descriptor that's ours alone.
    let watch = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    if watch < 0 { return Err(std::io::Error::last_os_error()) }
    // SAFETY: as above.
    let watch = unsafe { OwnedFd::from_raw_fd(watch) };
    let add = |at: &std::ffi::CStr, what: u32| unsafe { libc::inotify_add_watch(watch.as_raw_fd(), at.as_ptr(), what) >= 0 };
    let inputs = || add(c"/dev/input", libc::IN_CREATE | libc::IN_ATTRIB | libc::IN_MOVED_TO);
    // (a PC with nothing plugged in may not have the folder yet)
    let mut there = inputs();
    if !there { add(c"/dev", libc::IN_CREATE); there = inputs(); }

    let mut pads: HashMap<String, (OwnedFd, Made)> = HashMap::new();
    let (mut said, mut look_for, mut looked) = ((0u32, false), true, Instant::now());
    loop {
        let before = pads.len();
        if std::mem::take(&mut look_for) {
            for name in std::fs::read_dir("/dev/input").into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()) {
                if name.starts_with("event") && !pads.contains_key(&name) && let Some(p) = open(&name) { pads.insert(name, p); }
            }
        }
        if pads.len() != before && tell.send(News::Here(pads.len())).is_err() { return Ok(()) }

        let names: Vec<String> = pads.keys().cloned().collect();
        let mut wait: Vec<libc::pollfd> = std::iter::once(watch.as_raw_fd()).chain(names.iter().map(|n| pads[n].0.as_raw_fd())).map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
        let busy = pads.values().any(|p| p.1.busy());
        // SAFETY: as many as the list has.
        let n = unsafe { libc::poll(wait.as_mut_ptr(), wait.len() as _, if busy { 500 } else { -1 }) };
        if n < 0 {
            let err = std::io::Error::last_os_error();
            if err.raw_os_error() == Some(libc::EINTR) { continue }
            return Err(err);
        }
        if wait[0].revents != 0 {
            let mut b = [0u8; 4096];
            // SAFETY: into our own buffer, as long as it is.
            while unsafe { libc::read(watch.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) } > 0 {}
            if !there { there = inputs(); }
            look_for = true;
        }

        let here = pads.len();
        let mut open = true;
        // Buttons are told one by one, each together with what the other pads hold.
        for (name, w) in names.iter().zip(&wait[1..]).filter(|(_, w)| w.revents != 0) {
            let others = together(pads.iter().filter(|(n, _)| *n != name).map(|(_, p)| &p.1)).0;
            let Some((fd, m)) = pads.get_mut(name) else { continue };
            let alive = read(fd.as_raw_fd(), m, |m| {
                let now = m.buttons() | others;
                if now != said.0 { said.0 = now; open &= tell.send(News::Is { buttons: now, tilted: said.1 }).is_ok(); }
            });
            if !alive || w.revents & (libc::POLLHUP | libc::POLLERR | libc::POLLNVAL) != 0 { info!("the controller {name} is gone"); pads.remove(name); look_for = true; }
        }
        if busy && looked.elapsed() > Duration::from_millis(500) {
            looked = Instant::now();
            for (fd, m) in pads.values_mut() { look(fd.as_raw_fd(), m, false); }
        }
        let (buttons, at) = together(pads.values().map(|p| &p.1));
        for (i, s) in at.into_iter().enumerate() { sticks.set(i, s); }
        let now = (buttons, at.iter().any(|s| tilt(*s) >= DEAD));
        if now != said { said = now; open &= tell.send(News::Is { buttons: now.0, tilted: now.1 }).is_ok(); }
        if pads.len() != here { open &= tell.send(News::Here(pads.len())).is_ok(); }
        if !open { return Ok(()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn made(make: Make, has: &[u16], min: i32, max: i32) -> Made {
        let axes = axes(|c| has.contains(&c)).into_iter().map(|(code, is)| { let (min, max) = match is { Is::Hat(..) => (-1, 1), Is::Trigger(_) => (0, 255), _ => (min, max) }; Axis { code, is, min, max } }).collect();
        Made { make, axes, keys: 0, turned: 0, sticks: [[0.0; 2]; 2], heard: 0 }
    }

    #[test]
    fn the_letters_count_whoever_made_it() {
        let four = |m: Make| [0x130, 0x131, 0x133, 0x134].map(|c| m.button(c).unwrap());
        assert_eq!(four(Make::Xbox), [B::A, B::B, B::X, B::Y]);
        assert_eq!(four(Make::Sony), [B::A, B::B, B::Y, B::X]);
        assert_eq!(four(Make::Nintendo), [B::B, B::A, B::X, B::Y]);
        assert_eq!((Make::of(0x045e), Make::of(0x0b05), Make::of(0x054c), Make::of(0x057e)), (Make::Xbox, Make::Xbox, Make::Sony, Make::Nintendo));
    }

    #[test]
    fn an_xbox_pad_on_a_wire() {
        let mut m = made(Make::Xbox, &[0, 1, 2, 3, 4, 5, 16, 17], -32768, 32767);
        m.axis(3, 32767); m.axis(4, -32768); m.axis(5, 255); m.axis(17, -1);
        assert!(m.sticks[1][0] > 0.99 && m.sticks[1][1] < -0.99 && m.sticks[0] == [0.0; 2]);
        assert_eq!(m.buttons(), B::Rt.bit() | B::Up.bit());
        m.axis(17, 1); assert_eq!(m.buttons(), B::Rt.bit() | B::Down.bit());
        m.axis(17, 0); m.axis(5, 120); assert_eq!(m.buttons(), B::Rt.bit(), "still held a little lower");
        m.axis(5, 90); assert_eq!(m.buttons(), 0);
        m.axis(5, 120); assert_eq!(m.buttons(), 0, "and not pressed again there");
    }

    #[test]
    fn an_xbox_pad_over_bluetooth() {
        let mut m = made(Make::Xbox, &[0, 1, 2, 5, 9, 10, 16, 17], 0, 65535);
        m.axis(2, 65535); m.axis(5, 32768); m.axis(10, 255);
        assert!(m.sticks[1][0] > 0.99 && m.sticks[1][1].abs() < 0.01);
        assert_eq!(m.buttons(), B::Lt.bit());
        m.key(172, true); assert_eq!(m.buttons(), B::Lt.bit() | B::Guide.bit());
    }

    #[test]
    fn a_playstation_pad_rests_in_the_middle() {
        let mut m = made(Make::Sony, &[0, 1, 2, 3, 4, 5, 16, 17], 0, 255);
        for a in [0, 1, 3, 4] { m.axis(a, 127); }
        assert!(!m.busy() && together([&m].into_iter()).1 == [[0.0; 2]; 2]);
        m.key(0x138, true); m.axis(2, 255); m.key(0x138, false);
        assert_eq!(m.buttons(), B::Lt.bit(), "its trigger is a button and an axis: held as long as either says so");
    }

    #[test]
    fn two_pads_are_one() {
        let (mut a, mut b) = (made(Make::Xbox, &[0, 1, 3, 4], -100, 100), made(Make::Xbox, &[0, 1, 3, 4], -100, 100));
        a.key(0x130, true); b.key(0x131, true); a.axis(0, 20); b.axis(0, -90); a.axis(3, 5);
        let (buttons, sticks) = together([&a, &b].into_iter());
        assert_eq!(buttons, B::A.bit() | B::B.bit());
        assert!((sticks[0][0] + 0.9).abs() < 0.01 && sticks[1] == [0.0; 2]);
    }

    #[test]
    fn the_sticks_go_over_whole() {
        let s = Sticks::default();
        s.set(0, [0.25, -1.0]); s.set(1, [-0.5, 0.75]);
        assert_eq!((s.left(), s.right()), ([0.25, -1.0], [-0.5, 0.75]));
    }

    #[test]
    fn made_up_pads_arent_heard_twice() {
        assert!(!wanted(0x28de, 0x11ff, "Microsoft X-Box 360 pad 0") && !wanted(0x045e, 0x028e, "Hearth Remote Controller"));
        assert!(wanted(0x28de, 0x1205, "Steam Deck") && wanted(0x0b05, 0x1b4c, "ROG Ally X Gamepad"));
        // (a handheld's own pad comes through a helper that makes it up again: that one is the real one)
        assert!(wanted(0x045e, 0x028f, "Handheld Daemon Controller") && Make::of(0x045e) == Make::Xbox);
    }
}
