//! What isn't saved is kept beside the desktop's other state, so it's there again after a crash or when the PC stopped.
use std::{fs, io::Write, os::unix::fs::{DirBuilderExt, OpenOptionsExt}, path::{Path, PathBuf}};

#[derive(Debug, Clone, PartialEq)]
pub struct Draft { pub path: Option<PathBuf>, pub text: String, pub crlf: bool, pub bom: bool, pub lang: Option<String> }

pub fn folder() -> PathBuf {
    std::env::var_os("XDG_STATE_HOME").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/state"))
        .join("brackhorn/notepad")
}

/// Whole or not at all, and for nobody else to read.
fn write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() { fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?; }
    let part = path.with_extension("part");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
    f.write_all(data)?;
    f.sync_all()?;
    fs::rename(&part, path)
}

fn file(dir: &Path, id: u64) -> PathBuf { dir.join(format!("{}-{id}.json", std::process::id())) }

pub fn keep(dir: &Path, id: u64, d: &Draft) {
    let path = d.path.as_ref().map(|p| p.to_string_lossy().into_owned());
    let json = serde_json::json!({ "path": path, "text": d.text, "crlf": d.crlf, "bom": d.bom, "lang": d.lang });
    if let Err(err) = write(&file(dir, id), json.to_string().as_bytes()) { eprintln!("Couldn't keep what isn't saved: {err}"); }
}

pub fn forget(dir: &Path, id: u64) { let _ = fs::remove_file(file(dir, id)); }

/// Whether the Notepad that kept it is still open.
fn open(pid: u32) -> bool { fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.starts_with("brackhorn-notep")) }

/// Takes over what a Notepad that isn't there any more left. A file nobody can read stays where it is.
pub fn left(dir: &Path) -> Vec<Draft> { left_by(dir, |pid| pid == std::process::id() || open(pid)) }

fn left_by(dir: &Path, open: impl Fn(u32) -> bool) -> Vec<Draft> {
    let mut files: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
    files.sort();
    files.into_iter().filter_map(|p| {
        let pid = p.file_stem()?.to_str()?.split('-').next()?.parse().ok()?;
        if open(pid) { return None; }
        // (two that start at once: only the one that gets to move it has it)
        let mine = p.with_extension(format!("taken-{}", std::process::id()));
        fs::rename(&p, &mine).ok()?;
        let json = fs::read(&mine).ok().and_then(|t| serde_json::from_slice::<serde_json::Value>(&t).ok());
        let Some((json, text)) = json.and_then(|j| { let t = j["text"].as_str()?.to_string(); Some((j, t)) }) else {
            let _ = fs::rename(&mine, p.with_extension("unreadable"));
            return None;
        };
        let draft = Draft { path: json["path"].as_str().map(PathBuf::from), text, crlf: json["crlf"] == true, bom: json["bom"] == true, lang: json["lang"].as_str().map(str::to_string) };
        Some((mine, draft))
    }).map(|(mine, draft)| { TAKEN.lock().unwrap().push(mine); draft }).collect()
}

/// The files `left` took: gone once what was in them is kept again under this Notepad's own name.
static TAKEN: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

pub fn taken_is_kept() { for p in TAKEN.lock().unwrap().drain(..) { let _ = fs::remove_file(p); } }

/// How the page looks: line numbers and wrapping, for code and for the rest.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look { pub numbers: [bool; 2], pub wrap: [bool; 2] }

impl Default for Look { fn default() -> Look { Look { numbers: [false, true], wrap: [true, false] } } }

impl Look {
    pub fn load(dir: &Path) -> Look {
        let json = fs::read(dir.join("look")).ok().and_then(|t| serde_json::from_slice::<serde_json::Value>(&t).ok()).unwrap_or_default();
        let usual = Look::default();
        let get = |k: &str, usual: [bool; 2]| [0, 1].map(|i| json[k][i].as_bool().unwrap_or(usual[i]));
        Look { numbers: get("numbers", usual.numbers), wrap: get("wrap", usual.wrap) }
    }
    pub fn save(&self, dir: &Path) {
        let json = serde_json::json!({ "numbers": self.numbers, "wrap": self.wrap });
        if let Err(err) = write(&dir.join("look"), json.to_string().as_bytes()) { eprintln!("Couldn't remember how Notepad looks: {err}"); }
    }
}

/// As the administrator, for a file that belongs to the system: the one from before is kept beside it, and it stays whose it was.
pub fn save_for_the_system(path: &Path, data: &[u8]) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, chown};
    if !path.is_absolute() { return Err("It needs the whole path".into()); }
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let before = fs::metadata(&target).ok();
    if before.as_ref().is_some_and(|m| !m.is_file()) { return Err("That isn't a file".into()); }
    let name = target.file_name().ok_or("It needs a name")?.to_string_lossy().into_owned();
    let said = |e: std::io::Error| e.to_string();
    let part = target.with_file_name(format!(".{name}.new-{}", std::process::id()));
    let done = (|| {
        if let Some(m) = &before {
            let old = target.with_file_name(format!("{name}.before"));
            fs::copy(&target, &old)?;
            chown(&old, Some(m.uid()), Some(m.gid()))?;
        }
        let mut f = fs::File::create_new(&part)?;
        f.write_all(data)?;
        if let Some(m) = &before {
            chown(&part, Some(m.uid()), Some(m.gid()))?;
            f.set_permissions(m.permissions())?;
        }
        f.sync_all()?;
        fs::rename(&part, &target)
    })();
    if done.is_err() { let _ = fs::remove_file(&part); }
    done.map_err(said)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("notepad-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn what_was_not_saved_is_there_again() {
        let d = dir("drafts");
        let one = Draft { path: Some("/home/robin/Trip plan.txt".into()), text: "Leave at 6 AM\n".into(), crlf: false, bom: false, lang: None };
        let two = Draft { path: None, text: "é猫".into(), crlf: true, bom: true, lang: Some("Python".into()) };
        keep(&d, 1, &one);
        keep(&d, 2, &two);
        fs::write(d.join("7-1.json"), "{broken").unwrap();
        // while it's open nobody else takes it
        assert!(left(&d).is_empty() && d.join("7-1.unreadable").exists());
        assert_eq!(left_by(&d, |_| false), [one, two]);
        assert!(left_by(&d, |_| false).is_empty());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn how_it_looks_is_remembered() {
        let d = dir("look");
        assert_eq!(Look::load(&d), Look::default());
        let l = Look { numbers: [true, false], wrap: [true, true] };
        l.save(&d);
        assert_eq!(Look::load(&d), l);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_system_file_keeps_the_one_from_before() {
        use std::os::unix::fs::PermissionsExt;
        let d = dir("system");
        fs::create_dir_all(&d).unwrap();
        let f = d.join("hosts");
        fs::write(&f, "old").unwrap();
        fs::set_permissions(&f, fs::Permissions::from_mode(0o640)).unwrap();
        save_for_the_system(&f, b"new").unwrap();
        assert_eq!((fs::read_to_string(&f).unwrap(), fs::read_to_string(d.join("hosts.before")).unwrap()), ("new".into(), "old".into()));
        assert_eq!(fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o640);
        assert!(save_for_the_system(&d, b"x").is_err() && save_for_the_system(Path::new("hosts"), b"x").is_err());
        assert_eq!(fs::read_dir(&d).unwrap().count(), 2);
        fs::remove_dir_all(d).unwrap();
    }
}
