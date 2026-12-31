//! What Videos remembers: where each video was left, and how subtitles look.
use std::{collections::BTreeMap, fs, io::Write, path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

/// This many videos are remembered; the ones watched longest ago go first.
const MOST: usize = 400;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Left { pub at: f64, pub long: f64, pub when: u64, pub later: f64 }

#[derive(Debug, Clone, PartialEq)]
pub struct Store { file: Option<PathBuf>, pub left: BTreeMap<String, Left>, pub subtitles: bool, pub language: String, pub size: f32, pub volume: f32 }

impl Default for Store { fn default() -> Store { Store { file: None, left: BTreeMap::new(), subtitles: false, language: String::new(), size: 0.5, volume: 1.0 } } }

pub fn file() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"))
        .join("brackhorn/videos.json")
}

fn key(path: &Path) -> String { std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf()).to_string_lossy().into_owned() }

impl Store {
    pub fn load(file: PathBuf) -> Store {
        let mut s = Store::default();
        let text = match fs::read_to_string(&file) { Ok(t) => t, Err(_) => { s.file = Some(file); return s; } };
        // (what can't be read isn't written over)
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { let _ = fs::rename(&file, file.with_extension("unreadable")); s.file = Some(file); return s };
        s.file = Some(file);
        for (path, l) in json["left"].as_object().into_iter().flatten() {
            let n = |k: &str| l[k].as_f64().unwrap_or(0.0);
            s.left.insert(path.clone(), Left { at: n("at"), long: n("long"), when: n("when") as u64, later: n("later") });
        }
        s.subtitles = json["subtitles"] == true;
        s.language = json["language"].as_str().unwrap_or("").into();
        s.size = json["size"].as_f64().map_or(0.5, |v| (v as f32).clamp(0.0, 1.0));
        s.volume = json["volume"].as_f64().map_or(1.0, |v| (v as f32).clamp(0.0, 1.0));
        s
    }

    pub fn save(&self) {
        let Some(file) = &self.file else { return };
        let left: serde_json::Map<String, serde_json::Value> = self.left.iter().map(|(p, l)| (p.clone(), serde_json::json!({ "at": l.at, "long": l.long, "when": l.when, "later": l.later }))).collect();
        let json = serde_json::json!({ "left": left, "subtitles": self.subtitles, "language": self.language, "size": self.size, "volume": self.volume });
        let part = file.with_extension(format!("part-{}", std::process::id()));
        let done = fs::create_dir_all(file.parent().unwrap_or(Path::new("."))).and_then(|_| {
            let mut f = fs::File::create(&part)?;
            f.write_all(json.to_string().as_bytes())?;
            f.sync_all()?;
            fs::rename(&part, file)
        });
        if let Err(err) = done { eprintln!("Couldn't remember where the video was: {err}"); }
    }

    pub fn of(&self, path: &Path) -> Option<Left> { self.left.get(&key(path)).copied() }

    /// Where a video is now. One that's as good as over begins at the start again.
    pub fn leave(&mut self, path: &Path, at: f64, long: f64, later: f64) {
        let over = long > 0.0 && at > long - (long * 0.04).clamp(1.0, 90.0);
        let when = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
        self.left.insert(key(path), Left { at: if over || at < 5.0 { 0.0 } else { at }, long, when, later });
        while self.left.len() > MOST {
            let Some(oldest) = self.left.iter().min_by_key(|(_, l)| l.when).map(|(p, _)| p.clone()) else { break };
            self.left.remove(&oldest);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_it_was_left() {
        let d = std::env::temp_dir().join(format!("videos-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let file = d.join("videos.json");
        let mut s = Store::load(file.clone());
        let v = Path::new("/home/robin/Up north.mkv");
        s.leave(v, 758.0, 1628.0, 0.2);
        s.size = 0.8;
        s.save();
        let back = Store::load(file.clone());
        assert_eq!((back.of(v).unwrap().at, back.of(v).unwrap().later, back.size), (758.0, 0.2, 0.8));
        s.leave(v, 1620.0, 1628.0, 0.0);
        assert_eq!(s.of(v).unwrap().at, 0.0, "it was over");
        s.leave(v, 2.0, 1628.0, 0.0);
        assert_eq!(s.of(v).unwrap().at, 0.0);
        for i in 0..MOST + 5 { s.leave(Path::new(&format!("/v/{i}")), 60.0, 600.0, 0.0); }
        assert_eq!(s.left.len(), MOST);
        fs::write(&file, "{no").unwrap();
        assert!(Store::load(file.clone()).left.is_empty() && file.with_extension("unreadable").exists());
        fs::remove_dir_all(d).unwrap();
    }
}
