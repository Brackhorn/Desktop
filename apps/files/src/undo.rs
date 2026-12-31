//! Undo and redo: what was done to files, each thing kept as what takes it back.

use std::{io, path::{Path, PathBuf}};

use crate::model;

/// Something that was done. Taking it back gives what brings it again, so undo and redo are one and the same.
#[derive(Debug, Clone, PartialEq)]
pub enum Done {
    /// Moved or renamed: from, to.
    Moved(Vec<(PathBuf, PathBuf)>),
    /// Copied here or newly made.
    Made(Vec<PathBuf>),
    /// In the Trash: where it was, where it is.
    Trashed(Vec<(PathBuf, PathBuf)>),
}

impl Done {
    pub fn len(&self) -> usize {
        match self {
            Done::Moved(v) | Done::Trashed(v) => v.len(),
            Done::Made(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool { self.len() == 0 }

    /// What it was, for "Undo …".
    pub fn words(&self) -> String {
        let what = match self {
            Done::Moved(v) if v.iter().all(|(a, b)| a.parent() == b.parent()) => "rename",
            Done::Moved(_) => "move",
            Done::Made(_) => "copy",
            Done::Trashed(_) => "move to Trash",
        };
        match self.len() {
            1 => what.to_string(),
            n => format!("{what} of {n} items"),
        }
    }

    /// Takes it back. Nothing is ever written over: what can't go back stays where it is, and is said.
    pub fn reverse(self) -> (Option<Done>, Vec<String>) {
        let mut wrong = Vec::new();
        let mut keep = |path: &Path, r: io::Result<()>| match r {
            Ok(()) => true,
            Err(e) => {
                wrong.push(format!("{}: {e}", path.file_name().unwrap_or_default().to_string_lossy()));
                false
            }
        };
        let back = match self {
            // the last first: a folder and then something in it
            Done::Moved(v) => Done::Moved(v.into_iter().rev().filter(|(from, to)| keep(to, move_to(to, from))).map(|(from, to)| (to, from)).collect()),
            Done::Trashed(v) => Done::Made(v.into_iter().filter(|(was, is)| keep(was, restore(is, was))).map(|(was, _)| was).collect()),
            Done::Made(v) => {
                let mut out = Vec::new();
                for p in v {
                    match model::trash(&p) {
                        Ok(is) => out.push((p, is)),
                        Err(e) => { keep(&p, Err(e)); }
                    }
                }
                Done::Trashed(out)
            }
        };
        ((!back.is_empty()).then_some(back), wrong)
    }
}

fn move_to(from: &Path, to: &Path) -> io::Result<()> {
    if std::fs::symlink_metadata(to).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "something with that name is there now"));
    }
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::rename(from, to).or_else(|_| {
        model::copy_recursive(from, to)?;
        model::remove_recursive(from)
    })
}

/// Out of the Trash, with the note that belongs to it.
fn restore(is: &Path, was: &Path) -> io::Result<()> {
    move_to(is, was)?;
    if let (Some(root), Some(name)) = (is.parent().and_then(Path::parent), is.file_name()) {
        let _ = std::fs::remove_file(root.join("info").join(format!("{}.trashinfo", name.to_string_lossy())));
    }
    Ok(())
}

/// What can be undone, and what was undone and can be done again.
#[derive(Default)]
pub struct History { undo: Vec<Done>, redo: Vec<Done> }

impl History {
    const MOST: usize = 50;

    pub fn did(&mut self, d: Done) {
        if !d.is_empty() {
            self.undo.push(d);
            self.redo.clear();
            if self.undo.len() > Self::MOST { self.undo.remove(0); }
        }
    }

    pub fn take(&mut self, redo: bool) -> Option<Done> {
        if redo { self.redo.pop() } else { self.undo.pop() }
    }

    /// It was taken back (or done again): the other side has it now.
    pub fn taken(&mut self, redo: bool, back: Option<Done>) {
        if let Some(b) = back {
            if redo { self.undo.push(b) } else { self.redo.push(b) }
        }
    }

    pub fn can(&self, redo: bool) -> bool { if redo { !self.redo.is_empty() } else { !self.undo.is_empty() } }

    pub fn undo_words(&self) -> Option<String> { self.undo.last().map(Done::words) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("brackhorn-undo-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("b")).unwrap();
        fs::write(d.join("a.txt"), "a").unwrap();
        d
    }

    #[test]
    fn a_move_goes_back_and_comes_again() {
        let d = dir("move");
        let (from, to) = (d.join("a.txt"), d.join("b/a.txt"));
        fs::rename(&from, &to).unwrap();
        let mut h = History::default();
        h.did(Done::Moved(vec![(from.clone(), to.clone())]));
        assert_eq!(h.undo_words().unwrap(), "move");
        let (back, wrong) = h.take(false).unwrap().reverse();
        assert!(wrong.is_empty() && from.exists() && !to.exists());
        h.taken(false, back);
        let (again, wrong) = h.take(true).unwrap().reverse();
        assert!(wrong.is_empty() && to.exists() && !from.exists());
        h.taken(true, again);
        assert_eq!(h.undo_words().unwrap(), "move");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn nothing_is_written_over_when_its_name_is_taken() {
        let d = dir("taken");
        let (from, to) = (d.join("a.txt"), d.join("b/a.txt"));
        fs::rename(&from, &to).unwrap();
        fs::write(&from, "somebody else's").unwrap();
        let (back, wrong) = Done::Moved(vec![(from.clone(), to.clone())]).reverse();
        assert!(back.is_none() && wrong.len() == 1 && to.exists());
        assert_eq!(fs::read_to_string(&from).unwrap(), "somebody else's");
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn what_left_the_trash_has_no_note_there_any_more() {
        let d = dir("trash");
        fs::create_dir_all(d.join("Trash/files")).unwrap();
        fs::create_dir_all(d.join("Trash/info")).unwrap();
        fs::write(d.join("Trash/files/x.txt"), "x").unwrap();
        fs::write(d.join("Trash/info/x.txt.trashinfo"), "").unwrap();
        let (back, wrong) = Done::Trashed(vec![(d.join("x.txt"), d.join("Trash/files/x.txt"))]).reverse();
        assert_eq!((back, wrong.len()), (Some(Done::Made(vec![d.join("x.txt")])), 0));
        assert!(d.join("x.txt").exists() && !d.join("Trash/info/x.txt.trashinfo").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn something_new_ends_what_could_be_done_again() {
        let mut h = History::default();
        h.taken(false, Some(Done::Made(vec!["/x".into()])));
        h.did(Done::Made(vec!["/y".into(), "/z".into()]));
        assert!(h.take(true).is_none());
        assert_eq!(h.undo_words().unwrap(), "copy of 2 items");
    }
}
