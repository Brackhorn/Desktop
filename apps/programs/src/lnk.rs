//! Windows' shortcuts (.lnk), from Microsoft's "[MS-SHLLINK]: Shell Link (.LNK) Binary File Format".

use crate::file::{u16_at, u32_at, wide};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Link { pub target: String, pub args: String, pub dir: String, pub icon: String, pub about: String }

/// Windows' one-byte letters (code page 1252), until a zero.
fn narrow(b: &[u8]) -> String {
    const HIGH: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ'];
    b.iter().take_while(|c| **c != 0).map(|c| if (0x80..0xa0).contains(c) { HIGH[*c as usize - 0x80] } else { *c as char }).collect()
}

pub fn read(b: &[u8]) -> Option<Link> {
    // (its size, and the number every shortcut has)
    if u32_at(b, 0)? != 0x4c || b.get(4..20)? != [1, 0x14, 2, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46] { return None }
    let flags = u32_at(b, 20)?;
    let has = |n: u32| flags >> n & 1 == 1;
    let mut at = 0x4c;
    let mut l = Link::default();
    if has(0) { at += 2 + u16_at(b, at)? as usize; }
    if has(1) {
        let size = u32_at(b, at)? as usize;
        let i = b.get(at..at.checked_add(size)?)?;
        let (head, what) = (u32_at(i, 4)?, u32_at(i, 8)?);
        if what & 1 == 1 {
            let text = |o: usize| u32_at(i, o).filter(|o| *o != 0).and_then(|o| i.get(o as usize..));
            if head >= 0x24 { l.target = text(28).map(wide).unwrap_or_default() + &text(32).map(wide).unwrap_or_default(); }
            if l.target.is_empty() { l.target = text(16).map(narrow).unwrap_or_default() + &text(24).map(narrow).unwrap_or_default(); }
        }
        at += size;
    }
    let mut near = String::new();
    for n in 2..=6 {
        if !has(n) { continue }
        let (count, each) = (u16_at(b, at)? as usize, if has(7) { 2 } else { 1 });
        let t = b.get(at + 2..at + 2 + count * each)?;
        let t = if each == 2 { wide(t) } else { narrow(t) };
        at += 2 + count * each;
        match n { 2 => l.about = t, 3 => near = t, 4 => l.dir = t, 5 => l.args = t, _ => l.icon = t }
    }
    // What's after it: the target with names in it (%ProgramFiles%\x.exe), when it isn't said before.
    while let Some(size) = u32_at(b, at).filter(|s| *s >= 8) {
        if u32_at(b, at + 4) == Some(0xa000_0001) && l.target.is_empty() && let Some(t) = b.get(at + 8 + 260..at + 8 + 260 + 520) { l.target = wide(t); }
        at = at.checked_add(size as usize)?;
    }
    if l.target.is_empty() { l.target = near; }
    (!l.target.is_empty()).then_some(l)
}

/// A line of arguments as each of them: quotes keep blanks together, and a backslash only counts before a quote ("Parsing C Command-Line Arguments").
pub fn apart(line: &str) -> Vec<String> {
    let (mut out, mut now, mut inside, mut any, mut slashes) = (Vec::new(), String::new(), false, false, 0);
    for c in line.chars() {
        match c {
            '\\' => { slashes += 1; any = true; continue }
            '"' => {
                now.extend(std::iter::repeat_n('\\', slashes / 2));
                if slashes % 2 == 1 { now.push('"'); } else { inside = !inside; }
                any = true;
            }
            c => {
                now.extend(std::iter::repeat_n('\\', slashes));
                if c.is_whitespace() && !inside { if any { out.push(std::mem::take(&mut now)); } any = false; } else { now.push(c); any = true; }
            }
        }
        slashes = 0;
    }
    now.extend(std::iter::repeat_n('\\', slashes));
    if any { out.push(now); }
    out
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A shortcut the way the pages say one is made.
    pub fn make(target: &str, args: &str, dir: &str, icon: &str, one_byte: bool) -> Vec<u8> {
        let mut b = vec![0u8; 0x4c];
        b[0] = 0x4c;
        b[4..20].copy_from_slice(&[1, 0x14, 2, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46]);
        b[20..24].copy_from_slice(&(3u32 | 1 << 4 | 1 << 5 | 1 << 6 | if one_byte { 0 } else { 1 << 7 }).to_le_bytes());
        // (a list of what's on the way there, which isn't read: one of four bytes and its end)
        b.extend_from_slice(&[8, 0, 6, 0, 1, 2, 3, 4, 0, 0]);
        let text = |t: &str| -> Vec<u8> { if one_byte { t.bytes().chain([0]).collect() } else { t.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect() } };
        let head: u32 = if one_byte { 0x1c } else { 0x24 };
        // The drive, then the path, then nothing more of it.
        let drive = [0x11u32, 3, 7, 0x10].iter().flat_map(|n| n.to_le_bytes()).chain([0]).collect::<Vec<u8>>();
        let (path, base) = (text(target), head + drive.len() as u32);
        let after = base + path.len() as u32;
        let mut i: Vec<u8> = Vec::new();
        let size = after + 2;
        for n in [size, head, 1, head, if one_byte { base } else { after }, 0, after] { i.extend_from_slice(&n.to_le_bytes()); }
        if !one_byte { i.extend_from_slice(&base.to_le_bytes()); i.extend_from_slice(&after.to_le_bytes()); }
        i.extend_from_slice(&drive);
        i.extend_from_slice(&path);
        i.extend_from_slice(&[0, 0]);
        b.extend_from_slice(&i);
        for t in [dir, args, icon] {
            b.extend_from_slice(&(t.encode_utf16().count() as u16).to_le_bytes());
            if one_byte { b.extend(t.bytes()); } else { b.extend(t.encode_utf16().flat_map(u16::to_le_bytes)); }
        }
        b.extend_from_slice(&[0; 4]);
        b
    }

    #[test]
    fn a_shortcut_says_where_it_leads() {
        for one in [false, true] {
            let b = make("C:\\Program Files\\Sketcher\\Sketcher.exe", "/new \"two words\"", "C:\\Program Files\\Sketcher", "C:\\Program Files\\Sketcher\\Sketcher.exe", one);
            let l = read(&b).unwrap();
            assert_eq!((l.target.as_str(), l.dir.as_str(), apart(&l.args)), ("C:\\Program Files\\Sketcher\\Sketcher.exe", "C:\\Program Files\\Sketcher", vec!["/new".to_string(), "two words".into()]), "{one}");
            for cut in 0..b.len() { let _ = read(&b[..cut]); }
            for at in 0..b.len() { let mut x = b.clone(); x[at] = 0xff; let _ = read(&x); }
        }
        assert_eq!((read(b""), read(&[0x4c; 200])), (None, None));
        assert_eq!(narrow(b"Caf\xe9 \x80\0x"), "Café €");
        assert_eq!(apart("a \"\" \"b\\\\\" c\\d \\\"e"), ["a", "", "b\\", "c\\d", "\"e"]);
    }
}
