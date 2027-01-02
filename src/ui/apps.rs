//! Desktop entry discovery (freedesktop `.desktop` files) for the launcher.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use crate::config::home;

#[derive(Debug, Clone)]
pub struct App {
    pub id: String,
    pub name: String,
    pub generic_name: Option<String>,
    pub keywords: Vec<String>,
    pub exec: String,
    pub icon: Option<String>,
    pub terminal: bool,
    /// Lower-case `StartupWMClass`, used to match running windows to apps.
    pub wm_class: Option<String>,
    /// What else it can be started for ("New private window"): the words and the command.
    pub can: Vec<(String, String)>,
    pub game: bool,
}

pub fn data_dirs() -> Vec<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/share"));
    let mut dirs = vec![data_home.clone()];
    let system = std::env::var("XDG_DATA_DIRS").unwrap_or_default();
    dirs.extend(system.split(':').filter(|s| !s.is_empty()).map(PathBuf::from));
    for extra in [
        data_home.join("flatpak/exports/share"),
        PathBuf::from("/var/lib/flatpak/exports/share"),
        PathBuf::from("/usr/local/share"),
        PathBuf::from("/usr/share"),
    ] {
        if !dirs.contains(&extra) {
            dirs.push(extra);
        }
    }
    dirs
}

fn current_desktops() -> Vec<String> {
    std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .split(':')
        .map(|s| s.to_ascii_lowercase())
        .collect()
}

/// Parses the `[Desktop Entry]` group, honouring the user's locale for names.
pub(super) fn parse_entry(path: &Path, locale: &[String]) -> Option<HashMap<String, String>> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut map = HashMap::new();
    let mut localized: HashMap<String, (usize, String)> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        if let Some((base, lang)) = key.split_once('[') {
            let lang = lang.trim_end_matches(']');
            if let Some(rank) = locale.iter().position(|l| l == lang) {
                let better = localized.get(base).is_none_or(|(r, _)| rank < *r);
                if better {
                    localized.insert(base.to_string(), (rank, value.to_string()));
                }
            }
        } else {
            map.insert(key.to_string(), value.to_string());
        }
    }
    for (key, (_, value)) in localized {
        map.insert(key, value);
    }
    Some(map)
}

/// What a desktop entry says its app can do besides starting, in the order it names them.
fn actions(text: &str, order: &str, locale: &[String]) -> Vec<(String, String)> {
    order.split(';').filter(|a| !a.is_empty()).filter_map(|id| {
        let head = format!("[Desktop Action {id}]");
        let part: Vec<&str> = text.lines().map(str::trim).skip_while(|l| *l != head).skip(1).take_while(|l| !l.starts_with('[')).collect();
        let get = |k: &str| part.iter().find_map(|l| l.split_once('=').filter(|(a, _)| a.trim() == k).map(|(_, v)| v.trim().to_string()));
        let name = locale.iter().find_map(|l| get(&format!("Name[{l}]"))).or_else(|| get("Name"))?;
        Some((name, clean_exec(&get("Exec")?))).filter(|a| !a.0.is_empty() && !a.1.is_empty())
    }).collect()
}

#[cfg(test)]
mod action_tests {
    use super::*;

    #[test]
    fn what_an_app_can_do_is_read_in_its_own_order() {
        let text = "[Desktop Entry]\nName=Web\nActions=private;down;none;\n[Desktop Action down]\nName=Downloads\nExec=web --downloads %u\n[Desktop Action private]\nName=New private window\nName[de]=Privates Fenster\nExec=web --private\n";
        let read = actions(text, "private;down;none;", &[]);
        assert_eq!(read, [("New private window".to_string(), "web --private".to_string()), ("Downloads".into(), "web --downloads".into())]);
        assert_eq!(actions(text, "private;", &["de".into()])[0].0, "Privates Fenster");
    }
}

pub(super) fn locale_candidates() -> Vec<String> {
    let lang = std::env::var("LC_MESSAGES")
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let lang = lang.split('.').next().unwrap_or("").to_string();
    let mut out = Vec::new();
    if !lang.is_empty() && lang != "C" {
        out.push(lang.clone());
        if let Some((short, _)) = lang.split_once('_') {
            out.push(short.to_string());
        }
    }
    out
}

/// Removes `%f`-style field codes from an `Exec` line.
pub fn clean_exec(exec: &str) -> String {
    let mut out = String::new();
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            match chars.next() {
                Some('%') => out.push('%'),
                _ => {}
            }
        } else {
            out.push(c);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Brackhorn's own apps, always present in the start menu.
fn builtin() -> Vec<App> {
    let app = |id: &str, name: &str, generic: &str, keywords: &[&str]| App {
        id: id.into(),
        name: name.into(),
        generic_name: Some(generic.into()),
        keywords: keywords.iter().map(|k| k.to_string()).collect(),
        exec: format!("brackhorn:{id}"),
        icon: Some(format!("brackhorn:{id}")),
        terminal: false,
        wm_class: Some(id.into()),
        can: Vec::new(),
        game: false,
    };
    vec![
        app("brackhorn-terminal", "Terminal", "Terminal emulator", &["terminal", "shell", "console", "command"]),
        app("brackhorn-files", "Files", "File manager", &["files", "folders", "explorer", "browse"]),
        app("brackhorn-calculator", "Calculator", "Calculator", &["calculator", "math", "calc"]),
        app("brackhorn-notepad", "Notepad", "Text editor", &["notepad", "text", "editor", "notes", "write"]),
        app("brackhorn-viewer", "Photos", "Image and PDF viewer", &["photos", "images", "pictures", "pdf", "viewer"]),
        app("brackhorn-videos", "Videos", "Video player", &["videos", "movies", "player", "media"]),
        app("brackhorn-music", "Music", "Music player", &["music", "audio", "songs", "player", "mp3"]),
        app("brackhorn-cadence", "Cadence", "Music streaming", &["cadence", "music", "spotify", "youtube", "stream", "playlist"]),
        app("brackhorn-archives", "Archives", "Archive manager", &["archive", "zip", "tar", "extract", "compress", "7z"]),
        app("brackhorn-screenshot", "Screenshot", "Capture your screen", &["screenshot", "capture", "screen", "snip"]),
        app("brackhorn-recorder", "Recorder", "Desktop video recorder", &["record", "screen", "capture", "webm", "video"]),
        app("brackhorn-monitor", "Task Manager", "System monitor", &["task", "manager", "monitor", "processes", "cpu", "memory", "performance"]),
        app("brackhorn-network", "Network", "Wi-Fi and network connections", &["network", "wifi", "wi-fi", "internet", "wireless"]),
        app("brackhorn-bluetooth", "Bluetooth", "Bluetooth devices", &["bluetooth", "pair", "headphones", "wireless"]),
        app("brackhorn-settings", "Settings", "All of this PC's settings", &["settings", "display", "hdr", "vrr", "wallpaper", "theme"]),
    ]
}

/// The name of a program that isn't in the menu and has windows all the same (NoDisplay): Windows programs that are only run once, for example.
pub fn hidden_name(app_id: &str) -> Option<String> {
    hidden_name_in(&data_dirs(), app_id)
}

fn hidden_name_in(dirs: &[PathBuf], app_id: &str) -> Option<String> {
    if app_id.is_empty() || app_id.contains('/') { return None; }
    let locale = locale_candidates();
    dirs.iter().find_map(|d| parse_entry(&d.join("applications").join(format!("{app_id}.desktop")), &locale)?.remove("Name")).filter(|n| !n.trim().is_empty())
}

pub fn discover() -> Vec<App> {
    let locale = locale_candidates();
    let desktops = current_desktops();
    // Earlier data dirs take precedence for the same desktop-file id.
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut apps = Vec::new();

    for dir in data_dirs() {
        let apps_dir = dir.join("applications");
        let mut stack = vec![apps_dir.clone()];
        while let Some(d) = stack.pop() {
            let Ok(read) = std::fs::read_dir(&d) else {
                continue;
            };
            for entry in read.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().and_then(|e| e.to_str()) != Some("desktop") {
                    continue;
                }
                let id = path
                    .strip_prefix(&apps_dir)
                    .ok()
                    .and_then(|p| p.to_str())
                    .map(|p| p.replace('/', "-"))
                    .unwrap_or_default();
                if seen.contains_key(&id) {
                    continue;
                }
                seen.insert(id.clone(), ());

                let Some(map) = parse_entry(&path, &locale) else {
                    continue;
                };
                if map.get("Type").map(String::as_str) != Some("Application") {
                    continue;
                }
                let truthy = |k: &str| map.get(k).is_some_and(|v| v == "true");
                if truthy("NoDisplay") || truthy("Hidden") {
                    continue;
                }
                let list = |k: &str| -> Vec<String> {
                    map.get(k)
                        .map(|v| {
                            v.split(';')
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_ascii_lowercase())
                                .collect()
                        })
                        .unwrap_or_default()
                };
                let only = list("OnlyShowIn");
                if !only.is_empty() && !only.iter().any(|d| desktops.contains(d)) {
                    continue;
                }
                let not = list("NotShowIn");
                if not.iter().any(|d| desktops.contains(d)) {
                    continue;
                }
                // Brackhorn is self-contained: KDE's apps and helpers stay out of the menu.
                if is_kde(&id, &list("Categories"), &only) {
                    continue;
                }
                let (Some(name), Some(exec)) = (map.get("Name"), map.get("Exec")) else {
                    continue;
                };
                apps.push(App {
                    id: id.trim_end_matches(".desktop").to_string(),
                    name: name.clone(),
                    generic_name: map.get("GenericName").cloned(),
                    keywords: list("Keywords"),
                    exec: clean_exec(exec),
                    icon: map.get("Icon").cloned(),
                    terminal: truthy("Terminal"),
                    game: list("Categories").iter().any(|c| c == "game") && !id.to_lowercase().contains("steam.desktop"),
                    wm_class: map.get("StartupWMClass").map(|s| s.to_ascii_lowercase()),
                    can: if map.contains_key("Actions") { std::fs::read_to_string(&path).map(|t| actions(&t, map["Actions"].as_str(), &locale)).unwrap_or_default() } else { Vec::new() },
                });
            }
        }
    }
    merge_builtin(&mut apps);
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

// Native entries have canonical ids and built-in launch handling. Installed
// .desktop files register those same apps for other desktops, not extra menu
// entries inside Brackhorn. Keep the built-in metadata and merge by identity.
/// Brackhorn OS's older apps carry this in front of their ids. One that does what a built-in app does isn't shown twice;
/// Settings is, until every page of the older one is in the built-in one.
const OLDER: &str = "hearth-";

fn is_older_twin(app: &App, native: &App) -> bool {
    app.id.starts_with(OLDER) && native.id != "brackhorn-settings" && app.name.eq_ignore_ascii_case(&native.name)
}

/// Our own apps go by what they are: Notes, not Brackhorn Notes (the owner, Dec 31, 2026). The older Settings has to differ from the one there is now
/// for as long as both are in the menu.
fn plain_name(app: &mut App) {
    if app.id == "hearth-settings" {
        app.name = "Older settings".into();
        return;
    }
    if !(app.id.starts_with(OLDER) || app.id.starts_with("brackhorn-")) { return; }
    for brand in ["Brackhorn ", "Hearth "] {
        let Some(rest) = app.name.strip_prefix(brand) else { continue };
        let rest = rest.trim_start_matches('(').trim_end_matches(')');
        let mut letters = rest.chars();
        if let Some(first) = letters.next() { app.name = first.to_uppercase().chain(letters).collect(); }
        return;
    }
}

fn merge_builtin(apps: &mut Vec<App>) {
    let native = builtin();
    apps.iter_mut().for_each(plain_name);
    for app in apps.iter_mut() {
        if let Some(name) = super::icons::our_picture(&app.id) { app.icon = Some(format!("brackhorn:{name}")); }
    }
    apps.retain(|app| !native.iter().any(|builtin| builtin.id == app.id || is_older_twin(app, builtin)));
    apps.extend(native);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn our_apps_go_by_what_they_are() {
        let named = |id: &str, name: &str| {
            let mut a = builtin().remove(0);
            (a.id, a.name) = (id.into(), name.into());
            plain_name(&mut a);
            a.name
        };
        assert_eq!(named("hearth-notes", "Brackhorn Notes"), "Notes");
        assert_eq!(named("hearth-store-part-hearth-forge-app", "Hearth Forge"), "Forge");
        assert_eq!(named("hearth-store-command-center", "Hearth AI Command Center"), "AI Command Center");
        assert_eq!(named("hearth-join", "Brackhorn (game invites)"), "Game invites");
        assert_eq!(named("hearth-settings", "Brackhorn Settings"), "Older settings");
        assert_eq!(named("org.example.Hearth", "Hearth Stone"), "Hearth Stone", "somebody else's keeps its name");
    }

    #[test]
    fn a_program_that_stays_out_of_the_menu_has_its_name() {
        let dir = std::env::temp_dir().join(format!("brackhorn-hidden-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("applications")).unwrap();
        std::fs::write(dir.join("applications/windows.sketcher.desktop"), "[Desktop Entry]\nType=Application\nName=Sketcher\nNoDisplay=true\nExec=true\n").unwrap();
        let named = |id: &str| hidden_name_in(std::slice::from_ref(&dir), id);
        assert_eq!(named("windows.sketcher").as_deref(), Some("Sketcher"));
        assert_eq!((named("windows.other"), named(""), named("../applications/windows.sketcher")), (None, None, None));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_built_in_app_has_a_picture() {
        for app in builtin() { assert!(crate::ui::icons::our_picture(&app.id).is_some(), "{}", app.id); }
    }

    #[test]
    fn installed_native_launchers_merge_with_builtins_without_losing_other_apps() {
        let mut apps = builtin();
        // Installed desktop files can use different names, icons and Exec paths.
        for app in &mut apps {
            app.name = format!("Installed {}", app.name);
            app.exec = format!("/usr/bin/{}", app.id);
            app.icon = Some("system-icon".into());
        }
        let mut firefox = apps[0].clone();
        firefox.id = "firefox".into(); firefox.name = "Firefox".into(); firefox.exec = "firefox".into();
        apps.push(firefox);
        merge_builtin(&mut apps);
        merge_builtin(&mut apps);
        for native in builtin() {
            let matches: Vec<_> = apps.iter().filter(|a| a.id == native.id).collect();
            assert_eq!(matches.len(), 1, "duplicate native app: {}", native.id);
            assert_eq!(matches[0].exec, native.exec);
            assert_eq!(matches[0].icon, native.icon);
        }
        assert_eq!(apps.iter().filter(|a| a.id == "firefox").count(), 1);
        assert_eq!(apps.len(), builtin().len() + 1);
    }
}

#[cfg(test)]
mod twin_tests {
    use super::*;

    #[test]
    fn an_older_app_that_does_the_same_is_not_shown_twice() {
        let native = builtin();
        let like = |id: &str, name: &str| App { id: id.into(), name: name.into(), exec: id.into(), ..native[0].clone() };
        let mut apps = vec![like("hearth-calculator", "Calculator"), like("hearth-settings", "Settings"),
            like("hearth-forge", "Forge"), like("org.gnome.Calculator", "Calculator")];
        merge_builtin(&mut apps);
        let has = |id: &str| apps.iter().any(|a| a.id == id);
        assert!(!has("hearth-calculator"), "ours twice");
        assert!(has("hearth-settings") && has("hearth-forge"), "nothing else may go");
        assert!(has("org.gnome.Calculator"), "an app the person installed stays");
        assert!(has("brackhorn-calculator"));
    }
}

fn is_kde(id: &str, categories: &[String], only_show_in: &[String]) -> bool {
    let id = id.to_ascii_lowercase();
    id.starts_with("org.kde.")
        || id.starts_with("kde-")
        || id.starts_with("kcm_")
        || matches!(id.trim_end_matches(".desktop"), "systemsettings" | "kdesystemsettings" | "plasma-discover")
        || categories.iter().any(|c| c == "kde")
        || only_show_in.iter().any(|d| d == "kde")
}

/// Scores how well `app` matches `query`; `None` if it doesn't match.
pub fn match_score(app: &App, query: &str) -> Option<u32> {
    if query.is_empty() {
        return Some(0);
    }
    let q = query.to_lowercase();
    let name = app.name.to_lowercase();
    if name.starts_with(&q) {
        return Some(100);
    }
    if name.split_whitespace().any(|w| w.starts_with(&q)) {
        return Some(80);
    }
    if name.contains(&q) {
        return Some(60);
    }
    if app.id.to_lowercase().contains(&q) {
        return Some(40);
    }
    if app
        .generic_name
        .as_ref()
        .is_some_and(|g| g.to_lowercase().contains(&q))
    {
        return Some(30);
    }
    if app.keywords.iter().any(|k| k.starts_with(&q)) {
        return Some(20);
    }
    // Subsequence match as a last resort ("ffx" → "Firefox").
    let mut it = name.chars();
    if q.chars().all(|c| it.any(|n| n == c)) {
        return Some(10);
    }
    None
}
