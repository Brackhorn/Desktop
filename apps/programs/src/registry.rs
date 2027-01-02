//! What a program wrote in its registry: what it's called among the installed ones, and which files it opens. Each program has a registry of its
//! own, kept as text in its room: the way Windows' own regedit saves one ("How to add, modify, or delete registry subkeys and values by using a .reg
//! file"), or the way Proton keeps it, which differs in small things.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Key { pub path: String, pub words: Vec<(String, String)>, pub numbers: Vec<(String, u32)> }

impl Key {
    pub fn get(&self, name: &str) -> &str { self.words.iter().find(|w| w.0.eq_ignore_ascii_case(name)).map_or("", |w| w.1.as_str()) }
    pub fn number(&self, name: &str) -> Option<u32> { self.numbers.iter().find(|w| w.0.eq_ignore_ascii_case(name)).map(|w| w.1) }
}

fn letters(b: &[u8]) -> String {
    match b { [0xff, 0xfe, rest @ ..] => String::from_utf16_lossy(&rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()), [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(), _ => String::from_utf8_lossy(b).into_owned() }
}

/// What's between quotes, and the rest after it.
fn quoted(t: &str) -> Option<(String, &str)> {
    let t = t.strip_prefix('"')?;
    let mut out = String::new();
    let mut c = t.char_indices();
    while let Some((i, ch)) = c.next() {
        match ch {
            '"' => return Some((out, &t[i + 1..])),
            '\\' => match c.next()?.1 {
                'n' => out.push('\n'), 'r' => out.push('\r'), 't' => out.push('\t'), '0' => out.push('\0'),
                'x' => {
                    let hex: String = c.clone().map(|x| x.1).take_while(char::is_ascii_hexdigit).take(4).collect();
                    for _ in 0..hex.len() { c.next(); }
                    out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
                }
                other => out.push(other),
            },
            ch => out.push(ch),
        }
    }
    None
}

pub const HEAD: &str = "Windows Registry Editor Version 5.00";

pub fn read(text: &[u8], hive: &str) -> Vec<Key> {
    let text = letters(text);
    let mut out: Vec<Key> = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let mut line = line.trim().to_string();
        if let Some(l) = line.strip_prefix('[') {
            let Some(end) = l.rfind(']') else { continue };
            // (Proton doubles the backslashes, and says the time after it)
            let path = l[..end].replace("\\\\", "\\");
            out.push(Key { path: if path.to_uppercase().starts_with("HKEY_") { path } else { format!("{hive}\\{path}") }, ..Key::default() });
            continue;
        }
        while line.ends_with('\\') && !line.ends_with("\\\\") { line.pop(); let Some(more) = lines.next() else { break }; line.push_str(more.trim()); }
        let Some(key) = out.last_mut() else { continue };
        let Some((name, rest)) = (if let Some(r) = line.strip_prefix('@') { Some((String::new(), r)) } else { quoted(&line) }) else { continue };
        let Some(value) = rest.trim_start().strip_prefix('=') else { continue };
        let low = value.to_ascii_lowercase();
        if let Some((v, _)) = quoted(value) { key.words.push((name, v.replace('\0', ""))); }
        else if let Some((v, _)) = value.split_once(':').filter(|v| v.0.starts_with("str(")).and_then(|v| quoted(v.1)) { key.words.push((name, v.replace('\0', ""))); }
        else if let Some(n) = low.strip_prefix("dword:").and_then(|n| u32::from_str_radix(n.trim(), 16).ok()) { key.numbers.push((name, n)); }
        else if let Some(h) = low.strip_prefix("hex(2):").or_else(|| low.strip_prefix("hex(1):")) {
            let b: Vec<u8> = h.split(',').map_while(|b| u8::from_str_radix(b.trim(), 16).ok()).collect();
            key.words.push((name, crate::file::wide(&b)));
        }
    }
    out
}

/// Every registry there is in a program's room.
pub fn all(places: &[PathBuf]) -> Vec<Key> {
    let mut out = Vec::new();
    for d in places {
        let mut files: Vec<PathBuf> = std::fs::read_dir(d).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("reg"))).collect();
        files.sort();
        for f in files {
            let yours = f.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase().starts_with("user"));
            if f.metadata().is_ok_and(|m| m.len() < 256 << 20) && let Ok(b) = std::fs::read(&f) { out.extend(read(&b, if yours { "HKEY_CURRENT_USER" } else { "HKEY_LOCAL_MACHINE" })); }
        }
    }
    out
}

/// The program an installer wrote down for taking it off again: what "Apps" shows on Windows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Installed { pub name: String, pub version: String, pub maker: String, pub icon: String, pub place: String }

pub fn installed(keys: &[Key]) -> Vec<Installed> {
    keys.iter().filter(|k| k.path.to_lowercase().rsplit_once('\\').is_some_and(|(up, _)| up.ends_with("\\microsoft\\windows\\currentversion\\uninstall")))
        .filter(|k| !k.get("DisplayName").is_empty() && k.number("SystemComponent") != Some(1) && k.get("ParentKeyName").is_empty())
        .map(|k| Installed { name: k.get("DisplayName").trim().into(), version: k.get("DisplayVersion").trim().into(), maker: k.get("Publisher").trim().into(), icon: k.get("DisplayIcon").into(), place: k.get("InstallLocation").into() }).collect()
}

/// The kinds of file something in it opens (without the dot), and the line that does.
pub fn opens(keys: &[Key]) -> Vec<(String, String)> {
    let classes = |p: &str| -> Option<String> { let l = p.to_lowercase(); ["hkey_classes_root\\", "hkey_local_machine\\software\\classes\\", "hkey_current_user\\software\\classes\\"].iter().find_map(|c| l.strip_prefix(c).map(String::from)) };
    let mut line: std::collections::HashMap<String, String> = Default::default();
    for k in keys { if let Some(id) = classes(&k.path).and_then(|p| p.strip_suffix("\\shell\\open\\command").map(String::from)) { line.insert(id, k.get("").into()); } }
    let mut out: Vec<(String, String)> = Vec::new();
    for k in keys {
        let Some(p) = classes(&k.path) else { continue };
        let Some(ext) = p.strip_prefix('.').map(|e| e.split('\\').next().unwrap_or("").to_string()).filter(|e| !e.is_empty() && e.len() <= 16 && e.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+'))) else { continue };
        let ids: Vec<String> = if p.ends_with("\\openwithprogids") { k.words.iter().map(|w| w.0.to_lowercase()).collect() } else if p == format!(".{ext}") { vec![k.get("").to_lowercase(), p.clone()] } else { continue };
        if let Some(l) = ids.iter().filter(|i| !i.is_empty()).find_map(|i| line.get(i)) && !out.iter().any(|o| o.0 == ext) { out.push((ext, l.clone())); }
    }
    out.sort();
    out
}

/// Makers in the registry that are the system itself.
const SYSTEMS: [&str; 6] = ["microsoft", "wine", "classes", "policies", "valve", ""];

/// Whose part a key under Software is ("[" is off already).
fn maker(k: &str) -> Option<String> {
    // (Proton doubles the backslashes, ours says whose part it is)
    let k = k.to_lowercase().replace("\\\\", "\\");
    let k = ["hkey_current_user\\", "hkey_local_machine\\"].iter().find_map(|h| k.strip_prefix(h)).unwrap_or(&k);
    k.strip_prefix("software\\").map(|r| r.strip_prefix("wow6432node\\").unwrap_or(r).split(['\\', ']']).next().unwrap_or("").to_string())
}

/// The other half of our layer's: what programs wrote, and which files they open.
pub fn theirs(text: &str) -> String {
    let (mut out, mut take) = (String::new(), false);
    for l in text.lines() {
        if let Some(k) = l.strip_prefix('[') { take = k.to_lowercase().starts_with("hkey_classes_root\\") || maker(k).is_some_and(|m| m == "classes" && !k.to_lowercase().ends_with("\\classes]") || !SYSTEMS.contains(&m.as_str())); }
        if take { out.push_str(l); out.push_str("\r\n"); }
    }
    out
}

/// A text the way Windows writes one down; one with a new line in it, or that's more than one, as its bytes.
fn written(t: &str, kind: u8) -> String {
    if kind == 1 && !t.contains(char::is_control) { return format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\"")) }
    format!("hex({kind}):{}", t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(","))
}

/// What programs wrote in Proton's registry, in our layer's words. (Which files they open stays: there, Windows' own are among them.)
pub fn from_proton(text: &str, hive: &str) -> String {
    let (mut out, mut lines, mut take): (Vec<String>, _, bool) = (Vec::new(), text.lines(), false);
    while let Some(l) = lines.next() {
        let mut l = l.trim().to_string();
        if let Some(k) = l.strip_prefix('[') {
            take = false;
            let Some(k) = k.rfind(']').map(|e| &k[..e]).filter(|k| maker(k).is_some_and(|m| !SYSTEMS.contains(&m.as_str()))) else { continue };
            let Some((k, _)) = quoted(&format!("\"{k}\"")).filter(|k| k.1.is_empty() && !k.0.contains(char::is_control)) else { continue };
            take = true;
            out.push(format!("[{hive}\\{k}]\n"));
            continue;
        }
        while l.ends_with('\\') && !l.ends_with("\\\\") { l.pop(); let Some(more) = lines.next() else { break }; l.push_str(more.trim()); }
        let Some(key) = out.last_mut().filter(|_| take) else { continue };
        let Some((name, v)) = (if let Some(r) = l.strip_prefix('@') { Some((String::new(), r)) } else { quoted(&l) }).and_then(|(n, r)| Some((n, r.strip_prefix('=')?))) else { continue };
        if name.contains(char::is_control) { continue }
        let value = if let Some((t, "")) = quoted(v) { written(&t, 1) }
            else if let Some((t, "")) = v.strip_prefix("str(2):").and_then(quoted) { written(&t, 2) }
            else if let Some((t, "")) = v.strip_prefix("str(7):").and_then(quoted) { written(&t, 7) }
            else if v.strip_prefix("dword:").is_some_and(|n| n.len() == 8 && n.bytes().all(|b| b.is_ascii_hexdigit())) { v.into() }
            else if v.starts_with("hex") && v.split_once(':').is_some_and(|(k, b)| (k == "hex" || k.strip_prefix("hex(").and_then(|k| k.strip_suffix(')')).is_some_and(|k| !k.is_empty() && k.bytes().all(|b| b.is_ascii_hexdigit()))) && b.split(',').all(|b| b.is_empty() || b.len() == 2 && b.bytes().all(|b| b.is_ascii_hexdigit()))) { v.into() }
            else { continue };
        key.push_str(&format!("{}={value}\n", if name.is_empty() { "@".into() } else { written(&name, 1) }));
    }
    out.join("\n")
}

/// The file of your own settings, our layer's or Proton's, with what programs wrote taken out; what's Windows' own stays.
pub fn fresh(text: &str) -> String {
    let (mut out, mut keep) = (String::with_capacity(text.len()), true);
    for l in text.split_inclusive('\n') {
        if let Some(k) = l.strip_prefix('[') {
            keep = maker(k).is_none_or(|m| SYSTEMS.contains(&m.as_str()));
        }
        if keep { out.push_str(l); }
    }
    out
}

/// Where a program's own files say "C:\…" and where that really is, whatever the case of its letters.
pub fn real(root: &Path, rest: &str) -> Option<PathBuf> {
    let mut at = root.to_path_buf();
    for part in rest.split(['\\', '/']).filter(|p| !p.is_empty() && *p != ".") {
        if part == ".." { return None }
        let exact = at.join(part);
        at = if exact.exists() { exact } else { std::fs::read_dir(&at).ok()?.flatten().find(|e| e.file_name().to_string_lossy().to_lowercase() == part.to_lowercase())?.path() };
    }
    Some(at)
}

#[cfg(test)]
mod tests {
    use super::*;

    const OURS: &str = "Windows Registry Editor Version 5.00\r\n\r\n[HKEY_LOCAL_MACHINE\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Sketcher_is1]\r\n\"DisplayName\"=\"Sketcher 4.2\"\r\n\"DisplayVersion\"=\"4.2\"\r\n\"Publisher\"=\"Northfield Software\"\r\n\"InstallLocation\"=\"C:\\\\Program Files\\\\Sketcher\\\\\"\r\n\"EstimatedSize\"=dword:00034800\r\n\r\n[HKEY_CLASSES_ROOT\\.skt]\r\n@=\"Sketcher.Drawing\"\r\n\r\n[HKEY_CLASSES_ROOT\\Sketcher.Drawing\\shell\\open\\command]\r\n@=\"\\\"C:\\\\Program Files\\\\Sketcher\\\\Sketcher.exe\\\" \\\"%1\\\"\"\r\n";
    const PROTONS: &str = "WINE REGISTRY Version 2\n;; All keys relative to \\\\Machine\n\n[Software\\\\Classes\\\\.skt] 1735000000\n#time=1db5\n@=\"Sketcher.Drawing\"\n\n[Software\\\\Classes\\\\Sketcher.Drawing\\\\shell\\\\open\\\\command] 1735000000\n@=str(2):\"\\\"C:\\\\Program Files\\\\Sketcher\\\\Sketcher.exe\\\" \\\"%1\\\"\"\n\n[Software\\\\Microsoft\\\\Windows\\\\CurrentVersion\\\\Uninstall\\\\Sketcher_is1] 1735000000\n\"DisplayName\"=\"Sketcher 4.2\"\n\"Publisher\"=\"Caf\\x00e9\"\n\"Long\"=hex:01,02,\\\n  03,04\n";

    #[test]
    fn both_ways_say_the_same() {
        for (t, hive, maker) in [(OURS, "", "Northfield Software"), (PROTONS, "HKEY_LOCAL_MACHINE", "Café")] {
            let k = read(t.as_bytes(), hive);
            let i = installed(&k);
            assert_eq!((i.len(), i[0].name.as_str(), i[0].maker.as_str()), (1, "Sketcher 4.2", maker), "{k:?}");
            assert_eq!(opens(&k), [("skt".to_string(), "\"C:\\Program Files\\Sketcher\\Sketcher.exe\" \"%1\"".to_string())]);
        }
        let wide: Vec<u8> = [0xff, 0xfe].into_iter().chain(OURS.encode_utf16().flat_map(u16::to_le_bytes)).collect();
        assert_eq!(read(&wide, ""), read(OURS.as_bytes(), ""));
        for cut in (0..PROTONS.len()).filter(|c| PROTONS.is_char_boundary(*c)) { let _ = (opens(&read(&PROTONS.as_bytes()[..cut], "x")), fresh(&PROTONS[..cut])); }
        assert!(read(&[0xff; 99], "x").is_empty());
    }

    #[test]
    fn what_programs_wrote_goes_from_one_to_the_other() {
        let t = theirs(OURS);
        assert!(t.starts_with("[HKEY_CLASSES_ROOT\\.skt]\r\n@=") && !t.contains("Uninstall"), "{t}");
        let t = "WINE REGISTRY Version 2\n\n[Software\\\\North\\\\Caf\\x00e9] 17\n#time=1\n\"Path\"=\"C:\\\\a \\\"b\\\"\"\n\"n\"=dword:0000000a\n\"e\"=str(2):\"%x%\"\n\"m\"=str(7):\"a\\0b\\0\"\n\"h\"=hex:01,\\\n  02\n\"two\"=\"a\\nb\"\n\"odd\"=link:x\n\n[Software\\\\Microsoft\\\\x] 17\n\"a\"=\"b\"\n";
        let f = from_proton(t, "HKEY_CURRENT_USER");
        assert_eq!(f, "[HKEY_CURRENT_USER\\Software\\North\\Café]\n\"Path\"=\"C:\\\\a \\\"b\\\"\"\n\"n\"=dword:0000000a\n\"e\"=hex(2):25,00,78,00,25,00,00,00\n\"m\"=hex(7):61,00,00,00,62,00,00,00,00,00\n\"h\"=hex:01,02\n\"two\"=hex(1):61,00,0a,00,62,00,00,00\n");
        for cut in (0..t.len()).filter(|c| t.is_char_boundary(*c)) { let _ = from_proton(&t[..cut], "x"); }
    }

    #[test]
    fn starting_fresh_takes_only_what_programs_wrote() {
        let t = "WINE REGISTRY Version 2\n\n[Control Panel\\\\Desktop] 1\n\"a\"=\"b\"\n\n[Software\\\\Northfield\\\\Sketcher] 2\n\"Zoom\"=\"3\"\n\n[Software\\\\Wine] 3\n\"c\"=\"d\"\n";
        let f = fresh(t);
        assert!(f.contains("Control Panel") && f.contains("\"c\"=\"d\"") && !f.contains("Northfield") && !f.contains("Zoom"), "{f}");
        let t = "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Control Panel\\Desktop]\n\"a\"=\"b\"\n\n[HKEY_CURRENT_USER\\Software\\Classes\\.skt]\n@=\"S\"\n\n[HKEY_CURRENT_USER\\Software\\Northfield\\Sketcher]\n\"Zoom\"=hex:01,\\\n  02\n\n[HKEY_CURRENT_USER\\Software\\WOW6432Node\\Northfield]\n\"Old\"=dword:00000001\n";
        let f = fresh(t);
        assert!(f.starts_with("Windows Registry Editor Version 5.00\n") && f.contains("\"a\"=\"b\"") && f.contains(".skt") && !f.contains("Northfield") && !f.contains("  02") && !f.contains("Old"), "{f}");
    }
}
