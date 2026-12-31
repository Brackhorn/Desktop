//! Which language a file is in, and what each piece of it is, so it can be colored.
use std::{ops::Range, path::Path};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece { Comment, Word, Name, Number, Text }

pub struct Lang {
    pub name: &'static str,
    /// Endings, and whole file names.
    files: &'static str,
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    /// What can go on over more than one line.
    long: &'static [&'static str],
    words: &'static str,
    /// Words that stand for a value.
    values: &'static str,
    /// What comes after one of these is a new name.
    names: &'static str,
}

const PLAIN: Lang = Lang { name: "Plain text", files: "", line: &[], block: None, quotes: "", long: &[], words: "", values: "", names: "" };
const SLASHES: Lang = Lang { line: &["//"], block: Some(("/*", "*/")), quotes: "\"'", ..PLAIN };

pub static LANGS: [Lang; 20] = [
    Lang { name: "Plain text", files: "txt log text", ..PLAIN },
    Lang { name: "C, C++", files: "c h cpp cc cxx hpp hh ino", words: "auto break case class const constexpr continue default delete do else enum explicit extern for friend goto if inline namespace new noexcept operator override private protected public register return sizeof static struct switch template this throw try catch typedef typename union using virtual volatile while int char float double bool void long short unsigned signed", values: "true false nullptr NULL", names: "class struct enum namespace", ..SLASHES },
    Lang { name: "C#", files: "cs", words: "abstract as async await base break case catch class const continue default do else enum event explicit extern finally fixed for foreach get if implicit in interface internal is lock namespace new operator out override params partial private protected public readonly record ref return sealed set static struct switch this throw try typeof unsafe using var virtual void while yield int string bool float double char byte long object decimal", values: "true false null", names: "class struct enum interface namespace record", ..SLASHES },
    Lang { name: "CSS", files: "css scss less", block: Some(("/*", "*/")), quotes: "\"'", words: "important media import supports keyframes font-face", values: "none auto inherit initial", ..PLAIN },
    Lang { name: "GDScript", files: "gd", line: &["#"], quotes: "\"'", long: &["\"\"\"", "'''"], words: "and as assert await break breakpoint class class_name const continue elif else enum extends for func if in is match not onready or pass return self setget signal static super tool var when while export", values: "true false null PI TAU INF NAN", names: "func class class_name signal enum", ..PLAIN },
    Lang { name: "Go", files: "go", quotes: "\"'", long: &["`"], words: "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var string int int64 uint byte rune bool float64 error any", values: "true false nil iota", names: "func type", ..SLASHES },
    Lang { name: "HTML, XML", files: "html htm xml svg xhtml ui policy", block: Some(("<!--", "-->")), quotes: "\"'", ..PLAIN },
    Lang { name: "Java, Kotlin", files: "java kt kts", long: &["\"\"\""], words: "abstract as break case catch class companion const continue data default do else enum extends final finally for fun if implements import in instanceof interface internal is lateinit new object open override package private protected public return sealed static super switch this throw throws try val var void when while by suspend int long float double boolean char byte short", values: "true false null", names: "class interface enum fun object", ..SLASHES },
    Lang { name: "JavaScript", files: "js mjs cjs jsx ts tsx", long: &["`"], words: "as async await break case catch class const continue debugger default delete do else enum export extends finally for from function get if implements import in instanceof interface let new of private public readonly return set static super switch this throw try type typeof var void while with yield string number boolean any unknown never", values: "true false null undefined NaN Infinity", names: "function class interface type enum", ..SLASHES },
    Lang { name: "JSON", files: "json jsonc", line: &["//"], quotes: "\"", values: "true false null", ..PLAIN },
    Lang { name: "Lua", files: "lua", line: &["--"], block: Some(("--[[", "]]")), quotes: "\"'", words: "and break do else elseif end for function goto if in local not or repeat return then until while", values: "true false nil", names: "function", ..PLAIN },
    Lang { name: "Markdown", files: "md markdown", block: Some(("<!--", "-->")), long: &["```"], ..PLAIN },
    Lang { name: "Python", files: "py pyw", line: &["#"], quotes: "\"'", long: &["\"\"\"", "'''"], words: "and as assert async await break class continue def del elif else except finally for from global if import in is lambda match case nonlocal not or pass raise return try while with yield", values: "True False None self", names: "def class", ..PLAIN },
    Lang { name: "Qt QML", files: "qml", long: &["`"], words: "import property signal function readonly required default alias on var let const if else for while return switch case break new int real string bool color url", values: "true false null undefined parent", names: "function signal component", ..SLASHES },
    Lang { name: "Rust", files: "rs", quotes: "\"", words: "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return static struct super trait type union unsafe use where while u8 u16 u32 u64 u128 usize i8 i16 i32 i64 i128 isize f32 f64 bool char str String Vec Option Result Box", values: "true false None Some Ok Err self Self", names: "fn struct enum trait mod type union", ..SLASHES },
    Lang { name: "Settings file", files: "conf cfg ini toml desktop service timer socket rules env properties hosts fstab passwd group resolv.conf", line: &["#", ";"], quotes: "\"'", long: &["\"\"\""], values: "true false yes no on off", ..PLAIN },
    Lang { name: "Shell", files: "sh bash zsh fish .bashrc .profile .zshrc PKGBUILD", line: &["#"], quotes: "\"'", words: "if then else elif fi for while until do done case esac in function select return exit local export readonly declare set unset shift break continue source alias echo cd test", values: "true false", names: "function", ..PLAIN },
    Lang { name: "SQL", files: "sql", line: &["--"], block: Some(("/*", "*/")), quotes: "'\"", words: "select from where and or not insert into values update set delete create table drop alter add index view join left right inner outer on group by order having limit offset as distinct union all primary key foreign references default unique case when then else end begin commit rollback SELECT FROM WHERE AND OR NOT INSERT INTO VALUES UPDATE SET DELETE CREATE TABLE DROP ALTER ADD INDEX VIEW JOIN LEFT RIGHT INNER OUTER ON GROUP BY ORDER HAVING LIMIT OFFSET AS DISTINCT UNION ALL PRIMARY KEY FOREIGN REFERENCES DEFAULT UNIQUE CASE WHEN THEN ELSE END BEGIN COMMIT ROLLBACK", values: "null true false NULL TRUE FALSE", ..PLAIN },
    Lang { name: "YAML", files: "yml yaml", line: &["#"], quotes: "\"'", values: "true false null yes no", ..PLAIN },
    Lang { name: "Zig", files: "zig", line: &["//"], quotes: "\"'", words: "const var fn pub return if else while for switch break continue defer errdefer try catch orelse struct enum union error comptime inline extern export test and or usize u8 u16 u32 u64 i8 i16 i32 i64 f32 f64 bool void type", values: "true false null undefined", names: "fn", ..PLAIN },
];

/// The language a file with this name is in, by what it's called or how it begins.
pub fn of(path: Option<&Path>, text: &str) -> usize {
    let name = path.and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ending = name.rsplit_once('.').map(|(_, e)| e.to_lowercase());
    let has = |l: &Lang, what: &str| l.files.split(' ').any(|f| f == what);
    if !name.is_empty() {
        if let Some(i) = LANGS.iter().position(|l| has(l, &name)) { return i; }
        if let Some(i) = ending.and_then(|e| LANGS.iter().position(|l| has(l, &e))) { return i; }
    }
    let first = text.lines().next().unwrap_or("");
    let named = |n: &str| LANGS.iter().position(|l| l.name == n).unwrap_or(0);
    if first.starts_with("#!") { return if first.contains("python") { named("Python") } else if first.contains("sh") { named("Shell") } else { 0 }; }
    if first.starts_with("<?xml") || first.to_lowercase().starts_with("<!doctype html") { return named("HTML, XML"); }
    0
}

fn starts(text: &str, at: usize, any: &[&'static str]) -> Option<&'static str> { any.iter().copied().find(|s| text[at..].starts_with(s)) }

/// The pieces of `text` that have a color, in order.
pub fn pieces(lang: &Lang, text: &str) -> Vec<(Range<usize>, Piece)> {
    let mut all = Vec::new();
    if lang.name == "Plain text" { return all; }
    let words: std::collections::HashSet<&str> = lang.words.split(' ').collect();
    let values: std::collections::HashSet<&str> = lang.values.split(' ').collect();
    let names: std::collections::HashSet<&str> = lang.names.split(' ').collect();
    let (html, markdown) = (lang.name.starts_with("HTML"), lang.name == "Markdown");
    let bytes = text.as_bytes();
    let line_end = |from: usize| text[from..].find('\n').map_or(text.len(), |n| from + n);
    let mut i = 0;
    let (mut line_start, mut naming, mut tag) = (true, false, false);
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap_or(' ');
        if ch.is_whitespace() { if ch == '\n' { line_start = true; naming = false; } i += ch.len_utf8(); continue; }
        if let Some((open, close)) = lang.block.filter(|(o, _)| text[i..].starts_with(o)) {
            let end = text[i + open.len()..].find(close).map_or(text.len(), |n| i + open.len() + n + close.len());
            all.push((i..end, Piece::Comment));
            i = end;
            continue;
        }
        // (a # inside a word of a shell script or an address isn't a comment)
        if starts(text, i, lang.line).is_some() && (i == 0 || !lang.line.contains(&"#") || bytes[i - 1].is_ascii_whitespace()  || !matches!(ch, '#' | ';') || (lang.name == "Python" || lang.name == "GDScript")) {
            let end = line_end(i);
            all.push((i..end, Piece::Comment));
            i = end;
            continue;
        }
        if markdown && line_start && ch == '#' {
            let end = line_end(i);
            all.push((i..end, Piece::Word));
            i = end;
            continue;
        }
        if let Some(long) = starts(text, i, lang.long) {
            let end = text[i + long.len()..].find(long).map_or(text.len(), |n| i + long.len() + n + long.len());
            all.push((i..end, Piece::Text));
            line_start = false;
            i = end;
            continue;
        }
        line_start = false;
        if lang.quotes.contains(ch) && (!html || tag) {
            let end = string_end(text, i, ch);
            // A key in JSON is a name, and what's after it the text.
            let key = lang.name == "JSON" && text[end..].trim_start().starts_with(':');
            all.push((i..end, if key { Piece::Name } else { Piece::Text }));
            i = end;
            continue;
        }
        if html && ch == '<' { tag = true; naming = true; i += 1; continue; }
        if html && ch == '>' { tag = false; naming = false; i += 1; continue; }
        if ch.is_ascii_digit() {
            let end = text[i..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '.')).map_or(text.len(), |n| i + n);
            if !markdown && (!html || tag) { all.push((i..end, Piece::Number)); }
            i = end;
            continue;
        }
        if ch.is_alphabetic() || ch == '_' {
            let dash = |c: char| c == '-' && (html || lang.name == "CSS" || lang.name == "YAML");
            let end = text[i..].find(|c: char| !(c.is_alphanumeric() || c == '_' || dash(c))).map_or(text.len(), |n| i + n);
            let word = &text[i..end];
            // Letters right before a quote belong to it: f"...", b"...".
            if end - i <= 2 && word.chars().all(|c| "rbfuRBFUL".contains(c)) && let Some(q) = text[end..].chars().next().filter(|q| lang.quotes.contains(*q)) {
                let to = match starts(text, end, lang.long) {
                    Some(long) => text[end + long.len()..].find(long).map_or(text.len(), |n| end + long.len() + n + long.len()),
                    None => string_end(text, end, q),
                };
                all.push((i..to, Piece::Text));
                i = to;
                continue;
            }
            let key = matches!(lang.name, "YAML" | "Settings file" | "CSS") && text[end..].trim_start_matches([' ', '\t']).starts_with(if lang.name == "Settings file" { '=' } else { ':' });
            let piece = if naming || key { Some(Piece::Name) } else if values.contains(word) { Some(Piece::Number) } else if words.contains(word) { Some(Piece::Word) } else if html && tag { Some(Piece::Word) } else { None };
            naming = !html && names.contains(word);
            if let Some(piece) = piece { all.push((i..end, piece)); }
            i = end;
            continue;
        }
        if !(html && ch == '/') { naming = false; }
        i += ch.len_utf8();
    }
    all
}

/// Where text in quotes ends: at the same quote, or with the line when there's none.
fn string_end(text: &str, at: usize, quote: char) -> usize {
    let mut skip = false;
    for (i, c) in text[at + 1..].char_indices() {
        if skip { skip = false; continue; }
        match c {
            '\\' => skip = true,
            '\n' => return at + 1 + i,
            c if c == quote => return at + 2 + i,
            _ => {}
        }
    }
    text.len()
}

/// More than this many aren't counted.
pub const MOST: usize = 5000;

/// Every place `what` is. Capitals only count when some were typed.
pub fn find(text: &str, what: &str) -> Vec<Range<usize>> {
    let mut all = Vec::new();
    let Some(first) = what.chars().next() else { return all };
    let exact = what.chars().any(char::is_uppercase);
    let same = |a: char, b: char| a == b || (!exact && a.to_lowercase().eq(b.to_lowercase()));
    let mut from = 0;
    for (i, c) in text.char_indices() {
        if i < from || !same(c, first) { continue; }
        let mut end = i;
        let mut rest = text[i..].chars();
        if what.chars().all(|w| rest.next().is_some_and(|c| { end += c.len_utf8(); same(c, w) })) {
            all.push(i..end);
            from = end;
            if all.len() >= MOST { break; }
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    fn see(lang: &str, text: &str) -> Vec<(String, Piece)> {
        let lang = LANGS.iter().find(|l| l.name == lang).unwrap();
        pieces(lang, text).into_iter().map(|(r, p)| (text[r].to_string(), p)).collect()
    }

    #[test]
    fn python_as_on_the_board() {
        let got = see("Python", "# How full\nimport shutil\ndef full(path):\n    return 100\nwhile True:\n    print(f\"{name} is\")\n");
        let want = [("# How full", Piece::Comment), ("import", Piece::Word), ("def", Piece::Word), ("full", Piece::Name), ("return", Piece::Word), ("100", Piece::Number), ("while", Piece::Word), ("True", Piece::Number), ("f\"{name} is\"", Piece::Text)];
        assert_eq!(got, want.map(|(t, p)| (t.to_string(), p)));
    }

    #[test]
    fn others() {
        assert_eq!(see("Rust", "fn go<'a>(x: &'a str) { \"a\\\"b\" } /* c */")[1].0, "go");
        assert_eq!(see("Rust", "fn go<'a>(x: &'a str) { \"a\\\"b\" } /* c */").last().unwrap(), &("/* c */".to_string(), Piece::Comment));
        assert_eq!(see("JSON", "{\"a\": \"b\", \"n\": 4}"), [("\"a\"".into(), Piece::Name), ("\"b\"".into(), Piece::Text), ("\"n\"".into(), Piece::Name), ("4".into(), Piece::Number)]);
        assert_eq!(see("Shell", "echo a#b # c")[1].0, "# c");
        assert_eq!(see("HTML, XML", "<a href=\"x\">it's 5</a>").iter().filter(|(_, p)| *p == Piece::Text).count(), 1);
        assert_eq!(see("Python", "x = 'not closed\ny = 1").len(), 2);
        assert!(see("Plain text", "if 1").is_empty());
        // nothing in any language stops it or reaches past the end
        for l in &LANGS {
            for t in ["", "\"", "/*", "'''", "é猫\"é", "`x", "#", "\\", "<!--", "0x", "f\"\"\""] {
                for (r, _) in pieces(l, t) { assert!(r.end <= t.len() && t.get(r).is_some(), "{} {t:?}", l.name); }
            }
        }
    }

    #[test]
    fn which_language() {
        let of = |p: &str, t: &str| LANGS[super::of(Some(Path::new(p)), t)].name;
        assert_eq!((of("/a/drives.py", ""), of("/etc/hosts", ""), of("/a/b", "#!/bin/sh\n"), of("/a/b.TXT", ""), of("/a/x.rs", "")), ("Python", "Settings file", "Shell", "Plain text", "Rust"));
    }

    #[test]
    fn finds() {
        assert_eq!(find("Full, full and FULL", "full"), [0..4, 6..10, 15..19]);
        assert_eq!(find("Full, full", "Full"), [0..4]);
        assert_eq!(find("aaa", "aa"), [0..2]);
        assert_eq!(find("éÉ", "é").len(), 2);
        assert!(find("a", "").is_empty());
    }
}
