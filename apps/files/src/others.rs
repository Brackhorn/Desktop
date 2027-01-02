//! Other PCs at the side: your own devices and what else shares folders on the network. Finding and opening them is the PC's own helper's
//! work (`hearth-files`); what it found is in its state file. A password goes to it in its surroundings, never on a command line, and isn't kept here.

use std::{path::PathBuf, process::{Command, Stdio}, time::Duration};

use brackhorn_ui::canvas::Symbol;
use serde_json::{Value, json};
use smithay_client_toolkit::reexports::calloop::channel;

use crate::{App, MenuCmd, model, ui::{Menu, SideItem}};

const HELPER: &str = "/usr/share/nimbus/desktop/shell/hearth-files";

pub fn helper() -> PathBuf { std::env::var_os("BRACKHORN_FILES_HELPER").map(PathBuf::from).unwrap_or_else(|| HELPER.into()) }

fn found_file() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| model::home().join(".local/state")).join("nimbus/files-devices.json")
}

/// When it was last looked for, to see a new answer.
pub fn found_at() -> Option<std::time::SystemTime> { std::fs::metadata(found_file()).and_then(|m| m.modified()).ok() }

/// Each PC: its name, whether it's on, and how to open each folder it shares (none: only opening it says which).
fn read(text: &str) -> Vec<(String, bool, Vec<Value>)> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    let s = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
    let mut out: Vec<(String, bool, Vec<Value>)> = v["devices"].as_array().into_iter().flatten().filter_map(|d| {
        let shares: Vec<Value> = d["shares"].as_array().into_iter().flatten().filter(|x| x["name"].is_string()).map(|x| {
            let mut n = json!({"device": s(d, "id"), "name": s(d, "name"), "share": s(x, "name"), "home": s(d, "home"), "away": s(d, "away"), "wake": d["wake"] == true, "reach": if x["reach"] == "tailscale" { "tailscale" } else { "home" }});
            if !s(d, "user").is_empty() { n["user"] = json!(s(d, "user")); }
            n
        }).collect();
        // (one that shares nothing isn't a place to go)
        (!shares.is_empty() && !s(d, "name").is_empty()).then(|| (s(d, "name"), d["online"] == true, shares))
    }).collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then(model::natural_cmp(&a.0, &b.0)));
    out.extend(v["servers"].as_array().into_iter().flatten().filter(|x| x["host"].is_string()).map(|x| {
        let (host, name, away) = (s(x, "host"), s(x, "name"), x["away"] == true);
        let name = if name.is_empty() { host.clone() } else { name };
        (name.clone(), true, vec![json!({"name": name, "share": "", "home": if away { "" } else { &host }, "away": if away { &host } else { "" }})])
    }));
    out
}

pub fn at_the_side() -> Vec<SideItem> {
    if !helper().is_file() { return Vec::new() }
    let mut v: Vec<SideItem> = read(&std::fs::read_to_string(found_file()).unwrap_or_default()).into_iter().map(|(name, on, shares)| {
        // (a server, or one of your own PCs)
        let symbol = if shares.first().is_some_and(|s| s["device"].is_null()) { Symbol::Drive } else { Symbol::Monitor };
        SideItem { net: Some(Value::Array(shares).to_string()), faint: !on, inside: true, ..SideItem::new(name.clone(), PathBuf::from(format!("//{name}")), symbol, None) }
    }).collect();
    v.insert(0, SideItem { net: Some("look".into()), inside: false, ..SideItem::new("Network", PathBuf::from("//"), Symbol::Ethernet, None) });
    v
}

/// The addresses other PCs answer at, each with the PC's name.
pub fn hosts() -> Vec<(String, String)> {
    let v: Value = serde_json::from_str(&std::fs::read_to_string(found_file()).unwrap_or_default()).unwrap_or_default();
    ["devices", "servers"].iter().flat_map(|k| v[*k].as_array().into_iter().flatten())
        .flat_map(|d| ["home", "away", "host"].into_iter().filter_map(|k| Some((d[k].as_str().filter(|h| !h.is_empty())?.to_string(), d["name"].as_str()?.to_string())))).collect()
}

/// Why the helper didn't do it, in its own words.
pub fn refused(said: &str) -> Option<String> {
    let v: Value = serde_json::from_str(said.trim()).unwrap_or_default();
    (v["ok"] != true).then(|| v["error"].as_str().unwrap_or("It couldn't be changed").to_string())
}

/// What the helper said about opening one.
#[derive(Debug, PartialEq)]
enum Said { There(PathBuf), Which(Vec<String>), SignIn { user: String, why: String }, Asleep(String), No(String) }

fn heard(text: &str) -> Said {
    let v: Value = serde_json::from_str(text.trim()).unwrap_or_default();
    let why = v["error"].as_str().unwrap_or("It couldn't be opened").trim_end_matches('.').to_string();
    if v["ok"] == true && let Some(p) = v["path"].as_str() { return Said::There(p.into()) }
    match v["need"].as_str().unwrap_or("") {
        "pick" => Said::Which(v["shares"].as_array().into_iter().flatten().filter_map(|s| s.as_str().map(String::from)).collect()),
        "password" => Said::SignIn { user: v["user"].as_str().unwrap_or("").into(), why },
        "asleep" if v["wake"] == true => Said::Asleep(why),
        _ => Said::No(why),
    }
}

/// Runs the helper with something to say to it that others mustn't see.
pub fn ask(args: &[&str], secret: Option<String>) -> String {
    let mut c = Command::new(helper());
    c.args(args).stdin(Stdio::null()).stderr(Stdio::null()).env_remove("HEARTH_INPUT");
    if let Some(s) = secret { c.env("HEARTH_INPUT", s); }
    c.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

impl App {
    /// Looks around in the background; what's found is at the side as soon as it's known.
    pub fn look_for_others(&mut self, asked: bool) {
        if !helper().is_file() { return }
        if asked { self.status = "Looking for other PCs…".into(); self.dirty = true; }
        let (tx, rx) = channel::channel::<()>();
        let _ = self.loop_handle.insert_source(rx, move |event, _, app: &mut App| if let channel::Event::Msg(()) = event {
            app.look_at_places();
            if asked {
                let n = app.side.iter().filter(|s| s.net.as_ref().is_some_and(|n| n != "look")).count();
                app.status = match n { 0 => "No other PC on this network shares a folder".into(), 1 => "1 PC shares folders".into(), n => format!("{n} PCs share folders") };
            }
            app.dirty = true;
        });
        std::thread::spawn(move || { ask(&["devices-refresh"], None); let _ = tx.send(()); });
    }

    /// One of them was pressed at the side.
    pub fn open_other(&mut self, net: &str, x: f32, y: f32) {
        if net == "look" { return self.look_for_others(true) }
        let shares: Vec<Value> = serde_json::from_str(net).unwrap_or_default();
        match shares.as_slice() {
            [] => {}
            [one] => self.open_share(one.to_string(), None),
            many => {
                self.menu = Some(Menu::new(x, y, many.iter().map(|n| (n["share"].as_str().unwrap_or("").to_string(), MenuCmd::Share(n.to_string()))).collect()));
                self.dirty = true;
            }
        }
    }

    /// Opens a shared folder like any other. `sign_in`: who, the password, and whether the keyring keeps it.
    pub fn open_share(&mut self, net: String, sign_in: Option<(String, String, bool)>) {
        let v: Value = serde_json::from_str(&net).unwrap_or_default();
        let name = v["name"].as_str().unwrap_or("it").to_string();
        self.status = format!("Opening {name}…");
        self.dirty = true;
        let (tx, rx) = channel::channel::<Said>();
        let asked = net.clone();
        let _ = self.loop_handle.insert_source(rx, move |event, _, app: &mut App| {
            let channel::Event::Msg(said) = event else { return };
            let (x, y) = (app.pointer_pos.0 as f32, app.pointer_pos.1 as f32);
            app.update_status();
            match said {
                Said::There(path) => {
                    app.look_at_places();
                    app.navigate(path, true);
                }
                Said::Which(shares) => {
                    let items = shares.into_iter().map(|s| { let mut n: Value = serde_json::from_str(&asked).unwrap_or_default(); n["share"] = json!(s); (s, MenuCmd::Share(n.to_string())) }).collect::<Vec<_>>();
                    if items.is_empty() { app.status = format!("{name} shares no folder"); } else { app.menu = Some(Menu::new(x, y, items)); }
                }
                Said::SignIn { user, why } => app.sign_in(asked.clone(), &name, &user, &why),
                Said::Asleep(why) => {
                    app.status = why;
                    app.menu = Some(Menu::new(x, y, vec![(format!("Wake {name} up"), MenuCmd::Wake(asked.clone())), ("Not now".into(), MenuCmd::CancelDelete)]));
                }
                Said::No(why) => app.status = why,
            }
            app.dirty = true;
        });
        std::thread::spawn(move || {
            let mut args = vec!["net-open", net.as_str()];
            let mut secret = None;
            if let Some((user, password, remember)) = &sign_in {
                args.extend(["--user", user.as_str()]);
                if *remember { args.push("--remember"); }
                secret = Some(json!({"password": password}).to_string());
            }
            let _ = tx.send(heard(&ask(&args, secret)));
        });
    }

    pub fn wake_other(&mut self, net: String) {
        let v: Value = serde_json::from_str(&net).unwrap_or_default();
        let Some(id) = v["device"].as_str().map(String::from) else { return };
        self.status = format!("Waking {} up…", v["name"].as_str().unwrap_or("it"));
        self.dirty = true;
        let (tx, rx) = channel::channel::<()>();
        // (a PC takes a while to come back)
        let _ = self.loop_handle.insert_source(rx, move |event, _, app: &mut App| if let channel::Event::Msg(()) = event { app.open_share(net.clone(), None); });
        std::thread::spawn(move || { ask(&["net-wake", &id], None); std::thread::sleep(Duration::from_secs(20)); let _ = tx.send(()); });
    }

    /// A window of its own asks who and the password, and says them only to this one.
    fn sign_in(&mut self, net: String, name: &str, user: &str, why: &str) {
        let Ok(mut child) = std::env::current_exe().and_then(|me| Command::new(me).args(["--sign-in", name, user, why]).stdout(Stdio::piped()).spawn()) else {
            self.status = "Couldn't open a window to sign in".into();
            return;
        };
        let (tx, rx) = channel::channel::<(String, String, bool)>();
        let _ = self.loop_handle.insert_source(rx, move |event, _, app: &mut App| if let channel::Event::Msg(s) = event { app.open_share(net.clone(), Some(s)); });
        std::thread::spawn(move || {
            let mut said = Vec::new();
            if let Some(mut out) = child.stdout.take() { let _ = std::io::Read::read_to_end(&mut out, &mut said); }
            let _ = child.wait();
            if let Some(s) = signed(&said) { let _ = tx.send(s); }
        });
    }
}

/// What the window said: who, the password, and 1 to keep it, each with a NUL after it.
fn signed(said: &[u8]) -> Option<(String, String, bool)> {
    let p: Vec<String> = said.split(|b| *b == 0).map(|x| String::from_utf8_lossy(x).into_owned()).collect();
    (p.len() == 4 && !p[0].is_empty()).then(|| (p[0].clone(), p[1].clone(), p[2] == "1"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_pc_that_shares_is_found_the_ones_that_are_on_first() {
        let v = read(r#"{"devices": [{"id": "a", "name": "Living room", "online": false, "wake": true, "home": "living.local", "away": "living", "shares": [{"name": "Movies", "reach": "home"}]},
            {"id": "b", "name": "chris-pc", "online": true, "home": "chris.local", "away": "", "user": "robin", "shares": [{"name": "Games"}, {"name": "home", "reach": "tailscale"}]},
            {"id": "c", "name": "Phone", "online": true, "shares": []}], "servers": [{"host": "nas.local", "name": "NAS"}, {"host": "far", "away": true}]}"#);
        assert_eq!(v.iter().map(|x| (x.0.as_str(), x.1, x.2.len())).collect::<Vec<_>>(), [("chris-pc", true, 2), ("Living room", false, 1), ("NAS", true, 1), ("far", true, 1)]);
        assert_eq!((v[0].2[1]["share"].as_str(), v[0].2[1]["reach"].as_str(), v[0].2[1]["user"].as_str()), (Some("home"), Some("tailscale"), Some("robin")));
        assert_eq!((v[2].2[0]["home"].as_str(), v[3].2[0]["away"].as_str(), v[3].2[0]["home"].as_str()), (Some("nas.local"), Some("far"), Some("")));
        assert!(read("").is_empty() && read("[1]").is_empty());
    }

    #[test]
    fn what_the_helper_answers_is_understood() {
        assert_eq!(heard(r#"{"ok": true, "path": "/run/user/1000/gvfs/x"}"#), Said::There("/run/user/1000/gvfs/x".into()));
        assert_eq!(heard(r#"{"ok": false, "need": "pick", "shares": ["A", "B"]}"#), Said::Which(vec!["A".into(), "B".into()]));
        assert_eq!(heard(r#"{"ok": false, "need": "password", "user": "robin", "error": "Wrong user name or password."}"#), Said::SignIn { user: "robin".into(), why: "Wrong user name or password".into() });
        assert_eq!(heard(r#"{"ok": false, "need": "asleep", "wake": true, "error": "It isn't answering"}"#), Said::Asleep("It isn't answering".into()));
        assert_eq!(heard(r#"{"ok": false, "need": "asleep", "error": "It isn't answering"}"#), Said::No("It isn't answering".into()));
        assert_eq!(heard("not json"), Said::No("It couldn't be opened".into()));
    }

    #[test]
    fn who_signed_in_is_read_back_whatever_is_in_the_password() {
        assert_eq!(signed("robin\0a b\"\n'c\01\0".as_bytes()), Some(("robin".into(), "a b\"\n'c".into(), true)));
        assert_eq!(signed(b""), None);
        assert_eq!(signed(b"robin\0half"), None);
    }
}
