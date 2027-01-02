//! Updates: what's ready, how updates are put in, restore points and the graphics driver. The Store does the work (its own list, its own
//! switches), hearth-admin the system's own update, hearth_restore.py the restore points; this page asks them and shows what they say.

use std::{collections::HashMap, io::{BufRead, BufReader}, path::Path, process::{Child, Command, Stdio}, time::Duration};

use serde_json::{Value, json};

use crate::{page::{Block, Did, Row, row}, tool};

const STORE: &str = "/usr/libexec/hearth/apps/hearth-store-app";
const ADMIN: &str = "/usr/libexec/nimbus/hearth-admin";
/// The system this PC had before, beside this one (Brackhorn put in by an update, not from a stick): which of the two starts.
const MOVE: &str = "/bin/hearth-move";
const MOVED: &str = "/data/system/home.json";
const RESTORE: &str = "/usr/share/nimbus/desktop/shell/hearth_restore.py";
/// The system's own update, among the Store's.
const OS: &str = "brackhorn-os";

pub enum News {
    List(Value),
    Os(Value),
    Points(Value),
    Driver(String),
    /// Which system starts, on a PC that still has the one from before; what went wrong choosing it, if something did.
    Beside(Value, Option<String>),
    Line(Value),
    /// What ran is over; what went wrong, if something did.
    Over(Option<String>),
}

#[derive(Default)]
pub struct Updates {
    list: Option<Value>,
    os: Option<Value>,
    points: Option<Value>,
    driver: Option<String>,
    beside: Option<Value>,
    /// "Go back" was pressed: it's asked once more.
    sure: bool,
    /// The choice is being written down.
    choosing: bool,
    looking: bool,
    /// What's being updated now: everything (""), or one by its id; and how far each is.
    busy: Option<String>,
    how: HashMap<String, (String, i64)>,
    failed: Vec<String>,
}

pub enum Ask { Look, Run(String), Set(&'static str, bool), Open(&'static str, Vec<String>), Restart, Keep(bool), Nothing }

struct Ready { id: String, name: String, note: String, system: bool }

fn s(v: &Value, k: &str) -> String { v[k].as_str().unwrap_or("").to_string() }

fn icon(id: &str) -> &'static str {
    let has = |w: &str| id.contains(w);
    if id == OS || has("session") { "pc" } else if has("mantel") || has("desktop") || has("settings") { "brush" } else if has("remote") || has("link") || has("tv") { "cast" }
    else if has("game") || has("steam") || has("controller") { "game" } else if has("server") { "server" } else if has("note") || has("document") { "doc" } else if has("sound") || has("music") { "sound" }
    else if id.split('-').any(|w| w == "ai") || has("forge") { "ai" } else { "apps" }
}

fn listed(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, rest @ ..] => format!("{a}, {b} and {} more", rest.len()),
    }
}

/// "from tonight", "from Dec 28": when a restore point was made, said the way a person would.
fn when(seconds: i64, now: i64) -> String {
    match (now - seconds).max(0) {
        d if d < 3600 => "from just now".into(),
        d if d < 20 * 3600 => format!("from {} hours ago", (d / 3600).max(1)),
        d if d < 2 * 86400 => "from yesterday".into(),
        d => format!("from {} days ago", d / 86400),
    }
}

impl Updates {
    fn ready(&self) -> Vec<Ready> {
        let mut out: Vec<Ready> = self.list.as_ref().and_then(|l| l["updates"].as_array()).into_iter().flatten()
            .map(|u| Ready { id: s(u, "id"), name: s(u, "name"), note: if s(u, "note").is_empty() { format!("Version {}", s(u, "to")) } else { s(u, "note") }, system: u["system"] == true }).collect();
        if let Some(os) = self.os.as_ref().filter(|o| o["available"].is_object() && !o["staged"].is_object()) {
            out.push(Ready { id: OS.into(), name: "Brackhorn OS".into(), note: format!("Version {}. It's used from the next restart.", s(&os["available"], "version")), system: false });
        }
        out
    }

    fn top(&self, ready: &[Ready]) -> Row {
        let error = self.list.as_ref().map(|l| s(l, "error")).unwrap_or_default();
        if let Some(what) = &self.busy {
            let at: Vec<String> = ready.iter().filter_map(|r| {
                let (state, pct) = self.how.get(&r.id)?;
                matches!(state.as_str(), "downloading" | "installing").then(|| if *pct > 0 && *pct < 100 { format!("{}, {pct}%", r.name) } else { r.name.clone() })
            }).collect();
            let name = ready.iter().find(|r| &r.id == what).map_or("Updating".to_string(), |r| format!("Updating {}", r.name));
            return row(&format!("{name}…"), if at.is_empty() { "Getting ready" } else { &at[0] }).icon("up");
        }
        if self.list.is_none() { return row("Looking for updates…", "This takes a few seconds.").icon("up"); }
        if ready.is_empty() {
            return if error.is_empty() { if self.looking { row("Everything is up to date", "Looking again…").icon("up") } else { row("Everything is up to date", "Looked just now.").icon("up").button("look", "Look again") } } else { row("Couldn't look for updates", &error).icon("up").button("look", "Try again") };
        }
        let names: Vec<String> = ready.iter().map(|r| r.name.clone()).collect();
        let restart = ready.iter().any(|r| r.id == OS || r.id == "hearth-session" || r.id == "hearth-link");
        let title = if ready.len() == 1 { "1 update is ready".into() } else { format!("{} updates are ready", ready.len()) };
        let end = if restart { "A restart finishes it, when you want." } else { "No restart needed." };
        row(&title, &format!("{}. {end}{}", listed(&names), if error.is_empty() { "" } else { " (From the last look: the Store can't be reached right now.)" })).icon("up").main_button("all", "Update all")
    }

    /// "Keep Brackhorn", for as long as the system from before is on this PC.
    fn two(&self) -> Vec<Row> {
        let Some(b) = &self.beside else { return vec![] };
        if b["error"].is_string() { return vec![row("Which system starts can't be told", &s(b, "error")).icon("pc").button("look", "Try again")]; }
        if b["beside"] != true { return vec![]; }
        if self.choosing { return vec![row("Changing what starts…", "This takes a few seconds.").icon("pc")]; }
        if self.sure {
            return vec![row("Go back to the system from before?", "This PC restarts now. Your files are the same ones; what you added in Brackhorn's own apps stays here.").icon("pc").button("stay", "Stay here").button("back", "Go back and restart")];
        }
        if b["first"] == true { return vec![row("Brackhorn starts on this PC", "The system from before is still here too.").icon("pc").button("sure", "Go back")]; }
        vec![row("Keep Brackhorn on this PC?", "Until you choose, the next restart opens the system from before.").icon("pc").button("sure", "Go back").main_button("keep", "Keep Brackhorn")]
    }

    pub fn blocks(&self, now: i64) -> Vec<Block> {
        let ready = self.ready();
        let mut out = vec![];
        let two = self.two();
        // (first while it has to be chosen, last once it's settled)
        let settled = self.beside.as_ref().is_some_and(|b| b["first"] == true) && !self.sure;
        if !settled && !two.is_empty() { out.push(Block::Card(two.clone())); }
        if self.os.as_ref().is_some_and(|o| o["staged"].is_object()) {
            let v = self.os.as_ref().map(|o| s(&o["staged"], "version")).unwrap_or_default();
            out.push(Block::Card(vec![row(&format!("Brackhorn OS {v} is in"), "It's used from the next restart. Save anything that's open first.").icon("pc").main_button("restart", "Restart now")]));
        }
        out.push(Block::Card(vec![self.top(&ready)]));
        if !ready.is_empty() {
            out.push(Block::Card(ready.iter().map(|r| {
                let line = row(&r.name, &r.note).icon(icon(&r.id));
                match self.how.get(&r.id).map(|h| (h.0.as_str(), h.1)) {
                    Some(("done", _)) => row(&r.name, "Updated").icon(icon(&r.id)),
                    Some(("downloading", p)) => row(&r.name, &format!("Downloading, {p}%")).icon(icon(&r.id)),
                    Some(("installing", _)) => row(&r.name, "Putting it in").icon(icon(&r.id)),
                    Some(("waiting", _)) if self.busy.is_some() => row(&r.name, "Waiting for its turn").icon(icon(&r.id)),
                    _ if self.busy.is_some() => line,
                    _ => line.button(&format!("one:{}", r.id), "Update"),
                }
            }).collect()));
        }
        let on = |k: &str| self.list.as_ref().is_some_and(|l| l[k] == true);
        let there = self.list.as_ref().is_some_and(|l| l["auto"].is_boolean());
        let points = self.points.as_ref().and_then(|p| p["points"].as_array());
        let saved = match points {
            None if self.points.is_none() => "Counting them…".to_string(),
            None => "They couldn't be read.".into(),
            Some(p) if p.is_empty() => "None saved yet. The first is made before the next update.".into(),
            Some(p) => {
                let newest = p.iter().filter_map(|x| x["created"].as_f64()).fold(0.0, f64::max) as i64;
                if newest > 0 { format!("{} saved, the newest {}", p.len(), when(newest, now)) } else { format!("{} saved", p.len()) }
            }
        };
        out.push(Block::Heading("How updates work".into()));
        out.push(Block::Card(vec![
            row("Install by itself", "Never while you play").switch("auto", on("auto")).off_unless(there, if self.list.is_none() { "Asking the Store…" } else { "The Store didn't say how this is set." }),
            row("Save a restore point first", "Go back with one click if something breaks").switch("restore", on("restorePoint")).off_unless(there, if self.list.is_none() { "Asking the Store…" } else { "The Store didn't say how this is set." }),
            row("Restore points", &saved).button("points", "See them"),
        ]));
        let newer = self.os.as_ref().is_some_and(|o| o["available"].is_object() || o["staged"].is_object());
        let driver = match (&self.driver, &self.os) {
            (None, _) => "Looking…".to_string(),
            (Some(d), Some(o)) if o["error"].is_string() => format!("{d}. It comes with Brackhorn OS, which couldn't be asked for a newer one."),
            (Some(d), Some(_)) if newer => format!("{d}. A newer Brackhorn OS is ready, with its newest drivers."),
            (Some(d), Some(_)) => format!("{d}, up to date"),
            (Some(d), None) => d.clone(),
        };
        out.push(Block::Card(vec![
            row("Graphics driver", &driver).icon("pc").button("look", "Check").off_unless(!self.looking && self.busy.is_none(), &driver),
            row("What's new", "Everything that changed lately").button("new", "Read"),
        ]));
        if settled && !two.is_empty() { out.push(Block::Card(two)); }
        out
    }

    pub fn did(&mut self, id: &str, did: &Did) -> Ask {
        match (id, did) {
            ("look", _) if self.busy.is_none() => Ask::Look,
            ("all", _) if self.busy.is_none() => Ask::Run(String::new()),
            ("restart", _) => Ask::Restart,
            ("keep", _) if !self.choosing => { self.choosing = true; Ask::Keep(true) }
            ("back", _) if self.sure && !self.choosing => { self.choosing = true; Ask::Keep(false) }
            ("sure", _) => { self.sure = true; Ask::Nothing }
            ("stay", _) => { self.sure = false; Ask::Nothing }
            ("auto", Did::Switched(on)) => Ask::Set("auto", *on),
            ("restore", Did::Switched(on)) => Ask::Set("restore", *on),
            ("points", _) => Ask::Open("hearth-system-restore", vec![]),
            ("new", _) => Ask::Open("hearth-store-app", vec!["--page".into(), "updates".into()]),
            (one, _) if self.busy.is_none() => match one.strip_prefix("one:") {
                // (a part of the system needs the admin password: its page in the Store asks for it)
                Some(id) if self.ready().iter().any(|r| r.id == id && r.system) => Ask::Open("hearth-store-app", vec!["--app".into(), id.into()]),
                Some(id) => Ask::Run(id.into()),
                None => Ask::Nothing,
            },
            _ => Ask::Nothing,
        }
    }

    /// Looking or updating right now.
    pub fn at_it(&self) -> bool { self.looking || self.busy.is_some() }

    pub fn looking(&mut self) { self.looking = true; self.how.clear(); }

    pub fn running(&mut self, what: &str) { self.busy = Some(what.into()); self.how.clear(); self.failed.clear(); }

    /// What was heard goes in; words to tell the person, and whether to look again.
    pub fn heard(&mut self, news: News) -> (Option<String>, bool) {
        match news {
            News::List(v) => { self.looking = false; self.list = Some(v); }
            News::Os(v) => self.os = Some(v),
            News::Points(v) => self.points = Some(v),
            News::Driver(d) => self.driver = Some(d),
            News::Beside(v, why) => {
                (self.choosing, self.sure) = (false, false);
                self.beside = Some(v);
                return (why, false);
            }
            News::Line(v) => {
                if let Some(app) = v["app"].as_str() {
                    let state = s(&v, "state");
                    if state == "error" || state == "skipped" {
                        let name = self.ready().into_iter().find(|r| r.id == app).map_or(app.to_string(), |r| r.name);
                        self.failed.push(format!("{name}: {}", s(&v, "note")));
                    }
                    let was = self.how.get(app).map_or(0, |h| h.1);
                    self.how.insert(app.into(), (state, v["pct"].as_i64().unwrap_or(was)));
                } else if v["restorePoint"] == false {
                    self.failed.push("A restore point couldn't be saved first".into());
                } else if let Some(why) = v["error"].as_str() { self.failed.push(why.into()); }
            }
            News::Over(why) => {
                self.busy = None;
                let mut said = std::mem::take(&mut self.failed);
                if said.is_empty() { said.extend(why); }
                return ((!said.is_empty()).then(|| said.join(" · ")), true);
            }
        }
        (None, false)
    }
}

fn quiet(program: &str, args: &[&str]) -> Command { tool::quiet(program, args, 120) }

fn os(look: bool) -> Value {
    if !Path::new(ADMIN).is_file() { return json!({ "error": "not here" }); }
    tool::answer(quiet("pkexec", &[ADMIN, if look { "update-check" } else { "update-status" }]), "no answer")
}

/// The driver in use, by what the kernel says.
fn driver() -> String {
    if let Ok(v) = std::fs::read_to_string("/proc/driver/nvidia/version") {
        let n = v.split_whitespace().find(|w| w.starts_with(|c: char| c.is_ascii_digit()) && w.contains('.')).unwrap_or("");
        return format!("Nvidia's own {n}").trim_end().into();
    }
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten()
        .filter(|e| { let n = e.file_name().to_string_lossy().into_owned(); n.starts_with("card") && !n.contains('-') })
        .filter_map(|e| Some(std::fs::read_link(e.path().join("device/driver")).ok()?.file_name()?.to_string_lossy().into_owned())).collect();
    names.sort();
    names.dedup();
    let named: Vec<String> = names.iter().map(|n| match n.as_str() {
        "nouveau" => "Nvidia (nouveau)".into(), "amdgpu" | "radeon" => format!("AMD ({n})"), "i915" | "xe" => format!("Intel ({n})"), "virtio_gpu" | "virtio-pci" => "A virtual PC's".into(), n => n.to_string(),
    }).collect();
    if named.is_empty() { "No graphics card was found".into() } else { named.join(" and ") }
}

/// Everything on the page is asked for. `now`: for the newest list and system too, not only what was seen last.
pub fn look(now: bool, tell: impl Fn(News) + Send + Clone + 'static) {
    let (a, b, c, d) = (tell.clone(), tell.clone(), tell.clone(), tell);
    std::thread::spawn(move || d(News::Beside(beside(), None)));
    std::thread::spawn(move || {
        a(News::Driver(driver()));
        let mut p = quiet("python3", &[RESTORE, "overview"]);
        // (its answer is one JSON over several lines or one: read whole)
        let said = p.output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
        a(News::Points(serde_json::from_str(said.trim()).unwrap_or_else(|_| json!({ "error": "no answer" }))));
    });
    std::thread::spawn(move || b(News::Os(os(now))));
    std::thread::spawn(move || {
        let args: &[&str] = if now { &["--updates-list", "--ask"] } else { &["--updates-list"] };
        c(News::List(if Path::new(STORE).is_file() { tool::answer(quiet(STORE, args), "The Store didn't answer.") } else { json!({ "error": "The Store isn't on this PC." }) }));
    });
}

pub fn set(what: &'static str, on: bool, tell: impl Fn(News, Option<String>) + Send + 'static) {
    std::thread::spawn(move || {
        let said = tool::answer(quiet(STORE, &["--set-updates", what, if on { "on" } else { "off" }]), "The Store didn't answer, so the switch stayed as it was.");
        let why = said["error"].as_str().map(String::from);
        // (what it is now, by the Store itself, not what was asked for)
        tell(News::List(tool::answer(quiet(STORE, &["--updates-list"]), "The Store didn't answer.")), why);
    });
}

fn beside() -> Value {
    if !Path::new(MOVED).is_file() { return json!({ "beside": false }); }
    tool::answer(quiet("pkexec", &[MOVE, "status"]), "It didn't answer.")
}

/// Brackhorn starts from now on, or (`keep` false) the system from before, and this PC restarts into it.
pub fn keep(keep: bool, tell: impl Fn(News) + Send + 'static) {
    std::thread::spawn(move || {
        let said = quiet("pkexec", &[MOVE, if keep { "keep" } else { "back" }]).output();
        let why = match &said {
            Ok(o) if o.status.success() => None,
            Ok(o) => Some(String::from_utf8_lossy(&o.stdout).lines().rev().find_map(|l| l.strip_prefix("error: ").map(String::from)).unwrap_or_else(|| "It didn't finish, so nothing changed.".into())),
            Err(e) => Some(format!("It didn't start, so nothing changed: {e}")),
        };
        if why.is_none() && !keep { let _ = Command::new("systemctl").arg("reboot").status(); }
        // (what starts now, by the PC itself, not what was asked for)
        tell(News::Beside(beside(), why));
    });
}

fn lines(mut child: Child, mut each: impl FnMut(&str)) -> bool {
    if let Some(out) = child.stdout.take() { for l in BufReader::new(out).lines().map_while(Result::ok) { each(l.trim()); } }
    child.wait().is_ok_and(|s| s.success())
}

/// Updates everything (""), or one. The system's own goes last. Hours are fine: a big download on a slow line.
pub fn run(what: String, with_os: bool, tell: impl Fn(News) + Send + 'static) {
    std::thread::spawn(move || {
        let mut why = None;
        let go = |program: &str, args: &[&str]| Command::new(program).args(args).env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn();
        if what != OS {
            let mut args = vec!["--update-all"];
            if !what.is_empty() { args.extend(["--only", &what]); }
            match go(STORE, &args) {
                Ok(child) => { lines(child, |l| if let Ok(v) = serde_json::from_str(l) { tell(News::Line(v)); }); }
                Err(e) => why = Some(format!("The Store didn't start: {e}")),
            }
        }
        if what == OS || (what.is_empty() && with_os) {
            tell(News::Line(json!({ "app": OS, "state": "downloading", "pct": 0 })));
            let mut said = String::new();
            let ok = match go("pkexec", &[ADMIN, "update"]) {
                Ok(child) => lines(child, |l| {
                    if let Some(p) = l.strip_prefix("progress: ").and_then(|p| p.split_whitespace().next()?.parse::<i64>().ok()) { tell(News::Line(json!({ "app": OS, "state": "downloading", "pct": p }))); }
                    if let Some(e) = l.strip_prefix("error: ") { said = e.into(); }
                }),
                Err(e) => { said = e.to_string(); false }
            };
            tell(News::Line(if ok { json!({ "app": OS, "state": "done", "pct": 100 }) } else { json!({ "app": OS, "state": "error", "note": if said.is_empty() { "it didn't finish; the system is as it was" } else { &said } }) }));
        }
        std::thread::sleep(Duration::from_millis(300));
        tell(News::Over(why));
    });
}

impl Updates { pub fn with_os(&self) -> bool { self.ready().iter().any(|r| r.id == OS) } }

#[cfg(test)]
pub fn example() -> Updates {
    let mut u = Updates::default();
    u.heard(News::List(json!({ "auto": false, "restorePoint": true, "updates": [
        { "id": "brackhorn-desktop", "name": "Brackhorn Desktop", "to": "1", "note": "The lock screen, and quicker menus", "system": false },
        { "id": "hearth-notes-app", "name": "Notes", "to": "1", "note": "Links open faster", "system": false },
        { "id": "hearth-remote-play", "name": "Remote Play", "to": "1", "note": "Fixes the mouse in full screen", "system": false } ] })));
    u.heard(News::Os(json!({ "booted": { "version": "1" }, "available": null, "staged": null })));
    u.heard(News::Points(json!({ "points": [{ "created": 9_000 }, { "created": 5 }, { "created": 6 }, { "created": 7 }] })));
    u.heard(News::Driver("Nvidia".into()));
    u
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(u: &Updates) -> Vec<Row> { u.blocks(16_200).into_iter().flat_map(|b| if let Block::Card(r) = b { r } else { vec![] }).collect() }

    #[test]
    fn the_page_says_what_is_there() {
        let u = example();
        let r = rows(&u);
        assert_eq!((r[0].title.as_str(), r[0].sub.as_str()), ("3 updates are ready", "Brackhorn Desktop, Notes and Remote Play. No restart needed."));
        assert!(r.iter().any(|x| x.title == "Restore points" && x.sub == "4 saved, the newest from 2 hours ago"));
        assert!(r.iter().any(|x| x.title == "Graphics driver" && x.sub == "Nvidia, up to date"));
        let nothing = Updates::default();
        assert_eq!(rows(&nothing)[0].title, "Looking for updates…");
        assert!(rows(&nothing).iter().filter(|x| x.title == "Install by itself").all(|x| !x.controls[0].on), "a switch nobody has read can't be used");
    }

    /// (the owner, Jan 2, 2027: on his ROG Xbox Ally "Keep" was only in the Settings from before, which isn't in Start)
    #[test]
    fn a_pc_with_the_system_from_before_is_asked_what_to_keep() {
        let mut u = example();
        u.heard(News::Beside(json!({ "beside": false, "first": true }), None));
        assert!(!rows(&u).iter().any(|r| r.title.contains("Keep") || r.title.contains("starts on this PC")), "every other PC sees nothing of it");
        u.heard(News::Beside(json!({ "beside": true, "first": false }), None));
        let r = rows(&u);
        assert_eq!(r[0].title, "Keep Brackhorn on this PC?");
        assert_eq!(r[0].controls.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["sure", "keep"]);
        assert!(matches!(u.did("keep", &Did::Pressed), Ask::Keep(true)));
        assert!(rows(&u)[0].controls.is_empty() && matches!(u.did("keep", &Did::Pressed), Ask::Nothing), "not twice at once");
        u.heard(News::Beside(json!({ "beside": true, "first": true }), None));
        assert_eq!((rows(&u)[0].title.as_str(), rows(&u).last().unwrap().title.as_str()), ("3 updates are ready", "Brackhorn starts on this PC"));
        assert!(matches!(u.did("back", &Did::Pressed), Ask::Nothing), "going back is asked once more");
        u.did("sure", &Did::Pressed);
        assert_eq!(rows(&u)[0].title, "Go back to the system from before?");
        u.did("stay", &Did::Pressed);
        assert_eq!(rows(&u).last().unwrap().title, "Brackhorn starts on this PC");
        let (why, _) = u.heard(News::Beside(json!({ "beside": true, "first": null }), Some("the PC's own list is locked".into())));
        assert_eq!((why.as_deref(), rows(&u)[0].title.as_str()), (Some("the PC's own list is locked"), "Keep Brackhorn on this PC?"));
    }

    #[test]
    fn nothing_found_and_couldnt_look_arent_the_same() {
        let mut u = Updates::default();
        u.heard(News::List(json!({ "updates": [], "auto": false, "restorePoint": true })));
        assert_eq!(rows(&u)[0].title, "Everything is up to date");
        u.heard(News::List(json!({ "error": "Check that this PC is online and try again." })));
        assert_eq!((rows(&u)[0].title.as_str(), rows(&u)[0].sub.as_str()), ("Couldn't look for updates", "Check that this PC is online and try again."));
    }

    #[test]
    fn updating_is_followed_and_what_failed_is_said() {
        let mut u = example();
        assert!(matches!(u.did("one:hearth-notes-app", &Did::Pressed), Ask::Run(id) if id == "hearth-notes-app"));
        u.running("");
        assert!(matches!(u.did("all", &Did::Pressed), Ask::Nothing), "not twice at once");
        u.heard(News::Line(json!({ "app": "hearth-notes-app", "state": "downloading", "pct": 40 })));
        assert_eq!(rows(&u)[0].sub, "Notes, 40%");
        assert!(rows(&u)[1..4].iter().all(|r| r.controls.is_empty()));
        u.heard(News::Line(json!({ "app": "hearth-notes-app", "state": "error", "note": "the drive is full" })));
        let (said, again) = u.heard(News::Over(None));
        assert_eq!((said.as_deref(), again), (Some("Notes: the drive is full"), true));
    }

    #[test]
    fn the_system_asks_for_a_restart_only_when_its_in() {
        let mut u = example();
        u.heard(News::Os(json!({ "available": { "version": "2" }, "staged": null })));
        assert!(rows(&u)[0].title.starts_with("4 updates") && rows(&u)[0].sub.contains("restart") && u.with_os());
        u.heard(News::Os(json!({ "available": { "version": "2" }, "staged": { "version": "2" } })));
        assert_eq!(rows(&u)[0].title, "Brackhorn OS 2 is in");
        assert!(!u.with_os());
    }
}
