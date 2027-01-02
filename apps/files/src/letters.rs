//! The Windows look of this PC's places: C: for the system, a letter for every other drive, This PC, Program Files. They're names only: nothing
//! on a drive moves, every one leads to the real folder, and a Linux path can be typed and copied everywhere too.
//!
//! The letters are the PC's own (`hearth/drive-letters.json`: its drive service gives them, D: to Y:, the same one every time). Folders of other
//! PCs get theirs from Z: down, kept in Files' own settings.

use std::{collections::BTreeMap, path::{Path, PathBuf}};

use brackhorn_ui::canvas::Symbol;
use serde_json::{Value, json};

use crate::{kind::Kind, model::{self, About, AppEntry, C, Entry, FILES, FILES86, PC, Page, SortBy, page}};

pub const LETTERS: &str = "DEFGHIJKLMNOPQRSTUVWXY";

#[derive(Debug, Clone, PartialEq)]
pub struct Drive { pub letter: Option<char>, pub key: String, pub name: String, pub path: PathBuf, pub symbol: Symbol, pub net: bool }

impl Drive {
    pub fn label(&self) -> String { self.letter.map_or_else(|| self.name.clone(), |l| format!("{} ({l}:)", self.name)) }
}

#[derive(Debug, Clone, PartialEq)]
struct Program { name: String, path: PathBuf, x86: bool, what: &'static str }

/// Everything a path needs to be said the Windows way.
#[derive(Debug, Default, Clone)]
pub struct Names { home: PathBuf, user: String, pub drives: Vec<Drive>, programs: Vec<Program>, taken: BTreeMap<char, String> }

fn config() -> PathBuf { std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| model::home().join(".config")) }

pub fn letters_file() -> PathBuf { config().join("hearth/drive-letters.json") }
fn network_file() -> PathBuf { config().join("brackhorn/files/network-letters.json") }

/// Each drive the PC's drive service knows: what it's kept under, its letter, name, place and kind.
fn known(text: &str) -> Vec<(String, char, String, PathBuf, String)> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    v["drives"].as_object().into_iter().flatten().filter_map(|(k, d)| {
        let s = |n: &str| d[n].as_str().unwrap_or("").to_string();
        let letter = s("letter").to_uppercase().chars().next().filter(|c| LETTERS.contains(*c))?;
        Some((k.clone(), letter, s("name"), s("path").into(), s("kind")))
    }).collect()
}

fn mounted(text: &str, path: &Path) -> bool {
    text.lines().filter_map(|l| l.split_whitespace().nth(1)).any(|m| Path::new(&m.replace("\\040", " ")) == path)
}

/// Folders of other PCs that are open now, as gvfs shows them, each with the name of the PC it's on when that's known.
fn shared(names: &[(String, String)]) -> Vec<(String, String, PathBuf)> {
    let Some(root) = std::env::var_os("XDG_RUNTIME_DIR").map(|r| PathBuf::from(r).join("gvfs")) else { return Vec::new() };
    let mut v: Vec<_> = std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| {
        let key = e.file_name().to_string_lossy().into_owned();
        (key.clone(), shared_name(&key, names), e.path())
    }).collect();
    v.sort();
    v
}

/// "smb-share:server=nas.local,share=Movies" is "Movies on Home server".
fn shared_name(key: &str, names: &[(String, String)]) -> String {
    let part = |n: &str| key.split_once(':').map_or("", |x| x.1).split(',').find_map(|p| p.strip_prefix(n)).unwrap_or("").to_string();
    let host = [part("server="), part("host=")].into_iter().find(|h| !h.is_empty()).unwrap_or_default();
    let on = names.iter().find(|(h, _)| h.eq_ignore_ascii_case(&host)).map_or(host.clone(), |(_, n)| n.clone());
    match (part("share="), on) {
        (s, on) if s.is_empty() => if on.is_empty() { "Network folder".into() } else { on },
        (s, on) if on.is_empty() => s,
        (s, on) => format!("{s} on {on}"),
    }
}

/// Z: and down, past the letters drives have. One that has a letter keeps it while no drive has the same.
fn give(keep: &mut BTreeMap<String, String>, keys: &[String], taken: &BTreeMap<char, String>) -> bool {
    let mut new = false;
    for k in keys {
        if keep.get(k).and_then(|l| l.chars().next()).is_some_and(|l| !taken.contains_key(&l)) { continue }
        let Some(l) = ('D'..='Z').rev().find(|l| !taken.contains_key(l) && !keep.values().any(|x| x.starts_with(*l))) else { continue };
        keep.insert(k.clone(), l.into());
        new = true;
    }
    new
}

fn network_letters() -> Option<BTreeMap<String, String>> {
    match std::fs::read_to_string(network_file()) {
        Ok(t) => serde_json::from_str(&t).ok(),
        Err(_) => Some(BTreeMap::new()),
    }
}

/// Written whole beside the old one, then given its name.
fn keep_network(all: &BTreeMap<String, String>) -> Result<(), String> {
    let file = network_file();
    let write = || {
        if let Some(d) = file.parent() { std::fs::create_dir_all(d)?; }
        let new = file.with_extension("new");
        std::fs::write(&new, json!(all).to_string())?;
        std::fs::rename(&new, &file)
    };
    write().map_err(|e: std::io::Error| e.to_string())
}

/// Another letter for a folder of another PC.
pub fn set_network(key: &str, letter: char) -> Result<(), String> {
    let mut all = network_letters().ok_or("the letters' file can't be read")?;
    all.insert(key.into(), letter.into());
    keep_network(&all)
}

fn picture(kind: &str) -> Symbol {
    match kind {
        "games" | "steam" => Symbol::Gamepad,
        "usb" | "sd" => Symbol::Stick,
        _ => Symbol::Drive,
    }
}

fn programs(apps: &[AppEntry]) -> Vec<Program> {
    let home = model::home();
    let data = home.join(".local/share");
    let dirs = |p: PathBuf| -> Vec<PathBuf> { std::fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir() && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))).collect() };
    let named = |p: &Path| {
        let id = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        apps.iter().find(|a| a.id.strip_suffix(".desktop").unwrap_or(&a.id) == id).map_or(id, |a| a.name.replace(['/', '\\'], "-"))
    };
    let mut out = Vec::new();
    for (at, what) in [(data.join("flatpak/app"), "App"), ("/var/lib/flatpak/app".into(), "App"), (data.join("hearth/store/apps"), "App from the Store"), ("/data/apps".into(), "App from the Store"), ("/opt".into(), "App")] {
        out.extend(dirs(at).into_iter().map(|p| Program { name: named(&p), path: p, x86: false, what }));
    }
    if let Some(steam) = [data.join("Steam"), home.join(".steam/steam")].into_iter().find(|p| p.is_dir()) {
        out.push(Program { name: "Steam".into(), path: steam, x86: true, what: "Steam and its games" });
    }
    for at in [home.join("Games/Windows apps"), home.join(".wine/drive_c/Program Files"), home.join(".wine/drive_c/Program Files (x86)")] {
        out.extend(dirs(at).into_iter().map(|p| Program { name: named(&p), path: p, x86: true, what: "Windows app" }));
    }
    // Two of the same name: the second one says where it comes from too.
    let mut seen = std::collections::HashSet::new();
    for p in &mut out {
        if !seen.insert((p.x86, p.name.to_lowercase())) {
            let id = p.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            p.name = (2..).map(|n| if n == 2 && id != p.name { format!("{} ({id})", p.name) } else { format!("{} ({n})", p.name) }).find(|n| seen.insert((p.x86, n.to_lowercase()))).unwrap_or_default();
        }
    }
    out.sort_by(|a, b| model::natural_cmp(&a.name, &b.name));
    out
}

/// Each part found the way Windows finds it: the exact name, or the one that differs only in capitals.
fn resolve(root: &Path, rest: &[&str]) -> PathBuf {
    let mut p = root.to_path_buf();
    for part in rest {
        if *part == ".." { p.pop(); continue }
        let exact = p.join(part);
        p = if exact.symlink_metadata().is_ok() { exact } else {
            std::fs::read_dir(&p).ok().and_then(|d| d.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == part.to_lowercase())).map_or(exact, |e| e.path())
        };
    }
    p
}

impl Names {
    /// Looks at what's here now. `names`: the other PCs found, by the address they answer at.
    pub fn now(mounts: &str, apps: &[AppEntry], names: &[(String, String)]) -> Names {
        let known = known(&std::fs::read_to_string(letters_file()).unwrap_or_default());
        let mut taken: BTreeMap<char, String> = known.iter().map(|k| (k.1, k.2.clone())).collect();
        let mut drives: Vec<Drive> = known.iter().filter(|k| mounted(mounts, &k.3))
            .map(|(key, letter, name, path, kind)| Drive { letter: Some(*letter), key: key.clone(), name: if name.is_empty() { path.file_name().unwrap_or_default().to_string_lossy().into_owned() } else { name.clone() }, path: path.clone(), symbol: picture(kind), net: false }).collect();
        for (name, path, _) in model::drives_in(mounts) {
            if !drives.iter().any(|d| d.path == path) { drives.push(Drive { letter: None, key: String::new(), name, path, symbol: Symbol::Stick, net: false }); }
        }
        drives.sort_by_key(|d| (d.letter.is_none(), d.letter));
        let net = shared(names);
        // (a file that can't be read is left alone, and those folders go without a letter)
        let mut keep = network_letters();
        if let Some(keep) = keep.as_mut()
            && give(keep, &net.iter().map(|n| n.0.clone()).collect::<Vec<_>>(), &taken)
            && let Err(e) = keep_network(keep) { eprintln!("The network folders' letters aren't kept: {e}"); }
        for (key, name, path) in net {
            let letter = keep.as_ref().and_then(|k| k.get(&key)?.chars().next());
            if let Some(l) = letter { taken.insert(l, name.clone()); }
            drives.push(Drive { letter, key, name, path, symbol: Symbol::Drive, net: true });
        }
        let home = model::home();
        let user = std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| home.file_name().unwrap_or_default().to_string_lossy().into_owned());
        Names { home, user, drives, programs: programs(apps), taken }
    }

    /// A drive the PC's drive service hasn't given a letter yet.
    pub fn one_without(&self) -> bool { self.drives.iter().any(|d| d.letter.is_none() && !d.net) }

    /// The drive this is on, and not C:.
    pub fn drive_of(&self, path: &Path) -> Option<&Drive> {
        self.drives.iter().filter(|d| path.starts_with(&d.path)).max_by_key(|d| d.path.components().count())
    }

    pub fn free_letters(&self, net: bool) -> Vec<char> {
        ('D'..=if net { 'Z' } else { 'Y' }).filter(|l| !self.taken.contains_key(l)).collect()
    }

    /// C:\Users\Chris\Documents, D:\Red Road, C:\Program Files\Firefox. A name with a \ in it can only be said the Linux way.
    pub fn show(&self, path: &Path) -> String {
        match page(path) {
            Some(Page::Pc) => return "This PC".into(),
            Some(Page::C) => return "C:\\".into(),
            Some(Page::Files) => return "C:\\Program Files".into(),
            Some(Page::Files86) => return "C:\\Program Files (x86)".into(),
            None => {}
        }
        let text = path.to_string_lossy();
        if text == "/" || !text.starts_with('/') || text.contains('\\') { return text.into_owned() }
        let under = |root: &Path, name: &str| path.strip_prefix(root).ok().map(|r| {
            let r = r.to_string_lossy().replace('/', "\\");
            if r.is_empty() { name.to_string() } else { format!("{}\\{r}", name.trim_end_matches('\\')) }
        });
        if let Some(d) = self.drive_of(path) {
            let Some(l) = d.letter else { return text.into_owned() };
            return under(&d.path, &format!("{l}:\\")).unwrap_or_default();
        }
        if let Some(p) = self.programs.iter().find(|p| path.starts_with(&p.path)) {
            return under(&p.path, &format!("C:\\Program Files{}\\{}", if p.x86 { " (x86)" } else { "" }, p.name)).unwrap_or_default();
        }
        let me = format!("C:\\Users\\{}", self.user);
        for (linux, name) in [(".config", "Roaming"), (".local/share", "Local"), (".cache", "Local\\Temp")] {
            if let Some(s) = under(&self.home.join(linux), &format!("{me}\\AppData\\{name}")) { return s }
        }
        if let Some(s) = under(&self.home, &me) { return s }
        for (linux, name) in [("/home", "Users"), ("/data/home", "Users"), ("/var/lib", "ProgramData"), ("/usr", "Windows"), ("/data/apps", "Program Files"), ("/data/games", "Games")] {
            if let Some(s) = under(Path::new(linux), &format!("C:\\{name}")) { return s }
        }
        format!("C:{}", text.replace('/', "\\"))
    }

    /// What was typed, when it's said the Windows way: the real folder, or why there's none.
    pub fn real(&self, typed: &str) -> Option<Result<PathBuf, String>> {
        let typed = typed.trim();
        if typed.eq_ignore_ascii_case("this pc") { return Some(Ok(PC.into())) }
        let me = format!("C:\\Users\\{}", self.user);
        let mut text = typed.to_string();
        // %APPDATA% and the like, at the beginning as people type them
        if let Some((name, rest)) = typed.strip_prefix('%').and_then(|t| t.split_once('%')) {
            let v = match name.to_uppercase().as_str() {
                "USERPROFILE" => me,
                "APPDATA" => format!("{me}\\AppData\\Roaming"),
                "LOCALAPPDATA" => format!("{me}\\AppData\\Local"),
                "TEMP" | "TMP" => format!("{me}\\AppData\\Local\\Temp"),
                "PROGRAMFILES" => "C:\\Program Files".into(),
                "PROGRAMFILES(X86)" => "C:\\Program Files (x86)".into(),
                "PROGRAMDATA" => "C:\\ProgramData".into(),
                "WINDIR" | "SYSTEMROOT" => "C:\\Windows".into(),
                _ => return None,
            };
            text = v + rest;
        }
        let mut c = text.chars();
        let letter = c.next().filter(char::is_ascii_alphabetic)?.to_ascii_uppercase();
        if c.next() != Some(':') || !matches!(c.next(), None | Some('\\' | '/')) { return None }
        let mut parts: Vec<&str> = Vec::new();
        for s in text[2..].split(['\\', '/']).filter(|s| !s.is_empty() && *s != ".") {
            if s == ".." { parts.pop(); } else { parts.push(s); }
        }
        if letter != 'C' {
            return Some(match self.drives.iter().find(|d| d.letter == Some(letter)) {
                Some(d) => Ok(resolve(&d.path, &parts)),
                None => Err(match self.taken.get(&letter).filter(|n| !n.is_empty()) {
                    Some(n) => format!("{letter}: is {n}, which isn't plugged in"),
                    None => format!("There's no drive {letter}: on this PC"),
                }),
            });
        }
        let low: Vec<String> = parts.iter().map(|p| p.to_lowercase()).collect();
        let low: Vec<&str> = low.iter().map(String::as_str).collect();
        Some(Ok(match low.as_slice() {
            [] => C.into(),
            ["program files"] => FILES.into(),
            ["program files (x86)"] => FILES86.into(),
            [files @ ("program files" | "program files (x86)"), name, ..] => {
                match self.programs.iter().find(|p| p.x86 == files.ends_with(')') && p.name.to_lowercase() == *name) {
                    Some(p) => resolve(&p.path, &parts[2..]),
                    None => return Some(Err(format!("There's no {} in {}", parts[1], parts[0]))),
                }
            }
            ["users", me, rest @ ..] if *me == self.user.to_lowercase() => match rest {
                // (where there's a real AppData, that's the one)
                ["appdata", ..] if self.home.join("AppData").is_dir() => resolve(&self.home, &parts[2..]),
                ["appdata", "roaming", ..] => resolve(&self.home.join(".config"), &parts[4..]),
                ["appdata", "local", "temp", ..] => resolve(&self.home.join(".cache"), &parts[5..]),
                ["appdata", "local", ..] => resolve(&self.home.join(".local/share"), &parts[4..]),
                _ => resolve(&self.home, &parts[2..]),
            },
            ["users", ..] => resolve(Path::new("/home"), &parts[1..]),
            ["programdata", ..] => resolve(Path::new("/var/lib"), &parts[1..]),
            ["windows", ..] => resolve(Path::new("/usr"), &parts[1..]),
            _ => resolve(Path::new("/"), &parts),
        }))
    }

    /// Where Up goes: out of a drive is This PC, out of Users, Windows and ProgramData is C:, out of an app is Program Files.
    pub fn up(&self, path: &Path) -> Option<PathBuf> {
        match page(path) {
            Some(Page::Pc) => return None,
            Some(Page::C) => return Some(PC.into()),
            Some(_) => return Some(C.into()),
            None => {}
        }
        if path == Path::new("/") || self.drives.iter().any(|d| d.path == path) { return Some(PC.into()) }
        if ["/home", "/usr", "/var/lib"].iter().any(|p| Path::new(p) == path) { return Some(C.into()) }
        if let Some(p) = self.programs.iter().find(|p| p.path == path) { return Some(if p.x86 { FILES86 } else { FILES }.into()) }
        path.parent().map(Into::into)
    }

    /// What a tab and the window are called.
    pub fn title(&self, path: &Path) -> String {
        match page(path) {
            Some(Page::Pc) => return "This PC".into(),
            Some(Page::C) => return "Brackhorn (C:)".into(),
            Some(Page::Files) => return "Program Files".into(),
            Some(Page::Files86) => return "Program Files (x86)".into(),
            None => {}
        }
        if path == model::home() { return "Home".into() }
        if let Some(d) = self.drives.iter().find(|d| d.path == path) { return d.label() }
        if let Some(p) = self.programs.iter().find(|p| p.path == path) { return p.name.clone() }
        match path.to_str() {
            Some("/") => "Linux folders".into(),
            Some("/home") => "Users".into(),
            Some("/usr") => "Windows".into(),
            Some("/var/lib") => "ProgramData".into(),
            _ => path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        }
    }

    /// The real place behind a page, where a program that only knows folders can start.
    pub fn place(&self, path: &Path) -> PathBuf {
        match page(path) { None => path.into(), Some(Page::C) => "/".into(), Some(_) => model::home() }
    }

    /// What's in a place, a page's own things too.
    pub fn list(&self, path: &Path, hidden: bool, sort: SortBy) -> std::io::Result<Vec<Entry>> {
        let row = |name: &str, path: PathBuf, what: &str, linux: &str| Entry { path, name: name.into(), kind: Kind::Folder, is_dir: true, size: 0, mtime: 0, hidden: false, about: Some(About { what: what.into(), linux: linux.into(), drive: None }) };
        Ok(match page(path) {
            None => return model::list(path, hidden, sort),
            Some(Page::C) => vec![
                row("Program Files", FILES.into(), "Your apps, a folder each", "The apps’ own places"),
                row("Program Files (x86)", FILES86.into(), "Windows apps and Steam", "Steam and Wine"),
                row("ProgramData", "/var/lib".into(), "What apps share", "/var/lib"),
                row("Users", "/home".into(), "You, with AppData", "/home"),
                row("Windows", "/usr".into(), "The system, look only", "/usr"),
            ],
            Some(p @ (Page::Files | Page::Files86)) => self.programs.iter().filter(|x| x.x86 == (p == Page::Files86)).map(|x| row(&x.name, x.path.clone(), x.what, &model::short(&x.path))).collect(),
            Some(Page::Pc) => {
                let mut v: Vec<Entry> = model::user_dirs().into_iter().map(|(n, p)| { let s = model::short(&p); row(&n, p, "Folder", &s) }).collect();
                v.sort_by(|a, b| model::natural_cmp(&a.name, &b.name));
                let drive = |name: String, path: PathBuf, symbol, room: Option<(u64, u64)>, linux: &str| { let mut e = row(&name, path, "Drive", linux); if let Some(a) = e.about.as_mut() { a.drive = Some((symbol, room)); } e };
                v.push(drive("Brackhorn (C:)".into(), C.into(), Symbol::Drive, model::room(&self.home), "/"));
                v.extend(self.drives.iter().map(|d| drive(d.label(), d.path.clone(), d.symbol, if d.net { far_room(&d.path) } else { model::room(&d.path) }, &model::short(&d.path))));
                v
            }
        })
    }

    /// The line at the bottom of a page.
    pub fn status(&self, page: Page, entries: &[Entry]) -> String {
        let n = entries.len();
        let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        match page {
            Page::Pc => count(entries.iter().filter(|e| e.about.as_ref().is_some_and(|a| a.drive.is_some())).count(), "drive"),
            Page::C => format!("{}   ·   These are names: nothing on your drive moves", count(n, "folder")),
            Page::Files | Page::Files86 => format!("{}   ·   Each opens where it really is", count(n, "app")),
        }
    }
}

/// The room on another PC's folder, when it answers soon enough: one that's asleep isn't waited for.
fn far_room(path: &Path) -> Option<(u64, u64)> {
    let (tx, rx) = std::sync::mpsc::channel();
    let path = path.to_path_buf();
    std::thread::spawn(move || { let _ = tx.send(model::room(&path)); });
    rx.recv_timeout(std::time::Duration::from_millis(300)).ok().flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui;

    fn names() -> Names {
        let drive = |l, name: &str, path: &str, net| Drive { letter: Some(l), key: name.into(), name: name.into(), path: path.into(), symbol: Symbol::Drive, net };
        Names {
            home: "/home/robin".into(), user: "robin".into(),
            drives: vec![drive('D', "Games", "/run/media/robin/D", false), drive('Z', "Movies on Home server", "/run/user/1000/gvfs/smb-share:server=nas.local,share=Movies", true)],
            programs: vec![Program { name: "Firefox".into(), path: "/var/lib/flatpak/app/org.mozilla.firefox".into(), x86: false, what: "App" }, Program { name: "Steam".into(), path: "/home/robin/.local/share/Steam".into(), x86: true, what: "" }],
            taken: [('D', "Games".to_string()), ('E', "Old stick".to_string()), ('Z', String::new())].into(),
        }
    }

    #[test]
    fn every_place_has_its_windows_name_and_the_name_leads_back() {
        let n = names();
        for (linux, windows) in [
            ("/home/robin/Documents/Trip", "C:\\Users\\robin\\Documents\\Trip"), ("/home", "C:\\Users"), ("/home/robin", "C:\\Users\\robin"), ("/home/robin/.config/x", "C:\\Users\\robin\\AppData\\Roaming\\x"),
            ("/home/robin/.local/share/x", "C:\\Users\\robin\\AppData\\Local\\x"), ("/home/robin/.cache", "C:\\Users\\robin\\AppData\\Local\\Temp"), ("/run/media/robin/D", "D:\\"), ("/run/media/robin/D/Red Road/saves", "D:\\Red Road\\saves"),
            ("/run/user/1000/gvfs/smb-share:server=nas.local,share=Movies/a", "Z:\\a"), ("/var/lib/flatpak/app/org.mozilla.firefox/current", "C:\\Program Files\\Firefox\\current"), ("/home/robin/.local/share/Steam/steamapps", "C:\\Program Files (x86)\\Steam\\steamapps"),
            ("/var/lib/x", "C:\\ProgramData\\x"), ("/usr/no-such", "C:\\Windows\\no-such"), ("/no-such/y", "C:\\no-such\\y"), (PC, "This PC"), (C, "C:\\"), (FILES, "C:\\Program Files"), (FILES86, "C:\\Program Files (x86)"),
        ] {
            assert_eq!(n.show(Path::new(linux)), windows);
            assert_eq!(n.real(windows), Some(Ok(linux.into())), "{windows}");
        }
        // (the top of Linux, and a name Windows couldn't say, stay as they are)
        assert_eq!(n.show(Path::new("/")), "/");
        assert_eq!(n.show(Path::new("/home/robin/a\\b")), "/home/robin/a\\b");
    }

    #[test]
    fn typed_any_way_people_type_it() {
        let n = names();
        for (typed, real) in [("c:", C), ("C:/Users/robin/x", "/home/robin/x"), ("d:", "/run/media/robin/D"), ("D:\\a\\..\\b\\", "/run/media/robin/D/b"), ("c:\\PROGRAM FILES\\firefox", "/var/lib/flatpak/app/org.mozilla.firefox"), ("%appdata%\\x", "/home/robin/.config/x"), ("this pc", PC)] {
            assert_eq!(n.real(typed), Some(Ok(real.into())), "{typed}");
        }
        for not in ["/home", "~", "", "C", "cd:", "c:x", "%nope%\\a", "Documents"] { assert_eq!(n.real(not), None, "{not}"); }
        assert_eq!(n.real("Q:\\"), Some(Err("There's no drive Q: on this PC".into())));
        assert_eq!(n.real("E:\\x"), Some(Err("E: is Old stick, which isn't plugged in".into())));
        assert!(n.real("C:\\Program Files\\Nothing").is_some_and(|r| r.is_err()));
    }

    #[test]
    fn up_ends_at_this_pc() {
        let n = names();
        for start in ["/run/media/robin/D/a/b", "/home/robin/Documents", "/usr/share", "/var/lib/flatpak/app/org.mozilla.firefox/current", "/home/robin/.local/share/Steam", "/etc/x"] {
            let (mut at, mut steps) = (PathBuf::from(start), 0);
            while let Some(up) = n.up(&at) { at = up; steps += 1; assert!(steps < 9, "{start}"); }
            assert_eq!(at, Path::new(PC));
        }
        assert_eq!(n.up(Path::new("/var/lib/flatpak/app/org.mozilla.firefox")), Some(FILES.into()));
        assert_eq!(n.up(Path::new("/home")), Some(C.into()));
    }

    #[test]
    fn letters_of_drives_here_and_of_other_pcs() {
        let k = known(r#"{"version":1,"drives":{"uuid:1":{"letter":"d","name":"Games","path":"/run/media/robin/D","kind":"games"},"uuid:2":{"letter":"C","path":"/x"},"uuid:3":{"name":"none"}}}"#);
        assert_eq!(k, [("uuid:1".to_string(), 'D', "Games".to_string(), PathBuf::from("/run/media/robin/D"), "games".to_string())]);
        assert!(mounted("/dev/sda1 /run/media/robin/My\\040stick ext4 rw 0 0", Path::new("/run/media/robin/My stick")));
        let (mut keep, mut taken) = (BTreeMap::new(), BTreeMap::new());
        let keys = ["a".to_string(), "b".to_string()];
        assert!(give(&mut keep, &keys, &taken));
        assert_eq!((keep["a"].as_str(), keep["b"].as_str()), ("Z", "Y"));
        assert!(!give(&mut keep, &keys, &taken));
        // a drive got Y: since: the folder moves, the drive doesn't
        taken.insert('Y', "Stick".into());
        assert!(give(&mut keep, &keys, &taken));
        assert_eq!((keep["a"].as_str(), keep["b"].as_str()), ("Z", "X"));
        let found = [("nas.local".to_string(), "Home server".to_string())];
        assert_eq!(shared_name("smb-share:server=nas.local,share=Movies", &found), "Movies on Home server");
        assert_eq!(shared_name("sftp:host=pc", &found), "pc");
        assert_eq!(names().free_letters(false).first(), Some(&'F'));
    }

    #[test]
    fn pages_have_their_rows_and_say_so_below() {
        let n = names();
        let c = n.list(Path::new(C), false, SortBy::Name).unwrap();
        assert_eq!(c.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["Program Files", "Program Files (x86)", "ProgramData", "Users", "Windows"]);
        assert_eq!(n.status(Page::C, &c), "5 folders   ·   These are names: nothing on your drive moves");
        let pc = n.list(Path::new(PC), false, SortBy::Name).unwrap();
        assert_eq!(n.status(Page::Pc, &pc), "3 drives");
        assert_eq!(n.list(Path::new(FILES), false, SortBy::Name).unwrap()[0].name, "Firefox");
    }

    #[test]
    fn a_menu_with_lines_and_one_in_columns_are_hit_where_they_are_drawn() {
        let item = |t: &str| ui::MenuItem::new(t, crate::MenuCmd::More);
        let m = vec![item("Open"), item("Cut").after_line(), item("Copy")];
        let c = ui::cells(&m, (10.0, 20.0, 250.0, 0.0));
        assert_eq!(ui::at(&c, 50.0, c[1].1 + 1.0), Some(1));
        assert_eq!(ui::at(&c, 50.0, c[1].1 - 1.0), None);
        assert_eq!(ui::rows_of(&m).1, 3.0 * 36.0 + ui::LINE + 12.0);
        let many: Vec<ui::MenuItem> = ('D'..='Y').map(|l| item(&format!("{l}:"))).collect();
        let c = ui::cells(&many, (0.0, 0.0, 248.0, 0.0));
        assert_eq!(ui::at(&c, 70.0, 50.0), Some(5));
        assert!(c.iter().all(|c| c.0 + c.2 <= 248.0));
    }
}
