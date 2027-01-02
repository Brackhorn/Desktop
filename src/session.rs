//! Process spawning and session environment.

use std::{
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
};

use tracing::{info, warn};

/// True when running as the login session (on a TTY) rather than nested.
static IS_SESSION: AtomicBool = AtomicBool::new(false);

pub fn set_session(is_session: bool) {
    IS_SESSION.store(is_session, Ordering::Relaxed);
}

pub fn is_session() -> bool {
    IS_SESSION.load(Ordering::Relaxed)
}

/// True when running as the login screen under greetd.
static IS_GREETER: AtomicBool = AtomicBool::new(false);

pub fn set_greeter(on: bool) {
    IS_GREETER.store(on, Ordering::Relaxed);
}

pub fn is_greeter() -> bool {
    IS_GREETER.load(Ordering::Relaxed)
}

/// How this PC goes over to Game Mode, when it has one: a command the session gives in BRACKHORN_GAME_MODE.
pub fn game_mode() -> Option<&'static str> {
    static COMMAND: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    COMMAND.get_or_init(|| std::env::var("BRACKHORN_GAME_MODE").ok().filter(|c| !c.trim().is_empty())).as_deref()
}

/// Tells whoever started the desktop that it's on the screen: the file named in BRACKHORN_READY is made, once.
pub fn say_ready() {
    static SAID: std::sync::Once = std::sync::Once::new();
    SAID.call_once(|| {
        if let Some(path) = std::env::var_os("BRACKHORN_READY").filter(|p| !p.is_empty())
            && let Err(err) = std::fs::write(&path, "")
        {
            warn!(?path, "couldn't say the desktop is up: {err}");
        }
    });
}

/// Asked to end (signing out, or on the way to Game Mode): the desktop closes properly and gives the screen back.
pub fn end_when_told(stop: smithay::reexports::calloop::LoopSignal) {
    match signal_hook::iterator::Signals::new([signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT]) {
        Ok(mut signals) => {
            let _ = std::thread::Builder::new().name("brackhorn-signals".into()).spawn(move || {
                for signal in signals.forever() {
                    info!(signal, "asked to end");
                    stop.stop();
                    stop.wakeup();
                }
            });
        }
        Err(err) => warn!("can't listen for being asked to end: {err}"),
    }
}

/// When each app was last opened from the desktop, for the Store's "Used yesterday": a small record beside colors.json, nothing more than that.
pub fn note_opened(id: &str) {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(dir) = std::env::var_os("XDG_STATE_HOME").map(std::path::PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))) else { return };
    let file = dir.join("brackhorn/opened.json");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let text = opened_with(&std::fs::read_to_string(&file).unwrap_or_default(), id, now);
    let part = file.with_extension("json.part");
    if std::fs::create_dir_all(file.parent().unwrap_or(&dir)).is_ok() && std::fs::write(&part, text).is_ok() {
        let _ = std::fs::rename(&part, &file);
    }
}

fn opened_with(old: &str, id: &str, now: u64) -> String {
    let mut all: std::collections::BTreeMap<String, u64> = serde_json::from_str(old).unwrap_or_default();
    all.insert(id.to_string(), now);
    while all.len() > 400 {
        let Some(k) = all.iter().min_by_key(|(_, t)| **t).map(|(k, _)| k.clone()) else { break };
        all.remove(&k);
    }
    serde_json::to_string(&all).unwrap_or_default()
}

/// Starts it in a session of its own, away from the terminal the desktop was signed in on. Left on it, an app that asks an interactive shell
/// for its settings (Claude, VS Code and other Electron apps do) is stopped by the system together with that shell: no window, and the
/// next click waits 20 seconds for the one that stands still.
pub fn on_its_own(command: &mut Command) -> &mut Command {
    // Safety: setsid is the only thing called between the fork and the new program, and it may be.
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        })
    }
}

/// Runs `cmd` through the shell, detached into its own session.
pub fn spawn(cmd: &str) {
    let cmd = cmd.to_string();
    let mut command = Command::new("/bin/sh");
    command
        .arg("-c")
        .arg(&cmd)
        .stdin(Stdio::null());
    match on_its_own(&mut command).spawn() {
        Ok(mut child) => {
            // Reap it so it doesn't linger as a zombie.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(err) => warn!(cmd, "failed to spawn: {err}"),
    }
}

/// A part of the desktop that's always there: started again when it ends by mistake, but not over and over.
pub fn keep_running(cmd: &'static str) {
    let _ = std::thread::Builder::new().name("brackhorn-keep".into()).spawn(move || {
        let mut quick = 0;
        while quick < 4 {
            let began = std::time::Instant::now();
            match on_its_own(Command::new("/bin/sh").arg("-c").arg(format!("exec {cmd}")).stdin(Stdio::null())).status() {
                Ok(s) if s.success() => return,
                Ok(s) => warn!(cmd, "ended: {s}"),
                Err(err) => warn!(cmd, "didn't start: {err}"),
            }
            quick = if began.elapsed().as_secs() < 10 { quick + 1 } else { 0 };
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    });
}

/// Sets the variables clients need. Called once the wayland socket exists.
pub fn setup_environment(socket_name: &std::ffi::OsStr) {
    // Safety: called from the main thread during startup, before helper threads read env.
    unsafe {
        std::env::set_var("WAYLAND_DISPLAY", socket_name);
        // Both installed sessions and nested development runs spawn sibling
        // apps by name. Prefer the running compositor's own binary directory,
        // then the user installation. Nested runs change only their own env;
        // export_environment below never updates the host session for them.
        let data_home = std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
        let installed_bin = data_home.join("brackhorn/bin");
        let old_path = std::env::var_os("PATH").unwrap_or_default();
        let mut paths: Vec<_> = std::env::split_paths(&old_path).collect();
        paths.retain(|path| path != &installed_bin);
        paths.insert(0, installed_bin);
        if let Some(bin) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(std::path::Path::to_path_buf)) {
            paths.retain(|path| path != &bin);
            paths.insert(0, bin);
        }
        if let Ok(path) = std::env::join_paths(paths) { std::env::set_var("PATH", path); }
        if is_session() {
            std::env::set_var("XDG_CURRENT_DESKTOP", "Brackhorn");
            std::env::set_var("XDG_SESSION_DESKTOP", "Brackhorn");
            std::env::set_var("XDG_SESSION_TYPE", "wayland");
            std::env::set_var("MOZ_ENABLE_WAYLAND", "1");
            std::env::set_var("QT_QPA_PLATFORM", "wayland;xcb");
            std::env::set_var("QT_WAYLAND_DISABLE_WINDOWDECORATION", "0");
            // Prefer the desktop portal for GTK file chooser requests. This lets
            // Brackhorn own the chooser route instead of apps creating fallback dialogs.
            std::env::set_var("GTK_USE_PORTAL", "1");
            std::env::set_var("SDL_VIDEODRIVER", "wayland,x11");
            std::env::set_var("_JAVA_AWT_WM_NONREPARENTING", "1");
            std::env::set_var("ELECTRON_OZONE_PLATFORM_HINT", "auto");
        }
        std::env::remove_var("DISPLAY");
    }
    export_environment(&[
        "WAYLAND_DISPLAY",
        "XDG_CURRENT_DESKTOP",
        "XDG_SESSION_DESKTOP",
        "XDG_SESSION_TYPE",
        "XDG_DATA_HOME",
        "XDG_DATA_DIRS",
        "XDG_CONFIG_HOME",
        "XDG_CONFIG_DIRS",
        "PATH",
        "GTK_USE_PORTAL",
        "XCURSOR_THEME",
        "XCURSOR_SIZE",
        "XCURSOR_PATH",
    ]);
    if is_session() {
        // Activate after exporting the actual Wayland socket and desktop name.
        // The frontend selects brackhorn-portals.conf and activates the backend via
        // its installed D-Bus service. Do not start duplicate daemons or replace
        // a frontend belonging to another active graphical session.
        start_portal();
    }
}

fn start_portal() {
    std::thread::spawn(|| {
        // The helper tries D-Bus activation, then execs a frontend directly if
        // graphical-session.target's Requisite prevents systemd activation.
        // setpriv ties that direct frontend to Brackhorn's lifetime without
        // starting/stopping a shared graphical target or replacing a daemon.
        let helper = portal_helper_path(std::env::current_exe().ok());
        match on_its_own(Command::new("setpriv").args(["--pdeathsig", "TERM"]).arg(helper).arg("--start-frontend").stdin(Stdio::null())).spawn()
        {
            Ok(mut child) => { let _ = child.wait(); }
            Err(error) => warn!(%error, "could not start desktop portal frontend helper"),
        }
    });
}

fn portal_helper_path(executable: Option<std::path::PathBuf>) -> std::path::PathBuf {
    // The compositor and its portal are packaged together, whether installed
    // system-wide, per-user, or running from a development build directory.
    executable.map(|exe| exe.with_file_name("brackhorn-portal"))
        .unwrap_or_else(|| "brackhorn-portal".into())
}

#[cfg(test)]
mod package_tests {
    use super::portal_helper_path;

    #[test]
    fn portal_uses_the_running_installation() {
        for dir in ["/usr/bin", "/home/test/.local/share/brackhorn/bin", "/build/target/release"] {
            let dir = std::path::Path::new(dir);
            assert_eq!(portal_helper_path(Some(dir.join("brackhorn"))), dir.join("brackhorn-portal"));
        }
        assert_eq!(portal_helper_path(None), std::path::PathBuf::from("brackhorn-portal"));
    }
}

/// Makes `vars` visible to systemd user units and D-Bus activated services
/// (portals, notification daemons…). Only done for a real session, so a nested
/// test run doesn't hijack the host desktop's environment.
pub fn export_environment(vars: &[&str]) {
    if !is_session() {
        return;
    }
    let vars: Vec<&str> = vars.iter().copied().filter(|v| std::env::var_os(v).is_some()).collect();
    if vars.is_empty() {
        return;
    }
    let _ = Command::new("systemctl")
        .arg("--user")
        .arg("import-environment")
        .args(&vars)
        .status();
    let _ = Command::new("dbus-update-activation-environment")
        .arg("--systemd")
        .args(&vars)
        .status();
    info!(?vars, "exported session environment");
}

/// A PC that came to Brackhorn by an update still starts the system from before until somebody says to keep this one: Settings opens on that
/// question after signing in, for as long as it isn't answered. On every other PC the file isn't there and nothing is asked.
pub fn ask_what_to_keep() {
    if !std::path::Path::new("/data/system/home.json").is_file() { return; }
    std::thread::spawn(|| {
        let said = Command::new("timeout").args(["60", "pkexec", "/bin/hearth-move", "status"]).stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null()).output();
        if said.is_ok_and(|o| still_to_choose(&String::from_utf8_lossy(&o.stdout))) { spawn("brackhorn-settings updates"); }
    });
}

fn still_to_choose(said: &str) -> bool {
    said.lines().rev().find_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok().filter(serde_json::Value::is_object)).is_some_and(|v| v["beside"] == true && v["first"] != true)
}

pub fn run_autostart(commands: &[String]) {
    for cmd in commands {
        info!(cmd, "autostart");
        spawn(cmd);
    }
}

#[cfg(test)]
mod opened_tests {
    use super::*;

    #[test]
    fn an_app_is_away_from_the_terminal_the_desktop_is_on() {
        let out = std::env::temp_dir().join(format!("brackhorn-own-session-{}", std::process::id()));
        let _ = std::fs::remove_file(&out);
        // (its number, its session's number, and the terminal it's on: the 1st, 6th and 7th of stat)
        spawn(&format!("cut -d' ' -f1,6,7 /proc/$$/stat > '{0}.new'; mv '{0}.new' '{0}'", out.display()));
        let said = (0..100).find_map(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            std::fs::read_to_string(&out).ok()
        }).expect("it ran");
        let _ = std::fs::remove_file(&out);
        let said: Vec<&str> = said.split_whitespace().collect();
        assert_eq!(said[0], said[1], "a session of its own");
        assert_eq!(said[2], "0", "no terminal");
    }

    #[test]
    fn what_to_keep_is_asked_until_its_answered() {
        assert!(still_to_choose(r#"{"beside":true,"first":false,"homes":true}"#));
        assert!(still_to_choose(r#"{"beside":true,"first":null}"#), "a PC that doesn't say what starts next");
        assert!(!still_to_choose(r#"{"beside":true,"first":true}"#) && !still_to_choose(r#"{"beside":false,"first":false}"#) && !still_to_choose("error: no") && !still_to_choose(""));
    }

    #[test]
    fn an_app_opened_again_has_the_newer_time() {
        let a = opened_with("", "org.a.B", 5);
        assert_eq!(opened_with(&a, "org.a.B", 9), r#"{"org.a.B":9}"#);
        assert_eq!(opened_with("not json", "x", 1), r#"{"x":1}"#);
    }
}
