//! The line to the desktop: what's set right now, and asking for a change.

use std::{io::{BufRead, BufReader, Write}, os::unix::net::UnixStream, path::PathBuf, time::Duration};

use serde_json::{Value, json};

fn path() -> Option<PathBuf> {
    let display = std::env::var("WAYLAND_DISPLAY").ok()?;
    let name = PathBuf::from(display).file_name()?.to_string_lossy().into_owned();
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(format!("brackhorn-{name}.settings")))
}

/// Tells `heard` what the desktop says from now on; None when it can't be reached (tried again every few seconds).
pub fn listen(heard: impl Fn(Option<Value>) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        loop {
            if let Some(mut line) = path().and_then(|p| UnixStream::connect(p).ok())
                && line.write_all(b"{\"watch\":true}\n").is_ok()
            {
                for said in BufReader::new(line).lines() {
                    let Ok(said) = said else { break };
                    if let Ok(value) = serde_json::from_str(&said) && !heard(Some(value)) { return; }
                }
            }
            if !heard(None) { return; }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

/// Asks for a change. `failed` hears why not; how things are afterwards comes through `listen`.
pub fn set(what: &str, screen: &str, value: Value, failed: impl FnOnce(String) + Send + 'static) {
    let ask = json!({ "set": what, "screen": screen, "value": value }).to_string() + "\n";
    std::thread::spawn(move || {
        let Some(mut line) = path().and_then(|p| UnixStream::connect(p).ok()) else { return failed("The desktop doesn't answer.".into()) };
        if line.write_all(ask.as_bytes()).is_err() { return failed("The desktop doesn't answer.".into()); }
        // Only what went wrong is said here.
        let _ = line.set_read_timeout(Some(Duration::from_millis(1500)));
        let mut said = String::new();
        if BufReader::new(line).read_line(&mut said).is_ok()
            && let Ok(v) = serde_json::from_str::<Value>(&said)
            && let Some(why) = v["error"].as_str()
        {
            failed(why.to_string());
        }
    });
}
