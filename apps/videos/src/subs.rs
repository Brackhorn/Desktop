//! Subtitles: which there are, reading them, and what's said when.
use std::{io::{BufRead, BufReader}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}}};

#[derive(Debug, Clone, PartialEq)]
pub struct Cue { pub from: f64, pub to: f64, pub text: String }

#[derive(Debug, Clone, PartialEq)]
pub enum Source { Inside(usize), File(PathBuf) }

#[derive(Debug, Clone, PartialEq)]
pub struct Track { pub name: String, pub language: String, pub source: Source, /// Some are pictures of words, which can't be read.
    pub words: bool }

const LANGUAGES: [(&str, &str, &str); 24] = [("en", "eng", "English"), ("es", "spa", "Spanish"), ("fr", "fre fra", "French"), ("de", "ger deu", "German"), ("it", "ita", "Italian"), ("pt", "por", "Portuguese"), ("nl", "dut nld", "Dutch"),
    ("ja", "jpn", "Japanese"), ("ko", "kor", "Korean"), ("zh", "chi zho", "Chinese"), ("ru", "rus", "Russian"), ("ar", "ara", "Arabic"), ("hi", "hin", "Hindi"), ("pl", "pol", "Polish"), ("sv", "swe", "Swedish"), ("no", "nor nob", "Norwegian"),
    ("da", "dan", "Danish"), ("fi", "fin", "Finnish"), ("tr", "tur", "Turkish"), ("el", "gre ell", "Greek"), ("cs", "cze ces", "Czech"), ("uk", "ukr", "Ukrainian"), ("vi", "vie", "Vietnamese"), ("he", "heb", "Hebrew")];

pub fn language(code: &str) -> Option<&'static str> {
    let code = code.to_lowercase();
    LANGUAGES.iter().find(|(a, b, c)| *a == code || b.split(' ').any(|x| x == code) || c.to_lowercase() == code).map(|l| l.2)
}

/// What's in the file, as ffprobe says it, then what's beside it.
pub fn tracks(path: &Path, streams: &serde_json::Value) -> Vec<Track> {
    let mut all = Vec::new();
    for (i, s) in streams["streams"].as_array().into_iter().flatten().filter(|s| s["codec_type"] == "subtitle").enumerate() {
        let code = s["tags"]["language"].as_str().unwrap_or("");
        let title = s["tags"]["title"].as_str().unwrap_or("").trim();
        let known = language(code).map(str::to_string);
        let mut name = known.clone().unwrap_or_else(|| if title.is_empty() { format!("Track {}", i + 1) } else { title.to_string() });
        if known.is_some() && !title.is_empty() && !title.to_lowercase().contains(&name.to_lowercase()) { name = format!("{name}, {title}"); }
        if s["disposition"]["forced"] == 1 { name += ", only what's needed"; }
        let words = !matches!(s["codec_name"].as_str().unwrap_or(""), "hdmv_pgs_subtitle" | "dvd_subtitle" | "dvb_subtitle" | "xsub");
        if all.iter().any(|t: &Track| t.name == name) { name = format!("{name} ({})", i + 1); }
        all.push(Track { name, language: known.unwrap_or_default(), source: Source::Inside(i), words });
    }
    all.extend(beside(path));
    all
}

/// "Up north.srt" and "Up north.en.srt" belong to "Up north.mkv".
fn beside(path: &Path) -> Vec<Track> {
    let (Some(dir), Some(stem)) = (path.parent(), path.file_stem().map(|s| s.to_string_lossy().into_owned())) else { return Vec::new() };
    let mut files: Vec<PathBuf> = std::fs::read_dir(if dir.as_os_str().is_empty() { Path::new(".") } else { dir }).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| is_subtitles(p)).collect();
    files.sort();
    files.into_iter().filter_map(|f| {
        let own = f.file_stem()?.to_string_lossy().into_owned();
        let rest = own.strip_prefix(&stem)?;
        if !rest.is_empty() && !rest.starts_with(['.', '-', '_', ' ']) { return None; }
        let code = rest.trim_start_matches(['.', '-', '_', ' ']).split(['.', '-', '_']).next().unwrap_or("");
        let lang = language(code).unwrap_or("");
        Some(Track { name: if lang.is_empty() { f.file_name()?.to_string_lossy().into_owned() } else { format!("{lang}, a file") }, language: lang.into(), source: Source::File(f), words: true })
    }).collect()
}

pub fn is_subtitles(p: &Path) -> bool { p.extension().is_some_and(|e| ["srt", "vtt", "ass", "ssa"].contains(&e.to_string_lossy().to_lowercase().as_str())) }

/// 01:02:03,450 or 02:03.450
fn time(t: &str) -> Option<f64> {
    let mut all = 0.0;
    for part in t.trim().split_whitespace().next()?.replace(',', ".").split(':') { all = all * 60.0 + part.parse::<f64>().ok()?; }
    Some(all)
}

/// What's said, without the marks for slanted letters and colors.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut inside = None;
    for c in text.chars() {
        match (inside, c) {
            (None, '<') => inside = Some('>'),
            (None, '{') => inside = Some('}'),
            (Some(end), c) if c == end => inside = None,
            (None, c) => out.push(c),
            _ => {}
        }
    }
    out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").replace("\\h", " ").trim().to_string()
}

/// Reads cues as they come and hands each over; false stops it.
fn read(from: impl BufRead, mut each: impl FnMut(Cue) -> bool) {
    let mut now: Option<Cue> = None;
    for line in from.split(b'\n') {
        let Ok(line) = line else { break };
        let line = match String::from_utf8(line) { Ok(l) => l, Err(e) => e.into_bytes().iter().map(|b| *b as char).collect() };
        let line = line.trim_end_matches('\r').trim_start_matches('\u{feff}');
        if let Some((a, b)) = line.split_once("-->") && let (Some(from), Some(to)) = (time(a), time(b)) {
            // (the number above it was taken for something said)
            if let Some(mut last) = now.take() {
                if let Some(i) = last.text.rfind('\n').filter(|i| last.text[i + 1..].trim().parse::<u32>().is_ok()) { last.text.truncate(i); }
                last.text = plain(&last.text);
                if !last.text.is_empty() && !each(last) { return; }
            }
            now = Some(Cue { from, to, text: String::new() });
        } else if line.trim().is_empty() {
            if let Some(mut last) = now.take() { last.text = plain(&last.text); if !last.text.is_empty() && !each(last) { return; } }
        } else if let Some(cue) = &mut now {
            if !cue.text.is_empty() { cue.text.push('\n'); }
            cue.text.push_str(line);
        }
    }
    if let Some(mut last) = now { last.text = plain(&last.text); if !last.text.is_empty() { each(last); } }
}

/// The cues of one track, filling up while it's read. It stops when it's dropped.
pub struct Reading { pub cues: Arc<Mutex<Vec<Cue>>>, stop: Arc<AtomicBool> }

impl Drop for Reading { fn drop(&mut self) { self.stop.store(true, Ordering::Relaxed); } }

pub fn start(video: &Path, source: &Source, failed: impl FnOnce(String) + Send + 'static) -> Reading {
    let r = Reading { cues: Default::default(), stop: Default::default() };
    let (cues, stop, video, source) = (r.cues.clone(), r.stop.clone(), video.to_path_buf(), source.clone());
    std::thread::spawn(move || {
        let add = |c: Cue| { let mut all = cues.lock().unwrap(); let at = all.partition_point(|x| x.from <= c.from); all.insert(at, c); !stop.load(Ordering::Relaxed) };
        if let Source::File(f) = &source && f.extension().is_some_and(|e| e.eq_ignore_ascii_case("srt") || e.eq_ignore_ascii_case("vtt")) {
            match std::fs::File::open(f) { Ok(f) => read(BufReader::new(f), add), Err(e) => return failed(format!("Couldn't read the subtitles: {e}")) }
        } else {
            let mut c = Command::new("ffmpeg");
            c.args(["-v", "error", "-nostdin", "-i"]);
            match &source { Source::Inside(n) => { c.arg(&video).args(["-map", &format!("0:s:{n}")]); } Source::File(f) => { c.arg(f); } }
            let child = c.args(["-f", "srt", "-flush_packets", "1", "-"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn();
            let Ok(mut child) = child else { return failed("Couldn't read the subtitles".into()) };
            if let Some(out) = child.stdout.take() { read(BufReader::new(out), add); }
            let _ = child.kill();
            let _ = child.wait();
        }
        if cues.lock().unwrap().is_empty() && !stop.load(Ordering::Relaxed) { failed("There's nothing in these subtitles that can be read".into()); }
    });
    r
}

/// What's said at this moment.
pub fn at(cues: &[Cue], t: f64) -> String {
    let end = cues.partition_point(|c| c.from <= t);
    cues[end.saturating_sub(8)..end].iter().filter(|c| c.to > t).map(|c| c.text.as_str()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(t: &str) -> Vec<Cue> { let mut v = Vec::new(); read(t.as_bytes(), |c| { v.push(c); true }); v }

    #[test]
    fn reads_both_kinds() {
        let srt = "\u{feff}1\r\n00:00:01,000 --> 00:00:02,500\r\n<i>We'll be back</i>\r\nbefore the snow comes.\r\n\r\n2\r\n00:00:02,000 --> 00:00:04,000\r\n{\\an8}Yes &amp; no\r\n";
        let c = all(srt);
        assert_eq!(c, [Cue { from: 1.0, to: 2.5, text: "We'll be back\nbefore the snow comes.".into() }, Cue { from: 2.0, to: 4.0, text: "Yes & no".into() }]);
        assert_eq!(at(&c, 0.5), "");
        assert_eq!(at(&c, 1.5), "We'll be back\nbefore the snow comes.");
        assert_eq!(at(&c, 2.2), "We'll be back\nbefore the snow comes.\nYes & no");
        assert_eq!(at(&c, 4.0), "");
        let vtt = "WEBVTT\n\nNOTE hi\n\n00:01.000 --> 00:02.000 align:start\nHello\n";
        assert_eq!(all(vtt), [Cue { from: 1.0, to: 2.0, text: "Hello".into() }]);
        // no empty line between them
        assert_eq!(all("1\n00:00:01,0 --> 00:00:02,0\nA\n2\n00:00:03,0 --> 00:00:04,0\nB").iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["A", "B"]);
        let mut old = Vec::new();
        read(&b"1\n00:00:01,0 --> 00:00:02,0\ncaf\xe9\n"[..], |c| { old.push(c); true });
        assert_eq!(old[0].text, "caf\u{e9}");
    }

    #[test]
    fn names_the_tracks() {
        let d = std::env::temp_dir().join(format!("videos-subs-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for f in ["Up north.es.srt", "Up north 2.srt", "Up north.srt", "x.srt"] { std::fs::write(d.join(f), "").unwrap(); }
        let j = serde_json::json!({ "streams": [{ "codec_type": "video" }, { "codec_type": "subtitle", "codec_name": "subrip", "tags": { "language": "eng" } }, { "codec_type": "subtitle", "codec_name": "hdmv_pgs_subtitle", "tags": { "language": "fre", "title": "Full" } }] });
        let t = tracks(&d.join("Up north.mkv"), &j);
        assert_eq!(t.iter().map(|t| (t.name.as_str(), t.words)).collect::<Vec<_>>(), [("English", true), ("French, Full", false), ("Up north 2.srt", true), ("Spanish, a file", true), ("Up north.srt", true)]);
        std::fs::remove_dir_all(d).unwrap();
    }
}
