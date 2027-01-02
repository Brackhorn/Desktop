//! After an installer: what it put in the Start menu and on the desktop is found and put where Brackhorn has those, with the program's own picture;
//! what it says it opens can be chosen; and taking it off takes all of that away again, and nothing you made.

use std::{fs, io, path::{Path, PathBuf}};

use image::RgbaImage;

use crate::{file, lnk, registry, run, space::{self, Entry, Record}, tool, way};

/// One of the places a program's C: can be: our layer's, or one Proton made.
enum Room { Ours, Proton(PathBuf) }

/// (the one it's run in now goes first)
fn rooms(r: &Record) -> Vec<Room> {
    let mut v: Vec<Room> = [Room::Ours].into_iter().chain(r.prefixes().into_iter().map(Room::Proton)).collect();
    if r.way == space::Way::Proton { v.rotate_left(1); }
    v
}

fn me() -> String { std::env::var("USER").ok().filter(|u| !u.is_empty()).unwrap_or_else(|| space::home().file_name().unwrap_or_default().to_string_lossy().into_owned()) }

impl Room {
    fn c(&self, r: &Record) -> PathBuf { match self { Room::Ours => r.space().join("C"), Room::Proton(p) => p.join("drive_c") } }

    /// Where "C:\…" of the program really is.
    fn real(&self, r: &Record, said: &str) -> Option<PathBuf> {
        let mut said = said.trim().trim_matches('"').to_string();
        for (name, is) in [("%programfiles%", "C:\\Program Files"), ("%programw6432%", "C:\\Program Files"), ("%programfiles(x86)%", "C:\\Program Files (x86)"), ("%programdata%", "C:\\ProgramData"), ("%allusersprofile%", "C:\\ProgramData"), ("%systemroot%", "C:\\Windows"), ("%windir%", "C:\\Windows"), ("%systemdrive%", "C:")] {
            if said.get(..name.len()).is_some_and(|s| s.eq_ignore_ascii_case(name)) { said = format!("{is}{}", &said[name.len()..]); }
        }
        let b = said.as_bytes();
        if b.len() < 3 || b[1] != b':' || !matches!(b[2], b'\\' | b'/') { return None }
        let rest = &said[3..];
        match b[0].to_ascii_uppercase() {
            b'Z' => registry::real(Path::new("/"), rest),
            b'C' => {
                let parts: Vec<String> = rest.split(['\\', '/']).filter(|p| !p.is_empty()).map(str::to_lowercase).collect();
                let after = |n: usize| rest.split(['\\', '/']).filter(|p| !p.is_empty()).skip(n).collect::<Vec<_>>().join("\\");
                match (self, parts.iter().map(String::as_str).collect::<Vec<_>>().as_slice()) {
                    (Room::Ours, ["users", u, "appdata", ..]) if *u == me().to_lowercase() => registry::real(&r.space().join("AppData"), &after(3)),
                    (Room::Ours, ["users", u, "desktop", ..]) if *u == me().to_lowercase() => registry::real(&r.space().join("Desktop"), &after(3)),
                    (Room::Ours, ["users", "public", ..]) => registry::real(&r.space().join("Public"), &after(2)),
                    (Room::Ours, ["users", u, ..]) if *u == me().to_lowercase() => registry::real(&r.space().join("home"), &after(2)),
                    _ => registry::real(&self.c(r), rest),
                }
            }
            _ => None,
        }
    }

    /// Its Start menus and desktops, and whether each is a desktop.
    fn menus(&self, r: &Record) -> Vec<(PathBuf, bool)> {
        const MENU: &str = "Microsoft/Windows/Start Menu/Programs";
        let mut v = vec![(self.c(r).join("ProgramData").join(MENU), false)];
        match self {
            Room::Ours => v.extend([(r.space().join("AppData/Roaming").join(MENU), false), (r.space().join("Desktop"), true), (r.space().join("Public/Desktop"), true)]),
            Room::Proton(p) => {
                for u in fs::read_dir(p.join("drive_c/users")).into_iter().flatten().flatten() { v.extend([(u.path().join("AppData/Roaming").join(MENU), false), (u.path().join("Desktop"), true)]); }
                v.push((r.space().join("Desktop"), true));
            }
        }
        v
    }
    fn registries(&self, r: &Record) -> Vec<PathBuf> { match self { Room::Ours => vec![r.space().join("registry")], Room::Proton(p) => vec![p.clone()] } }
}

#[derive(Debug, Clone)]
struct Found { entry: Entry, icon: Option<PathBuf>, desktop: bool }

/// Whether a name is one of the things beside the program: taking it off, reading about it, its home page.
fn beside(name: &str) -> bool {
    let n = name.to_lowercase();
    ["uninstall", "unins0", "remove ", "readme", "read me", "manual", "help", "documentation", "license", "licence", "website", "web site", "home page", "homepage", "release notes", "changelog", "what's new", "support", "register", "repair", "crash", "report a", "redist"].iter().any(|w| n.contains(w))
}

fn in_room(r: &Record, p: &Path) -> bool { match (fs::canonicalize(p), fs::canonicalize(r.space())) { (Ok(p), Ok(s)) => p.starts_with(s) && p.is_file(), _ => false } }

/// Where in its room something is ("/c/program files/…"): the room itself lies in a folder called windows.
fn within(r: &Record, p: &Path) -> String { format!("/{}", p.strip_prefix(r.space()).unwrap_or(p).to_string_lossy().to_lowercase()) }

fn shortcuts(r: &Record) -> Vec<Found> {
    let mut v: Vec<Found> = Vec::new();
    for room in rooms(r) {
        // (an older one of it, from when it was run the other way, isn't what was just put in)
        if !v.is_empty() && matches!(room, Room::Ours) != (r.way == space::Way::Ours) { break }
        for (d, desktop) in room.menus(r) {
            for f in file::walk(&d, 4) {
                if !f.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) || f.metadata().is_ok_and(|m| m.len() > 1 << 20) { continue }
                let Some(l) = fs::read(&f).ok().and_then(|b| lnk::read(&b)) else { continue };
                let name = f.file_stem().unwrap_or_default().to_string_lossy().trim().to_string();
                let Some(exe) = room.real(r, &l.target) else { continue };
                let program = exe.extension().is_some_and(|e| ["exe", "bat", "cmd"].iter().any(|x| e.eq_ignore_ascii_case(x)));
                if !program || beside(&name) || beside(&exe.file_name().unwrap_or_default().to_string_lossy()) || !in_room(r, &exe) { continue }
                let entry = Entry { name, exe: exe.to_string_lossy().into_owned(), args: lnk::apart(&l.args), dir: room.real(r, &l.dir).filter(|d| d.is_dir()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default() };
                match v.iter_mut().find(|x| x.entry.exe == entry.exe && x.entry.args == entry.args) {
                    Some(x) => x.desktop |= desktop,
                    None => v.push(Found { entry, icon: room.real(r, l.icon.rsplit_once(',').map_or(l.icon.as_str(), |i| i.0)).filter(|i| i.is_file()), desktop }),
                }
            }
        }
    }
    v
}

/// Without a shortcut: the biggest program it put in.
fn biggest(r: &Record) -> Option<Found> {
    let mut all: Vec<(u64, PathBuf)> = Vec::new();
    for room in rooms(r) {
        if !all.is_empty() && matches!(room, Room::Ours) != (r.way == space::Way::Ours) { break }
        let c = room.c(r);
        let mut places = vec![c.join("Program Files"), c.join("Program Files (x86)")];
        match &room { Room::Ours => places.push(r.space().join("AppData/Local/Programs")), Room::Proton(p) => places.extend(fs::read_dir(p.join("drive_c/users")).into_iter().flatten().flatten().map(|u| u.path().join("AppData/Local/Programs"))) }
        for f in places.iter().flat_map(|p| file::walk(p, 6)) {
            let t = within(r, &f);
            if !t.ends_with(".exe") || beside(&f.file_name().unwrap_or_default().to_string_lossy()) || ["common files", "windows nt", "internet explorer", "windows media player", "update"].iter().any(|w| t.contains(w)) { continue }
            all.push((f.metadata().map_or(0, |m| m.len()), f));
        }
    }
    all.sort();
    let (_, exe) = all.pop()?;
    let name = file::read(&exe).map(|p| p.name).unwrap_or_default();
    Some(Found { entry: Entry { name, exe: exe.to_string_lossy().into_owned(), ..Entry::default() }, icon: None, desktop: false })
}

/// What was put in, kept and put in Start and on the desktop. True: it's on the desktop too. Err: nothing was found.
pub fn done(id: &str, from: &Path) -> Result<(Record, bool), String> {
    let r = space::load(id)?.ok_or("This program isn’t here any more.")?;
    let mut found = shortcuts(&r);
    if found.is_empty() { found.extend(biggest(&r)); }
    if found.is_empty() { return Err("It ended without putting a program in.".into()) }
    // The one named like the program goes first; the rest are in Start beside it.
    let like = r.name.to_lowercase();
    found.sort_by_key(|f| { let n = f.entry.name.to_lowercase(); (n != like, !n.contains(&like), !f.desktop, n) });
    found.truncate(12);
    let keys = registry::all(&rooms(&r).iter().flat_map(|x| x.registries(&r)).collect::<Vec<_>>());
    let said = registry::installed(&keys);
    let said = said.iter().find(|i| i.name.to_lowercase().contains(&like)).or(said.first()).cloned().unwrap_or_default();
    let opens: Vec<String> = registry::opens(&keys).into_iter().filter(|(_, line)| {
        let exe = if let Some(l) = line.strip_prefix('"') { l.split('"').next().unwrap_or("") } else { let l = line.to_lowercase(); line.get(..l.find(".exe").map_or(0, |i| i + 4)).unwrap_or("") };
        rooms(&r).iter().filter_map(|x| x.real(&r, exe)).any(|p| in_room(&r, &p) && !within(&r, &p).contains("/windows/"))
    }).map(|o| o.0).collect();
    let desktop = found.iter().any(|f| f.desktop);
    let r = space::change(id, |r| {
        (r.installed, r.at) = (true, crate::now());
        if r.version.is_empty() { r.version = said.version.chars().take(24).collect(); }
        if r.maker.is_empty() { r.maker = said.maker.clone(); }
        r.entries = found.iter().map(|f| f.entry.clone()).collect();
        // (a kind of file something else opens already stays with that until you choose)
        let new: Vec<(String, bool)> = opens.iter().map(|k| (k.clone(), r.opens.iter().find(|o| o.0 == *k).map_or_else(|| known(k).is_none(), |o| o.1))).collect();
        r.opens = new;
    })?;
    for (n, f) in found.iter().enumerate() {
        let mut icons = f.icon.as_deref().map(file::icons).unwrap_or_default();
        if icons.is_empty() { icons = file::icons(Path::new(&f.entry.exe)); }
        if icons.is_empty() { icons = file::icons(from); }
        put_icons(&run::entry_id(id, n), &icons);
    }
    write_entries(&r).map_err(|e| format!("It’s in, but not in Start: {e}"))?;
    for (n, f) in found.iter().enumerate().filter(|f| f.1.desktop) {
        let to = space::yours("DESKTOP", "Desktop").join(format!("{}.desktop", plain(&f.entry.name)));
        if to.exists() && !ours(&to, id) { continue }
        let _ = fs::create_dir_all(to.parent().unwrap_or(Path::new("/")));
        let _ = put(&to, &entry_text(&r, n, &f.entry), 0o755);
    }
    for (k, on) in r.opens.clone() { if on { let _ = set_opens(id, &k, true); } }
    Ok((space::load(id)?.unwrap_or(r), desktop))
}

fn plain(n: &str) -> String { let t: String = n.chars().filter(|c| !c.is_control() && *c != '/').collect(); let t = t.trim_start_matches('.').trim(); if t.is_empty() { "Program".into() } else { t.into() } }

/// Its pictures where every program's are, in the sizes the desktop looks for.
pub fn put_icons(name: &str, icons: &[RgbaImage]) {
    let Some(biggest) = icons.first() else { return };
    for size in [16u32, 24, 32, 48, 64, 96, 128, 256] {
        if size > 48 && size > biggest.width() * 2 { continue }
        let d = space::data().join(format!("icons/hicolor/{size}x{size}/apps"));
        // (its own drawing of that size, or the next bigger one made smaller)
        let from = icons.iter().rev().find(|i| i.width() >= size).unwrap_or(biggest);
        let p = if from.width() == size { from.clone() } else { image::imageops::resize(from, size, size, image::imageops::FilterType::CatmullRom) };
        let part = d.join(format!(".{name}.part.png"));
        let _ = fs::create_dir_all(&d).and_then(|_| p.save(&part).map_err(io::Error::other)).and_then(|_| fs::rename(&part, d.join(format!("{name}.png"))));
    }
}

/// The picture of one that's here, as a file.
pub fn icon_file(name: &str) -> Option<PathBuf> { [256, 128, 96, 64, 48, 32].iter().map(|s| space::data().join(format!("icons/hicolor/{s}x{s}/apps/{name}.png"))).find(|p| p.is_file()) }

fn put(to: &Path, text: &str, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let d = to.parent().unwrap_or(Path::new("/"));
    fs::create_dir_all(d)?;
    let part = d.join(format!(".{}.part", to.file_name().unwrap_or_default().to_string_lossy()));
    fs::write(&part, text)?;
    fs::set_permissions(&part, fs::Permissions::from_mode(mode))?;
    fs::rename(&part, to)
}

/// How everybody else starts this program: where it's put for good, or else where it is now.
fn starter() -> String {
    let good = Path::new("/usr/lib/brackhorn/brackhorn-programs");
    let me = if good.is_file() { good.to_path_buf() } else { tool("brackhorn-programs").unwrap_or_else(|| "brackhorn-programs".into()) };
    format!("\"{}\"", me.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('$', "\\$").replace('`', "\\`"))
}

const MARK: &str = "X-Brackhorn-Windows=";

fn entry_text(r: &Record, n: usize, e: &Entry) -> String {
    let one = |t: &str| t.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
    let id = run::entry_id(&r.id, n);
    let types: String = if n == 0 { r.opens.iter().filter(|o| o.1).map(|o| format!("{};", kind(&o.0))).collect() } else { String::new() };
    format!("[Desktop Entry]\nType=Application\nName={}\nComment={}\nExec={} --run {}{} %f\nIcon={}\nTerminal=false\nStartupWMClass={id}\n{MARK}{}\n{}",
        one(&e.name), one(&if r.maker.is_empty() { "Made for Windows".into() } else { format!("From {}. Made for Windows.", r.maker) }), starter(), r.id, if n == 0 { String::new() } else { format!(" --entry {n}") },
        if icon_file(&id).is_some() { id.clone() } else { "application-x-executable".into() }, r.id, if types.is_empty() { String::new() } else { format!("MimeType={types}\n") })
}

fn menu() -> PathBuf { space::data().join("applications") }
fn ours(f: &Path, id: &str) -> bool { fs::read_to_string(f).is_ok_and(|t| t.lines().any(|l| l.strip_prefix(MARK) == Some(id))) }

fn write_entries(r: &Record) -> io::Result<()> {
    for (n, e) in r.entries.iter().enumerate() { put(&menu().join(format!("{}.desktop", run::entry_id(&r.id, n))), &entry_text(r, n, e), 0o644)?; }
    // (ones an older version of it had)
    for f in fs::read_dir(menu())?.flatten().map(|f| f.path()).filter(|f| ours(f, &r.id)) {
        let now = f.file_stem().is_some_and(|s| (0..r.entries.len()).any(|n| s.to_string_lossy() == run::entry_id(&r.id, n)));
        if !now { fs::remove_file(f)?; }
    }
    refresh();
    Ok(())
}

/// Other desktops' lists of what opens what, where the programs for that are here.
fn refresh() {
    for (t, d) in [("update-desktop-database", menu()), ("update-mime-database", space::data().join("mime"))] {
        if d.is_dir() && let Some(t) = tool(t) { let _ = std::process::Command::new(t).arg(d).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status(); }
    }
}

// ---- which files it opens ----------------------------------------------------

/// What the system calls a kind of file, from its own list ("50:image/png:*.png"); not the names made here.
fn known(ext: &str) -> Option<String> {
    let end = format!(":*.{}", ext.to_lowercase());
    [space::data(), "/usr/local/share".into(), "/usr/share".into()].iter().filter_map(|d| fs::read_to_string(d.join("mime/globs2")).ok())
        .find_map(|t| t.lines().filter(|l| l.to_lowercase().ends_with(&end)).filter_map(|l| l.split(':').nth(1)).find(|t| !t.starts_with(MADE)).map(String::from))
}
const MADE: &str = "application/x-windows-program-";
fn kind(ext: &str) -> String { known(ext).unwrap_or_else(|| format!("{MADE}{}", ext.to_lowercase())) }

/// What Files calls a kind of file it doesn't know itself.
pub fn mime_of(ext: &str) -> Option<String> { if ext.is_empty() { None } else { known(ext).or_else(|| space::opener(ext).map(|_| format!("{MADE}{}", ext.to_lowercase()))) } }

/// Makes a program the one that opens these files, or not any more.
pub fn set_opens(id: &str, ext: &str, on: bool) -> Result<Record, String> {
    if on { for other in space::list().into_iter().filter(|r| r.id != id && r.opens.iter().any(|o| o.1 && o.0 == ext)) { set_opens(&other.id, ext, false)?; } }
    let r = space::change(id, |r| for o in r.opens.iter_mut().filter(|o| o.0 == ext) { o.1 = on; })?;
    let wrong = |e: io::Error| format!("Couldn’t keep that: {e}");
    let new: Vec<&String> = r.opens.iter().filter(|o| o.1 && known(&o.0).is_none()).map(|o| &o.0).collect();
    let xml = space::data().join(format!("mime/packages/brackhorn-windows-{id}.xml"));
    if new.is_empty() { let _ = fs::remove_file(&xml); } else {
        let clean = |t: &str| t.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let each: String = new.iter().map(|e| format!("  <mime-type type=\"{}\">\n    <comment>{} file</comment>\n    <glob pattern=\"*.{e}\"/>\n  </mime-type>\n", kind(e), clean(&r.name))).collect();
        put(&xml, &format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<mime-info xmlns=\"http://www.freedesktop.org/standards/shared-mime-info\">\n{each}</mime-info>\n"), 0o644).map_err(wrong)?;
    }
    write_entries(&r).map_err(wrong)?;
    let at = space::config().join("mimeapps.list");
    let before = match fs::read_to_string(&at) { Ok(t) => t, Err(e) if e.kind() == io::ErrorKind::NotFound => String::new(), Err(e) => return Err(wrong(e)) };
    let after = with_default(&before, &kind(ext), &format!("{}.desktop", run::entry_id(id, 0)), on);
    if after != before { put(&at, &after, 0o644).map_err(wrong)?; }
    Ok(r)
}

/// The list of what opens what with one line changed; the rest stays as it is.
fn with_default(text: &str, mime: &str, id: &str, on: bool) -> String {
    const SECTION: &str = "[Default Applications]";
    let (mut out, mut inside, mut done) = (Vec::new(), false, !on);
    for l in text.lines() {
        let t = l.trim();
        if t.starts_with('[') {
            inside = t == SECTION;
            out.push(l.to_string());
            if inside && !done { out.push(format!("{mime}={id};")); done = true; }
            continue;
        }
        let this = inside && t.split_once('=').is_some_and(|(k, v)| k.trim() == mime && (on || v.split(';').any(|x| x.trim() == id)));
        if !this { out.push(l.into()); }
    }
    if !done { out.extend([SECTION.to_string(), format!("{mime}={id};")]); }
    if out.is_empty() { String::new() } else { out.join("\n") + "\n" }
}

// ---- the rest of its page in Settings ------------------------------------------

fn start_file(id: &str) -> PathBuf { space::config().join(format!("autostart/{}.desktop", run::entry_id(id, 0))) }
pub fn starts(id: &str) -> bool { start_file(id).is_file() }

pub fn set_starts(r: &Record, on: bool) -> Result<(), String> {
    let f = start_file(&r.id);
    let done = if on { r.entries.first().ok_or(io::ErrorKind::NotFound.into()).and_then(|e| put(&f, &entry_text(r, 0, e).replace(" %f\n", "\n"), 0o644)) } else { fs::remove_file(&f) };
    done.map_err(|e| format!("Couldn’t keep that: {e}"))
}

/// Takes it off: its room, its places in Start and on the desktop, its pictures. What you made with it isn't in there.
pub fn uninstall(id: &str) -> Result<(), String> {
    let r = space::load(id)?.ok_or("This program isn’t here any more.")?;
    let _one = space::resting(id).ok_or_else(|| format!("{} is open. Close it first.", r.name))?;
    for d in [menu(), space::yours("DESKTOP", "Desktop"), space::config().join("autostart")] {
        for f in fs::read_dir(d).into_iter().flatten().flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e == "desktop") && ours(f, id)) { let _ = fs::remove_file(f); }
    }
    let names: Vec<String> = (0..r.entries.len().max(1)).map(|n| format!("{}.png", run::entry_id(id, n))).collect();
    for d in fs::read_dir(space::data().join("icons/hicolor")).into_iter().flatten().flatten() { for n in &names { let _ = fs::remove_file(d.path().join("apps").join(n)); } }
    let at = space::config().join("mimeapps.list");
    if let Ok(before) = fs::read_to_string(&at) {
        let mut t = before.clone();
        for (k, _) in &r.opens { t = with_default(&t, &kind(k), &format!("{}.desktop", run::entry_id(id, 0)), false); }
        if t != before { let _ = put(&at, &t, 0o644); }
    }
    let _ = fs::remove_file(space::data().join(format!("mime/packages/brackhorn-windows-{id}.xml")));
    refresh();
    // (something saved at the top of your home folder comes out first)
    crate::boxed::bring_out(&r.space().join("home"), &space::home(), &[]);
    space::forget(id);
    Ok(())
}

/// Its settings go back to new: what it keeps in AppData and in your part of its registry. The program itself stays, wherever it is.
pub fn fresh(id: &str) -> Result<(), String> {
    let r = space::load(id)?.ok_or("This program isn’t here any more.")?;
    let _one = space::resting(id).ok_or_else(|| format!("{} is open. Close it first.", r.name))?;
    let exes: Vec<PathBuf> = r.entries.iter().map(|e| PathBuf::from(&e.exe)).collect();
    let mut data = vec![r.space().join("AppData")];
    for p in r.prefixes() { data.extend(fs::read_dir(p.join("drive_c/users")).into_iter().flatten().flatten().map(|u| u.path().join("AppData"))); }
    // (never through a link: the program could have put one there that leads to your own)
    for d in data.iter().flat_map(|d| ["Roaming", "Local", "LocalLow"].map(|x| d.join(x))).filter(|d| way::own(&r.space(), d, false).is_some()) {
        for e in fs::read_dir(&d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            // (Microsoft holds the Start menu; Programs, and wherever it is itself, the program)
            if matches!(name.as_str(), "microsoft" | "programs" | "temp") || exes.iter().any(|x| x.starts_with(e.path())) { continue }
            let _ = if e.file_type().is_ok_and(|t| t.is_dir()) { fs::remove_dir_all(e.path()) } else { fs::remove_file(e.path()) };
        }
    }
    for f in r.prefixes().into_iter().filter(|p| way::own(&r.space(), p, false).is_some()).map(|p| p.join("user.reg")) {
        let Ok(t) = fs::read_to_string(&f) else { continue };
        fs::copy(&f, f.with_extension("reg.before")).and_then(|_| put(&f, &registry::fresh(&t), 0o644)).map_err(|e| format!("Its settings couldn’t be changed: {e}"))?;
    }
    let _ = fs::remove_file(way::to_import(&r));
    if let Some(d) = way::own(&r.space(), &r.space().join("registry"), true) { fresh_registry(&d).map_err(|e| format!("Its settings couldn’t be changed: {e}"))?; }
    space::change(id, |r| (r.used, r.closed) = (0, 0))?;
    Ok(())
}

/// Our layer's: user.reg without what the program wrote. The layer takes the copy before it (before/user.reg.bak) when user.reg is gone or damaged, so that one
/// goes aside too: else everything would be back.
fn fresh_registry(d: &Path) -> io::Result<()> {
    let (f, kept) = (d.join("user.reg"), d.join("before/user.reg.bak"));
    let from = if f.exists() { &f } else { &kept };
    let t = match fs::read_to_string(from) { Ok(t) => t, Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()), Err(e) => return Err(e) };
    fs::create_dir_all(d.join("before"))?;
    put(&d.join("before/user.reg.fresh"), &t, 0o644)?;
    put(&f, &registry::fresh(&t), 0o644)?;
    match fs::remove_file(kept) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e), _ => Ok(()) }
}

/// The folder "Show in Files" opens: where it is.
pub fn folder(r: &Record) -> PathBuf { Path::new(r.exe()).parent().filter(|d| d.is_dir()).map(PathBuf::from).unwrap_or_else(|| r.space()) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_line_is_changed_and_the_rest_stays() {
        let t = "# mine\n[Added Associations]\nx/y=a.desktop;\n\n[Default Applications]\nx/y=old.desktop;\nimage/png=n.desktop;\n";
        let on = with_default(t, "x/y", "new.desktop", true);
        assert_eq!(on, "# mine\n[Added Associations]\nx/y=a.desktop;\n\n[Default Applications]\nx/y=new.desktop;\nimage/png=n.desktop;\n");
        assert_eq!(with_default(&on, "x/y", "new.desktop", false), "# mine\n[Added Associations]\nx/y=a.desktop;\n\n[Default Applications]\nimage/png=n.desktop;\n");
        assert_eq!(with_default(t, "x/y", "new.desktop", false), t, "somebody else's line isn't ours to take");
        assert_eq!(with_default("", "a/b", "c.desktop", true), "[Default Applications]\na/b=c.desktop;\n");
        assert_eq!(with_default("", "a/b", "c.desktop", false), "");
    }

    #[test]
    fn starting_fresh_stays_fresh() {
        let d = std::env::temp_dir().join(format!("brackhorn-fresh-{}", std::process::id()));
        fs::create_dir_all(d.join("before")).unwrap();
        let t = "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\Northfield]\n\"Zoom\"=\"3\"\n";
        for (now, before) in [(true, true), (false, true), (true, false)] {
            let _ = (fs::remove_file(d.join("user.reg")), fs::remove_file(d.join("before/user.reg.bak")));
            if now { fs::write(d.join("user.reg"), t).unwrap(); }
            if before { fs::write(d.join("before/user.reg.bak"), t).unwrap(); }
            fs::write(d.join("machine.reg"), "the program's own").unwrap();
            fresh_registry(&d).unwrap();
            assert_eq!(fs::read_to_string(d.join("user.reg")).unwrap(), "Windows Registry Editor Version 5.00\n\n");
            assert!(!d.join("before/user.reg.bak").exists(), "the layer would take the old ones from there");
            assert_eq!((fs::read_to_string(d.join("before/user.reg.fresh")).unwrap().as_str(), fs::read_to_string(d.join("machine.reg")).unwrap().as_str()), (t, "the program's own"));
        }
        fs::remove_dir_all(&d).unwrap();
        fs::create_dir_all(&d).unwrap();
        fresh_registry(&d).unwrap();
        assert!(!d.join("user.reg").exists(), "one that never had settings has none");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_room_in_a_folder_called_windows_isnt_windows() {
        let r = Record::new("Sketcher");
        assert!(r.space().to_string_lossy().contains("/windows/"));
        assert!(!within(&r, &r.space().join("C/Program Files/Sketcher/Sketcher.exe")).contains("/windows/"));
        assert!(within(&r, &r.space().join("C/Windows/System32/notepad.exe")).contains("/windows/"));
    }

    #[test]
    fn what_stands_beside_a_program_isnt_it() {
        for n in ["Uninstall Sketcher", "Sketcher Manual", "unins000.exe", "Sketcher on the Web home page"] { assert!(beside(n), "{n}"); }
        for n in ["Sketcher", "Sketcher 4.2", "Plant Designer"] { assert!(!beside(n), "{n}"); }
    }
}
