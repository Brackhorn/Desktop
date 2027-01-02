//! The pages whose work is done by the system's own programs (System, Sound, Network, Bluetooth, Printers, Apps, Accounts, AI): hearth-pc-panel says what's on the page
//! and does what's asked. It runs only while its page is open, says a line when something changed, and hears one when somebody did something.

use std::{io::{BufRead, BufReader, Write}, process::{Child, ChildStdin, Command, Stdio}};

use serde_json::{Value, json};

use crate::page::{Block, Control, Did, Kind, Row, row};

const PANEL: &str = "/usr/share/nimbus/desktop/shell/hearth-pc-panel";
pub const PAGES: [&str; 17] = ["system", "sound", "network", "bluetooth", "printers", "apps", "accounts", "time", "access", "privacy", "ai", "game", "remote", "devices", "help", "lights", "server"];

#[derive(Default)]
pub struct Panel {
    pub page: String,
    line: Option<(Child, ChildStdin)>,
    blocks: Option<Vec<Block>>,
    meters: std::collections::HashMap<String, f32>,
    /// Each page as it was last said, so a click shows it at once; what it is now follows in a moment (hearth-pc-panel says it as soon as the page is open).
    kept: std::collections::HashMap<String, Vec<Block>>,
    /// Which of the ones started is the one that's listened to.
    pub number: u64,
}

fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }

/// The names a page may use for its pictures (icon.rs).
fn icon(name: &str) -> Option<&'static str> {
    ["pc", "sun", "sound", "net", "bt", "print", "mouse", "game", "flag", "server", "music", "folder", "doc", "lock", "fan", "battery", "wifi", "keyboard", "phone", "mic", "ai", "apps", "user", "cube", "time", "cast", "help", "movie", "picture"].into_iter().find(|n| *n == name)
}

fn control(v: &Value) -> Option<Control> {
    let names = || v["names"].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(String::from)).collect::<Vec<_>>();
    let at = || v["at"].as_u64().map(|i| i as usize);
    let kind = match v["kind"].as_str()? {
        "button" => Kind::Button { text: s(v, "text"), main: v["main"] == true },
        "switch" => Kind::Switch(v["on"] == true),
        "choice" => Kind::Choice { names: names(), at: at() },
        "list" => Kind::List { names: names(), at: at() },
        "slider" => Kind::Slider { at: v["at"].as_f64()?.clamp(0.0, 1.0) as f32, says: s(v, "says") },
        "meter" => Kind::Meter(v["at"].as_f64()?.clamp(0.0, 1.0) as f32),
        "note" => Kind::Note(s(v, "text")),
        "go" => Kind::Go,
        _ => return None,
    };
    Some(Control { id: s(v, "id"), kind, on: v["able"] != false })
}

pub fn blocks(v: &Value) -> Vec<Block> {
    v.as_array().into_iter().flatten().filter_map(|b| {
        if let Some(h) = b["heading"].as_str() { return Some(Block::Heading(h.into())); }
        if let Some(h) = b["back"].as_str() { return Some(Block::Back(h.into())); }
        let rows: Vec<Row> = b["card"].as_array()?.iter().map(|r| {
            let mut line = row(&s(r, "title"), &s(r, "sub"));
            line.icon = icon(r["icon"].as_str().unwrap_or(""));
            line.controls = r["controls"].as_array().into_iter().flatten().filter_map(control).collect();
            line
        }).collect();
        (!rows.is_empty()).then_some(Block::Card(rows))
    }).collect()
}

pub enum Said { Page, Meter, Say(String), Dialog(Value), Pick(Value), Run(Vec<String>), Copy(String, String), Before(String), Nothing }

impl Panel {
    /// Starts the page's program. `tell` hears each line it says, and None when it has gone.
    pub fn open(&mut self, page: &str, tell: impl Fn(u64, Option<Value>) -> bool + Send + 'static) {
        self.close();
        (self.page, self.blocks) = (page.into(), self.kept.get(page).cloned());
        self.meters.clear();
        self.number += 1;
        let number = self.number;
        let started = Command::new("python3").arg(PANEL).arg(page).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
        match started {
            Ok(mut child) => {
                let (Some(to), Some(from)) = (child.stdin.take(), child.stdout.take()) else { return };
                self.line = Some((child, to));
                std::thread::spawn(move || {
                    for l in BufReader::new(from).lines().map_while(Result::ok) {
                        if let Ok(v) = serde_json::from_str::<Value>(&l) && !tell(number, Some(v)) { return; }
                    }
                    tell(number, None);
                });
            }
            Err(_) => self.gone(),
        }
    }

    /// Every page once, beside the window, before somebody clicks on one. `tell` hears each.
    pub fn warm(tell: impl Fn(Value) -> bool + Send + 'static) {
        let Ok(mut child) = Command::new("nice").args(["-n", "5", "python3", PANEL, "--first"]).stdin(Stdio::null()).stdout(Stdio::piped()).spawn() else { return };
        let Some(from) = child.stdout.take() else { return };
        std::thread::spawn(move || {
            for l in BufReader::new(from).lines().map_while(Result::ok) {
                if let Ok(v) = serde_json::from_str::<Value>(&l) && !tell(v) { let _ = child.kill(); break; }
            }
            let _ = child.wait();
        });
    }

    /// One of those. True: it's the page that's open and has nothing on it yet. (What a page said itself is newer, and stays.)
    pub fn first(&mut self, v: &Value) -> bool {
        let (page, b) = (s(v, "page"), blocks(&v["blocks"]));
        if v["is"] != "first" || b.is_empty() || self.kept.contains_key(&page) { return false; }
        let now = self.page == page && self.blocks.is_none();
        if now { self.blocks = Some(b.clone()); }
        self.kept.insert(page, b);
        now
    }

    /// The page isn't looked at any more: its program ends when its line does.
    pub fn close(&mut self) {
        if let Some((mut child, to)) = self.line.take() {
            drop(to);
            std::thread::spawn(move || {
                for _ in 0..30 { if matches!(child.try_wait(), Ok(Some(_))) { return; } std::thread::sleep(std::time::Duration::from_millis(100)); }
                let _ = child.kill();
                let _ = child.wait();
            });
        }
        self.page.clear();
    }

    fn gone(&mut self) {
        self.line = None;
        self.blocks = Some(vec![Block::Card(vec![row("This page didn't answer", "The part of the system that knows about it stopped, or isn't on this PC.").button("panel-again", "Try again")])]);
    }

    /// Which of the pages behind this one it is ("" for the page itself).
    pub fn behind(&self) -> &str { self.blocks.iter().flatten().find_map(|b| if let Block::Back(t) = b { Some(t.as_str()) } else { None }).unwrap_or("") }

    pub fn blocks(&self) -> Vec<Block> { self.blocks.clone().unwrap_or_default() }

    pub fn heard(&mut self, said: Option<Value>) -> Said {
        let Some(v) = said else { if self.line.is_some() { self.gone(); } return Said::Page };
        match v["is"].as_str().unwrap_or("") {
            "page" => { 
                self.blocks = Some(blocks(&v["blocks"]));
                // (a page behind this one is opened from it again, never by itself)
                if self.behind().is_empty() && let Some(b) = &self.blocks { self.kept.insert(self.page.clone(), b.clone()); }
                // (a page says its meters at nothing: they stay where they were until the next one)
                let meters = std::mem::take(&mut self.meters);
                self.each(|c| if let (Kind::Meter(at), Some(now)) = (&mut c.kind, meters.get(&c.id)) { *at = *now; });
                self.meters = meters;
                Said::Page
            }
            "meter" => {
                let (id, now) = (s(&v, "id"), v["at"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0) as f32);
                self.each(|c| if c.id == id && let Kind::Meter(at) = &mut c.kind { *at = now; });
                self.meters.insert(id, now);
                Said::Meter
            }
            "say" => Said::Say(s(&v, "text")),
            "dialog" => Said::Dialog(v),
            "pick" => Said::Pick(v),
            "run" => Said::Run(v["run"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect()),
            "copy" => Said::Copy(s(&v, "text"), s(&v, "say")),
            "before" => Said::Before(s(&v, "page")),
            _ => Said::Nothing,
        }
    }

    pub fn did(&mut self, id: &str, did: &Did) {
        let what = match did {
            Did::Pressed => json!({ "id": id }),
            Did::Switched(on) => json!({ "id": id, "on": on }),
            Did::Chose(i) => json!({ "id": id, "at": i }),
            Did::Slid(v, last) => json!({ "id": id, "at": v, "last": last }),
        };
        self.show_at_once(id, did);
        self.tell(what);
    }

    /// What somebody answered in a window that asked for something (nothing: they closed it).
    pub fn tell(&mut self, what: Value) {
        if let Some((_, to)) = &mut self.line { let _ = to.write_all((what.to_string() + "\n").as_bytes()).and_then(|()| to.flush()); }
    }

    /// A slider follows the hand; what the system made of it comes a moment later.
    fn show_at_once(&mut self, id: &str, did: &Did) {
        let Did::Slid(v, _) = did else { return };
        self.each(|c| if c.id == id && let Kind::Slider { at, .. } = &mut c.kind { *at = *v; });
    }

    fn each(&mut self, mut what: impl FnMut(&mut Control)) {
        for b in self.blocks.iter_mut().flatten() {
            let Block::Card(rows) = b else { continue };
            for c in rows.iter_mut().flat_map(|r| &mut r.controls) { what(c); }
        }
    }

    #[cfg(test)]
    pub fn example(page: &str, said: &Value) -> Panel {
        let mut p = Panel::default();
        (p.page, p.blocks) = (page.into(), Some(blocks(said)));
        p
    }
}

impl Drop for Panel { fn drop(&mut self) { self.close(); } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_what_its_program_says() {
        let v = json!([{ "heading": "Power" }, { "card": [
            { "icon": "sound", "title": "Volume", "sub": "", "controls": [{ "id": "volume", "kind": "slider", "at": 0.62, "says": "62" }] },
            { "icon": "no-such", "title": "Processor", "sub": "12 cores", "controls": [{ "kind": "note", "text": "14% busy" }, { "kind": "what", "id": "x" }] },
            { "title": "Sleep", "controls": [{ "id": "sleep", "kind": "list", "names": ["5 minutes", "Never"], "at": 1, "able": false }] } ] }, { "card": [] }]);
        let b = blocks(&v);
        assert_eq!(b.len(), 2, "an empty card isn't drawn");
        let Block::Card(rows) = &b[1] else { panic!() };
        assert_eq!(rows[0].icon, Some("sound"));
        assert_eq!((rows[1].icon, rows[1].controls.len()), (None, 1));
        assert!(!rows[2].controls[0].on);
        let mut p = Panel::example("sound", &v);
        p.did("volume", &Did::Slid(0.3, false));
        let Block::Card(rows) = &p.blocks()[1] else { panic!() };
        assert_eq!(rows[0].controls[0].kind, Kind::Slider { at: 0.3, says: "62".into() });
        // Said before, or said at first, a page is there when it's opened; and what it says itself goes before what was said at first.
        let mut q = Panel::default();
        assert!(!q.first(&json!({ "is": "first", "page": "sound", "blocks": v })), "nobody has it open");
        q.page = "help".into();
        assert!(q.first(&json!({ "is": "first", "page": "help", "blocks": v })), "open, and empty until now");
        assert_eq!(q.blocks().len(), 2);
        q.heard(Some(json!({ "is": "page", "blocks": [{ "card": [{ "title": "Now" }] }] })));
        assert!(!q.first(&json!({ "is": "first", "page": "help", "blocks": v })));
        let Block::Card(rows) = &q.kept["help"][0] else { panic!() };
        assert_eq!(rows[0].title, "Now");
        q.heard(Some(json!({ "is": "page", "blocks": [{ "back": "Behind" }, { "card": [{ "title": "Deeper" }] }] })));
        let Block::Card(rows) = &q.kept["help"][0] else { panic!() };
        assert_eq!(rows[0].title, "Now", "a page behind it isn't where it opens");
        // The microphone's bar moves by itself, and a new page doesn't make it jump to nothing.
        let page = json!({ "is": "page", "blocks": [{ "card": [{ "title": "Say something", "controls": [{ "id": "hears", "kind": "meter", "at": 0 }] }] }] });
        p.heard(Some(page.clone()));
        assert!(matches!(p.heard(Some(json!({ "is": "meter", "id": "hears", "at": 0.5 }))), Said::Meter));
        p.heard(Some(page));
        let Block::Card(rows) = &p.blocks()[0] else { panic!() };
        assert_eq!(rows[0].controls[0].kind, Kind::Meter(0.5));
    }
}
