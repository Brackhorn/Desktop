//! Home server: everything on or off at once, each service, pausing while you play, and backing up. hearth-home-panel does it and says how
//! things are; this page shows that.

use serde_json::{Value, json};

use crate::{page::{Block, Did, row}, tool};

const PANEL: &str = "/usr/share/nimbus/desktop/shell/hearth-home-panel";

#[derive(Default)]
pub struct Server { now: Option<Value>, busy: bool, backing_up: bool }

pub enum Ask { Do(Vec<String>), Link(String), Web(String), Page(String), Nothing }

fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }

fn icon(id: &str) -> &'static str {
    match id { "movies" => "movie", "studio" => "music", "files" => "folder", "chat" => "ai", "photos" => "picture", _ => "server" }
}

fn how_long(seconds: i64) -> String {
    let some = |n: i64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match seconds.max(0) { d if d < 120 => "a minute".into(), d if d < 7200 => some(d / 60, "minute"), d if d < 2 * 86400 => some(d / 3600, "hour"), d => some(d / 86400, "day") }
}

impl Server {
    pub fn at_it(&self) -> bool { self.busy }

    pub fn blocks(&self, now: i64) -> Vec<Block> {
        let Some(v) = &self.now else { return vec![Block::Card(vec![row("Home server", "Asking how it's going…").icon("server")])] };
        if v["services"].as_array().is_none_or(Vec::is_empty) {
            return vec![Block::Card(vec![row("Home server", &format!("It didn't say how it's going. {}", s(v, "error"))).icon("server").button("again", "Try again")])];
        }
        let (on, held, idle) = (v["on"] == true, v["held"] == true, !self.busy);
        let running = v["running"].as_i64().unwrap_or(0);
        let many = match running { 0 => "Nothing is running yet.".into(), 1 => "1 service running.".to_string(), n => format!("{n} services running.") };
        let since = v["since"].as_i64().filter(|t| *t > 0).map_or(String::new(), |t| format!(", for {}", how_long(now - t)));
        let top = if self.busy { "One moment…".into() } else if on { format!("On{since}. {many}") } else if held { "Off. Turning it on brings back what was on before.".into() } else { "Off. Turn on a service below to start it.".into() };
        let link = s(v, "link");
        let mut out = vec![Block::Card(vec![
            row("Home server", &top).icon("server").switch("all", on).off_unless(idle && (on || held), &top),
            row("Open it on another device", "Only your own devices can reach it").button("link", "Copy the link").off_unless(!link.is_empty(), "Turn on Files on the web, and this PC gets a link for your other devices."),
        ]), Block::Heading("Services".into())];
        out.push(Block::Card(v["services"].as_array().into_iter().flatten().map(|x| {
            let (id, there, on, wrong) = (s(x, "id"), x["installed"] == true, x["on"] == true, s(x, "wrong"));
            let sub = if !there { "Not on this PC yet".to_string() } else if !wrong.is_empty() { wrong } else if on && x["active"] != true && !s(x, "sub").starts_with("Paused") { "Starting, or stopped by itself".into() } else { s(x, "sub") };
            let line = row(&s(x, "name"), &sub).icon(icon(&id));
            if !there { return line.button(&format!("get:{id}"), "Set it up"); }
            let mut line = line.button(&format!("open:{id}"), "Open");
            // (a page that isn't being served can't open)
            if x["active"] != true && !s(x, "open").is_empty() { line.controls[0].on = false; }
            line = line.switch(&format!("on:{id}"), on);
            line.controls[1].on = idle;
            line
        }).collect()));
        let jobs = v["backup"]["jobs"].as_i64().unwrap_or(0);
        let last = v["backup"]["last"].as_i64().unwrap_or(0);
        let going = self.backing_up || v["backup"]["running"] == true;
        let when = if going { "Backing up…".to_string() } else if last > 0 { format!("Last one: {} ago", how_long(now - last)) } else { "None has finished yet".into() };
        out.push(Block::Heading("While you play".into()));
        out.push(Block::Card(vec![
            row("Pause the heavy ones", "Games get the graphics card to themselves").switch("pause", v["pause"]["on"] == true).off_unless(idle, "One moment…"),
            if jobs == 0 { row("Back up everything", "No backup is set up yet.").button("backup-set", "Set it up") } else { row("Back up everything", &when).main_button("backup", "Back up now").off_unless(!going, &when) },
        ]));
        out
    }

    pub fn did(&mut self, id: &str, did: &Did) -> Ask {
        let words = |on: &bool| if *on { "on".to_string() } else { "off".into() };
        let find = |id: &str, k: &str| self.now.as_ref().and_then(|v| v["services"].as_array()?.iter().find(|x| x["id"] == id).map(|x| s(x, k))).unwrap_or_default();
        match (id.split_once(':').unwrap_or((id, "")), did) {
            (("again", _), _) => Ask::Do(vec![]),
            (("all", _), Did::Switched(on)) => Ask::Do(vec!["all".into(), words(on)]),
            (("on", what), Did::Switched(on)) => Ask::Do(vec!["set".into(), what.into(), words(on)]),
            (("pause", _), Did::Switched(on)) => Ask::Do(vec!["pause".into(), words(on)]),
            (("backup", _), _) => { self.backing_up = true; Ask::Do(vec!["backup".into()]) }
            (("backup-set", _), _) => Ask::Page("hs-backups".into()),
            (("get", what), _) => Ask::Page(find(what, "page")),
            (("open", what), _) => { let at = find(what, "open"); if at.is_empty() { Ask::Page(find(what, "page")) } else { Ask::Web(at) } }
            (("link", _), _) => Ask::Link(self.now.as_ref().map(|v| s(v, "link")).unwrap_or_default()),
            _ => Ask::Nothing,
        }
    }

    pub fn busy(&mut self) { self.busy = true; }
    pub fn heard(&mut self, v: Value) { (self.busy, self.backing_up) = (false, false); self.now = Some(v); }
}

/// Does it (when there's something to do), then says how everything is; what went wrong, in words.
pub fn run(what: Vec<String>, tell: impl Fn(Value, Option<String>) + Send + 'static) {
    std::thread::spawn(move || {
        let ask = |args: &[&str]| {
            let mut all = vec![PANEL];
            all.extend(args);
            tool::answer(tool::quiet("python3", &all, 300), "The home server didn't answer.")
        };
        let mut why = None;
        if !what.is_empty() {
            let said = ask(&what.iter().map(String::as_str).collect::<Vec<_>>());
            why = said["error"].as_str().filter(|e| !e.is_empty()).map(String::from);
            // (a service that was just turned on takes a moment to be there)
            std::thread::sleep(std::time::Duration::from_millis(1200));
        }
        tell(if std::path::Path::new(PANEL).is_file() { ask(&["show"]) } else { json!({ "error": "It isn't on this PC." }) }, why);
    });
}

#[cfg(test)]
pub fn example() -> Server {
    let one = |id: &str, name: &str, sub: &str, on: bool| json!({ "id": id, "name": name, "sub": sub, "installed": true, "on": on, "active": on, "wrong": "", "open": if id == "chat" { "" } else { "http://localhost:1" }, "page": "hs-services" });
    let mut s = Server::default();
    s.heard(json!({ "on": true, "since": 1_000_000, "running": 4, "link": "http://chris-hearth.hearth:8097", "held": false, "error": "", "pause": { "on": true }, "backup": { "jobs": 2, "last": 1_250_000, "running": false },
        "services": [one("movies", "Movies and shows", "Jellyfin", true), one("studio", "Voice Studio", "Pauses while you play", true), one("files", "Files on the web", "Your folders in a browser", true),
            one("chat", "AI chat", "Runs on this PC", true), one("photos", "Photo backup", "From your phone", false)] }));
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::page::Row;

    fn rows(s: &Server) -> Vec<Row> { s.blocks(1_260_000).into_iter().flat_map(|b| if let Block::Card(r) = b { r } else { vec![] }).collect() }

    #[test]
    fn it_says_how_things_are() {
        let s = example();
        let r = rows(&s);
        assert_eq!(r[0].sub, "On, for 3 days. 4 services running.");
        assert_eq!(r.last().unwrap().sub, "Last one: 2 hours ago");
        let photos = r.iter().find(|x| x.title == "Photo backup").unwrap();
        assert!(!photos.controls[0].on && photos.controls[1].on, "nothing to open, but it can be turned on");
    }

    #[test]
    fn off_comes_back_only_when_there_is_something_to_bring_back() {
        let mut s = example();
        let mut v = s.now.clone().unwrap();
        v["on"] = json!(false);
        s.heard(v.clone());
        assert!(!rows(&s)[0].controls[0].on && rows(&s)[0].sub.contains("below"));
        v["held"] = json!(true);
        s.heard(v);
        assert!(rows(&s)[0].controls[0].on);
        assert!(matches!(s.did("all", &Did::Switched(true)), Ask::Do(w) if w == ["all", "on"]));
    }

    #[test]
    fn a_service_that_isnt_here_is_set_up_and_one_in_trouble_says_so() {
        let mut s = example();
        let mut v = s.now.clone().unwrap();
        v["services"][0]["installed"] = json!(false);
        v["services"][1]["wrong"] = json!("The disk is full");
        s.heard(v);
        let r = rows(&s);
        assert!(matches!(s.did(&r[2].controls[0].id, &Did::Pressed), Ask::Page(p) if p == "hs-services"));
        assert_eq!(r[3].sub, "The disk is full");
        s.heard(json!({ "error": "no" }));
        assert_eq!(rows(&s)[0].controls.len(), 1);
    }
}
