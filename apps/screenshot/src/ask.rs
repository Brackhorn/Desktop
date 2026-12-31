//! Asking the desktop for a picture: a line with where it goes and one with what of, and what it says back beside the picture.

use std::{fs, os::unix::ffi::OsStrExt, path::{Path, PathBuf}, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode { Part, Window, Screen, Long }

impl Mode {
    pub const ALL: [Mode; 4] = [Mode::Part, Mode::Window, Mode::Screen, Mode::Long];
    pub const NAMES: [&'static str; 4] = ["A part", "Window", "Screen", "Long page"];
    fn word(self) -> &'static str { match self { Mode::Part => "selection", Mode::Window => "window", Mode::Screen => "full", Mode::Long => "long" } }
    /// What its picture is called.
    pub fn called(self) -> &'static str { match self { Mode::Part => "Picture of a part", Mode::Window => "Picture of a window", Mode::Screen => "Picture of the screen", Mode::Long => "Picture of a long page" } }
}

pub fn folder() -> PathBuf {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let dirs = fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    let named = dirs.lines().find_map(|l| l.strip_prefix("XDG_PICTURES_DIR=")).map(|v| PathBuf::from(v.trim_matches('"').replace("$HOME", &home.to_string_lossy())));
    std::env::var_os("XDG_PICTURES_DIR").map(PathBuf::from).or(named).filter(|p| p.is_absolute()).unwrap_or_else(|| home.join("Pictures")).join("Screenshots")
}

/// "Picture of a part, Dec 31 9.40 PM.png", or with a number when that's there.
pub fn new_path(folder: &Path, mode: Mode, now: &str) -> PathBuf {
    (1..).map(|n| folder.join(if n == 1 { format!("{}, {now}.png", mode.called()) } else { format!("{}, {now} {n}.png", mode.called()) })).find(|p| !p.exists()).unwrap()
}

/// How a picture is called in the title bar: "Picture of a part, 9:40 PM" when it's from today.
pub fn title(path: &Path, today: &str) -> String {
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some((what, when)) = stem.split_once(", ").filter(|(w, _)| w.starts_with("Picture of ")) else { return stem };
    let when = when.strip_prefix(today).map(str::trim_start).unwrap_or(when);
    format!("{what}, {}", when.replacen('.', ":", 1))
}

fn state_dir() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")).join("brackhorn")
}

fn request_path() -> Result<PathBuf, String> {
    let socket = std::env::var_os("WAYLAND_DISPLAY").ok_or("There's no desktop to take a picture of")?;
    let name = Path::new(&socket).file_name().unwrap_or(&socket).to_os_string();
    let key: String = name.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    Ok(state_dir().join(format!("screenshot-request-{key}")))
}

fn request_text(path: &Path, mode: Mode) -> Result<String, String> {
    let text = path.to_str().ok_or("The folder for pictures has a name that can't be used")?;
    if !path.is_absolute() || text.contains(['\n', '\r']) { return Err("The folder for pictures has a name that can't be used".into()); }
    Ok(format!("{text}\n{}\n", mode.word()))
}

pub fn ask(path: &Path, mode: Mode) -> Result<(), String> {
    let (text, request) = (request_text(path, mode)?, request_path()?);
    let said = |e: std::io::Error| e.to_string();
    fs::create_dir_all(state_dir()).map_err(said)?;
    fs::create_dir_all(path.parent().ok_or("There's no folder for pictures")?).map_err(said)?;
    let temp = request.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, text).map_err(said)?;
    fs::rename(&temp, &request).map_err(|e| { let _ = fs::remove_file(&temp); e.to_string() })
}

pub fn status_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".status");
    PathBuf::from(name)
}

#[derive(Debug, PartialEq)]
pub enum Said { Nothing, Choosing, Saved, Cancelled, Error(String) }

/// Once the desktop has answered, choosing may take as long as it takes.
pub fn said(text: &str, waited: Duration, answered: bool) -> Said {
    match text.lines().next() {
        Some("saved") => Said::Saved,
        Some("cancelled") => Said::Cancelled,
        Some("error") => Said::Error(text.lines().nth(1).filter(|l| !l.trim().is_empty()).unwrap_or("It didn't work").into()),
        Some("selecting") => Said::Choosing,
        _ if !answered && waited >= Duration::from_secs(10) => Said::Error("The desktop doesn't answer. Try it again.".into()),
        _ => Said::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_titles() {
        let p = new_path(Path::new("/nowhere"), Mode::Part, "Dec 31 9.40 PM");
        assert_eq!(p, Path::new("/nowhere/Picture of a part, Dec 31 9.40 PM.png"));
        assert_eq!(title(&p, "Dec 31"), "Picture of a part, 9:40 PM");
        assert_eq!(title(&p, "Jan 1"), "Picture of a part, Dec 31 9:40 PM");
        assert_eq!(title(Path::new("/a/Red Road, v1.2.png"), "Jan 1"), "Red Road, v1.2");
    }

    #[test]
    fn asking_and_answers() {
        assert_eq!(Mode::ALL.map(|m| request_text(Path::new("/tmp/a 'b'.png"), m).unwrap()), ["selection", "window", "full", "long"].map(|w| format!("/tmp/a 'b'.png\n{w}\n")));
        assert!(request_text(Path::new("a.png"), Mode::Part).is_err() && request_text(Path::new("/tmp/a\nb.png"), Mode::Part).is_err());
        let late = Duration::from_secs(600);
        assert!(matches!(said("", late, false), Said::Error(_)));
        assert_eq!([said("selecting", late, false), said("", late, true), said("saved\n", late, true), said("cancelled", late, true)], [Said::Choosing, Said::Nothing, Said::Saved, Said::Cancelled]);
        assert_eq!(said("error\nThe disk is full", late, true), Said::Error("The disk is full".into()));
    }
}
