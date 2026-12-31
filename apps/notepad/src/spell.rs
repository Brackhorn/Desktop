//! Spelling, with Hunspell's own dictionaries: a word that isn't in them gets a line under it, and says what it might be. On and off, and
//! the language, are Settings' (Time and language, Check spelling); the words somebody added are kept in a list of their own.

use std::{cell::RefCell, collections::HashMap, ops::Range, path::{Path, PathBuf}, time::SystemTime};

pub struct Spell {
    dictionary: spellbook::Dictionary,
    known: RefCell<HashMap<String, bool>>,
    own: Vec<String>,
}

/// What Settings says: whether to check, in what language, and the words that are fine.
#[derive(Debug, Default, PartialEq)]
pub struct Wanted { pub on: bool, pub lang: String, pub fine: Vec<String> }

fn folder(var: &str, or: &str) -> PathBuf {
    std::env::var_os(var).map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(or))
}

fn asked() -> PathBuf { folder("XDG_CONFIG_HOME", ".config").join("KDE/Sonnet.conf") }
fn own() -> PathBuf { folder("XDG_CONFIG_HOME", ".config").join("brackhorn/words.txt") }

/// When Settings last changed it.
pub fn changed() -> Option<SystemTime> { std::fs::metadata(asked()).and_then(|m| m.modified()).ok() }

pub fn wanted() -> Wanted { read(&std::fs::read_to_string(asked()).unwrap_or_default()) }

fn read(text: &str) -> Wanted {
    let get = |k: &str| text.lines().find_map(|l| l.split_once('=').filter(|(n, _)| n.trim() == k).map(|(_, v)| v.trim().to_string()));
    let lang = get("defaultLanguage").filter(|l| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))).unwrap_or_else(|| "en_US".into());
    let fine = get(&format!("ignore_{lang}")).unwrap_or_default().split(',').map(|w| w.trim().to_string()).filter(|w| !w.is_empty()).collect();
    Wanted { on: get("checkerEnabledByDefault").is_some_and(|v| v.eq_ignore_ascii_case("true")), lang, fine }
}

fn letters(b: Vec<u8>, set: &str) -> Option<String> {
    match set.trim().to_ascii_uppercase().as_str() {
        "UTF-8" | "UTF8" => String::from_utf8(b).ok(),
        "ISO8859-1" | "ISO-8859-1" => Some(b.into_iter().map(char::from).collect()),
        _ => None,
    }
}

/// Reads the dictionary: a moment's work, so not on the window's own thread.
pub fn load(w: &Wanted) -> Option<Spell> {
    let dictionary = [folder("XDG_DATA_HOME", ".local/share").join("hunspell"), "/usr/share/hunspell".into()].iter().find_map(|d| from(d, &w.lang))?;
    let mut own: Vec<String> = std::fs::read_to_string(own()).unwrap_or_default().lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
    own.extend(w.fine.iter().cloned());
    Some(Spell { dictionary, known: Default::default(), own })
}

fn from(folder: &Path, lang: &str) -> Option<spellbook::Dictionary> {
    let (aff, dic) = (std::fs::read(folder.join(format!("{lang}.aff"))).ok()?, std::fs::read(folder.join(format!("{lang}.dic"))).ok()?);
    let set = String::from_utf8_lossy(&aff).lines().find_map(|l| l.trim_start_matches('\u{feff}').strip_prefix("SET ").map(str::to_string)).unwrap_or_else(|| "UTF-8".into());
    spellbook::Dictionary::new(&letters(aff, &set)?, &letters(dic, &set)?).ok()
}

/// The words of a text that spelling is about: no numbers, no addresses, no names of files, nothing in capitals.
pub fn words(text: &str) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut at = 0;
    for part in text.split_whitespace() {
        let start = at + text[at..].find(part).unwrap_or(0);
        at = start + part.len();
        let inner = part.trim_matches(|c: char| !c.is_alphanumeric());
        if inner.chars().any(|c| c.is_ascii_digit() || matches!(c, '/' | '\\' | '@' | '_' | '=' | '<' | '>' | '{' | '}' | '~' | '#' | '$')) { continue }
        // (a dot or a colon with a letter behind it: an address or a file)
        if inner.char_indices().any(|(i, c)| matches!(c, '.' | ':') && inner[i + 1..].starts_with(char::is_alphanumeric)) { continue }
        let mut from = None;
        for (i, c) in part.char_indices().chain([(part.len(), ' ')]) {
            let inside = c.is_alphabetic() || (matches!(c, '\'' | '’') && from.is_some() && part[i + c.len_utf8()..].starts_with(char::is_alphabetic));
            match (inside, from) {
                (true, None) => from = Some(i),
                (false, Some(f)) => { out.push(start + f..start + i); from = None; }
                _ => {}
            }
        }
    }
    out.retain(|r| { let w = &text[r.clone()]; w.chars().nth(1).is_some() && w.chars().any(char::is_lowercase) });
    out
}

impl Spell {
    pub fn right(&self, word: &str) -> bool {
        if let Some(r) = self.known.borrow().get(word) { return *r }
        let plain = word.replace('’', "'");
        let r = self.dictionary.check(&plain) || self.own.iter().any(|w| w.to_lowercase() == plain.to_lowercase());
        let mut known = self.known.borrow_mut();
        if known.len() > 20_000 { known.clear(); }
        known.insert(word.to_string(), r);
        r
    }

    pub fn instead(&self, word: &str) -> Vec<String> {
        let mut out = Vec::new();
        self.dictionary.suggest(&word.replace('’', "'"), &mut out);
        out.truncate(5);
        out
    }

    /// From now on this word is right.
    pub fn add(&mut self, word: &str) -> Result<(), String> {
        self.own.push(word.to_string());
        self.known.borrow_mut().clear();
        let file = own();
        if let Some(d) = file.parent() { std::fs::create_dir_all(d).map_err(|e| e.to_string())?; }
        let mut text = match std::fs::read_to_string(&file) { Ok(t) => t, Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(), Err(e) => return Err(e.to_string()) };
        if !text.is_empty() && !text.ends_with('\n') { text.push('\n'); }
        text += word;
        text.push('\n');
        crate::buffer::write_atomic(&file, text.as_bytes()).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_are_looked_at() {
        let t = "Leave at 6 AM, don't forget teh grill's lid. See brackhorn.com, /home/kit and v2 (naïve) x";
        let w: Vec<&str> = words(t).into_iter().map(|r| &t[r]).collect();
        assert_eq!(w, ["Leave", "at", "don't", "forget", "teh", "grill's", "lid", "See", "and", "naïve"]);
        assert!(words("").is_empty());
    }

    #[test]
    fn right_wrong_and_what_instead() {
        let dictionary = spellbook::Dictionary::new("SET UTF-8\nTRY esianrtolcdugmphbyfvkwz\nREP 1\nREP ie ei\n", "3\nreceive\nthe\ndon't\n").unwrap();
        let s = Spell { dictionary, known: Default::default(), own: vec!["Neverdeep".into()] };
        assert!(s.right("the") && s.right("The") && s.right("don’t") && s.right("neverdeep") && !s.right("recieve"));
        assert!(s.instead("recieve").contains(&"receive".to_string()));
    }

    #[test]
    fn settings_decide() {
        assert_eq!(read(""), Wanted { on: false, lang: "en_US".into(), fine: vec![] });
        assert_eq!(read("[General]\ndefaultLanguage=de_DE\ncheckerEnabledByDefault=true\nignore_de_DE=Kit, Robin\n"), Wanted { on: true, lang: "de_DE".into(), fine: vec!["Kit".into(), "Robin".into()] });
        assert_eq!(read("defaultLanguage=../x").lang, "en_US");
    }
}
