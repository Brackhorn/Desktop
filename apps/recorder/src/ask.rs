//! Talking with the desktop, which does the recording, and voice memos, which it doesn't need for.

use std::{fs, io::Write, os::unix::ffi::OsStrExt, path::{Path, PathBuf}, process::{Child, Command, Stdio}, time::{Duration, Instant}};
use serde_json::Value;

pub fn home() -> PathBuf { PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/tmp".into())) }
pub fn state_dir() -> PathBuf { std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".local/state")).join("brackhorn") }

/// Videos › Recordings, wherever this person's videos are.
pub fn folder() -> PathBuf {
    let config = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".config"));
    let dirs = fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    dirs.lines().find_map(|l| l.trim().strip_prefix("XDG_VIDEOS_DIR=")).map(|v| PathBuf::from(v.trim().trim_matches('"').replace("$HOME", &home().to_string_lossy()))).filter(|p| p.is_absolute()).unwrap_or_else(|| home().join("Videos")).join("Recordings")
}

fn request(what: &str) -> Result<PathBuf, String> {
    let socket = std::env::var_os("WAYLAND_DISPLAY").ok_or("There's no desktop to record")?;
    let name = Path::new(&socket).file_name().unwrap_or(&socket).to_os_string();
    let key: String = name.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
    Ok(state_dir().join(format!("{what}-request-{key}")))
}

fn put(what: &str, text: &str) -> Result<(), String> {
    let to = request(what)?;
    fs::create_dir_all(state_dir()).map_err(|e| e.to_string())?;
    let temp = to.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&temp, text).and_then(|_| fs::rename(&temp, &to)).map_err(|e| { let _ = fs::remove_file(&temp); e.to_string() })
}

pub fn recorder(value: &Value) -> Result<(), String> { put("recorder", &value.to_string()) }

fn beside(path: &Path, ending: &str) -> PathBuf { let mut n = path.as_os_str().to_os_string(); n.push(ending); n.into() }
pub fn status_path(path: &Path) -> PathBuf { beside(path, ".status.json") }
pub fn status(path: &Path) -> Option<Value> { serde_json::from_str(&fs::read_to_string(status_path(path)).ok()?).ok() }

/// Where the answer to "which one?" goes.
pub fn choosing() -> PathBuf { state_dir().join(format!("recorder-choice-{}", std::process::id())) }

pub fn choose(window: bool) -> Result<(), String> {
    let _ = fs::remove_file(beside(&choosing(), ".status"));
    put("screenshot", &format!("{}\n{}\n", choosing().to_string_lossy(), if window { "tell-window" } else { "tell-selection" }))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Chosen { Waiting(bool), Not, Wrong(String), This { place: [i64; 4], window: Option<u64>, title: String } }

pub fn chosen() -> Chosen {
    let at = beside(&choosing(), ".status");
    let said = read_choice(&fs::read_to_string(&at).unwrap_or_default());
    if !matches!(said, Chosen::Waiting(_)) { let _ = fs::remove_file(at); }
    said
}

fn read_choice(text: &str) -> Chosen {
    let mut lines = text.lines();
    match lines.next() {
        Some("cancelled") => Chosen::Not,
        Some("error") => Chosen::Wrong(lines.next().unwrap_or("It didn't work").into()),
        Some("told") => {
            let place: Vec<i64> = lines.next().unwrap_or_default().split(' ').filter_map(|n| n.parse().ok()).collect();
            let Ok(place) = place.try_into() else { return Chosen::Wrong("It didn't work".into()) };
            Chosen::This { place, window: lines.next().and_then(|n| n.parse().ok()), title: lines.next().unwrap_or_default().trim().into() }
        }
        said => Chosen::Waiting(said == Some("selecting")),
    }
}

/// A name for a file from a window's title: nothing a folder can't have, and not too long.
pub fn name(title: &str, otherwise: &str, now: &str) -> String {
    let clean: String = title.chars().map(|c| if c == '/' || c == '\\' || c.is_control() { ' ' } else { c }).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clean.trim_start_matches('.').chars().take(80).collect::<String>().trim().to_string();
    if clean.is_empty() { format!("{otherwise}, {now}") } else { clean }
}

pub fn free(folder: &Path, name: &str, ending: &str) -> PathBuf {
    (1..).map(|n| folder.join(if n == 1 { format!("{name}.{ending}") } else { format!("{name} {n}.{ending}") })).find(|p| !p.exists() && !status_path(p).exists()).unwrap()
}

/// Whether there's something that plays sound ("sink") or hears it ("source").
pub fn there(what: &str) -> bool {
    let out = Command::new("pactl").arg(format!("get-default-{what}")).stdin(Stdio::null()).stderr(Stdio::null()).output();
    out.is_ok_and(|o| { let name = String::from_utf8_lossy(&o.stdout).trim().to_string(); o.status.success() && !name.is_empty() && !name.contains("auto_null") && !(what == "source" && name.ends_with(".monitor") && std::env::var_os("BRACKHORN_TEST_SOUND").is_none()) })
}

/// A voice memo: a piece for each time it goes on after a pause.
pub struct Memo { pub path: PathBuf, folder: PathBuf, pieces: Vec<PathBuf>, child: Option<Child>, since: Instant, before: Duration }

impl Memo {
    pub fn begin(path: PathBuf) -> Result<Memo, String> {
        let folder = path.parent().ok_or("There's no folder for it")?.join(format!(".memo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
        let mut m = Memo { path, folder, pieces: Vec::new(), child: None, since: Instant::now(), before: Duration::ZERO };
        m.go_on()?;
        Ok(m)
    }

    pub fn go_on(&mut self) -> Result<(), String> {
        let piece = self.folder.join(format!("{:03}.mka", self.pieces.len()));
        self.child = Some(Command::new("ffmpeg").args(["-v", "error", "-y", "-f", "pulse", "-i", "default", "-c:a", "aac", "-b:a", "160k", "-flush_packets", "1"]).arg(&piece)
            .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("FFmpeg didn't start: {e}"))?);
        self.pieces.push(piece);
        self.since = Instant::now();
        Ok(())
    }

    /// Lets it write its end. It isn't killed.
    pub fn pause(&mut self) {
        let Some(mut child) = self.child.take() else { return };
        self.before += self.since.elapsed();
        if let Some(mut to) = child.stdin.take() { let _ = to.write_all(b"q"); }
        let _ = child.wait();
    }

    pub fn paused(&self) -> bool { self.child.is_none() }
    pub fn seconds(&self) -> f64 { (self.before + if self.paused() { Duration::ZERO } else { self.since.elapsed() }).as_secs_f64() }
    pub fn bytes(&self) -> u64 { self.pieces.iter().filter_map(|p| fs::metadata(p).ok()).map(|m| m.len()).sum() }
    /// It ended without being asked: there's no microphone, or it was taken out.
    pub fn broke(&mut self) -> bool { self.child.as_mut().is_some_and(|c| c.try_wait().is_ok_and(|s| s.is_some())) }

    pub fn finish(mut self) -> Result<PathBuf, String> {
        self.pause();
        let good: Vec<_> = self.pieces.iter().filter(|p| fs::metadata(p).is_ok_and(|m| m.len() > 0)).collect();
        if good.is_empty() { let _ = fs::remove_dir_all(&self.folder); return Err("There's no microphone to be heard".into()); }
        let list = self.folder.join("list.txt");
        fs::write(&list, good.iter().map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''"))).collect::<String>()).map_err(|e| e.to_string())?;
        let ok = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-n", "-f", "concat", "-safe", "0", "-i"]).arg(&list).args(["-c", "copy", "-movflags", "+faststart"]).arg(&self.path).stdin(Stdio::null()).status().is_ok_and(|s| s.success());
        // (what was said is kept when it couldn't be put together)
        if !ok { return Err(format!("It couldn't be put together. The pieces are in {}", self.folder.display())); }
        let _ = fs::remove_dir_all(&self.folder);
        Ok(self.path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_chosen() {
        assert_eq!((read_choice(""), read_choice("selecting"), read_choice("cancelled")), (Chosen::Waiting(false), Chosen::Waiting(true), Chosen::Not));
        assert_eq!(read_choice("told\n10 -20 300 200\n7\nRed Road\n"), Chosen::This { place: [10, -20, 300, 200], window: Some(7), title: "Red Road".into() });
        assert_eq!(read_choice("told\n1 2 3 4\n\n\n"), Chosen::This { place: [1, 2, 3, 4], window: None, title: String::new() });
        assert!(matches!(read_choice("told\n1 2 3"), Chosen::Wrong(_)));
    }

    #[test]
    fn names_that_can_be_files() {
        assert_eq!(name("Red Road", "Window", "x"), "Red Road");
        assert_eq!(name("a/b\\c\n  d", "Window", "x"), "a b c d");
        assert_eq!((name("...", "Window", "Dec 31 9.12 PM"), name(&"é".repeat(200), "", "").chars().count()), ("Window, Dec 31 9.12 PM".into(), 80));
    }
}
