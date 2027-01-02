//! Who has a place at this PC: the list Settings keeps (people.json).
//!
//!   { "on": true, "people": [ { "user": "robin", "screen": "HDMI-A-1", "things": ["046d:c31c:KB123"] } ] }

use std::{ffi::CString, fs, os::{fd::AsRawFd, unix::net::UnixStream}, path::Path};

use serde_json::Value;

#[derive(Clone, Debug, PartialEq)]
pub struct Person { pub user: String, pub screen: String, pub things: Vec<String> }

pub fn read(file: &Path) -> Result<Vec<Person>, String> {
    let t = fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    understood(&serde_json::from_str(&t).map_err(|e| format!("{}: {e}", file.display()))?)
}
fn understood(v: &Value) -> Result<Vec<Person>, String> {
    if v["on"] != true { return Err("it's switched off".into()) }
    let mut all: Vec<Person> = Vec::new();
    for p in v["people"].as_array().into_iter().flatten() {
        let (Some(user), Some(screen)) = (p["user"].as_str(), p["screen"].as_str()) else { return Err("somebody has no account or no screen".into()) };
        // (a door has this name: nothing that leads elsewhere)
        if user.is_empty() || user.starts_with('.') || user == "control" || !user.chars().all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c)) { return Err(format!("{user} isn't an account")) }
        let things: Vec<String> = p["things"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(String::from)).collect();
        for o in &all {
            if o.user == user { return Err(format!("{user} is there twice")) }
            if o.screen == screen { return Err(format!("{} and {user} have the same screen", o.user)) }
            if let Some(t) = things.iter().find(|t| o.things.contains(t)) { return Err(format!("{} and {user} have the same {t}", o.user)) }
        }
        all.push(Person { user: user.into(), screen: screen.into(), things });
    }
    if all.len() < 2 { return Err("it takes two".into()) }
    Ok(all)
}
pub fn uid(user: &str) -> Option<u32> { let n = CString::new(user).ok()?; let p = unsafe { libc::getpwnam(n.as_ptr()) }; if p.is_null() { None } else { Some(unsafe { (*p).pw_uid }) } }
/// Whose program is at the other end.
pub fn peer(s: &UnixStream) -> Option<u32> {
    let mut c: libc::ucred = unsafe { std::mem::zeroed() };
    let mut n = size_of_val(&c) as u32;
    (unsafe { libc::getsockopt(s.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut c).cast(), &mut n) } == 0).then_some(c.uid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn two_people_never_have_the_same_thing() {
        let p = |u: &str, s: &str, t: &str| json!({ "user": u, "screen": s, "things": [t] });
        let of = |v: Vec<Value>| understood(&json!({ "on": true, "people": v }));
        assert_eq!(of(vec![p("robin", "HDMI-A-1", "a"), p("sam", "DP-1", "b")]).unwrap()[1], Person { user: "sam".into(), screen: "DP-1".into(), things: vec!["b".into()] });
        for wrong in [vec![p("robin", "DP-1", "a"), p("sam", "DP-1", "b")], vec![p("robin", "DP-1", "a"), p("sam", "DP-2", "a")], vec![p("sam", "DP-1", "a"), p("sam", "DP-2", "b")], vec![p("sam", "DP-1", "a")], vec![p("../x", "DP-1", "a"), p("sam", "DP-2", "b")], vec![p("control", "DP-1", "a"), p("sam", "DP-2", "b")]] { assert!(of(wrong).is_err()); }
        assert!(understood(&json!({ "on": false })).is_err() && understood(&Value::Null).is_err());
    }
}
