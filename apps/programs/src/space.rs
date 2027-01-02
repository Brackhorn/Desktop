//! The room each program has: ~/.local/share/brackhorn/windows/<id>/ is all it can change besides your files. What Brackhorn remembers about it
//! stands beside that room, in <id>.json, where the program itself can't reach: else it could allow itself everything.

use std::{fs, io::Write, os::fd::AsRawFd, path::{Path, PathBuf}};

use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Way { #[default] Ours, Proton }

impl Way {
    pub fn word(self) -> &'static str { match self { Way::Ours => "ours", Way::Proton => "proton" } }
    pub fn name(self) -> &'static str { match self { Way::Ours => "Brackhorn’s own", Way::Proton => "Proton" } }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Files { #[default] All, Documents, Ask, None }

impl Files { fn word(self) -> &'static str { match self { Files::All => "all", Files::Documents => "documents", Files::Ask => "ask", Files::None => "none" } } }

/// What was missing, and in which layer and program: with another of either it may go well.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Tried { pub layer: String, pub program: String, pub missing: String }

/// One thing in Start: an installer can bring several.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Entry { pub name: String, pub exe: String, pub args: Vec<String>, pub dir: String }

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    pub id: String,
    pub name: String,
    pub version: String,
    pub maker: String,
    /// The file it came from.
    pub from: String,
    /// Put in by an installer; else it's only opened.
    pub installed: bool,
    pub at: i64,
    pub way: Way,
    /// Somebody chose the way: it isn't changed by itself.
    pub picked: bool,
    pub used: u64,
    pub closed: u64,
    pub files: Files,
    pub internet: bool,
    pub devices: bool,
    pub opens: Vec<(String, bool)>,
    pub entries: Vec<Entry>,
    /// Its number with the helper that runs Proton.
    pub winapp: String,
    pub bits: u8,
    /// The way it was run last: what it keeps is there.
    pub ran: Option<Way>,
    /// What Brackhorn's own once stopped on (way.rs).
    pub tried: Option<Tried>,
    /// What a newer version wrote that this one doesn't know.
    rest: Map<String, Value>,
}

pub fn home() -> PathBuf { PathBuf::from(std::env::var_os("HOME").filter(|h| !h.is_empty()).unwrap_or_else(|| "/".into())) }
fn var_dir(name: &str, otherwise: &str) -> PathBuf { std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join(otherwise)) }
pub fn data() -> PathBuf { var_dir("XDG_DATA_HOME", ".local/share") }
pub fn config() -> PathBuf { var_dir("XDG_CONFIG_HOME", ".config") }
pub fn root() -> PathBuf { data().join("brackhorn/windows") }

/// A folder of yours by what it's for ("DOCUMENTS"), wherever it is.
pub fn yours(what: &str, otherwise: &str) -> PathBuf {
    let text = fs::read_to_string(config().join("user-dirs.dirs")).unwrap_or_default();
    let key = format!("XDG_{what}_DIR=");
    text.lines().find_map(|l| l.trim().strip_prefix(&key)).map(|v| PathBuf::from(v.trim().trim_matches('"').replace("$HOME", &home().to_string_lossy()))).filter(|p| p.is_absolute() && *p != home()).unwrap_or_else(|| home().join(otherwise))
}

pub fn good_id(id: &str) -> bool { !id.is_empty() && id.len() <= 60 && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') && !id.starts_with('-') }

/// "Sketcher" is sketcher, and a name with no letters of ours in it gets a number from them.
pub fn id_of(name: &str) -> String {
    let mut s = String::new();
    for c in name.to_lowercase().chars() { if c.is_ascii_alphanumeric() { s.push(c); } else if !s.ends_with('-') && !s.is_empty() { s.push('-'); } }
    let s: String = s.trim_end_matches('-').chars().take(40).collect();
    if s.is_empty() { format!("program-{:x}", name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ b as u32)) } else { s.trim_end_matches('-').into() }
}

impl Record {
    pub fn new(name: &str) -> Record { Record { id: id_of(name), name: name.into(), at: crate::now(), internet: true, ..Record::default() } }
    pub fn space(&self) -> PathBuf { root().join(&self.id) }
    pub fn log(&self) -> PathBuf { root().join(format!("{}.log", self.id)) }
    pub fn title(&self) -> String { if self.version.is_empty() { self.name.clone() } else { format!("{} {}", self.name, self.version) } }
    pub fn exe(&self) -> &str { self.entries.first().map_or("", |e| e.exe.as_str()) }
    /// C: of its room, in each of the ways it has been run.
    pub fn c(&self) -> Vec<PathBuf> {
        let mut v = vec![self.space().join("C")];
        v.extend(self.prefixes().into_iter().map(|p| p.join("drive_c")));
        v
    }
    /// What Proton made for it.
    pub fn prefixes(&self) -> Vec<PathBuf> { fs::read_dir(self.space().join("Proton")).into_iter().flatten().flatten().map(|e| e.path().join("prefix")).filter(|p| p.is_dir()).collect() }

    fn from(v: &Value) -> Option<Record> {
        let m = v.as_object()?;
        let w = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let id = w("id");
        if !good_id(&id) { return None }
        let known = ["id", "name", "version", "maker", "from", "installed", "at", "way", "picked", "used", "closed", "files", "internet", "devices", "opens", "entries", "winapp", "bits", "ran", "tried"];
        let list = |v: &Value| v.as_array().into_iter().flatten().filter_map(|a| a.as_str().map(String::from)).collect::<Vec<_>>();
        Some(Record {
            id, name: w("name"), version: w("version"), maker: w("maker"), from: w("from"), installed: v["installed"] == true, at: v["at"].as_i64().unwrap_or(0),
            way: if v["way"] == "proton" { Way::Proton } else { Way::Ours }, picked: v["picked"] == true, used: v["used"].as_u64().unwrap_or(0), closed: v["closed"].as_u64().unwrap_or(0),
            // (what can't be read allows less, not more)
            files: match v["files"].as_str() { Some("all") => Files::All, Some("documents") => Files::Documents, _ => Files::Ask }, internet: v["internet"] == true, devices: v["devices"] == true,
            opens: v["opens"].as_array().into_iter().flatten().filter_map(|o| Some((o["kind"].as_str()?.to_string(), o["on"] == true))).collect(),
            entries: v["entries"].as_array().into_iter().flatten().filter_map(|e| Some(Entry { name: e["name"].as_str()?.into(), exe: e["exe"].as_str()?.into(), args: list(&e["args"]), dir: e["dir"].as_str().unwrap_or("").into() })).collect(),
            winapp: w("winapp"), bits: v["bits"].as_u64().unwrap_or(0) as u8,
            ran: match v["ran"].as_str() { Some("ours") => Some(Way::Ours), Some("proton") => Some(Way::Proton), _ => None },
            tried: v["tried"].as_object().map(|_| { let t = |k: &str| v["tried"][k].as_str().unwrap_or("").to_string(); Tried { layer: t("layer"), program: t("program"), missing: t("missing") } }),
            rest: m.iter().filter(|(k, _)| !known.contains(&k.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect(),
        })
    }

    fn to(&self) -> Value {
        let mut m = self.rest.clone();
        let v = json!({
            "id": self.id, "name": self.name, "version": self.version, "maker": self.maker, "from": self.from, "installed": self.installed, "at": self.at, "way": self.way.word(), "picked": self.picked,
            "used": self.used, "closed": self.closed, "files": self.files.word(), "internet": self.internet, "devices": self.devices, "winapp": self.winapp, "bits": self.bits,
            "ran": self.ran.map(Way::word), "tried": self.tried.as_ref().map(|t| json!({ "layer": t.layer, "program": t.program, "missing": t.missing })),
            "opens": self.opens.iter().map(|(k, on)| json!({ "kind": k, "on": on })).collect::<Vec<_>>(),
            "entries": self.entries.iter().map(|e| json!({ "name": e.name, "exe": e.exe, "args": e.args, "dir": e.dir })).collect::<Vec<_>>(),
        });
        if let Value::Object(v) = v { m.extend(v); }
        Value::Object(m)
    }
}

fn file(root: &Path, id: &str) -> PathBuf { root.join(format!("{id}.json")) }

/// None: there is no such program. Err: there is, and what's remembered about it can't be read.
fn load_in(root: &Path, id: &str) -> Result<Option<Record>, String> {
    if !good_id(id) { return Ok(None) }
    let at = file(root, id);
    let mut there = false;
    for f in [at.clone(), at.with_extension("json.bak")] {
        match fs::read(&f) {
            Ok(b) => { there = true; if let Some(r) = serde_json::from_slice(&b).ok().and_then(|v| Record::from(&v)).filter(|r| r.id == id) { return Ok(Some(r)) } }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => there = true,
        }
    }
    if there { Err(format!("What’s remembered about {id} can’t be read. It’s left as it is.")) } else { Ok(None) }
}

fn save_in(root: &Path, r: &Record) -> Result<(), String> {
    let at = file(root, &r.id);
    let wrong = |e: std::io::Error| format!("Couldn’t keep that: {e}");
    // (one that can't be read is never written over)
    load_in(root, &r.id)?;
    fs::create_dir_all(root).map_err(wrong)?;
    let part = root.join(format!(".{}.{}.part", r.id, std::process::id()));
    let text = serde_json::to_string_pretty(&r.to()).map_err(|e| e.to_string())? + "\n";
    let mut f = fs::File::create(&part).map_err(wrong)?;
    let done = f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).and_then(|_| {
        // (only a good one becomes the spare one)
        if fs::read(&at).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).is_some_and(|v| Record::from(&v).is_some()) { fs::copy(&at, at.with_extension("json.bak"))?; }
        fs::rename(&part, &at)
    });
    if done.is_err() { let _ = fs::remove_file(&part); }
    done.map_err(wrong)
}

/// Held while something's being changed, or (shared) while a program runs.
pub struct Held(#[allow(dead_code)] fs::File);

fn hold(at: &Path, shared: bool, wait: bool) -> Option<Held> {
    let _ = at.parent().map(fs::create_dir_all);
    let f = fs::OpenOptions::new().create(true).truncate(false).write(true).open(at).ok()?;
    let how = if shared { libc::LOCK_SH } else { libc::LOCK_EX } | if wait { 0 } else { libc::LOCK_NB };
    // SAFETY: the file is open for as long as it's held.
    (unsafe { libc::flock(f.as_raw_fd(), how) } == 0).then_some(Held(f))
}

pub fn load(id: &str) -> Result<Option<Record>, String> { load_in(&root(), id) }
pub fn save(r: &Record) -> Result<(), String> { let _one = hold(&root().join(".lock"), false, true); save_in(&root(), r) }

/// Changes what's remembered as it is now, not as it was when a window opened.
pub fn change(id: &str, f: impl FnOnce(&mut Record)) -> Result<Record, String> {
    let _one = hold(&root().join(".lock"), false, true);
    let mut r = load_in(&root(), id)?.ok_or("This program isn’t here any more")?;
    f(&mut r);
    save_in(&root(), &r)?;
    Ok(r)
}

/// A program that runs; None when somebody is taking it off this moment.
pub fn running(id: &str) -> Option<Held> { hold(&root().join(format!(".{id}.runs")), true, false) }
/// The other way round: held only while none of it runs.
pub fn resting(id: &str) -> Option<Held> { hold(&root().join(format!(".{id}.runs")), false, false) }

fn list_in(root: &Path) -> Vec<Record> {
    let mut v: Vec<Record> = fs::read_dir(root).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_string_lossy().strip_suffix(".json").map(String::from)).filter_map(|id| load_in(root, &id).ok().flatten()).collect();
    v.sort_by_key(|r| r.name.to_lowercase());
    v
}
pub fn list() -> Vec<Record> { list_in(&root()) }

/// The program a file belongs to: the one that was opened from it, or that it was put in by.
pub fn of_file(path: &Path) -> Option<Record> { let p = path.to_string_lossy(); list().into_iter().find(|r| r.from == *p || r.entries.iter().any(|e| e.exe == *p)) }

/// Which program opens this kind of file, when somebody chose one.
pub fn opener(ext: &str) -> Option<Record> { if ext.is_empty() { return None } list().into_iter().find(|r| r.opens.iter().any(|(k, on)| *on && k.eq_ignore_ascii_case(ext))) }

/// How much room it takes.
pub fn size(r: &Record) -> u64 { r.space().symlink_metadata().map_or(0, |_| heavy(&r.space())) }
fn heavy(d: &Path) -> u64 {
    fs::read_dir(d).into_iter().flatten().flatten().map(|e| match e.metadata() { Ok(m) if m.is_dir() => heavy(&e.path()), Ok(m) if m.is_file() => m.len(), _ => 0 }).sum()
}

/// What nobody uses any more: rooms made to run something only once, when that ended badly.
pub fn tidy() {
    for e in fs::read_dir(root()).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let Some(id) = name.strip_suffix(".json").filter(|i| i.starts_with("once-") && good_id(i)) else { continue };
        if let Some(_still) = resting(id) { forget(id); }
    }
}

/// Takes a program's room and everything remembered about it. Your own files aren't in there.
pub fn forget(id: &str) {
    if !good_id(id) { return }
    let (d, gone) = (root().join(id), root().join(format!(".gone-{id}-{}", std::process::id())));
    // (moved first: what's half taken away never looks like a program)
    if d.symlink_metadata().is_ok_and(|m| m.is_dir()) && fs::rename(&d, &gone).is_ok() { free(&gone); let _ = fs::remove_dir_all(&gone); }
    for end in ["json", "json.bak", "log"] { let _ = fs::remove_file(root().join(format!("{id}.{end}"))); }
    let _ = fs::remove_file(root().join(format!(".{id}.runs")));
}

/// Folders a program made that nobody may write in can be taken away too.
fn free(d: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let _ = fs::set_permissions(d, fs::Permissions::from_mode(0o700));
    for e in fs::read_dir(d).into_iter().flatten().flatten() { if e.file_type().is_ok_and(|t| t.is_dir()) { free(&e.path()); } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_remembered_stays_and_a_damaged_one_is_never_written_over() {
        let d = std::env::temp_dir().join(format!("brackhorn-space-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let mut r = Record::new("Sketcher");
        (r.version, r.opens, r.files) = ("4.2".into(), vec![("skt".into(), true)], Files::Documents);
        (r.ran, r.tried) = (Some(Way::Proton), Some(Tried { layer: "a".into(), program: "1-2".into(), missing: "x (y)".into() }));
        r.entries.push(Entry { name: "Sketcher".into(), exe: "/x/Sketcher.exe".into(), args: vec!["/a b".into()], dir: "/x".into() });
        r.rest.insert("later".into(), json!([1]));
        save_in(&d, &r).unwrap();
        assert_eq!(load_in(&d, "sketcher").unwrap().as_ref(), Some(&r));
        r.used = 2;
        save_in(&d, &r).unwrap();
        // The one in use is damaged: the spare one is a step behind, and is taken.
        fs::write(d.join("sketcher.json"), "{\"id\": \"sk").unwrap();
        assert_eq!(load_in(&d, "sketcher").unwrap().unwrap().used, 0);
        save_in(&d, &r).unwrap();
        assert_eq!(load_in(&d, "sketcher").unwrap().unwrap().used, 2);
        // Both: nothing is written.
        for f in ["sketcher.json", "sketcher.json.bak"] { fs::write(d.join(f), "rubbish").unwrap(); }
        assert!(load_in(&d, "sketcher").is_err() && save_in(&d, &r).is_err());
        assert_eq!(fs::read_to_string(d.join("sketcher.json")).unwrap(), "rubbish");
        assert!(list_in(&d).is_empty());
        assert_eq!(load_in(&d, "../x").unwrap(), None);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_name_makes_a_folder() {
        for (n, id) in [("Sketcher", "sketcher"), ("Plant Designer 2026", "plant-designer-2026"), ("  C++ & Co. ", "c-co")] { assert_eq!(id_of(n), id); assert!(good_id(id)); }
        assert!(good_id(&id_of("絵")) && id_of("絵") != id_of("図") && !good_id("../x") && !good_id("") && !good_id("A"));
    }

    #[test]
    fn what_cant_be_read_allows_less() {
        let r = Record::from(&json!({ "id": "x" })).unwrap();
        assert_eq!((r.files, r.internet, r.devices, r.ran, r.tried), (Files::Ask, false, false, None, None));
    }
}
