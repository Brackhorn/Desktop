//! Keyboards, mice, controllers: which there are, what each is known by wherever it's plugged in, and handing them out.

use std::{fs, io, os::fd::{FromRawFd, OwnedFd, RawFd}, path::{Path, PathBuf}};

#[derive(Clone, Debug, PartialEq)]
pub struct Thing { pub path: String, pub name: String, pub key: String, pub kind: &'static str }

const REVOKE: libc::c_ulong = 0x4004_4591;

fn line(p: PathBuf) -> String { fs::read_to_string(p).unwrap_or_default().trim().to_string() }

/// What something is known by: its own address (Bluetooth), else who made it and its number, else the plug it's in.
fn key_of(d: &Path) -> String {
    let id = format!("{}:{}", line(d.join("id/vendor")), line(d.join("id/product")));
    let own = line(d.join("uniq"));
    if !own.is_empty() { return format!("{id}:{own}") }
    let real = fs::canonicalize(d).unwrap_or(d.into());
    if let Some(n) = real.ancestors().find(|a| a.join("idVendor").exists()).map(|a| line(a.join("serial"))).filter(|s| !s.is_empty()) { return format!("{id}:{n}") }
    // (the thing itself has a maker: what it hangs on, a hub, isn't asked)
    // (usb-0000:00:14.0-3/input1: several of one thing are in the same plug)
    let plug = line(d.join("phys"));
    format!("{id}@{}", plug.split('/').next().unwrap_or(""))
}
/// From what it can do (the kernel's list of bits, in hex, the highest first).
fn kind_of(d: &Path) -> &'static str {
    let bits = |f: &str| -> Vec<u64> { line(d.join("capabilities").join(f)).split_whitespace().rev().filter_map(|w| u64::from_str_radix(w, 16).ok()).collect() };
    let (key, rel, abs) = (bits("key"), bits("rel"), bits("abs"));
    let has = |v: &[u64], n: usize| v.get(n / 64).is_some_and(|w| w >> (n % 64) & 1 == 1);
    // (A or its like; a finger on a pad or a screen; a button of a mouse; the letter Q)
    if has(&key, 0x130) { "controller" } else if has(&key, 0x14a) && has(&abs, 0) { if has(&key, 0x145) { "touchpad" } else { "touchscreen" } } else if has(&key, 0x110) && has(&rel, 0) { "mouse" } else if has(&key, 16) { "keyboard" } else { "other" }
}
fn read(d: &Path, path: String) -> Option<Thing> { let name = line(d.join("name")); (!name.is_empty() || d.is_dir()).then(|| Thing { path, name, key: key_of(d), kind: kind_of(d) }) }
pub fn at(path: &str) -> Option<Thing> { let n = path.strip_prefix("/dev/input/").filter(|n| n.starts_with("event") && !n.contains('/'))?; let d = Path::new("/sys/class/input").join(n).join("device"); d.exists().then(|| read(&d, path.into()))? }
pub fn all() -> Vec<Thing> {
    let mut v: Vec<Thing> = fs::read_dir("/sys/class/input").into_iter().flatten().flatten().filter_map(|e| at(&format!("/dev/input/{}", e.file_name().to_str()?))).collect();
    v.sort_by_key(|t| (t.path.len(), t.path.clone()));
    v
}

pub fn open(path: &str) -> io::Result<OwnedFd> {
    let p = std::ffi::CString::new(path)?;
    let fd = unsafe { libc::open(p.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC) };
    if fd < 0 { Err(io::Error::last_os_error()) } else { Ok(unsafe { OwnedFd::from_raw_fd(fd) }) }
}
/// Whoever has it hears nothing more from it, also through a copy they kept.
pub fn take_back(fd: RawFd) { unsafe { libc::ioctl(fd, REVOKE as _, 0); } }
/// Whether a key or a button just went down.
pub fn pressed(fd: RawFd) -> bool {
    let mut hit = false;
    let mut e: [libc::input_event; 32] = unsafe { std::mem::zeroed() };
    loop {
        let n = unsafe { libc::read(fd, e.as_mut_ptr().cast(), size_of_val(&e)) };
        if n <= 0 { return hit }
        hit |= e[..n as usize / size_of::<libc::input_event>()].iter().any(|e| e.type_ == 1 && e.value == 1);
    }
}
/// The system says anew that it's there, so the desktop it belongs to now asks for it.
pub fn say_again(path: &str) { if let Some(n) = path.rsplit('/').next() { let _ = fs::write(Path::new("/sys/class/input").join(n).join("uevent"), "add"); } }


#[cfg(test)]
mod tests {
    use super::*;

    fn made(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("keeper-{}-{name}", std::process::id())).join("usb/3-2/3-2:1.0/input9");
        for (f, t) in files { let p = d.join(f); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, format!("{t}\n")).unwrap(); }
        d
    }
    #[test]
    fn the_same_thing_has_the_same_key_in_every_plug() {
        let id = [("id/vendor", "046d"), ("id/product", "c31c"), ("name", "Keyboard")];
        let a = made("own", &[&id[..], &[("uniq", "aa:bb:cc:dd:ee:ff"), ("phys", "x")]].concat());
        assert_eq!(key_of(&a), "046d:c31c:aa:bb:cc:dd:ee:ff");
        let b = made("number", &[&id[..], &[("uniq", ""), ("phys", "usb-0000:00:14.0-2/input0"), ("../../idVendor", "046d"), ("../../serial", "KB123")]].concat());
        assert_eq!(key_of(&b), "046d:c31c:KB123");
        let c = made("plug", &[&id[..], &[("uniq", ""), ("phys", "usb-0000:00:14.0-2/input1"), ("../../idVendor", "046d"), ("../../../serial", "HUB")]].concat());
        assert_eq!(key_of(&c), "046d:c31c@usb-0000:00:14.0-2");
    }
    #[test]
    fn kinds_are_told_from_what_they_can_do() {
        let k = |n: &str, key: &str, rel: &str, abs: &str| kind_of(&made(n, &[("capabilities/key", key), ("capabilities/rel", rel), ("capabilities/abs", abs)]));
        assert_eq!(k("kb", "1000000000007 ff9f207ac14057ff febeffdfffefffff fffffffffffffffe", "0", "0"), "keyboard");
        assert_eq!(k("mouse", "1f0000 0 0 0 0", "903", "0"), "mouse");
        assert_eq!(k("pad", "7cdb000000000000 0 0 0 0", "0", "3003f"), "controller");
        assert_eq!(k("touch", "400 0 0 0 0 0", "0", "260800000000003"), "touchscreen");
    }
}
