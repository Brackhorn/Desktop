//! Starting a program in its box, in the way that suits it, writing down what it said, and knowing whether it ended by itself.

use std::{fs, io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, atomic::{AtomicBool, Ordering}}, time::{Duration, Instant}};

use crate::{boxed::{self, Here, Want}, file::Kind, parts, sound, space::{self, Files, Record, Way}, tool, way};

/// Our own layer, and the helper that runs Proton.
pub const OURS: &str = "brackhorn-exe";
const PROTON: &str = "hearth-winapps";
const PROTON_FILES: &str = "hearth-proton-run";

pub fn ways() -> Vec<Way> { [(OURS, Way::Ours), (PROTON, Way::Proton)].into_iter().filter(|(t, _)| tool(t).is_some()).map(|w| w.1).collect() }

/// How a file could run here.
#[derive(Debug, Clone, PartialEq)]
pub struct Can { pub way: Option<Way>, pub missing: Vec<String> }

/// Really looked at, by asking our layer about the file. With another way at hand, ours goes first also when it may not be enough.
pub fn look(path: &Path, kind: Kind) -> Can {
    let ways = ways();
    let mut missing = Vec::new();
    if ways.contains(&Way::Ours) && matches!(kind, Kind::Program | Kind::Installer) {
        match ask(path) { Some((0, _)) => return Can { way: Some(Way::Ours), missing }, Some((3, said)) if ways.contains(&Way::Proton) && way::worth(&said) => return Can { way: Some(Way::Ours), missing: said }, Some((3, said)) => missing = said, _ => {} }
    }
    Can { way: ways.contains(&Way::Proton).then_some(Way::Proton), missing }
}

/// What it asks for that our layer doesn't have: the way it ended, and each line of it.
pub fn ask(path: &Path) -> Option<(i32, Vec<String>)> {
    let mut c = Command::new(tool(OURS)?).arg("--can").arg(path).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    let mut out = c.stdout.take()?;
    let said = std::thread::spawn(move || { let mut b = Vec::new(); let _ = out.by_ref().take(1 << 20).read_to_end(&mut b); let _ = std::io::copy(&mut out, &mut std::io::sink()); String::from_utf8_lossy(&b).lines().map(String::from).collect::<Vec<_>>() });
    let code = ended_within(&mut c, Duration::from_secs(30))?;
    Some((code, said.join().ok()?))
}

fn ended_within(c: &mut std::process::Child, most: Duration) -> Option<i32> {
    let began = Instant::now();
    loop {
        match c.try_wait() { Ok(Some(s)) => return Some(s.code().unwrap_or(-1)), Ok(None) if began.elapsed() < most => std::thread::sleep(Duration::from_millis(40)), _ => { let _ = c.kill(); let _ = c.wait(); return None } }
    }
}

pub enum What { Install(PathBuf), Open { entry: usize, files: Vec<PathBuf> } }

pub struct Ended {
    pub code: i32,
    pub crashed: bool,
    pub said: String,
    /// What it started itself may go on: this ends when that does.
    rest: Option<std::thread::JoinHandle<()>>,
    _held: space::Held,
    log: PathBuf,
}

impl Ended {
    /// Everything that was said, once all of it has ended.
    pub fn wait_for_the_rest(mut self) -> String { if let Some(r) = self.rest.take() { let _ = r.join(); } fs::read(&self.log).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default() }
    /// What a stopped program leaves running usually ends by itself in a moment.
    pub fn let_go(self) { for _ in 0..100 { if self.rest.as_ref().is_none_or(|r| r.is_finished()) { break } std::thread::sleep(Duration::from_millis(50)); } }
}

/// A path of this PC the way Windows says it.
fn windows(p: &Path, way: Way) -> String {
    let home = space::home();
    let user = std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| home.file_name().unwrap_or_default().to_string_lossy().into_owned());
    match p.strip_prefix(&home) { Ok(r) if way == Way::Ours => format!("C:\\Users\\{user}\\{}", r.to_string_lossy().replace('/', "\\")), _ => format!("Z:{}", p.to_string_lossy().replace('/', "\\")) }
}

/// What Proton's helper wrote down about the app it made in this room: its number, where it is, and what it starts.
pub fn proton_app(r: &Record) -> Option<(String, PathBuf, String)> {
    fs::read_dir(r.space().join("Proton")).ok()?.flatten().filter_map(|e| {
        let v: serde_json::Value = serde_json::from_slice(&fs::read(e.path().join("hearth-app.json")).ok()?).ok()?;
        let id = v["id"].as_str().filter(|i| space::good_id(i))?.to_string();
        Some((id, e.path(), v["exe"].as_str().unwrap_or("").to_string()))
    }).max_by_key(|a| (a.0 == r.winapp, !a.2.is_empty()))
}

/// Where the helper says something is, from inside the box, and where that is from outside.
pub fn outside(r: &Record, inside: &str) -> PathBuf {
    match Path::new(inside).strip_prefix(space::home().join("Games/Windows apps")) { Ok(rest) => r.space().join("Proton").join(rest), Err(_) => inside.into() }
}

struct Start { runner: PathBuf, words: Vec<String>, dir: PathBuf, given: Vec<PathBuf>, set: Vec<(String, String)> }

fn start_words(r: &Record, what: &What) -> Result<Start, String> {
    let t = |n: &str| tool(n).ok_or_else(|| "What runs Windows programs isn’t on this PC.".to_string());
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let mut set = Vec::new();
    Ok(match (what, r.way) {
        (What::Install(f), Way::Ours) => Start { runner: t(OURS)?, words: vec![text(f)], dir: f.parent().unwrap_or(Path::new("/")).into(), given: vec![f.clone()], set },
        (What::Install(f), Way::Proton) => Start { runner: t(PROTON)?, words: vec!["open".into(), text(f)], dir: f.parent().unwrap_or(Path::new("/")).into(), given: vec![f.clone()], set },
        (What::Open { entry, files }, way) => {
            let e = r.entries.get(*entry).or(r.entries.first()).ok_or("There’s nothing in it to open.")?;
            let exe = PathBuf::from(&e.exe);
            if !exe.is_file() { return Err(format!("{} isn’t there any more.", exe.file_name().unwrap_or_default().to_string_lossy())) }
            let dir = if e.dir.is_empty() { exe.parent().unwrap_or(Path::new("/")).into() } else { PathBuf::from(&e.dir) };
            let said: Vec<String> = e.args.iter().cloned().chain(files.iter().map(|f| windows(f, way))).collect();
            let given = [vec![exe.clone()], files.clone()].concat();
            match way {
                Way::Ours => Start { runner: t(OURS)?, words: [vec![e.exe.clone()], said].concat(), dir, given, set },
                Way::Proton => match proton_app(r).filter(|a| !a.2.is_empty()) {
                    Some((id, _, own)) if files.is_empty() && outside(r, &own) == exe => Start { runner: t(PROTON)?, words: vec!["run".into(), id], dir, given, set },
                    Some((_, at, _)) => {
                        // (the helper itself takes no file along: the one under it does, in the same room)
                        let home = space::home().join("Games/Windows apps").join(at.file_name().unwrap_or_default());
                        set.push(("WINEPREFIX".into(), text(&home.join("prefix"))));
                        let inside = exe.strip_prefix(&at).map(|x| home.join(x)).unwrap_or(exe.clone());
                        Start { runner: t(PROTON_FILES)?, words: [vec![text(&inside)], said].concat(), dir, given, set }
                    }
                    None => Start { runner: t(PROTON)?, words: vec!["open".into(), e.exe.clone()], dir, given, set },
                },
            }
        }
    })
}

/// Runs it and waits until it has ended. `files`: what it may use of yours this time.
pub fn start(id: &str, what: What, files: Files) -> Result<Ended, String> {
    let r = space::load(id)?.ok_or("This program isn’t here any more.")?;
    if matches!(what, What::Open { .. }) && r.ran != Some(r.way) {
        // (while another one of it is open nothing is moved: then it's the next time's turn)
        let along = match r.ran { None => true, Some(was) => match space::resting(id) { Some(_one) => { way::carry(&r, was).map_err(|e| format!("What it keeps couldn’t be taken along: {e}"))?; true } None => false } };
        if along { let _ = space::change(id, |x| x.ran = Some(r.way)); }
    }
    let held = space::running(id).ok_or("It’s being taken off this moment.")?;
    let bwrap = tool("bwrap").ok_or("bubblewrap isn’t on this PC. Without it a Windows program could change anything, so none is started.")?;
    boxed::make_ready(&r).map_err(|e| format!("There’s no room for it: {e}"))?;
    let s = start_words(&r, &what)?;
    let here = Here::now();
    let line = boxed::run_dir().join(format!("brackhorn-programs/{}", std::process::id()));
    let installing = matches!(what, What::Install(_));
    let sound = sound::server().and_then(|server| { let at = line.with_extension("sound"); sound::open(&at, server, may_record(&r)).ok().map(|_| at) });
    let mut bus = if installing { None } else { open_bus(&line.with_extension("bus")) };
    let want = Want { record: &r, files, given: s.given, installing, runner: s.runner.clone(), dir: s.dir, sound: sound.clone(), bus: bus.as_ref().map(|b| b.1.clone()) };
    let (words, put) = boxed::words(&want, &here);

    let mut log = fs::File::create(r.log()).map_err(|e| format!("Couldn’t write down what it says: {e}"))?;
    let _ = writeln!(log, "{} · {} · {} · {}", r.title(), r.way.word(), chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), s.words.join(" "));
    // What it wrote in our registry, for Proton's: in the same box, before it starts.
    let import = way::to_import(&r);
    if r.way == Way::Proton && import.is_file() && let (Some(t), Some((_, at, _))) = (tool(PROTON_FILES), proton_app(&r)) {
        let home = space::home().join("Games/Windows apps").join(at.file_name().unwrap_or_default()).join("prefix");
        let c = Command::new(&bwrap).args(&words).arg(t).args(["reg", "import"]).arg(format!("Z:{}", import.to_string_lossy().replace('/', "\\"))).env("WINEPREFIX", home).stdin(Stdio::null()).stdout(log.try_clone().map_err(|e| e.to_string())?).stderr(log.try_clone().map_err(|e| e.to_string())?).spawn();
        // (when it doesn't work, it's tried again the next time)
        if c.ok().and_then(|mut c| ended_within(&mut c, Duration::from_secs(240))) == Some(0) { let _ = fs::remove_file(&import); }
    }

    let (mut rx, tx) = std::io::pipe().map_err(|e| e.to_string())?;
    let mut c = Command::new(bwrap);
    c.args(words).arg(&s.runner).args(&s.words).envs(s.set).env("BRACKHORN_APP_ID", entry_id(&r.id, if let What::Open { entry, .. } = &what { *entry } else { 0 })).env("BRACKHORN_EXE_LOG", "1").stdin(Stdio::null());
    let more = r.space().join("parts");
    if more.is_dir() { c.env("BRACKHORN_DLLS", more); }
    c.stdout(tx.try_clone().map_err(|e| e.to_string())?).stderr(tx);
    let child = c.spawn();
    drop(c);
    let mut child = match child { Ok(c) => c, Err(e) => { end_bus(&mut bus); return Err(format!("It didn’t start: {e}")) } };
    let at = r.log();
    let rest = std::thread::spawn(move || {
        let (mut b, mut room) = ([0u8; 16384], 4usize << 20);
        while let Ok(n) = rx.read(&mut b) { if n == 0 { break } let n = n.min(room); let _ = log.write_all(&b[..n]); room -= n; }
    });
    let code = child.wait().ok().and_then(|s| { use std::os::unix::process::ExitStatusExt; s.code().or(s.signal().map(|g| 128 + g)) }).unwrap_or(-1);
    // (its last words are written down in a moment; what it left running can go on for hours)
    for _ in 0..20 { if rest.is_finished() { break } std::thread::sleep(Duration::from_millis(50)); }
    let said = fs::read(&at).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let alone = rest.is_finished();
    if alone { end_bus(&mut bus); let _ = fs::remove_file(line.with_extension("sound")); }
    drop(held);
    // Nothing of it runs any more: what it made in your home folder comes out.
    if alone && let Some(_one) = space::resting(id) { boxed::bring_out(&r.space().join("home"), &here.home, &put); }
    let held = space::running(id).ok_or("It was taken off.")?;
    let crashed = ended_badly(r.way, code, &said);
    let _ = space::change(id, |r| { if !installing { r.used += 1; if crashed { r.closed += 1; } } if installing && r.ran.is_none() { r.ran = Some(r.way); } if let Some(a) = proton_app(r) { r.winapp = a.0; } });
    Ok(Ended { code, crashed, said, rest: Some(rest), _held: held, log: r.log() })
}

/// Whether it ended by itself, from how it ended and what was said on the way.
pub fn ended_badly(way: Way, code: i32, said: &str) -> bool {
    // (ended from outside: Task Manager, signing out)
    if matches!(code, 0 | 129 | 130 | 137 | 143) { return false }
    match way {
        Way::Ours => said.contains(" stopped working: ") || said.contains("doesn't have yet") || code >= 126,
        Way::Proton => said.lines().rev().find_map(|l| serde_json::from_str::<serde_json::Value>(l).ok()).is_some_and(|v| v["crashed"] == true) || said.lines().any(|l| l.starts_with("error: ")) || code >= 126,
    }
}

/// What it was missing, when that can be told from what was said.
#[derive(Debug, Clone, PartialEq)]
pub enum Need { Part(&'static parts::Part), Ours(String), Unknown }

pub fn need(said: &str) -> Need {
    for l in said.lines() {
        let low = l.to_lowercase();
        if !["doesn't have yet", "not found", "isn't here", "couldn't", "cannot", "missing", "needed by", ".dll: "].iter().any(|w| low.contains(w)) { continue }
        if let Some(p) = parts::of(&low) { return Need::Part(p) }
    }
    said.lines().find_map(|l| l.split_once("doesn't have yet: ")).map_or(Need::Unknown, |(_, w)| Need::Ours(w.trim().chars().take(80).collect()))
}

/// The name of one of its things in Start; its windows go by it too.
pub fn entry_id(id: &str, n: usize) -> String { if n == 0 { format!("brackhorn-windows-{id}") } else { format!("brackhorn-windows-{id}-{}", n + 1) } }

/// Asked each time it wants to record. When it isn't allowed, you're told once, and can allow it there.
fn may_record(r: &Record) -> sound::Asks {
    let (id, name, told) = (r.id.clone(), r.name.clone(), Arc::new(AtomicBool::new(false)));
    Arc::new(move || {
        if space::load(&id).ok().flatten().is_some_and(|r| r.devices) { return true }
        if !told.swap(true, Ordering::SeqCst) {
            let (id, name) = (id.clone(), name.clone());
            std::thread::spawn(move || if tell(&entry_id(&id, 0), &format!("{name} wants to use the microphone"), "It can’t until you allow it. Settings turns it off again.", Some("Allow")) { let _ = space::change(&id, |r| r.devices = true); });
        }
        false
    })
}

/// A notice with one button; true when that was pressed.
pub fn tell(icon: &str, title: &str, text: &str, button: Option<&str>) -> bool {
    let Some(t) = tool("notify-send") else { return false };
    let mut c = Command::new(t);
    c.args(["-a", "Windows programs", "-i", icon, "-t", "12000"]);
    if let Some(b) = button { c.arg("-A").arg(format!("go={b}")); }
    let Ok(mut c) = c.arg("--").arg(title).arg(text).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return false };
    let out = c.stdout.take();
    // (it stays under the bell for a while, and the button works there too)
    if ended_within(&mut c, Duration::from_secs(600)).is_none() { return false }
    let mut said = String::new();
    out.is_some_and(|mut o| o.read_to_string(&mut said).is_ok()) && said.trim() == "go"
}

/// A line to what every box may ask the desktop: its file window, and notices. Nothing else on the bus can be seen.
fn open_bus(at: &Path) -> Option<(std::process::Child, PathBuf)> {
    let (proxy, bus) = (tool("xdg-dbus-proxy")?, std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().filter(|b| !b.is_empty())?);
    fs::create_dir_all(at.parent()?).ok()?;
    let _ = fs::remove_file(at);
    let mut c = Command::new(proxy).arg(bus).arg(at).args(["--filter", "--talk=org.freedesktop.portal.Desktop", "--talk=org.freedesktop.Notifications"]).stdin(Stdio::null()).spawn().ok()?;
    for _ in 0..60 { if at.exists() { return Some((c, at.into())) } std::thread::sleep(Duration::from_millis(25)); }
    let _ = c.kill();
    let _ = c.wait();
    None
}

fn end_bus(b: &mut Option<(std::process::Child, PathBuf)>) { if let Some((mut c, at)) = b.take() { let _ = c.kill(); let _ = c.wait(); let _ = fs::remove_file(at); } }

/// What's wrong with a program that's here, looked for and said plainly.
pub fn problems(r: &Record) -> Vec<String> {
    let mut v = Vec::new();
    let exe = Path::new(r.exe());
    if !exe.is_file() { v.push("Its program isn’t where it was. Installing it again brings it back.".into()); return v }
    if !ways().contains(&r.way) { v.push(format!("{} isn’t on this PC any more. Pick another way below.", if r.way == Way::Ours { "Brackhorn’s own way to run it" } else { "Proton" })); }
    if let Some(g) = crate::file::guard(exe, &tops()) { v.push(format!("It has a guard against cheating ({g}) that only accepts Windows itself.")); }
    if r.way == Way::Ours && let Some((3, said)) = ask(exe) {
        v.push(match parts::of(&said.join("\n").to_lowercase()) { Some(p) => format!("It needs {}. Opening it offers to get that.", p.name), None => format!("It asks for {} {} Brackhorn can’t do yet. {}", said.len(), if said.len() == 1 { "thing" } else { "things" }, if !ways().contains(&Way::Proton) { "An update may bring them." } else if r.picked { "Proton may run it better." } else { "When it needs one, it goes on with Proton by itself." }) });
    }
    if r.closed > 0 {
        let said = fs::read_to_string(r.log()).unwrap_or_default();
        match need(&said) { Need::Part(p) if v.is_empty() => v.push(format!("The last time it asked for {}.", p.name)), Need::Ours(w) if v.is_empty() => v.push(format!("The last time it asked for something that isn’t here yet: {w}.")), _ => {} }
    }
    v
}

/// Folders with everything of yours in them: what stands beside a program there doesn't belong to it.
pub fn tops() -> Vec<PathBuf> { [space::home(), space::yours("DOWNLOAD", "Downloads"), space::yours("DOCUMENTS", "Documents"), space::yours("DESKTOP", "Desktop")].into() }

/// What goes along when the log is sent: how it ended and its last lines, without who you are.
pub fn for_sending(r: &Record) -> String {
    let said = fs::read_to_string(r.log()).unwrap_or_default();
    let all: Vec<&str> = said.lines().collect();
    let mut t = format!("Windows program: {} ({}, {}-bit), {}", r.title(), r.maker, r.bits, r.way.word());
    for l in &all[all.len().saturating_sub(12)..] { t.push_str(" | "); t.push_str(&l.chars().take(160).collect::<String>()); }
    without_you(&t, &space::home().to_string_lossy(), &std::env::var("USER").unwrap_or_default()).chars().take(900).collect()
}

fn without_you(t: &str, home: &str, user: &str) -> String {
    let mut t = t.to_string();
    if home.len() > 1 { t = t.replace(home, "~").replace(&home.replace('/', "\\"), "~"); }
    if user.len() > 1 {
        for (a, b) in [("\\Users\\", "\\"), ("/home/", "/")] { t = t.replace(&format!("{a}{user}{b}"), &format!("{a}you{b}")); }
    }
    // (an address of somebody's)
    t.split(' ').map(|w| if w.contains('@') && w.split('@').nth(1).is_some_and(|d| d.contains('.')) { "(address)" } else { w }).collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_it_said_tells_what_was_wrong() {
        let n = need("Sketcher.exe asked for something our runner doesn't have yet: msvcp140.dll ?cout@std");
        assert!(matches!(n, Need::Part(p) if p.name.contains("C++")), "{n:?}");
        assert_eq!(need("x.exe asked for something our runner doesn't have yet: kernel32 CreateFooW"), Need::Ours("kernel32 CreateFooW".into()));
        assert_eq!(need("all well with msvcp140.dll"), Need::Unknown);
        for (way, code, said, bad) in [(Way::Ours, 0, "", false), (Way::Ours, 1, "", false), (Way::Ours, 5, "x stopped working: it used memory", true), (Way::Ours, 139, "", true), (Way::Ours, 137, "", false), (Way::Proton, 1, "{\"crashed\": true}", true), (Way::Proton, 1, "{\"crashed\": false}", false), (Way::Proton, 1, "error: no Proton", true)] { assert_eq!(ended_badly(way, code, said), bad, "{code} {said}"); }
    }

    #[test]
    fn who_you_are_isnt_sent() {
        let t = without_you("C:\\Users\\robin\\x /home/robin/a.skt \\home\\robin\\b robin@example.com Robin Hood", "/home/robin", "robin");
        assert_eq!(t, "C:\\Users\\you\\x ~/a.skt ~\\b (address) Robin Hood");
    }
}
