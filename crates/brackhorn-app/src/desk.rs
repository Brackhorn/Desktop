//! Asking the desktop for a change, as Settings does.

use std::{io::{BufRead, BufReader, Write}, os::unix::net::UnixStream, path::PathBuf, time::Duration};

fn path() -> Option<PathBuf> {
    let display = std::env::var("WAYLAND_DISPLAY").ok()?;
    let name = PathBuf::from(display).file_name()?.to_string_lossy().into_owned();
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(format!("brackhorn-{name}.settings")))
}

/// Sets something, like "wallpaper". It says what went wrong. Not on the window's own thread: it waits for the answer.
pub fn set(what: &str, value: &str) -> Result<(), String> { set_to(what, value.into()) }

/// The same for a switch or a number.
pub fn set_to(what: &str, value: serde_json::Value) -> Result<(), String> {
    let silent = || "The desktop doesn't answer.".to_string();
    let mut line = path().and_then(|p| UnixStream::connect(p).ok()).ok_or_else(silent)?;
    line.write_all((serde_json::json!({ "set": what, "value": value }).to_string() + "\n").as_bytes()).map_err(|_| silent())?;
    let _ = line.set_read_timeout(Some(Duration::from_millis(1500)));
    let mut said = String::new();
    let _ = BufReader::new(line).read_line(&mut said);
    match serde_json::from_str::<serde_json::Value>(&said).ok().and_then(|v| v["error"].as_str().map(str::to_string)) {
        Some(why) => Err(why),
        None => Ok(()),
    }
}

/// How the desktop is set now, as Settings sees it. Not on the window's own thread either.
pub fn now() -> Option<serde_json::Value> {
    let mut line = UnixStream::connect(path()?).ok()?;
    line.write_all(b"{\"watch\":true}\n").ok()?;
    let _ = line.set_read_timeout(Some(Duration::from_millis(1500)));
    let mut said = String::new();
    BufReader::new(line).read_line(&mut said).ok()?;
    serde_json::from_str(&said).ok()
}
