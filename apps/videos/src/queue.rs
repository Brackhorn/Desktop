//! What plays next: a list of videos, from the folder or from a list that was kept.
use std::path::{Path, PathBuf};

const ENDINGS: [&str; 17] = ["mp4", "mkv", "webm", "mov", "avi", "m4v", "mpg", "mpeg", "ogv", "wmv", "flv", "ts", "m2ts", "3gp", "mts", "vob", "divx"];

pub fn is_video(p: &Path) -> bool { p.extension().is_some_and(|e| ENDINGS.contains(&e.to_string_lossy().to_lowercase().as_str())) }
pub fn is_list(p: &Path) -> bool { p.extension().is_some_and(|e| ["m3u", "m3u8"].contains(&e.to_string_lossy().to_lowercase().as_str())) }

/// "Part 2" comes before "Part 10".
pub fn natural(name: &str) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    let mut rest = name.to_lowercase();
    while !rest.is_empty() {
        let words: String = rest.chars().take_while(|c| !c.is_ascii_digit()).collect();
        let digits: String = rest[words.len()..].chars().take_while(char::is_ascii_digit).collect();
        rest = rest[words.len() + digits.len()..].to_string();
        out.push((0, words));
        if !digits.is_empty() { out.push((digits.parse().unwrap_or(u64::MAX), String::new())); }
    }
    out
}

/// The video and what comes after it in its folder.
pub fn from_folder(path: &Path) -> Vec<PathBuf> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut all: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_video(p)).collect();
    all.sort_by_cached_key(|p| natural(&name(p)));
    match all.iter().position(|p| p.file_name() == path.file_name()) { Some(i) => all.split_off(i), None => vec![path.to_path_buf()] }
}

pub fn read(list: &Path) -> std::io::Result<Vec<PathBuf>> {
    let dir = list.parent().unwrap_or(Path::new("."));
    let text = String::from_utf8_lossy(&std::fs::read(list)?).into_owned();
    Ok(text.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).filter(|l| !l.is_empty() && !l.starts_with('#') && !l.contains("://")).map(|l| dir.join(l)).collect())
}

/// Videos beside the list are written by name, so the folder can move.
pub fn write(list: &Path, all: &[(PathBuf, f64)]) -> std::io::Result<()> {
    let mut text = String::from("#EXTM3U\n");
    for (p, long) in all {
        let p = std::path::absolute(p)?;
        text += &format!("#EXTINF:{},{}\n", long.round(), p.file_stem().map(|n| n.to_string_lossy()).unwrap_or_default());
        text += &format!("{}\n", p.strip_prefix(list.parent().unwrap_or(Path::new("/"))).unwrap_or(&p).display());
    }
    let part = list.with_extension("part");
    std::fs::write(&part, text)?;
    std::fs::rename(part, list)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_and_a_list() {
        let d = std::env::temp_dir().join(format!("videos-queue-{}", std::process::id()));
        std::fs::create_dir_all(d.join("more")).unwrap();
        for f in ["Part 10.mkv", "Part 2.mkv", "part 1.MP4", "notes.txt", "more/x.mp4"] { std::fs::write(d.join(f), "").unwrap(); }
        let names = |v: &[PathBuf]| v.iter().map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).collect::<Vec<_>>();
        assert_eq!(names(&from_folder(&d.join("Part 2.mkv"))), ["Part 2.mkv", "Part 10.mkv"]);
        assert_eq!(names(&from_folder(&d.join("part 1.MP4"))).len(), 3);
        let list = d.join("Trip.m3u8");
        let all = [(d.join("Part 2.mkv"), 61.0), (d.join("more/x.mp4"), 5.0), (PathBuf::from("/else/y.mp4"), 1.0)];
        write(&list, &all).unwrap();
        assert!(std::fs::read_to_string(&list).unwrap().contains("\nPart 2.mkv\n"));
        assert_eq!(read(&list).unwrap(), all.map(|a| a.0));
        std::fs::remove_dir_all(d).unwrap();
    }
}
