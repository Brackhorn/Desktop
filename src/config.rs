//! User configuration, loaded from `~/.config/brackhorn/config.toml`.

use std::{collections::{BTreeMap, HashMap}, path::PathBuf};

use serde::{Deserialize, Serialize};
use tracing::{info, warn};

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Config {
    pub appearance: Appearance,
    pub input: Input,
    pub time: Time,
    pub access: Access,
    pub apps: Apps,
    pub comfort: Comfort,
    pub recorder: Recorder,
    pub bar: Bar,
    pub start: crate::start::Start,
    /// Shortcuts the person changed: what it does, and its keys (`super+shift+h`).
    pub shortcuts: BTreeMap<String, String>,
    /// Per-connector display settings, keyed by connector name (e.g. `DP-1`).
    pub display: HashMap<String, Display>,
    pub workspaces: usize,
    /// Commands run once when the session starts.
    pub autostart: Vec<String>,
    /// Desktop-file ids (e.g. `org.mozilla.firefox`) pinned as start menu tiles.
    pub pinned: Vec<String>,
    /// Desktop-file ids pinned to the taskbar, in order. `None` = defaults.
    pub taskbar: Option<Vec<String>>,
    /// Run X11 apps at native resolution and tell them the real DPI, instead of
    /// upscaling them (blurry). Turn off for old apps that can't scale.
    pub xwayland_native_scaling: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            input: Input::default(),
            time: Time::default(),
            access: Access::default(),
            apps: Apps::default(),
            comfort: Comfort::default(),
            recorder: Recorder::default(),
            bar: Bar::default(),
            start: Default::default(),
            shortcuts: BTreeMap::new(),
            display: HashMap::new(),
            workspaces: 4,
            autostart: Vec::new(),
            pinned: Vec::new(),
            taskbar: None,
            xwayland_native_scaling: true,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Appearance {
    /// Wallpaper image. The Material You palette is derived from it unless `accent` is set.
    pub wallpaper: Option<PathBuf>,
    /// Seed colour as `#rrggbb`; overrides wallpaper extraction.
    pub accent: Option<String>,
    /// `tonal-spot` (default), `vibrant`, `expressive`, `neutral`, `fidelity`, `content`, `monochrome`.
    pub scheme: String,
    pub dark: bool,
    /// Dark from sunset to sunrise, light by day.
    pub by_the_sun: bool,
    /// How much of what's behind shows through the bar and the menus, in percent (0 to 60).
    pub see_through: u32,
    /// Window, menu and workspace animations.
    pub animations: bool,
    /// With animations on: windows and menus only fade, and quicker; nothing glides.
    pub less_motion: bool,
    pub corner_radius: f32,
    pub font: Option<String>,
    pub icon_theme: Option<String>,
    /// GNOME's Adwaita by default; other installed XCursor themes can be selected.
    /// Former Brackhorn/Breeze defaults migrate to Adwaita at startup.
    pub cursor_theme: Option<String>,
    pub cursor_size: u32,
    /// Write the palette to GTK/Qt colour files (see README) so apps follow the theme.
    pub export_app_colors: bool,
}

/// The picture a new desktop starts with, when it is installed.
const DEFAULT_WALLPAPER: &str = "/usr/share/brackhorn/wallpaper.jpg";

impl Default for Appearance {
    fn default() -> Self {
        Self {
            wallpaper: Some(PathBuf::from(DEFAULT_WALLPAPER)).filter(|p| p.exists()),
            accent: Some("#F7630C".into()),
            scheme: "tonal-spot".into(),
            dark: true,
            by_the_sun: false,
            see_through: 0,
            animations: true,
            less_motion: false,
            corner_radius: 12.0,
            font: None,
            icon_theme: None,
            cursor_theme: Some(crate::cursor::DEFAULT_THEME.into()),
            cursor_size: 24,
            export_app_colors: false,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Input {
    pub keyboard_layout: String,
    pub keyboard_variant: String,
    pub keyboard_options: Option<String>,
    /// Other layouts to type in ("de", "de neo"); Alt and Shift goes to the next one.
    pub more_layouts: Vec<String>,
    pub repeat_delay: i32,
    pub repeat_rate: i32,
    pub natural_scroll: bool,
    pub tap_to_click: bool,
    /// libinput pointer acceleration in [-1, 1].
    pub pointer_accel: f64,
    /// `adaptive` or `flat`.
    pub accel_profile: String,
    /// Multiplies how far each wheel notch or touchpad swipe scrolls apps.
    pub scroll_speed: f64,
    /// The right button is the main one.
    pub left_handed: bool,
    /// A controller moves the pointer and presses keys while no game is in front.
    pub controller: bool,
    /// How many times as fast its stick moves the pointer, 0.2 to 3.
    pub controller_speed: f64,
}

impl Default for Input {
    fn default() -> Self {
        Self {
            keyboard_layout: String::new(),
            keyboard_variant: String::new(),
            keyboard_options: None,
            more_layouts: Vec::new(),
            repeat_delay: 300,
            repeat_rate: 30,
            natural_scroll: false,
            tap_to_click: true,
            pointer_accel: 0.0,
            accel_profile: "adaptive".into(),
            scroll_speed: 1.0,
            left_handed: false,
            controller: true,
            controller_speed: 1.0,
        }
    }
}

impl Input {
    /// The layouts, their variants and the options, the way xkb wants them.
    pub fn xkb(&self) -> (String, String, Option<String>) {
        if self.more_layouts.is_empty() { return (self.keyboard_layout.clone(), self.keyboard_variant.clone(), self.keyboard_options.clone()); }
        let first = if self.keyboard_layout.is_empty() { std::env::var("XKB_DEFAULT_LAYOUT").ok().filter(|l| !l.is_empty()).unwrap_or_else(|| "us".into()) } else { self.keyboard_layout.clone() };
        let (mut layout, mut variant) = (first, self.keyboard_variant.clone());
        for m in &self.more_layouts {
            let (l, v) = m.split_once(' ').unwrap_or((m, ""));
            layout += &format!(",{l}");
            variant += &format!(",{v}");
        }
        let switch = "grp:alt_shift_toggle";
        let options = match &self.keyboard_options { Some(o) if o.contains("grp:") => o.clone(), Some(o) if !o.is_empty() => format!("{o},{switch}"), _ => switch.into() };
        (layout, variant, Some(options))
    }
}

/// Easier to see and to type.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Access {
    /// How big text is, in percent (100 to 130).
    pub text: u32,
    /// Super and plus zooms in.
    pub zoom: bool,
    /// Clear lines around everything, and text at its strongest.
    pub contrast: bool,
    /// Shift, Ctrl and Alt count for the next key when they're tapped.
    pub one_key: bool,
    /// The colors that are hard to tell apart, moved to where they aren't.
    pub colors: Colors,
    /// The screen lights up for a moment when a sound calls.
    pub flash: bool,
    /// The keyboard on the screen comes up when a finger taps where text goes.
    pub keyboard: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Colors {
    #[default]
    None,
    /// Red and green look alike.
    Green,
    /// They do, and red looks dark too.
    Red,
    /// Blue and green, yellow and pink.
    Blue,
    /// No colors at all.
    Gray,
}

impl Default for Access {
    fn default() -> Self { Self { text: 100, zoom: true, contrast: false, one_key: false, colors: Colors::None, flash: false, keyboard: true } }
}

static CONTRAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_contrast(on: bool) { CONTRAST.store(on, std::sync::atomic::Ordering::Relaxed); }
pub fn contrast() -> bool { CONTRAST.load(std::sync::atomic::Ordering::Relaxed) }

/// How times are written, and what day a week starts on.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Time {
    /// 19:05 and not 7:05 PM.
    pub hours_24: bool,
    /// Weeks start on Monday and not on Sunday.
    pub monday: bool,
}

static HOURS_24: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_hours_24(on: bool) { HOURS_24.store(on, std::sync::atomic::Ordering::Relaxed); }

static MONDAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn set_monday(on: bool) { MONDAY.store(on, std::sync::atomic::Ordering::Relaxed); }
pub fn monday() -> bool { MONDAY.load(std::sync::atomic::Ordering::Relaxed) }

/// A time's format, the way this person reads it: from one with "%-I:%M %p" in it.
pub fn hours(format: &str) -> String {
    if HOURS_24.load(std::sync::atomic::Ordering::Relaxed) { format.replace("%-I:%M %p", "%H:%M").replace("%-I:%M", "%H:%M") } else { format.into() }
}

/// The side of the screen the bar is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

/// How big the bar and what's on it are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Size {
    Small,
    #[default]
    Normal,
    Big,
}

/// Which icons have their name beside them, when there's room.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Names {
    #[default]
    Never,
    Open,
    Always,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(default)]
pub struct Bar {
    pub edge: Edge,
    /// Away until the pointer goes to that side of the screen.
    pub hide: bool,
    /// Everything that's pressed in the middle instead of at the start.
    pub middle: bool,
    pub size: Size,
    pub names: Names,
    /// One button for all the windows of an app, or one for each.
    pub together: bool,
    /// A bar on each screen, with what's on that screen, or only on the main one.
    pub every_screen: bool,
    /// It stays on its side of the screen when it's pulled.
    pub lock: bool,
    pub search: bool,
    /// The button that shows all windows.
    pub windows: bool,
    pub meters: bool,
    pub seconds: bool,
    pub bell: bool,
    /// The on-screen keyboard's button, also where there's no touchscreen.
    pub keyboard: bool,
    /// The very end of the bar shows the desktop.
    pub end: bool,
    /// Small pictures of an app's windows while the pointer rests on it.
    pub pictures: bool,
    /// Numbers and progress on the icons.
    pub numbers: bool,
}

impl Default for Bar {
    fn default() -> Self {
        Self { edge: Edge::Bottom, hide: false, middle: false, size: Size::Normal, names: Names::Never, together: true, every_screen: true, lock: true,
            search: true, windows: true, meters: true, seconds: false, bell: true, keyboard: false, end: true, pictures: true, numbers: true }
    }
}

/// Keeping the last while of what was on the screen, to save when something happened.
#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Recorder {
    pub replay: bool,
    pub replay_seconds: u32,
}

impl Default for Recorder {
    fn default() -> Self { Self { replay: false, replay_seconds: 60 } }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Comfort {
    /// Warmer colors from sunset to sunrise.
    pub night_light: bool,
    /// Notifications don't pop up: they wait on the bell.
    pub quiet: bool,
    /// The screens go off after this long without anybody; 0 is never.
    pub screen_off_minutes: u32,
    /// The PC goes to sleep after this long without anybody; 0 is never.
    pub sleep_minutes: u32,
    /// Waking up shows the lock screen.
    pub lock_after_sleep: bool,
    /// The screen locks when it goes off by itself.
    pub lock_when_away: bool,
    /// What a tap on the PC's power button does.
    pub power_button: PowerButton,
    /// The log says more until this moment (seconds since 1970); 0 is not at all.
    pub log_more_until: u64,
    /// When the home server's screen comes up.
    pub server_screen: ServerScreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum ServerScreen {
    /// When it's opened.
    #[default]
    Ask,
    /// Also when nobody touched anything for a while; it goes when somebody does.
    Away,
    /// When the desktop starts, and again when nobody's here.
    Always,
}

impl Default for Comfort {
    fn default() -> Self {
        Self { night_light: false, quiet: false, screen_off_minutes: 15, sleep_minutes: 0, lock_after_sleep: true, lock_when_away: false, power_button: PowerButton::Sleep, log_more_until: 0, server_screen: ServerScreen::Ask }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PowerButton {
    #[default]
    Sleep,
    Off,
    Ask,
    Nothing,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Apps {
    pub terminal: Option<String>,
    pub browser: Option<String>,
    pub files: Option<String>,
}

impl Default for Apps {
    fn default() -> Self {
        Self {
            terminal: None,
            browser: None,
            files: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum VrrMode {
    Off,
    On,
    /// Enable VRR only while a fullscreen window is shown (games, video).
    #[default]
    Auto,
}

impl VrrMode {
    /// The quick toggle: games-only VRR or none. "Always" (VRR on the
    /// desktop too, which flickers on OLEDs) is only offered in Settings.
    pub fn next(self) -> Self {
        match self {
            VrrMode::Auto => VrrMode::Off,
            VrrMode::On | VrrMode::Off => VrrMode::Auto,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            VrrMode::Off => "off",
            VrrMode::On => "always on",
            VrrMode::Auto => "auto (fullscreen)",
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(default)]
pub struct Display {
    /// `WIDTHxHEIGHT` or `WIDTHxHEIGHT@HZ`.
    pub mode: Option<String>,
    /// Output scale; `0` picks one from the pixel density.
    pub scale: f64,
    pub vrr: VrrMode,
    pub hdr: bool,
    /// Brightness of SDR white in HDR mode, in nits.
    pub sdr_white_nits: f32,
    /// Override the panel peak brightness reported by EDID, in nits.
    pub peak_nits: Option<f32>,
    /// Built-in panel backlight level (0..1), re-applied on connect; unset
    /// leaves whatever the system restored at boot.
    pub brightness: Option<f32>,
    pub position: Option<(i32, i32)>,
    pub enabled: bool,
}

impl Default for Display {
    fn default() -> Self {
        Self {
            mode: None,
            scale: 0.0,
            vrr: VrrMode::Auto,
            hdr: false,
            sdr_white_nits: 203.0,
            peak_nits: None,
            brightness: None,
            position: None,
            enabled: true,
        }
    }
}

impl Display {
    /// Parses `mode` into (width, height, refresh in Hz).
    pub fn parsed_mode(&self) -> Option<(u16, u16, Option<f64>)> {
        let mode = self.mode.as_deref()?;
        let (size, hz) = match mode.split_once('@') {
            Some((size, hz)) => (size, hz.trim_end_matches("Hz").parse().ok()),
            None => (mode, None),
        };
        let (w, h) = size.split_once('x')?;
        Some((w.trim().parse().ok()?, h.trim().parse().ok()?, hz))
    }
}

pub fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".config"))
        .join("brackhorn")
}

pub fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(".local/state"))
        .join("brackhorn")
}

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

pub fn expand_home(path: &std::path::Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home().join(rest),
        Err(_) => path.to_path_buf(),
    }
}

fn beside(path: &std::path::Path, end: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".");
    name.push(end);
    name.into()
}

/// The whole file or none of it, whatever happens meanwhile; what was there before (when it can be read) is kept as `.bak`.
fn write_whole(path: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    // (a settings file that's a link, as people with their own dotfiles have, stays one)
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let before = std::fs::read_to_string(&path).ok();
    if before.as_deref() == Some(text) {
        return Ok(());
    }
    if before.is_some_and(|b| toml::from_str::<Config>(&b).is_ok()) {
        let _ = std::fs::copy(&path, beside(&path, "bak"));
    }
    let temp = beside(&path, "new");
    let mut file = std::fs::File::create(&temp)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&temp, &path)
}

#[cfg(test)]
mod file_tests {
    use super::*;

    #[test]
    fn more_layouts_come_after_the_first() {
        let plain = Input { keyboard_layout: "us".into(), ..Input::default() };
        assert_eq!(plain.xkb(), ("us".into(), String::new(), None));
        let two = Input { more_layouts: vec!["de neo".into(), "fr".into()], keyboard_options: Some("caps:escape".into()), ..plain };
        assert_eq!(two.xkb(), ("us,de,fr".into(), ",neo,".into(), Some("caps:escape,grp:alt_shift_toggle".into())));
    }

    #[test]
    fn a_broken_settings_file_costs_nothing() {
        let dir = std::env::temp_dir().join(format!("brackhorn-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.toml");
        let with = |n: usize| toml::to_string_pretty(&Config { workspaces: n, ..Config::default() }).unwrap();
        write_whole(&path, &with(2)).unwrap();
        write_whole(&path, &with(3)).unwrap();
        assert_eq!(Config::read_from(&path).workspaces, 3);
        std::fs::write(&path, "workspaces = [cut o").unwrap();
        assert_eq!(Config::read_from(&path).workspaces, 2, "the copy from before");
        assert!(std::fs::read_to_string(beside(&path, "broken")).unwrap().contains("cut o"));
        write_whole(&path, &with(5)).unwrap();
        assert_eq!(toml::from_str::<Config>(&std::fs::read_to_string(beside(&path, "bak")).unwrap()).unwrap().workspaces, 2, "a broken file never becomes the copy");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

impl Config {
    pub fn path() -> PathBuf {
        if crate::session::is_greeter() {
            // The login screen wears the theme the desktop left for it.
            return PathBuf::from(crate::ui::greeter::SHARED_DIR).join("greeter.toml");
        }
        config_dir().join("config.toml")
    }

    pub fn load() -> Self {
        let path = Self::path();
        let mut config = Self::read_from(&path);
        config.workspaces = config.workspaces.clamp(1, 10);
        if let Some(wallpaper) = &config.appearance.wallpaper {
            config.appearance.wallpaper = Some(expand_home(wallpaper));
        }
        config
    }

    /// The file, or the copy kept from before the last change when the file can't be read. One that can't be read is put
    /// aside (`.broken`), never written over.
    fn read_from(path: &std::path::Path) -> Self {
        let backup = beside(path, "bak");
        for file in [path, backup.as_path()] {
            match std::fs::read_to_string(file) {
                Ok(text) => match toml::from_str::<Config>(&text) {
                    Ok(config) => {
                        info!(?file, "loaded config");
                        return config;
                    }
                    Err(err) => {
                        warn!(?file, "this settings file can't be read: {err}");
                        if file == path {
                            let _ = std::fs::copy(path, beside(path, "broken"));
                        }
                    }
                },
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(err) => warn!(?file, "couldn't open the settings file: {err}"),
            }
        }
        info!(?path, "no config file, using defaults");
        Config::default()
    }

    /// Writes the config back to disk (used by the Settings app).
    pub fn save(&self) {
        if crate::session::is_greeter() {
            return;
        }
        if crate::session::is_session() {
            self.share_with_greeter();
        }
        let _ = std::fs::create_dir_all(config_dir());
        match toml::to_string_pretty(self) {
            Ok(text) => {
                let text = format!("# Brackhorn configuration (edited by Brackhorn Settings).\n\n{text}");
                if let Err(err) = write_whole(&Self::path(), &text) {
                    warn!("failed to save config: {err}");
                }
            }
            Err(err) => warn!("failed to serialize config: {err}"),
        }
    }

    /// Leaves the look (colours, wallpaper, displays) where the login screen can
    /// read it, if the installer created the shared directory for us.
    pub fn share_with_greeter(&self) {
        let dir = std::path::Path::new(crate::ui::greeter::SHARED_DIR);
        if !dir.is_dir() {
            return;
        }
        if let Err(err) = self.write_greeter_theme(dir) {
            warn!("couldn't share the theme with the login screen: {err}");
        }
    }

    fn write_greeter_theme(&self, dir: &std::path::Path) -> std::io::Result<()> {
        let mut shared = self.clone();
        shared.autostart.clear();
        if let Some(src) = &self.appearance.wallpaper {
            let src = src.as_path();
            let ext = src.extension().and_then(|e| e.to_str()).unwrap_or("img");
            let dst = dir.join(format!("wallpaper.{ext}"));
            // Copy only when it changed: wallpapers can be large.
            let same = std::fs::metadata(src)
                .and_then(|a| std::fs::metadata(&dst).map(|b| (a, b)))
                .is_ok_and(|(a, b)| a.len() == b.len() && a.modified().ok() <= b.modified().ok());
            if same || std::fs::copy(src, &dst).is_ok() {
                shared.appearance.wallpaper = Some(dst);
            } else {
                shared.appearance.wallpaper = None;
            }
        }
        let text = toml::to_string_pretty(&shared).map_err(std::io::Error::other)?;
        let path = dir.join("greeter.toml");
        let tmp = dir.join(format!("greeter-{}.toml.tmp", std::process::id()));
        let result = std::fs::write(&tmp, &text).and_then(|_| std::fs::rename(&tmp, &path));
        if let Err(error) = result {
            let _ = std::fs::remove_file(&tmp);
            if error.kind() != std::io::ErrorKind::PermissionDenied {
                return Err(error);
            }
            // Packaged desktops may provide a root-owned shared directory
            // with an existing user-writable config. Update that file without
            // requiring permission to create or rename its directory entries.
            // Do not create a file or change its ownership/permissions here.
            use std::io::Write;
            let mut file = std::fs::OpenOptions::new().write(true).truncate(true).open(&path)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        Ok(())
    }

    pub fn display(&self, connector: &str) -> Display {
        self.display.get(connector).cloned().unwrap_or_default()
    }

    /// Brackhorn's own terminal unless the user configured another.
    pub fn terminal(&self) -> String {
        self.apps
            .terminal
            .clone()
            .or_else(|| brackhorn_binary("brackhorn-terminal"))
            .unwrap_or_else(|| "brackhorn-terminal".into())
    }

    pub fn browser(&self) -> String {
        self.apps
            .browser
            .clone()
            .unwrap_or_else(|| "xdg-open https://".into())
    }

    /// Brackhorn's own file manager unless the user configured another.
    pub fn files(&self) -> String {
        self.apps
            .files
            .clone()
            .or_else(|| brackhorn_binary("brackhorn-files"))
            .unwrap_or_else(|| "brackhorn-files".into())
    }
}

/// Path of one of Brackhorn's own programs, installed next to the compositor.
pub fn brackhorn_binary(name: &str) -> Option<String> {
    // Next to the running compositor first, then the per-user install
    // (~/.local/bin is not on the session PATH).
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name)));
    let user = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/bin").join(name));
    [beside, user].into_iter().flatten().find(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned())
}

pub fn first_installed(candidates: &[&str]) -> Option<String> {
    let path = std::env::var_os("PATH")?;
    candidates
        .iter()
        .find(|name| std::env::split_paths(&path).any(|dir| dir.join(name).is_file()))
        .map(|name| name.to_string())
}

const DEFAULT_CONFIG: &str = include_str!("../config/default.toml");

/// Writes the commented default config if the user has none yet.
pub fn ensure_config_file() {
    let path = Config::path();
    if !path.exists() {
        let _ = std::fs::create_dir_all(config_dir());
        let _ = std::fs::write(&path, DEFAULT_CONFIG);
    }
}

#[cfg(test)]
mod greeter_theme_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn selected_swatch_reaches_greeter_with_a_readonly_shared_directory() {
        for readonly in [false, true] {
            let dir = std::env::temp_dir().join(format!("brackhorn-greeter-test-{}-{readonly}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("greeter.toml"), "[appearance]\naccent = '#69a9ff'\n").unwrap();
            if readonly {
                std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
            }
            let mut config = Config::default();
            config.autostart = vec!["must-not-run-at-login".into()];
            for (accent, dark) in [("#f7630c", true), ("#0078d7", false), ("#ff00ff", true)] {
                config.appearance.accent = Some(accent.into());
                config.appearance.dark = dark;
                let result = config.write_greeter_theme(&dir);
                // Restore permissions even if the write fails, for cleanup.
                if result.is_err() {
                    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
                }
                result.unwrap();
                let shared: Config = toml::from_str(&std::fs::read_to_string(dir.join("greeter.toml")).unwrap()).unwrap();
                assert_eq!(shared.appearance.accent.as_deref(), Some(accent));
                assert_eq!(shared.appearance.dark, dark);
                assert!(shared.autostart.is_empty());
            }
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
}
