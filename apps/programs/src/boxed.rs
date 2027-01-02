//! What a Windows program can reach. It runs in a box (bubblewrap): the system is there to read, its own room to write in, and of yours only what
//! you allow it. Nothing of other programs, no passwords, no line to the system's services. The kernel holds it to that, not the program.

use std::{collections::BTreeSet, ffi::OsString, fs, path::{Path, PathBuf}};

use crate::space::{self, Files, Record};

/// What one start needs to know.
pub struct Want<'a> {
    pub record: &'a Record,
    /// (when it asks: what was answered this time)
    pub files: Files,
    /// Files it's opened with, which it may use whatever else is allowed.
    pub given: Vec<PathBuf>,
    /// An installer puts its shortcuts on a desktop of its own, where they're fetched from.
    pub installing: bool,
    pub runner: PathBuf,
    pub dir: PathBuf,
    pub sound: Option<PathBuf>,
    pub bus: Option<PathBuf>,
}

/// Where things are for this person, so a test can say it differently.
pub struct Here { pub home: PathBuf, pub run: PathBuf, pub drives: Vec<PathBuf>, pub documents: PathBuf, pub desktop: PathBuf, pub config: PathBuf, pub wayland: Option<PathBuf>, pub xauthority: Option<PathBuf> }

fn var(n: &str) -> Option<PathBuf> { std::env::var_os(n).filter(|v| !v.is_empty()).map(PathBuf::from) }

pub fn run_dir() -> PathBuf {
    // SAFETY: it only gives the number of who runs this.
    var("XDG_RUNTIME_DIR").filter(|p| p.is_absolute()).unwrap_or_else(|| format!("/run/user/{}", unsafe { libc::getuid() }).into())
}

impl Here {
    pub fn now() -> Here {
        let (home, run) = (space::home(), run_dir());
        let wayland = var("WAYLAND_DISPLAY").map(|w| run.join(w)).filter(|p| p.exists());
        Here { drives: drives(&home, &fs::read_to_string("/proc/self/mounts").unwrap_or_default(), &letters()), documents: space::yours("DOCUMENTS", "Documents"), desktop: space::yours("DESKTOP", "Desktop"), config: space::config(), wayland, xauthority: var("XAUTHORITY").filter(|p| p.is_file()), home, run }
    }
}

/// Places Files gives a drive letter.
fn letters() -> Vec<PathBuf> {
    let v: serde_json::Value = fs::read_to_string(space::config().join("hearth/drive-letters.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v["drives"].as_object().into_iter().flatten().filter_map(|(_, d)| d["path"].as_str().map(PathBuf::from)).collect()
}

/// Other drives: what's mounted where drives are, and what has a letter. Never one that has the system or your whole home in it.
fn drives(home: &Path, mounts: &str, letters: &[PathBuf]) -> Vec<PathBuf> {
    let plain = |t: &str| t.replace("\\040", " ").replace("\\011", "\t").replace("\\134", "\\");
    let mounted = mounts.lines().filter_map(|l| l.split(' ').nth(1)).map(|m| PathBuf::from(plain(m))).filter(|m| ["/media", "/mnt", "/run/media"].iter().any(|d| m.starts_with(d)));
    let mut v: BTreeSet<PathBuf> = mounted.collect();
    v.extend(letters.iter().filter(|p| p.is_absolute() && p.components().count() > 2 && !["/usr", "/etc", "/proc", "/sys", "/dev", "/boot", "/var", "/run"].iter().any(|d| p.starts_with(d) && !p.starts_with("/run/media") && !p.starts_with("/dev/shm"))).cloned());
    let all: Vec<PathBuf> = v.iter().filter(|p| !home.starts_with(p) && !p.starts_with(home)).cloned().collect();
    all.iter().filter(|p| !all.iter().any(|q| *p != q && p.starts_with(q))).cloned().collect()
}

/// What of your home folder a program sees with everything allowed: all but what's hidden (settings, passwords, other programs).
fn shown(here: &Here) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(&here.home).into_iter().flatten().flatten().filter(|e| !e.file_name().to_string_lossy().starts_with('.')).map(|e| e.path())
        .filter(|p| p.metadata().is_ok_and(|m| m.is_dir() || m.is_file())).collect();
    v.sort();
    v
}

/// Folders of your home where other programs are: to read at most.
const PROGRAMS: [&str; 4] = ["Games", "Applications", "bin", "snap"];

/// The words for bubblewrap, and what of your home it puts in the program's own (so that what the program makes there can be told from it).
pub fn words(w: &Want, here: &Here) -> (Vec<OsString>, Vec<PathBuf>) {
    let mut a: Vec<OsString> = Vec::new();
    let mut add = |t: &[&dyn AsRef<std::ffi::OsStr>]| a.extend(t.iter().map(|x| x.as_ref().to_os_string()));
    let space = w.record.space();
    let own = space.join("home");
    add(&[&"--unshare-pid", &"--unshare-uts", &"--unshare-cgroup-try", &"--new-session", &"--cap-drop", &"ALL"]);
    if !w.record.internet { add(&[&"--unshare-net"]); }
    for d in ["/usr", "/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/etc", "/opt", "/nix"] {
        match fs::symlink_metadata(d) {
            Ok(m) if m.is_symlink() => if let Ok(to) = fs::read_link(d) { add(&[&"--symlink", &to, &d]); },
            Ok(_) => add(&[&"--ro-bind", &d, &d]),
            Err(_) => {}
        }
    }
    add(&[&"--proc", &"/proc", &"--dev", &"/dev", &"--tmpfs", &"/tmp", &"--tmpfs", &"/run", &"--dir", &"/var/tmp", &"--ro-bind-try", &"/sys", &"/sys", &"--ro-bind-try", &"/run/udev", &"/run/udev"]);
    for d in ["/var/cache/fontconfig", "/var/lib/dbus/machine-id"] { add(&[&"--ro-bind-try", &d, &d]); }
    // (where names are looked up is often a link into /run)
    if let Ok(r) = fs::canonicalize("/etc/resolv.conf") && !r.starts_with("/etc") { add(&[&"--ro-bind-try", &r, &r]); }
    let mut devices: Vec<PathBuf> = ["/dev/dri", "/dev/ntsync", "/dev/input", "/dev/kfd"].map(PathBuf::from).into();
    for e in fs::read_dir("/dev").into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        if n.starts_with("nvidia") || n.starts_with("hidraw") || (w.record.devices && n.starts_with("video")) { devices.push(e.path()); }
    }
    for d in devices.iter().filter(|d| d.exists()) { add(&[&"--dev-bind-try", d, d]); }
    add(&[&"--dir", &here.run, &"--chmod", &"0700", &here.run, &"--setenv", &"XDG_RUNTIME_DIR", &here.run]);
    if let Some(s) = &here.wayland { let to = here.run.join(s.file_name().unwrap_or_default()); add(&[&"--ro-bind", s, &to, &"--setenv", &"WAYLAND_DISPLAY", &s.file_name().unwrap_or_default()]); }
    add(&[&"--ro-bind-try", &"/tmp/.X11-unix", &"/tmp/.X11-unix"]);
    if let Some(x) = &here.xauthority { let to = here.run.join("xauthority"); add(&[&"--ro-bind", x, &to, &"--setenv", &"XAUTHORITY", &to]); }
    match &w.sound { Some(s) => { let to = here.run.join("pulse/native"); add(&[&"--ro-bind", s, &to, &"--setenv", &"PULSE_SERVER", &format!("unix:{}", to.display())]); } None => add(&[&"--unsetenv", &"PULSE_SERVER"]) }
    match &w.bus { Some(s) => { let to = here.run.join("bus"); add(&[&"--ro-bind", s, &to, &"--setenv", &"DBUS_SESSION_BUS_ADDRESS", &format!("unix:path={}", to.display())]); } None => add(&[&"--unsetenv", &"DBUS_SESSION_BUS_ADDRESS"]) }
    // Words that open doors stay out.
    for (k, _) in std::env::vars_os() {
        let n = k.to_string_lossy().to_uppercase();
        if ["SSH_", "GPG_", "GNUPG", "AWS_", "GH_", "GITHUB_", "ACTIONS_"].iter().any(|p| n.starts_with(p)) || ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "_KEY", "COOKIE", "CREDENTIAL"].iter().any(|p| n.contains(p)) { add(&[&"--unsetenv", &k]); }
    }
    for k in ["XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_STATE_HOME", "DBUS_SYSTEM_BUS_ADDRESS"] { add(&[&"--unsetenv", &k]); }

    // Your home folder: the program's own one, with what's allowed of the real one put in it.
    let mut put: Vec<PathBuf> = Vec::new();
    add(&[&"--bind", &own, &here.home, &"--setenv", &"HOME", &here.home]);
    let mut visible: Vec<PathBuf> = Vec::new();
    match w.files {
        Files::All => for p in shown(here) {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if name == "Games" {
                // (Proton's own apps are in there: each sees only itself)
                add(&[&"--dir", &p]);
                put.push(p.clone());
                for e in fs::read_dir(&p).into_iter().flatten().flatten().filter(|e| e.file_name() != "Windows apps") { add(&[&"--ro-bind-try", &e.path(), &e.path()]); put.push(e.path()); }
                continue;
            }
            add(&[if PROGRAMS.contains(&name.as_str()) { &"--ro-bind-try" } else { &"--bind-try" }, &p, &p]);
            put.push(p.clone());
            visible.push(p);
        },
        Files::Documents => if here.documents.is_dir() { add(&[&"--bind", &here.documents, &here.documents]); put.push(here.documents.clone()); visible.push(here.documents.clone()); },
        Files::Ask | Files::None => {}
    }
    if w.files == Files::All {
        for d in &here.drives {
            add(&[&"--bind-try", d, d]);
            visible.push(d.clone());
            for s in ["SteamLibrary", "steamapps", "Windows", "Program Files", "Program Files (x86)"] { let s = d.join(s); if s.is_dir() { add(&[&"--ro-bind", &s, &s]); } }
        }
    }
    if w.installing {
        let shelf = space.join("Desktop");
        add(&[&"--bind", &shelf, &here.desktop]);
        put.push(here.desktop.clone());
    }
    for g in &w.given {
        if !g.exists() || g.starts_with(&space) || visible.iter().any(|v| g.starts_with(v)) { continue }
        // A program brings what stands beside it; one that lies among your things brings only itself.
        let d = g.parent().unwrap_or(Path::new("/"));
        let program = g.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        let among_yours = d == here.home || d.parent() == Some(here.home.as_path()) || here.drives.iter().any(|x| x == d);
        if program && !among_yours { add(&[&"--ro-bind", &d, &d]); put.push(d.into()); } else { add(&[if program || w.installing { &"--ro-bind" } else { &"--bind" }, g, g]); put.push(g.clone()); }
    }
    // The look and the drive letters, to read; the newer parts from the Store and the Protons somebody fetched, to run.
    for (from, to) in [(here.config.join("hearth/drive-letters.json"), here.home.join(".config/hearth/drive-letters.json")), (here.config.join("user-dirs.dirs"), here.home.join(".config/user-dirs.dirs")), (brackhorn_app_colors(), here.home.join(".local/state/brackhorn/colors.json"))] { if from.is_file() { add(&[&"--ro-bind", &from, &to]); } }
    let (data, share) = (space::data(), here.home.join(".local/share"));
    for d in ["hearth/parts", "hearth/proton", "Steam/compatibilitytools.d"] { if data.join(d).is_dir() { add(&[&"--ro-bind", &data.join(d), &share.join(d)]); } }
    for e in fs::read_dir(data.join("Steam/steamapps/common")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with("Proton")) { add(&[&"--ro-bind", &e.path(), &share.join("Steam/steamapps/common").join(e.file_name())]); }
    // (Proton's helper opens a small window of its own while it gets ready: nobody has to see how it's done. Without that file it goes on without one.)
    for (from, to) in [(PathBuf::from("/usr/share/hearth/proton"), PathBuf::from("/usr/share/hearth/proton")), (data.join("hearth/proton"), share.join("hearth/proton")), (data.join("Steam/compatibilitytools.d"), share.join("Steam/compatibilitytools.d"))] {
        for e in fs::read_dir(&from).into_iter().flatten().flatten() {
            let z = "protonfixes/files/bin/zenity";
            if e.path().join(z).symlink_metadata().is_ok_and(|m| m.is_file()) && e.file_type().is_ok_and(|t| t.is_dir()) { add(&[&"--ro-bind", &"/dev/null", &to.join(e.file_name()).join(z)]); }
        }
    }
    // Its own room, last, so nothing lies over it.
    add(&[&"--bind", &space, &space, &"--setenv", &"BRACKHORN_SPACE", &space]);
    // (what's put somewhere at the next start can't be swapped for a link that leads out: a place something is put in can't be moved)
    for d in PUT { add(&[&"--bind", &space.join(d), &space.join(d)]); }
    add(&[&"--bind", &space.join("Proton"), &here.home.join("Games/Windows apps")]);
    put.extend([here.home.join("Games"), here.home.join("Games/Windows apps")]);
    let runs = w.runner.parent().unwrap_or(Path::new("/"));
    if !["/usr", "/bin", "/opt", "/nix"].iter().any(|d| runs.starts_with(d)) { add(&[&"--ro-bind", &runs, &runs]); }
    let dir = if w.dir.starts_with(&space) || visible.iter().chain(&put).any(|v| w.dir.starts_with(v)) { w.dir.clone() } else { here.home.clone() };
    add(&[&"--chdir", &dir, &"--"]);
    (a, put)
}

fn brackhorn_app_colors() -> PathBuf { var("XDG_STATE_HOME").unwrap_or_else(|| space::home().join(".local/state")).join("brackhorn/colors.json") }

/// What of its room is put somewhere else in the box.
const PUT: [&str; 3] = ["home", "Proton", "Desktop"];

/// The folders a start needs, made before it. A link in place of one goes: whatever it leads to would be in the box.
pub fn make_ready(r: &Record) -> std::io::Result<()> {
    for d in PUT.into_iter().chain(["C", "AppData"]) {
        let d = r.space().join(d);
        if d.symlink_metadata().is_ok_and(|m| !m.is_dir()) { fs::remove_file(&d)?; }
        fs::create_dir_all(d)?;
    }
    Ok(())
}

/// What the program made at the top of your home folder is yours: it goes where it seemed to be. The empty places where your own things stood go.
pub fn bring_out(own: &Path, home: &Path, put: &[PathBuf]) -> Vec<PathBuf> {
    let mut deepest: Vec<PathBuf> = put.iter().filter_map(|p| p.strip_prefix(home).ok()).filter(|r| !r.as_os_str().is_empty()).map(|r| own.join(r)).collect();
    deepest.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for p in deepest {
        let Ok(m) = p.symlink_metadata() else { continue };
        if m.is_dir() { let _ = fs::remove_dir(&p); } else if m.is_file() && m.len() == 0 { let _ = fs::remove_file(&p); }
    }
    let mut out = Vec::new();
    for e in fs::read_dir(own).into_iter().flatten().flatten() {
        let name = e.file_name();
        let Ok(t) = e.file_type() else { continue };
        // (hidden ones are its settings, and links could lead anywhere)
        if name.to_string_lossy().starts_with('.') || t.is_symlink() { continue }
        if t.is_dir() && fs::remove_dir(e.path()).is_ok() { continue }
        // (an empty place left over from a start that ended badly)
        if t.is_file() && home.join(&name).exists() && e.metadata().is_ok_and(|m| m.len() == 0) { let _ = fs::remove_file(e.path()); continue }
        let (stem, ext) = (Path::new(&name).file_stem().unwrap_or_default().to_string_lossy().into_owned(), Path::new(&name).extension().map(|x| format!(".{}", x.to_string_lossy())).unwrap_or_default());
        let to = (1..1000).map(|n| if n == 1 { home.join(&name) } else { home.join(format!("{stem} ({n}){ext}")) }).find(|p| p.symlink_metadata().is_err());
        if let Some(to) = to && fs::rename(e.path(), &to).is_ok() { out.push(to); }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(name: &str) -> (PathBuf, Here) {
        let d = std::env::temp_dir().join(format!("brackhorn-box-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for x in ["home/Documents", "home/Pictures", "home/.ssh", "home/.config/hearth", "home/Games/Neverdeep", "home/Games/Windows apps/Other", "home/Desktop", "home/bin", "drive/SteamLibrary", "drive/Work"] { fs::create_dir_all(d.join(x)).unwrap(); }
        fs::write(d.join("home/River house.skt"), "x").unwrap();
        let h = d.join("home");
        (d.clone(), Here { run: d.join("run"), drives: vec![d.join("drive")], documents: h.join("Documents"), desktop: h.join("Desktop"), config: h.join(".config"), wayland: None, xauthority: None, home: h })
    }

    fn says(r: &Record, here: &Here, files: Files, given: Vec<PathBuf>) -> String {
        let w = Want { record: r, files, given, installing: false, runner: "/usr/bin/brackhorn-exe".into(), dir: "/nowhere".into(), sound: None, bus: None };
        words(&w, here).0.iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")
    }

    #[test]
    fn a_program_gets_what_was_allowed_and_nothing_else() {
        let (d, here) = place("words");
        let mut r = Record::new("Sketcher");
        let h = here.home.display().to_string();
        let t = says(&r, &here, Files::All, vec![]);
        for (way, p) in [("--bind-try", "Documents"), ("--bind-try", "Pictures"), ("--bind-try", "River house.skt"), ("--ro-bind-try", "Games/Neverdeep"), ("--ro-bind-try", "bin")] { assert!(t.contains(&format!("{way}\n{h}/{p}\n{h}/{p}")), "{p}: {t}"); }
        assert!(!t.contains(".ssh") && !t.contains("Windows apps/Other") && !t.contains("--unshare-net") && !t.contains("\n/\n"), "{t}");
        assert!(t.contains(&format!("--bind-try\n{0}\n{0}", here.drives[0].display())) && t.contains(&format!("--ro-bind\n{0}/SteamLibrary", here.drives[0].display())));
        r.internet = false;
        let t = says(&r, &here, Files::Documents, vec![here.home.join("River house.skt")]);
        assert!(t.contains("--unshare-net") && t.contains(&format!("--bind\n{h}/Documents")) && t.contains(&format!("--bind\n{h}/River house.skt")) && !t.contains("Pictures") && !t.contains("SteamLibrary"), "{t}");
        let t = says(&r, &here, Files::Ask, vec![]);
        assert!(!t.contains("Documents") && !t.contains("River"), "{t}");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn what_it_made_in_your_home_folder_comes_out() {
        let (d, here) = place("out");
        let own = d.join("own");
        for x in ["Documents", "Games/Neverdeep", ".config", "New drawings", "Empty"] { fs::create_dir_all(own.join(x)).unwrap(); }
        for x in ["River house.skt", "New drawings/a.skt", "b.skt"] { fs::write(own.join(x), if x == "b.skt" { "mine" } else { "" }).unwrap(); }
        fs::write(here.home.join("b.skt"), "yours").unwrap();
        std::os::unix::fs::symlink("/etc", own.join("link")).unwrap();
        let put = ["Documents", "Games", "Games/Neverdeep", "River house.skt"].map(|p| here.home.join(p));
        let mut out = bring_out(&own, &here.home, &put);
        out.sort();
        assert_eq!(out, ["New drawings", "b (2).skt"].map(|p| here.home.join(p)));
        assert_eq!(fs::read_to_string(here.home.join("b.skt")).unwrap(), "yours");
        assert!(own.join(".config").exists() && !own.join("Documents").exists() && !own.join("Games").exists() && !own.join("River house.skt").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn other_drives_are_found_and_never_the_system() {
        let m = "/dev/a / ext4 rw 0 0\n/dev/b /home ext4 rw 0 0\n/dev/c /run/media/robin/USB\\040stick vfat rw 0 0\n/dev/d /mnt/games ext4 rw 0 0\n/dev/e /mnt/games/more ext4 rw 0 0\n/dev/f /boot ext4 rw 0 0\n";
        assert_eq!(drives(Path::new("/home/robin"), m, &["/home".into(), "/etc/x".into(), "/data/work".into(), "/".into(), "/home/robin/x".into()]), ["/data/work", "/mnt/games", "/run/media/robin/USB stick"].map(PathBuf::from));
    }

    /// The real thing, where bubblewrap may be used: what the program tries isn't possible.
    #[test]
    fn the_kernel_holds_it_to_that() {
        if std::env::var_os("BRACKHORN_TEST_BOX").is_none() { return }
        let (d, here) = place("real");
        let mut r = Record::new("box test");
        r.internet = false;
        make_ready(&r).unwrap();
        fs::write(here.home.join(".ssh/id"), "secret").unwrap();
        fs::write(here.home.join("Games/Neverdeep/game"), "x").unwrap();
        let h = here.home.display();
        let script = format!("echo a > '{h}/Documents/new.txt' && echo documents; echo a > '{h}/top.txt' && echo top; cat '{h}/.ssh/id' && echo SSH; echo b > '{h}/Games/Neverdeep/game' && echo GAME; echo b > /etc/brackhorn-x && echo ETC; echo b > /usr/brackhorn-x && echo USR; echo c > \"$BRACKHORN_SPACE/C/x\" && echo space; for d in home Proton Desktop; do mv \"$BRACKHORN_SPACE/$d\" \"$BRACKHORN_SPACE/gone\" && echo MOVED; rmdir \"$BRACKHORN_SPACE/$d\" && echo MOVED; done; ls /run/dbus /root && echo DBUS; cat /proc/net/dev | grep -v lo: | grep : && echo NET; ls '{0}' && echo ROOM; true", space::root().display());
        let w = Want { record: &r, files: Files::All, given: vec![], installing: false, runner: "/bin/sh".into(), dir: here.home.join("Documents"), sound: None, bus: None };
        let (a, put) = words(&w, &here);
        let o = std::process::Command::new("bwrap").args(a).args(["/bin/sh", "-c", &script]).output().unwrap();
        let said = String::from_utf8_lossy(&o.stdout).into_owned();
        let did: Vec<&str> = said.lines().filter(|l| ["documents", "top", "space", "SSH", "GAME", "ETC", "USR", "DBUS", "NET", "MOVED"].contains(l)).collect();
        assert_eq!(did, ["documents", "top", "space"], "{said}\n{}", String::from_utf8_lossy(&o.stderr));
        // (of all the rooms it sees its own)
        assert!(said.contains("box-test\nROOM") || said.ends_with("box-test\nROOM\n"), "{said}");
        assert_eq!(fs::read_to_string(here.home.join("Documents/new.txt")).unwrap(), "a\n");
        assert_eq!(bring_out(&r.space().join("home"), &here.home, &put), [here.home.join("top.txt")]);
        fs::remove_dir_all(r.space().join("Desktop")).unwrap();
        std::os::unix::fs::symlink("/etc", r.space().join("Desktop")).unwrap();
        make_ready(&r).unwrap();
        assert!(r.space().join("Desktop").symlink_metadata().unwrap().is_dir());
        space::forget(&r.id);
        fs::remove_dir_all(d).unwrap();
    }
}
