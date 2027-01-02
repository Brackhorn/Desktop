//! What the start menu knows: the groups of tiles, what was opened lately, what's new, files by name, and sums. Nothing here draws.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{config, ui::apps::App};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Big { Small, #[default] Big, Whole }

/// Lumen's own, one like Windows 11's, or one like Windows 7's (that one is the start menu alone).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Look { #[default] Lumen, Eleven, Glass }

/// The start menu as it's set.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(default)]
pub struct Start {
    pub look: Look,
    pub size: Big,
    /// The app used last is first in the list, in place of A to Z.
    pub by_use: bool,
    /// What was opened lately is shown.
    pub lately: bool,
    /// Empty until the person changes something: then it's what's made from the apps there are.
    pub groups: Vec<Group>,
}

impl Default for Start { fn default() -> Self { Self { look: Look::Lumen, size: Big::Big, by_use: false, lately: true, groups: Vec::new() } } }

#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Group { pub name: String, pub tiles: Vec<Tile> }

/// An app, or a folder of them.
#[derive(Debug, Clone, PartialEq, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Tile {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub app: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub wide: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub folder: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub holds: Vec<String>,
}

impl Tile {
    pub fn app(id: &str) -> Tile { Tile { app: id.into(), ..Tile::default() } }
    pub fn is_folder(&self) -> bool { self.app.is_empty() }
    fn has(&self, id: &str) -> bool { self.app == id || self.holds.iter().any(|h| h == id) }
}

/// What's changed on the tiles. They're known by the app's id: a place in the list may be another one's by the time a menu is answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    On(String),
    Off(String),
    Wide(String, bool),
    /// Into the folder with this name, or a new one.
    Fold(String, Option<String>),
    /// Out of the folder it's in, beside it.
    Unfold(String),
    /// A folder's apps stand by themselves again.
    Apart(String),
    /// To the end of the nth group, or to a new one.
    Group(String, Option<usize>),
    /// To where another tile is (by app or folder name).
    Before(String, String),
    Name(usize, String),
    Add,
}

/// What a tile is known by: its app, or its folder's name.
pub fn known_by(t: &Tile) -> &str { if t.is_folder() { &t.folder } else { &t.app } }

fn free_name(groups: &[Group], base: &str, folders: bool) -> String {
    let taken = |n: &str| if folders { groups.iter().flat_map(|g| &g.tiles).any(|t| t.is_folder() && t.folder == n) } else { groups.iter().any(|g| g.name == n) };
    if !taken(base) { return base.into(); }
    (2..).map(|i| format!("{base} {i}")).find(|n| !taken(n)).unwrap_or_default()
}

/// Takes an app, or a folder by its name, off the tiles and says what it was.
fn take(groups: &mut [Group], what: &str) -> Option<Tile> {
    for g in groups.iter_mut() {
        if let Some(i) = g.tiles.iter().position(|t| known_by(t) == what) { return Some(g.tiles.remove(i)); }
        for i in 0..g.tiles.len() {
            if let Some(h) = g.tiles[i].holds.iter().position(|h| h == what) {
                g.tiles[i].holds.remove(h);
                if g.tiles[i].holds.is_empty() { g.tiles.remove(i); }
                return Some(Tile::app(what));
            }
        }
    }
    None
}

pub fn change(groups: &mut Vec<Group>, what: Change) {
    if groups.is_empty() { groups.push(Group { name: "Every day".into(), tiles: Vec::new() }); }
    match what {
        Change::On(id) => if !groups.iter().flat_map(|g| &g.tiles).any(|t| t.has(&id)) { if let Some(g) = groups.last_mut() { g.tiles.push(Tile::app(&id)); } },
        Change::Off(id) => { take(groups, &id); }
        Change::Wide(id, wide) => if let Some(t) = groups.iter_mut().flat_map(|g| &mut g.tiles).find(|t| known_by(t) == id) { t.wide = wide; },
        Change::Fold(id, into) => {
            if let Some(name) = into {
                let there = groups.iter().flat_map(|g| &g.tiles).any(|t| t.is_folder() && t.folder == name && !t.holds.contains(&id));
                if !there { return; }
                // (its last app may be what's moved: the folder stays for it)
                take(groups, &id);
                if let Some(t) = groups.iter_mut().flat_map(|g| &mut g.tiles).find(|t| t.is_folder() && t.folder == name) { t.holds.push(id); }
            } else {
                let name = free_name(groups, "Folder", true);
                let folder = Tile { folder: name, holds: vec![id.clone()], ..Tile::default() };
                for g in groups.iter_mut() {
                    if let Some(i) = g.tiles.iter().position(|t| t.app == id) { g.tiles[i] = folder; return; }
                }
                take(groups, &id);
                if let Some(g) = groups.last_mut() { g.tiles.push(folder); }
            }
        }
        Change::Unfold(id) => {
            let Some((g, t)) = groups.iter().enumerate().find_map(|(g, x)| x.tiles.iter().position(|t| t.holds.contains(&id)).map(|t| (g, t))) else { return };
            let last = groups[g].tiles[t].holds.len() == 1;
            take(groups, &id);
            groups[g].tiles.insert(if last { t } else { t + 1 }, Tile::app(&id));
        }
        Change::Apart(name) => for g in groups.iter_mut() {
            if let Some(i) = g.tiles.iter().position(|t| t.is_folder() && t.folder == name) {
                let holds = g.tiles.remove(i).holds;
                g.tiles.splice(i..i, holds.iter().map(|h| Tile::app(h)));
                return;
            }
        },
        Change::Group(id, to) => {
            if to.is_some_and(|n| n >= groups.len()) { return; }
            let Some(tile) = take(groups, &id) else { return };
            let n = to.unwrap_or_else(|| { let name = free_name(groups, "New group", false); groups.push(Group { name, tiles: Vec::new() }); groups.len() - 1 });
            groups[n].tiles.push(tile);
        }
        Change::Before(id, other) => {
            if id == other || !groups.iter().flat_map(|g| &g.tiles).any(|t| known_by(t) == other) { return; }
            let place = |groups: &[Group], what: &str| groups.iter().enumerate().find_map(|(g, x)| x.tiles.iter().position(|t| known_by(t) == what).map(|t| (g, t)));
            let (from, to) = (place(groups, &id), place(groups, &other));
            let Some(tile) = take(groups, &id) else { return };
            // Moved further along its own row it takes the other's place, as a hand expects.
            let after = matches!((from, to), (Some(a), Some(b)) if a.0 == b.0 && a.1 < b.1);
            match place(groups, &other) { Some((g, t)) => groups[g].tiles.insert(t + usize::from(after), tile), None => groups[0].tiles.push(tile) }
        }
        Change::Name(n, name) => {
            let name: String = name.trim().chars().take(40).collect();
            if let Some(g) = groups.get_mut(n).filter(|_| !name.is_empty()) { g.name = name; }
        }
        Change::Add => { let name = free_name(groups, "New group", false); groups.push(Group { name, tiles: Vec::new() }); }
    }
    // A group that has nothing goes, unless it was just made or it's the only one.
    let n = groups.len();
    let mut i = 0;
    groups.retain(|g| { i += 1; !g.tiles.is_empty() || n == 1 || (i == n && g.name.starts_with("New group")) });
}

/// The tiles before anybody changed them: what was pinned before there were groups, or what most people open.
pub fn first_groups(apps: &[App], pinned: &[String]) -> Vec<Group> {
    let find = |w: &str| apps.iter().find(|a| a.id.eq_ignore_ascii_case(w)).or_else(|| apps.iter().find(|a| {
        let id = a.id.to_lowercase();
        id.ends_with(&format!(".{w}")) || id.contains(w)
    })).map(|a| a.id.clone());
    let group = |name: &str, tiles: Vec<Tile>| Group { name: name.into(), tiles };
    if !pinned.is_empty() {
        let mut ids: Vec<String> = Vec::new();
        for id in pinned.iter().filter_map(|p| find(&p.to_lowercase())) { if !ids.contains(&id) { ids.push(id); } }
        return vec![group("Every day", ids.iter().map(|i| Tile::app(i)).collect())];
    }
    let mut had: HashSet<String> = HashSet::new();
    let mut all = |wanted: &[&str]| -> Vec<Tile> { wanted.iter().filter_map(|w| find(w)).filter(|id| had.insert(id.clone())).map(|id| Tile { wide: id == "brackhorn-music" || id.ends_with("-weather"), ..Tile::app(&id) }).collect() };
    let mut play = all(&["steam", "moonlight"]);
    play.extend(apps.iter().filter(|a| a.game).map(|a| a.id.clone()).filter(|id| play.iter().all(|t| t.app != *id)).take(5).map(|id| Tile::app(&id)).collect::<Vec<_>>());
    play.truncate(5);
    let mut day = all(&["firefox", "chrome", "chromium", "hearth-store-app", "brackhorn-store", "-weather", "brackhorn-music", "brackhorn-files", "brackhorn-notepad", "brackhorn-terminal", "brackhorn-settings", "discord", "vesktop", "spotify"]);
    let media: Vec<String> = ["brackhorn-viewer", "brackhorn-videos", "brackhorn-cadence", "brackhorn-recorder"].iter().filter_map(|w| find(w)).collect();
    if media.len() > 1 { day.insert(day.len().min(2), Tile { folder: "Media".into(), holds: media, ..Tile::default() }); }
    [group("Play", play), group("Every day", day)].into_iter().filter(|g| !g.tiles.is_empty()).collect()
}

/// Something opened lately.
#[derive(Debug, Clone, PartialEq)]
pub struct Late { pub what: LateOf, pub when: u64 }
#[derive(Debug, Clone, PartialEq)]
pub enum LateOf { File(PathBuf), App(String) }

pub fn now() -> u64 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) }

fn read(name: &str) -> Value { std::fs::read(config::state_dir().join(name)).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default() }

fn write(name: &str, v: &Value) {
    let file = config::state_dir().join(name);
    let part = file.with_extension("json.part");
    if std::fs::create_dir_all(config::state_dir()).is_ok() && std::fs::write(&part, v.to_string()).is_ok() { let _ = std::fs::rename(&part, &file); }
}

fn unescaped(s: &str) -> String { s.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&") }

fn from_uri(uri: &str) -> Option<PathBuf> {
    let b = uri.strip_prefix("file://")?.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let coded = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(coded.unwrap_or(b[i]));
        i += if coded.is_some() { 3 } else { 1 };
    }
    String::from_utf8(out).ok().filter(|p| p.starts_with('/')).map(PathBuf::from)
}

/// The list other programs keep together (`recently-used.xbel`).
fn from_shared(text: &str) -> Vec<(PathBuf, u64)> {
    text.split("<bookmark ").skip(1).filter_map(|b| {
        let b = b.split_once('>')?.0;
        let get = |k: &str| b.split_once(&format!("{k}=\"")).and_then(|(_, r)| r.split_once('"')).map(|(v, _)| unescaped(v));
        let at = |k: &str| get(k).and_then(|t| DateTime::parse_from_rfc3339(&t).ok()).map_or(0, |t| t.timestamp().max(0) as u64);
        Some((from_uri(&get("href")?)?, at("modified").max(at("visited")).max(at("added"))))
    }).collect()
}

/// Files and games opened lately, the newest first. Whatever was taken off the list stays off until it's opened again.
pub fn lately(games: &[String]) -> Vec<Late> {
    let shared = std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| config::home().join(".local/share")).join("recently-used.xbel");
    let files = from_shared(&std::fs::read_to_string(shared).unwrap_or_default());
    put_together(files, &read("lately.json"), &read("opened.json"), games, |p| p.is_file())
}

fn put_together(files: Vec<(PathBuf, u64)>, ours: &Value, opened: &Value, games: &[String], there: impl Fn(&Path) -> bool) -> Vec<Late> {
    let mut all: HashMap<PathBuf, u64> = HashMap::new();
    let own = ours["files"].as_array().into_iter().flatten().filter_map(|f| Some((PathBuf::from(f[0].as_str()?), f[1].as_u64()?)));
    for (p, t) in files.into_iter().chain(own) { let was = all.entry(p).or_default(); *was = t.max(*was); }
    let from = ours["before"].as_u64().unwrap_or(0);
    let hidden = |k: &str, t: u64| t <= from || ours["off"][k].as_u64().is_some_and(|off| t <= off);
    let mut out: Vec<Late> = all.into_iter().filter(|(p, t)| !hidden(&p.to_string_lossy(), *t)).map(|(p, when)| Late { what: LateOf::File(p), when }).collect();
    out.extend(games.iter().filter_map(|id| Some(Late { what: LateOf::App(id.clone()), when: opened[id.as_str()].as_u64()? })).filter(|l| matches!(&l.what, LateOf::App(id) if !hidden(id, l.when))));
    out.sort_by(|a, b| b.when.cmp(&a.when));
    // (only the ones that are shown are looked for: a drive that's away can take its time)
    out.into_iter().filter(|l| match &l.what { LateOf::File(p) => there(p), LateOf::App(_) => true }).take(24).collect()
}

/// Takes one off the list, or all of them.
pub fn forget(what: Option<&LateOf>) {
    let mut v = read("lately.json");
    if !v.is_object() { v = json!({}); }
    match what {
        None => { v["before"] = json!(now()); v["files"] = json!([]); v["off"] = json!({}); }
        Some(w) => {
            let key = match w { LateOf::File(p) => p.to_string_lossy().into_owned(), LateOf::App(id) => id.clone() };
            if let Some(files) = v["files"].as_array_mut() { files.retain(|f| f[0] != key.as_str()); }
            if !v["off"].is_object() { v["off"] = json!({}); }
            v["off"][key] = json!(now());
        }
    }
    write("lately.json", &v);
}

/// When it was, as it's said: "Opened at 9:48 PM", "Yesterday", "Tuesday". A game was played.
pub fn when_said(when: u64, game: bool, now: DateTime<Local>) -> String {
    let Some(t) = Local.timestamp_opt(when as i64, 0).single() else { return String::new() };
    let days = (now.date_naive() - t.date_naive()).num_days();
    let mins = (now - t).num_minutes().max(0);
    let many = |n: i64, one: &str| if n == 1 { format!("{n} {one} ago") } else { format!("{n} {one}s ago") };
    if game && mins < 12 * 60 { return if mins < 2 { "Played just now".into() } else if mins < 60 { format!("Played {}", many(mins, "minute")) } else { format!("Played {}", many(mins / 60, "hour")) }; }
    let day = match days { ..=0 => return format!("Opened at {}", t.format(&config::hours("%-I:%M %p"))), 1 => "Yesterday".to_string(), 2..=6 => t.format("%A").to_string(), _ => t.format("%B %-d").to_string() };
    if !game { day } else if days == 1 { "Played yesterday".into() } else { format!("Played {}{day}", if days > 1 { "on " } else { "" }) }
}

/// Apps that weren't there before and weren't opened yet, the newest first.
pub fn just_added(apps: &[App]) -> Vec<String> {
    let (was, opened) = (read("start.json"), read("opened.json"));
    let (seen, new) = added(&was, &opened, apps, now());
    if was["seen"] != seen { write("start.json", &json!({ "seen": seen })); }
    new
}

fn added(was: &Value, opened: &Value, apps: &[App], now: u64) -> (Value, Vec<String>) {
    let first = !was["seen"].is_object();
    let seen: serde_json::Map<String, Value> = apps.iter().map(|a| (a.id.clone(), if first { json!(0) } else { was["seen"].get(&a.id).cloned().unwrap_or(json!(now)) })).collect();
    let mut new: Vec<(u64, String)> = seen.iter().filter_map(|(id, t)| Some((t.as_u64()?, id.clone()))).filter(|(t, id)| *t > 0 && now.saturating_sub(*t) < 7 * 86400 && opened[id.as_str()].is_null()).collect();
    new.sort_by(|a, b| b.cmp(a));
    (Value::Object(seen), new.into_iter().map(|n| n.1).take(3).collect())
}

pub fn opened() -> HashMap<String, u64> { read("opened.json").as_object().into_iter().flatten().filter_map(|(k, v)| Some((k.clone(), v.as_u64()?))).collect() }

/// The names of the person's own files, for finding them: nothing hidden, nothing a program made for itself.
pub fn all_files(home: &Path) -> Vec<PathBuf> {
    const NOT: [&str; 6] = ["node_modules", "target", "steamapps", "__pycache__", "SteamLibrary", "venv"];
    let (mut out, mut next) = (Vec::new(), std::collections::VecDeque::from([(home.to_path_buf(), 0)]));
    while let Some((dir, deep)) = next.pop_front() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = e.file_name();
            let name = name.to_string_lossy();
            if name.starts_with('.') || NOT.contains(&name.as_ref()) { continue; }
            let Ok(kind) = e.file_type() else { continue };
            if kind.is_dir() && deep < 6 { next.push_back((e.path(), deep + 1)); }
            if kind.is_dir() || kind.is_file() { out.push(e.path()); }
            if out.len() >= 60_000 { return out; }
        }
    }
    out
}

pub fn find_files<'a>(all: &'a [PathBuf], typed: &str, most: usize) -> Vec<&'a PathBuf> {
    let typed = typed.to_lowercase();
    let words: Vec<&str> = typed.split_whitespace().collect();
    if typed.trim().chars().count() < 2 { return Vec::new(); }
    let mut found: Vec<(bool, usize, usize, &PathBuf)> = all.iter().filter_map(|p| {
        let name = p.file_name()?.to_string_lossy().to_lowercase();
        words.iter().all(|w| name.contains(w)).then(|| (!name.starts_with(words[0]), p.components().count(), name.len(), p))
    }).collect();
    found.sort();
    found.into_iter().take(most).map(|f| f.3).collect()
}

/// The pages of Settings, with what people call them. (a test keeps these the same as Settings' own)
pub const PAGES: [(&str, &str, &str); 23] = [
    ("system", "System", "about name computer memory processor storage power battery restart"),
    ("display", "Display", "screen monitor resolution refresh rate hz scale size hdr vrr brightness night light cooler"),
    ("sound", "Sound", "audio volume speakers headphones microphone mic output input"),
    ("notices", "Notifications", "quiet do not disturb pop up messages"),
    ("network", "Network", "wifi wi-fi internet ethernet cable vpn"),
    ("bluetooth", "Bluetooth", "pair headphones controller wireless"),
    ("printers", "Printers", "print scan paper"),
    ("input", "Mouse and keyboard", "touchpad pointer speed scroll layout typing keys repeat controller gamepad"),
    ("personalization", "Personalization", "theme wallpaper background colors accent dark light fonts look animations"),
    ("bar", "Start and bar", "taskbar panel menu tiles icons middle small clock seconds cpu memory names hide edge"),
    ("apps", "Apps", "default browser remove uninstall start up"),
    ("accounts", "Accounts", "password sign in user picture people"),
    ("time", "Time and language", "clock date zone region language format"),
    ("access", "Accessibility", "text size contrast motion zoom reader"),
    ("privacy", "Privacy and security", "lock firewall permissions camera location"),
    ("updates", "Updates", "update version restore point driver nvidia news"),
    ("game", "Game Mode", "steam controller start in games handheld"),
    ("remote", "Remote play", "stream pc phone tv"),
    ("devices", "Your devices", "link tailscale phone laptop files"),
    ("server", "Home server", "jellyfin movies backup voice studio services"),
    ("lights", "Lights and fans", "rgb cooler speed temperature"),
    ("ai", "AI", "models assistant helper control undo pilot ithil command center"),
    ("help", "Help and logs", "problem report bug support"),
];

pub fn find_pages(typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let words: Vec<&str> = typed.split_whitespace().collect();
    if words.is_empty() { return Vec::new(); }
    let mut found: Vec<(bool, usize)> = PAGES.iter().enumerate().filter_map(|(i, (_, name, more))| {
        let name = name.to_lowercase();
        words.iter().all(|w| name.split(' ').chain(more.split(' ')).any(|x| x.starts_with(w))).then(|| (!words.iter().all(|w| name.contains(w)), i))
    }).collect();
    found.sort();
    found.into_iter().map(|f| f.1).take(4).collect()
}

/// What a sum comes to: + − × ÷ ^ %, brackets, and a comma in big numbers. Nothing when it isn't one.
pub fn sum(typed: &str) -> Option<String> {
    let text: Vec<char> = typed.chars().filter(|c| !c.is_whitespace() && *c != ',' && *c != '=').map(|c| match c { '×' | 'x' | 'X' => '*', '÷' => '/', '−' | '–' => '-', c => c }).collect();
    if text.len() > 200 || !text.iter().any(char::is_ascii_digit) || !text.iter().skip(1).any(|c| "+-*/^%".contains(*c)) { return None; }
    struct Reader { t: Vec<char>, at: usize, deep: usize }
    impl Reader {
        fn next(&mut self, c: char) -> bool { let is = self.t.get(self.at) == Some(&c); if is { self.at += 1; } is }
        fn add(&mut self) -> Option<f64> {
            self.deep += 1;
            if self.deep > 40 { return None; }
            let mut v = self.times()?;
            loop { if self.next('+') { v += self.times()?; } else if self.next('-') { v -= self.times()?; } else { self.deep -= 1; return Some(v); } }
        }
        fn times(&mut self) -> Option<f64> { let mut v = self.sign()?; loop { if self.next('*') { v *= self.sign()?; } else if self.next('/') { v /= self.sign()?; } else { return Some(v); } } }
        fn sign(&mut self) -> Option<f64> {
            let mut less = false;
            loop { if self.next('-') { less = !less; } else if !self.next('+') { break; } }
            let v = self.power()?;
            Some(if less { -v } else { v })
        }
        fn power(&mut self) -> Option<f64> { let v = self.number()?; if self.next('^') { self.deep += 1; if self.deep > 40 { return None; } let p = self.sign()?; self.deep -= 1; Some(v.powf(p)) } else { Some(v) } }
        fn number(&mut self) -> Option<f64> {
            let mut v = if self.next('(') { let v = self.add()?; self.next(')').then_some(v)? } else {
                let from = self.at;
                while self.t.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == '.') { self.at += 1; }
                self.t[from..self.at].iter().collect::<String>().parse().ok()?
            };
            while self.next('%') { v /= 100.0; }
            Some(v)
        }
    }
    let mut r = Reader { t: text, at: 0, deep: 0 };
    let v = r.add()?;
    if r.at != r.t.len() || !v.is_finite() { return None; }
    if v != 0.0 && (v.abs() >= 1e15 || v.abs() < 1e-9) { return Some(format!("{v:e}")); }
    let text = format!("{v:.10}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Some(if text == "-0" { "0".into() } else { text.into() })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Weather { pub temp: String, pub said: String, pub code: i64, pub day: bool }

/// What the Weather app last heard, for the place chosen in it. Nothing when no place was, or it's from long ago.
pub fn weather() -> Option<Weather> {
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).unwrap_or_else(|| config::home().join(".cache"));
    ["brackhorn-weather", "hearth-weather"].iter().find_map(|d| weather_of(&serde_json::from_slice(&std::fs::read(cache.join(d).join("summary.json")).ok()?).ok()?, now()))
}

fn weather_of(v: &Value, now: u64) -> Option<Weather> {
    let (temp, day) = (v["temp"].as_str().filter(|t| !t.is_empty())?, v["day"] != false);
    if now.saturating_sub(v["updated"].as_u64()? / 1000) > 3 * 3600 { return None; }
    let text = v["text"].as_str().unwrap_or_default();
    Some(Weather { temp: temp.into(), said: format!("{text} {}", if day { "now" } else { "tonight" }).trim().into(), code: v["code"].as_i64().unwrap_or(-1), day })
}

/// The person's own folders, as the system names them (`user-dirs.dirs`), when they're there.
pub fn own_folder(key: &str, usual: &str) -> Option<PathBuf> {
    let file = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| config::home().join(".config")).join("user-dirs.dirs");
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let named = text.lines().find_map(|l| l.trim().strip_prefix(&format!("XDG_{key}_DIR="))).map(|v| v.trim_matches('"').replace("$HOME", &config::home().to_string_lossy()));
    Some(named.map(PathBuf::from).unwrap_or_else(|| config::home().join(usual))).filter(|p| p.is_dir())
}

/// What the person is called: their full name, or the name they sign in with.
pub fn person() -> String {
    let user = std::env::var("USER").unwrap_or_default();
    let full = std::fs::read_to_string("/etc/passwd").ok().and_then(|t| t.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|f| f.len() == 7 && f[0] == user).map(|f| f[4].split(',').next().unwrap_or_default().trim().to_string()));
    let name = full.filter(|n| !n.is_empty()).unwrap_or(user);
    let mut c = name.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

/// What another thread found: reading lists and walking folders never holds the desktop up.
pub enum News { Lately(Vec<Late>), Files(Vec<PathBuf>) }

pub fn look(games: Vec<String>, files: bool) -> Option<std::sync::mpsc::Receiver<News>> {
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("start-menu".into()).spawn(move || {
        let _ = send.send(News::Lately(lately(&games)));
        if files { let _ = send.send(News::Files(all_files(&config::home()))); }
    }).ok().map(|_| receive)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups() -> Vec<Group> {
        vec![Group { name: "Play".into(), tiles: vec![Tile::app("steam")] }, Group { name: "Every day".into(), tiles: ["web", "files", "music"].map(Tile::app).into() }]
    }
    fn said(g: &[Group]) -> String { g.iter().map(|g| format!("{}: {}", g.name, g.tiles.iter().map(|t| if t.is_folder() { format!("[{} {}]", t.folder, t.holds.join("+")) } else { t.app.clone() }).collect::<Vec<_>>().join(" "))).collect::<Vec<_>>().join("; ") }

    #[test]
    fn tiles_move_fold_and_go() {
        let after = |what: Vec<Change>| { let mut g = groups(); for w in what { change(&mut g, w); } said(&g) };
        let s = |s: &str| s.to_string();
        assert_eq!(after(vec![Change::On(s("notes")), Change::On(s("web"))]), "Play: steam; Every day: web files music notes");
        assert_eq!(after(vec![Change::Off(s("steam"))]), "Every day: web files music", "a group with nothing goes");
        assert_eq!(after(vec![Change::Fold(s("web"), None), Change::Fold(s("music"), Some(s("Folder")))]), "Play: steam; Every day: [Folder web+music] files");
        assert_eq!(after(vec![Change::Fold(s("web"), None), Change::Fold(s("web"), Some(s("Folder")))]), "Play: steam; Every day: [Folder web] files music", "into the folder it's in");
        assert_eq!(after(vec![Change::Fold(s("web"), None), Change::Fold(s("music"), Some(s("Folder"))), Change::Unfold(s("web"))]), "Play: steam; Every day: [Folder music] web files");
        assert_eq!(after(vec![Change::Fold(s("web"), None), Change::Unfold(s("web"))]), "Play: steam; Every day: web files music");
        assert_eq!(after(vec![Change::Fold(s("web"), None), Change::Fold(s("files"), None), Change::Apart(s("Folder"))]), "Play: steam; Every day: web [Folder 2 files] music");
        assert_eq!(after(vec![Change::Before(s("music"), s("web"))]), "Play: steam; Every day: music web files");
        assert_eq!(after(vec![Change::Before(s("web"), s("music"))]), "Play: steam; Every day: files music web");
        assert_eq!(after(vec![Change::Before(s("web"), s("steam"))]), "Play: web steam; Every day: files music");
        assert_eq!(after(vec![Change::Group(s("web"), Some(0))]), "Play: steam web; Every day: files music");
        assert_eq!(after(vec![Change::Group(s("web"), None), Change::Name(2, s(" Work "))]), "Play: steam; Every day: files music; Work: web");
        assert_eq!(after(vec![Change::Group(s("web"), Some(9)), Change::Fold(s("web"), Some(s("None"))), Change::Name(0, s(" ")), Change::Before(s("web"), s("gone"))]), said(&groups()), "what can't be changes nothing");
        assert_eq!(after(["steam", "web", "files", "music"].map(|a| Change::Off(s(a))).into()), "Every day: ", "one group always stays, so they don't all come back");
    }

    #[test]
    fn what_is_set_is_read_back() {
        let mut g = groups();
        change(&mut g, Change::Fold("web".into(), None));
        change(&mut g, Change::Wide("music".into(), true));
        let s = Start { look: Look::Eleven, size: Big::Whole, by_use: true, lately: false, groups: g };
        assert_eq!(toml::from_str::<Start>(&toml::to_string(&s).unwrap()).unwrap(), s);
        assert_eq!(toml::from_str::<Start>("").unwrap(), Start::default());
    }

    #[test]
    fn sums() {
        let all = [("12*(3+4)", "84"), ("1,250 + 750", "2000"), ("10/4", "2.5"), ("2^3^2", "512"), ("-3 + 5", "2"), ("0.1+0.2", "0.3"), ("20% x 50", "10"), ("7 × 6 =", "42"), ("-2^2", "-4")];
        for (typed, is) in all { assert_eq!(sum(typed).as_deref(), Some(is), "{typed}"); }
        for not in ["42", "firefox", "1/0", "3+", "(2+3", "2 2 +", "-5", "", "1.2.3+1", &"(".repeat(150), "x+1"] { assert_eq!(sum(not), None, "{not}"); }
    }

    #[test]
    fn opened_lately() {
        let xbel = r#"<xbel><bookmark href="file:///home/kit/Trip%20plan.pdf" added="2026-12-30T08:00:00Z" modified="2026-12-31T08:00:00.123456Z" visited="2026-12-30T08:00:00Z"><info/></bookmark>
            <bookmark href="https://x.y" added="2026-12-30T08:00:00Z"></bookmark><bookmark href="file:///home/kit/A&amp;B.txt" added="2026-12-29T08:00:00Z"></bookmark></xbel>"#;
        let files = from_shared(xbel);
        assert_eq!(files.iter().map(|f| f.0.to_str().unwrap()).collect::<Vec<_>>(), ["/home/kit/Trip plan.pdf", "/home/kit/A&B.txt"]);
        let t = files[0].1;
        let ours = json!({ "files": [["/home/kit/A&B.txt", t + 50], ["/gone", t + 90]], "off": { "/home/kit/Trip plan.pdf": t - 1 } });
        let all = put_together(files.clone(), &ours, &json!({ "road": t + 70, "web": t + 80 }), &["road".into()], |p| p != Path::new("/gone"));
        assert_eq!(all.iter().map(|l| match &l.what { LateOf::File(p) => p.to_str().unwrap(), LateOf::App(a) => a }).collect::<Vec<_>>(), ["road", "/home/kit/A&B.txt", "/home/kit/Trip plan.pdf"]);
        assert!(put_together(files.clone(), &json!({ "before": t }), &json!({}), &[], |_| true).is_empty(), "cleared");
        assert_eq!(put_together(files, &json!({ "off": { "/home/kit/Trip plan.pdf": t } }), &json!({}), &[], |_| true).len(), 1);
    }

    #[test]
    fn when_it_was() {
        let now = Local.with_ymd_and_hms(2027, 1, 1, 22, 15, 0).unwrap();
        let ago = |h: i64, game| when_said((now.timestamp() - h * 3600) as u64, game, now);
        assert!(ago(1, false).starts_with("Opened at "));
        assert_eq!(ago(24, false), "Yesterday");
        assert_eq!(ago(72, false), "Tuesday");
        assert_eq!(ago(24 * 20, false), "December 12");
        assert_eq!([ago(2, true), ago(1, true), ago(24, true), ago(72, true)], ["Played 2 hours ago", "Played 1 hour ago", "Played yesterday", "Played on Tuesday"]);
    }

    #[test]
    fn new_apps() {
        let app = |id: &str| App { id: id.into(), ..crate::ui::apps::discover()[0].clone() };
        let (seen, new) = added(&Value::Null, &json!({}), &[app("a"), app("b")], 1000);
        assert!(new.is_empty(), "the first time nothing is new");
        let (seen, new) = added(&json!({ "seen": seen }), &json!({}), &[app("a"), app("b"), app("c")], 2000);
        assert_eq!(new, ["c"]);
        assert!(added(&json!({ "seen": seen }), &json!({ "c": 2100 }), &[app("a"), app("c")], 2200).1.is_empty(), "opened, it isn't new");
        assert!(added(&json!({ "seen": seen }), &json!({}), &[app("c")], 2000 + 8 * 86400).1.is_empty(), "nor a week later");
    }

    #[test]
    fn files_and_settings_by_name() {
        let all: Vec<PathBuf> = ["/h/Trip plan.pdf", "/h/Documents/trip costs.xlsx", "/h/My trip.txt", "/h/other"].map(PathBuf::from).into();
        assert_eq!(find_files(&all, "trip", 9).iter().map(|p| p.to_str().unwrap()).collect::<Vec<_>>(), ["/h/Trip plan.pdf", "/h/Documents/trip costs.xlsx", "/h/My trip.txt"]);
        assert_eq!(find_files(&all, "plan trip", 9).len(), 1);
        assert!(find_files(&all, "t", 9).is_empty());
        assert_eq!(PAGES[find_pages("wifi")[0]].0, "network");
        // The same pages, in the same words, as Settings has.
        let nav = include_str!("../apps/settings/src/nav.rs");
        for (id, name, words) in PAGES { assert!(nav.lines().any(|l| l.contains(&format!("s(\"{id}\", \"{name}\"")) && l.contains(&format!("\"{words}\""))), "{id}"); }
    }

    #[test]
    fn the_weather_is_only_shown_while_its_true() {
        let v = json!({ "temp": "38°", "text": "Clear", "code": 0, "day": false, "updated": 5_000_000u64 });
        assert_eq!(weather_of(&v, 5_600).unwrap().said, "Clear tonight");
        assert!(weather_of(&v, 5_000 + 4 * 3600).is_none());
        assert!(weather_of(&json!({}), 5_000).is_none());
    }
}
