//! What an app remembers from one time to the next, in a small file of its own.

use std::{fs, path::{Path, PathBuf}};
use serde_json::{Map, Value};

fn file(app: &str) -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state")).join(format!("brackhorn/{app}.json"))
}

fn read(at: &Path) -> Map<String, Value> {
    let Ok(text) = fs::read_to_string(at) else { return Map::new() };
    match serde_json::from_str(&text) { Ok(Value::Object(m)) => m, _ => { let _ = fs::rename(at, at.with_extension("unreadable")); Map::new() } }
}

fn write(at: &Path, new: Value) {
    let mut all = read(at);
    if let Value::Object(new) = new { all.extend(new); }
    let part = at.with_extension(format!("{}.part", std::process::id()));
    let _ = at.parent().map(fs::create_dir_all);
    if fs::write(&part, Value::Object(all).to_string()).and_then(|_| fs::rename(&part, at)).is_err() { let _ = fs::remove_file(part); }
}

pub fn load(app: &str) -> Value { Value::Object(read(&file(app))) }

/// Keeps these, and leaves what else is kept as it is.
pub fn save(app: &str, new: Value) { write(&file(app), new) }

/// Which of `most` choices was taken.
pub fn choice(kept: &Value, what: &str, most: usize, otherwise: usize) -> usize { kept[what].as_u64().map(|n| n as usize).filter(|n| *n < most).unwrap_or(otherwise) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn it_stays_and_nothing_else_goes() {
        let at = std::env::temp_dir().join(format!("brackhorn-kept-{}/app.json", std::process::id()));
        write(&at, serde_json::json!({ "a": 1, "b": 2 }));
        write(&at, serde_json::json!({ "b": 3 }));
        let v = Value::Object(read(&at));
        assert_eq!((choice(&v, "a", 4, 0), choice(&v, "b", 4, 0), choice(&v, "b", 3, 1), choice(&v, "c", 3, 2)), (1, 3, 1, 2));
        fs::write(&at, "{\"a\": ").unwrap();
        assert!(read(&at).is_empty() && at.with_extension("unreadable").exists());
        let _ = fs::remove_dir_all(at.parent().unwrap());
    }
}
