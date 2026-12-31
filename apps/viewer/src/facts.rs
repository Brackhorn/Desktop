//! What a photo says about itself: when it was taken and with what.
use std::path::Path;

#[derive(Debug, Default, Clone, PartialEq)]
pub struct Facts { pub taken: Option<String>, pub camera: Option<String>, pub how: Option<String> }

struct Tiff<'a> { data: &'a [u8], big: bool }

impl Tiff<'_> {
    fn short(&self, at: usize) -> Option<u32> { let b: [u8; 2] = self.data.get(at..at.checked_add(2)?)?.try_into().ok()?; Some(if self.big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) } as u32) }
    fn long(&self, at: usize) -> Option<u32> { let b: [u8; 4] = self.data.get(at..at.checked_add(4)?)?.try_into().ok()?; Some(if self.big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) }) }

    /// Every entry of the list at `at`: its number, its kind, how many, and where its value is.
    fn entries(&self, at: usize) -> Vec<(u32, u32, usize, usize)> {
        let n = self.short(at).unwrap_or(0).min(400) as usize;
        (0..n).filter_map(|i| {
            let e = at + 2 + i * 12;
            let (tag, kind, count) = (self.short(e)?, self.short(e + 2)?, self.long(e + 4)? as usize);
            let size = count.checked_mul(match kind { 3 => 2, 4 | 9 => 4, 5 | 10 => 8, _ => 1 })?;
            Some((tag, kind, count, if size <= 4 { e + 8 } else { self.long(e + 8)? as usize }))
        }).collect()
    }
    fn text(&self, at: usize, count: usize) -> Option<String> {
        let t = String::from_utf8_lossy(self.data.get(at..at.checked_add(count)?)?).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
        (!t.is_empty()).then_some(t)
    }
    fn number(&self, kind: u32, at: usize) -> Option<f64> {
        match kind {
            3 => self.short(at).map(f64::from),
            4 => self.long(at).map(f64::from),
            5 => { let (a, b) = (self.long(at)?, self.long(at.checked_add(4)?)?); (b != 0).then(|| a as f64 / b as f64) }
            _ => None,
        }
    }
}

/// 1.8, but 2 and not 2.0.
fn tidy(v: f64) -> String { let t = format!("{v:.1}"); t.strip_suffix(".0").map_or(t.clone(), str::to_string) }

/// From a photo's Exif data.
pub fn read(exif: &[u8]) -> Facts {
    let mut f = Facts::default();
    let big = match exif.get(..4) { Some(b"II*\0") => false, Some(b"MM\0*") => true, _ => return f };
    let t = Tiff { data: exif, big };
    let mut all = t.entries(t.long(4).unwrap_or(0) as usize);
    if let Some(more) = all.iter().find(|e| e.0 == 0x8769).and_then(|e| t.long(e.3)) { all.extend(t.entries(more as usize)); }
    let get = |tag: u32| all.iter().find(|e| e.0 == tag).copied();
    let text = |tag: u32| get(tag).and_then(|(_, _, n, at)| t.text(at, n));
    let number = |tag: u32| get(tag).and_then(|(_, kind, _, at)| t.number(kind, at));
    f.taken = text(0x9003).or_else(|| text(0x0132)).and_then(|d| chrono::NaiveDateTime::parse_from_str(&d, "%Y:%m:%d %H:%M:%S").ok()).map(|d| said(&d));
    f.camera = match (text(0x010f), text(0x0110)) {
        (Some(make), Some(model)) => Some(if model.to_lowercase().starts_with(&make.split(' ').next().unwrap_or("").to_lowercase()) { model } else { format!("{make} {model}") }),
        (make, model) => model.or(make),
    };
    let how: Vec<String> = [
        number(0x829d).filter(|v| *v > 0.0).map(|v| format!("f/{}", tidy(v))),
        number(0x829a).filter(|v| *v > 0.0).map(|v| if v < 0.5 { format!("1/{} s", (1.0 / v).round()) } else { format!("{} s", tidy(v)) }),
        number(0x8827).filter(|v| *v > 0.0).map(|v| format!("ISO {v}")),
    ].into_iter().flatten().collect();
    f.how = (!how.is_empty()).then(|| how.join(", "));
    f
}

pub fn said(d: &chrono::NaiveDateTime) -> String { d.format("%B %-d, %Y, %-I:%M %p").to_string() }

/// When the file last changed, for what has no date of its own.
pub fn changed(path: &Path) -> Option<String> {
    let at: chrono::DateTime<chrono::Local> = std::fs::metadata(path).ok()?.modified().ok()?.into();
    Some(said(&at.naive_local()))
}

pub fn weight(bytes: u64) -> String {
    match bytes as f64 { b if b >= 1e9 => format!("{:.1} GB", b / 1e9), b if b >= 1e6 => format!("{:.1} MB", b / 1e6), b if b >= 1e3 => format!("{:.0} KB", b / 1e3), _ => format!("{bytes} bytes") }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A phone photo's data, as small as it gets.
    pub fn sample(big: bool, orientation: u16) -> Vec<u8> {
        let s = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let l = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let entry = |tag: u16, kind: u16, n: u32, v: [u8; 4]| [&s(tag)[..], &s(kind), &l(n), &v].concat();
        let short = |v: u16| [s(v), [0, 0]].concat().try_into().unwrap();
        let mut d = if big { b"MM\0*".to_vec() } else { b"II*\0".to_vec() };
        d.extend(l(8));
        // two entries here (8 to 38), then four (38 to 92), then what they point at
        d.extend(s(2));
        d.extend(entry(0x0112, 3, 1, short(orientation)));
        d.extend(entry(0x8769, 4, 1, l(38)));
        d.extend(l(0));
        d.extend(s(4));
        d.extend(entry(0x829a, 5, 1, l(92)));
        d.extend(entry(0x829d, 5, 1, l(100)));
        d.extend(entry(0x8827, 3, 1, short(64)));
        d.extend(entry(0x9003, 2, 20, l(108)));
        d.extend(l(0));
        d.extend([l(1), l(120), l(18), l(10)].concat());
        d.extend(b"2026:08:14 20:41:09\0");
        d
    }

    #[test]
    fn a_photo_says_when_and_how() {
        for big in [false, true] {
            let f = read(&sample(big, 1));
            assert_eq!(f.taken.as_deref(), Some("August 14, 2026, 8:41 PM"));
            assert_eq!(f.how.as_deref(), Some("f/1.8, 1/120 s, ISO 64"));
        }
        for n in 0..sample(false, 1).len() { read(&sample(false, 1)[..n]); }
        assert_eq!(read(b"nothing"), Facts::default());
        assert_eq!((weight(4_200_000), weight(900)), ("4.2 MB".into(), "900 bytes".into()));
    }
}
