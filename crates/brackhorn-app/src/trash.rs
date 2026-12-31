//! Moving a file to the Trash that every desktop shares, and back.

use std::{fs, io, path::{Path, PathBuf}};

fn folder() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"))
        .join("Trash")
}

/// Where a file came from and where it is in the Trash.
#[derive(Debug, Clone, PartialEq)]
pub struct Trashed { pub from: PathBuf, file: PathBuf, info: PathBuf }

fn shift(from: &Path, to: &Path) -> io::Result<()> {
    if fs::rename(from, to).is_ok() { return Ok(()); }
    // (another drive)
    fs::copy(from, to)?;
    fs::remove_file(from)
}

fn put_in(trash: &Path, path: &Path, keep: bool) -> io::Result<Trashed> {
    let path = std::path::absolute(path)?;
    let (files, infos) = (trash.join("files"), trash.join("info"));
    fs::create_dir_all(&files)?;
    fs::create_dir_all(&infos)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?.to_string_lossy().into_owned();
    let (mut target, mut n) = (name.clone(), 1);
    while files.join(&target).exists() || infos.join(format!("{target}.trashinfo")).exists() {
        n += 1;
        target = format!("{name}.{n}");
    }
    let t = Trashed { file: files.join(&target), info: infos.join(format!("{target}.trashinfo")), from: path };
    fs::write(&t.info, format!("[Trash Info]\nPath={}\nDeletionDate={}\n", t.from.display(), chrono::Local::now().format("%Y-%m-%dT%H:%M:%S")))?;
    let done = if keep { fs::copy(&t.from, &t.file).map(|_| ()) } else { shift(&t.from, &t.file) };
    if done.is_err() { let _ = fs::remove_file(&t.info); }
    done.map(|_| t)
}

pub fn put(path: &Path) -> io::Result<Trashed> { put_in(&folder(), path, false) }

/// A copy goes there and the file itself stays, for when it's about to be written over.
pub fn put_copy(path: &Path) -> io::Result<Trashed> { put_in(&folder(), path, true) }

impl Trashed {
    pub fn back(&self) -> io::Result<()> {
        if self.from.exists() { return Err(io::Error::new(io::ErrorKind::AlreadyExists, "There's another file with that name now")); }
        shift(&self.file, &self.from)?;
        let _ = fs::remove_file(&self.info);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let d = std::env::temp_dir().join(format!("trash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        let (trash, f) = (d.join("Trash"), d.join("Lake.jpg"));
        fs::write(&f, "one").unwrap();
        let kept = put_in(&trash, &f, true).unwrap();
        assert!(f.exists() && kept.file.exists() && kept.back().is_err());
        let gone = put_in(&trash, &f, false).unwrap();
        assert!(!f.exists() && gone.file.ends_with("Lake.jpg.2"));
        assert!(fs::read_to_string(&gone.info).unwrap().contains(&format!("Path={}", f.display())));
        gone.back().unwrap();
        assert_eq!(fs::read_to_string(&f).unwrap(), "one");
        assert!(!gone.info.exists());
        fs::remove_dir_all(d).unwrap();
    }
}
