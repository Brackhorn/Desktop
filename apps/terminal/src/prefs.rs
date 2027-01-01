//! The Terminal's own settings, and the shells and other PCs a new tab can open.

use std::path::{Path, PathBuf};

use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};
use brackhorn_app::kept;
use serde_json::json;

pub const SIZE: i32 = 15;
pub const SIZES: std::ops::RangeInclusive<i32> = 9..=32;
/// More than this and it can't be read.
pub const SEE_THROUGH: i32 = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Prefs {
    /// One of [`crate::colors::LOOKS`].
    pub colors: usize,
    pub size: i32,
    /// How much of what's behind shows, in percent.
    pub see_through: i32,
    /// A line, a block, or under the letter.
    pub cursor: usize,
    pub blinks: bool,
    /// The shell's name; empty is the person's own.
    pub shell: String,
    pub quick_keys: bool,
}

impl Default for Prefs {
    fn default() -> Prefs { Prefs { colors: 0, size: SIZE, see_through: 0, cursor: 1, blinks: true, shell: String::new(), quick_keys: false } }
}

impl Prefs {
    pub fn load() -> Prefs { Prefs::read(&kept::load("terminal")) }

    fn read(v: &serde_json::Value) -> Prefs {
        let d = Prefs::default();
        let number = |k: &str, least: i32, most: i32, otherwise: i32| v[k].as_i64().map_or(otherwise, |n| n.clamp(least as i64, most as i64) as i32);
        Prefs {
            colors: kept::choice(v, "colors", crate::colors::LOOKS.len(), d.colors),
            size: number("size", *SIZES.start(), *SIZES.end(), d.size),
            see_through: number("see_through", 0, SEE_THROUGH, d.see_through),
            cursor: kept::choice(v, "cursor", 3, d.cursor),
            blinks: v["blinks"].as_bool().unwrap_or(d.blinks),
            shell: v["shell"].as_str().unwrap_or_default().to_string(),
            quick_keys: v["quick_keys"].as_bool().unwrap_or(d.quick_keys),
        }
    }

    fn all(&self) -> serde_json::Value {
        json!({ "colors": self.colors, "size": self.size, "see_through": self.see_through, "cursor": self.cursor, "blinks": self.blinks, "shell": self.shell, "quick_keys": self.quick_keys })
    }

    /// Keeps only what changed: another window may have changed something else.
    pub fn save(&self, before: &Prefs) {
        let (mut new, old) = (self.all(), before.all());
        if let Some(new) = new.as_object_mut() { new.retain(|k, v| old[k.as_str()] != *v); }
        if new.as_object().is_some_and(|n| !n.is_empty()) { kept::save("terminal", new); }
    }

    pub fn cursor_style(&self) -> CursorStyle {
        CursorStyle { shape: [CursorShape::Beam, CursorShape::Block, CursorShape::Underline][self.cursor.min(2)], blinking: self.blinks }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shell { pub name: String, pub program: String, pub yours: bool }

/// The person's own shell first, then what else can be typed into here.
pub fn shells() -> Vec<Shell> {
    let own = std::env::var("SHELL").ok().filter(|s| Path::new(s).exists());
    let own = own.or_else(|| std::fs::read_to_string("/etc/passwd").ok().and_then(|t| own_shell(&t, &std::env::var("USER").unwrap_or_default())).filter(|s| Path::new(s).exists()));
    pick_shells(own, &std::fs::read_to_string("/etc/shells").unwrap_or_default(), |p| Path::new(p).exists())
}

fn own_shell(passwd: &str, user: &str) -> Option<String> {
    passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|f| f.len() == 7 && f[0] == user).map(|f| f[6].to_string())
}

fn pick_shells(own: Option<String>, listed: &str, there: impl Fn(&str) -> bool) -> Vec<Shell> {
    let mut all: Vec<Shell> = Vec::new();
    let mut add = |program: &str, yours: bool| {
        let name = program.rsplit('/').next().unwrap_or_default();
        // (these are in the list and aren't something to type into, or are a bash that's locked down)
        let other = ["false", "git-shell", "rbash", "tmux", "screen", "sudosh"].contains(&name) || name.contains("nologin");
        if name.is_empty() || (other && !yours) || all.iter().any(|s| s.name == name) { return; }
        all.push(Shell { name: name.into(), program: program.into(), yours });
    };
    if let Some(own) = &own { add(own, true); }
    for line in listed.lines().map(str::trim).filter(|l| l.starts_with('/') && there(l)) { add(line, false); }
    add("/bin/sh", false);
    all
}

/// Other PCs that ssh has a name for.
pub fn pcs() -> Vec<String> {
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else { return Vec::new() };
    pcs_in(&std::fs::read_to_string(home.join(".ssh/config")).unwrap_or_default())
}

fn pcs_in(config: &str) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for line in config.lines() {
        let Some((key, names)) = line.trim().split_once(|c: char| c.is_whitespace() || c == '=') else { continue };
        if !key.eq_ignore_ascii_case("host") { continue; }
        for name in names.split_whitespace().map(|w| w.trim_matches('"')) {
            if name.contains(['*', '?', '!']) || name.starts_with('-') || all.iter().any(|a| a == name) { continue; }
            all.push(name.into());
        }
    }
    all.truncate(8);
    all
}

/// What it was started with: a folder to begin in, and something to run in place of the shell.
#[derive(Debug, Default, PartialEq)]
pub struct Asked { pub folder: Option<PathBuf>, pub run: Option<Vec<String>> }

pub fn asked(words: impl IntoIterator<Item = String>) -> Asked {
    let mut asked = Asked::default();
    let mut words = words.into_iter();
    while let Some(word) = words.next() {
        match word.as_str() {
            "-e" | "-x" | "--execute" | "--" => {
                let rest: Vec<String> = words.collect();
                // (one word with spaces in it is a whole line, as some programs hand it over)
                asked.run = match rest.as_slice() { [] => None, [one] if one.contains(' ') => Some(vec!["/bin/sh".into(), "-c".into(), one.clone()]), _ => Some(rest) };
                break;
            }
            "--working-directory" | "--cwd" | "-d" => asked.folder = words.next().map(PathBuf::from),
            other => {
                let folder = other.strip_prefix("--working-directory=").or_else(|| other.strip_prefix("--cwd=")).or_else(|| (!other.starts_with('-')).then_some(other));
                if let Some(folder) = folder { asked.folder = Some(folder.into()); }
            }
        }
    }
    asked
}

/// A program to run, or a shell that says it isn't here.
pub fn or_say(run: Vec<String>) -> Vec<String> {
    let there = run.first().is_some_and(|p| if p.contains('/') { Path::new(p).exists() } else { std::env::var_os("PATH").is_some_and(|all| std::env::split_paths(&all).any(|d| d.join(p).is_file())) });
    if there { return run; }
    ["/bin/sh", "-c", "printf '%s\\n\\n' \"$1 isn't on this PC.\"; exec \"${SHELL:-/bin/sh}\"", "sh"].into_iter().map(String::from).chain(run.into_iter().take(1)).collect()
}

/// Another PC over ssh. What went wrong stays to be read: the tab doesn't close with it.
pub fn to_pc(pc: &str) -> Vec<String> {
    let line = "ssh \"$1\"; c=$?; if [ $c -eq 255 ]; then printf '\\n%s\\n' \"The connection to $1 ended. Press Enter to close this.\"; read -r _; fi; exit $c";
    ["/bin/sh", "-c", line, "sh", pc].map(String::from).to_vec()
}

/// A path as it's typed in a shell.
pub fn typed(path: &Path) -> String {
    let text = path.to_string_lossy();
    if !text.is_empty() && text.chars().all(|c| c.is_alphanumeric() || "/._-+@%:,".contains(c)) { return text.into_owned(); }
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// The files something dragged here says it is.
pub fn files_in(list: &str) -> Vec<PathBuf> {
    list.lines().filter_map(|l| l.trim().strip_prefix("file://")).filter_map(|l| {
        let bytes = l.strip_prefix("localhost").unwrap_or(l).as_bytes();
        let (mut out, mut i) = (Vec::new(), 0);
        while i < bytes.len() {
            let coded = (bytes[i] == b'%').then(|| bytes.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
            out.push(coded.unwrap_or(bytes[i]));
            i += if coded.is_some() { 3 } else { 1 };
        }
        // (a name with a line's end in it would press Enter)
        String::from_utf8(out).ok().filter(|p| p.starts_with('/') && !p.chars().any(char::is_control)).map(PathBuf::from)
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_was_kept_is_read_and_nonsense_is_not() {
        assert_eq!(Prefs::read(&json!({})), Prefs::default());
        let p = Prefs::read(&json!({ "colors": 2, "size": 900, "see_through": -4, "cursor": 7, "blinks": false, "shell": "fish", "quick_keys": true }));
        assert_eq!(p, Prefs { colors: 2, size: 32, see_through: 0, cursor: 1, blinks: false, shell: "fish".into(), quick_keys: true });
        assert_eq!(Prefs::read(&p.all()), p);
    }

    #[test]
    fn shells_and_other_pcs() {
        let listed = "# shells\n/bin/sh\n/bin/bash\n/usr/bin/bash\n/usr/bin/fish\n/usr/sbin/nologin\n/usr/bin/tmux\n/gone/zsh\n";
        let all = pick_shells(Some("/usr/bin/bash".into()), listed, |p| !p.starts_with("/gone"));
        assert_eq!(all.iter().map(|s| (s.name.as_str(), s.yours)).collect::<Vec<_>>(), [("bash", true), ("sh", false), ("fish", false)]);
        assert_eq!(pick_shells(None, "", |_| true).len(), 1, "there is always one");
        assert_eq!(own_shell("root:x:0:0::/root:/bin/sh\nkit:x:1000:1000:Kit:/home/kit:/usr/bin/fish\n", "kit").as_deref(), Some("/usr/bin/fish"));
        assert_eq!(pcs_in("Host home-server nas\n  HostName 10.0.0.2\nHost *\n  User kit\nhost=\"garage\"\nHost !nas -odd nas\n"), ["home-server", "nas", "garage"]);
    }

    #[test]
    fn what_other_programs_start_it_with() {
        let a = |w: &[&str]| asked(w.iter().map(|s| s.to_string()));
        assert_eq!(a(&[]), Asked::default());
        assert_eq!(a(&["-e", "htop", "-d", "5"]).run.unwrap(), ["htop", "-d", "5"]);
        assert_eq!(a(&["-e", "ls -la"]).run.unwrap(), ["/bin/sh", "-c", "ls -la"]);
        assert_eq!(a(&["--working-directory=/srv", "--", "ls"]), Asked { folder: Some("/srv".into()), run: Some(vec!["ls".into()]) });
        assert_eq!(a(&["/tmp"]).folder, Some("/tmp".into()));
        assert_eq!(or_say(vec!["/bin/sh".into()]), ["/bin/sh"]);
        assert_eq!(or_say(vec!["/no/such".into(), "x".into()]).last().unwrap(), "/no/such");
    }

    #[test]
    fn files_dropped_here() {
        let all = files_in("# list\r\nfile:///home/kit/Old%20truck.jpg\r\nfile://localhost/a'b\r\nhttps://x.y\r\nfile:///bad%0Aname\r\nfile:///odd%zz\r\n");
        assert_eq!(all.iter().map(|p| typed(p)).collect::<Vec<_>>(), ["'/home/kit/Old truck.jpg'", "'/a'\\''b'", "/odd%zz"]);
    }
}
