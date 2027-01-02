//! What a Windows program's file says about itself: its name, version and maker, its picture, and what kind it is. Written from Microsoft's
//! "PE Format", "VS_VERSIONINFO" and "ICONDIR" pages. A damaged file says less; it never stops anything.

use std::{collections::BTreeMap, fs::File, io::Read, os::unix::fs::FileExt, path::{Path, PathBuf}};

use image::RgbaImage;

pub struct Source { file: File, pub len: u64 }

impl Source {
    pub fn open(path: &Path) -> std::io::Result<Source> {
        let file = File::open(path)?;
        let m = file.metadata()?;
        if !m.is_file() { return Err(std::io::ErrorKind::InvalidInput.into()) }
        Ok(Source { len: m.len(), file })
    }
    /// Exactly that much from there, or nothing.
    pub fn read(&self, at: u64, len: usize) -> Option<Vec<u8>> {
        if at.checked_add(len as u64)? > self.len { return None }
        let mut b = vec![0; len];
        self.file.read_exact_at(&mut b, at).ok()?;
        Some(b)
    }
    /// What there is from there, at most that much.
    pub fn some(&self, at: u64, most: usize) -> Vec<u8> { self.read(at, self.len.saturating_sub(at).min(most as u64) as usize).unwrap_or_default() }
}

pub fn u16_at(b: &[u8], at: usize) -> Option<u16> { Some(u16::from_le_bytes(b.get(at..at.checked_add(2)?)?.try_into().ok()?)) }
pub fn u32_at(b: &[u8], at: usize) -> Option<u32> { Some(u32::from_le_bytes(b.get(at..at.checked_add(4)?)?.try_into().ok()?)) }

/// Two-byte letters until a zero.
pub fn wide(b: &[u8]) -> String { String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect::<Vec<_>>()) }

struct Section { name: String, at: u32, size: u32, from: u32, len: u32 }

pub struct Pe {
    pub bits: u8,
    pub machine: u16,
    sections: Vec<Section>,
    /// Where the checksum is, where the signature's place is written, and the signature itself: what the signature isn't about.
    pub sum_at: u64,
    pub signed_at: u64,
    pub signature: (u64, u64),
    resources: (u32, u32),
}

/// What's at the front of the file: a program of today's Windows, one from before, or none at all.
pub enum Front { Pe(Box<Pe>), Old(&'static str), Msi, Not }

pub fn front(s: &Source) -> Front {
    let b = s.some(0, 4096);
    if b.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) { return Front::Msi }
    if !b.starts_with(b"MZ") { return Front::Not }
    let at = u32_at(&b, 0x3c).unwrap_or(0) as u64;
    let sign = s.read(at, 4).unwrap_or_default();
    match sign.get(..2) {
        Some(b"PE") if sign == b"PE\0\0" && at >= 4 => pe(s, at).map_or(Front::Not, |p| Front::Pe(Box::new(p))),
        Some(b"NE") if at >= 0x40 => Front::Old("Windows 3.1"),
        Some(b"LE" | b"LX") if at >= 0x40 => Front::Old("Windows 95 or OS/2"),
        _ => Front::Old("DOS"),
    }
}

fn pe(s: &Source, at: u64) -> Option<Pe> {
    let h = s.read(at, 24)?;
    let (machine, many, more) = (u16_at(&h, 4)?, u16_at(&h, 6)?, u16_at(&h, 20)? as usize);
    let o = s.read(at + 24, more)?;
    let (bits, dirs) = match u16_at(&o, 0)? { 0x10b => (32, 96), 0x20b => (64, 112), _ => return None };
    let count = u32_at(&o, dirs - 4)?;
    let dir = |i: usize| if (i as u32) < count { Some((u32_at(&o, dirs + i * 8)?, u32_at(&o, dirs + i * 8 + 4)?)) } else { None };
    let list = s.read(at + 24 + more as u64, many.min(96) as usize * 40)?;
    let sections = list.chunks_exact(40).filter_map(|c| Some(Section {
        name: String::from_utf8_lossy(&c[..8]).trim_end_matches('\0').to_string(), size: u32_at(c, 8)?, at: u32_at(c, 12)?, len: u32_at(c, 16)?, from: u32_at(c, 20)?,
    })).collect();
    let signature = dir(4).unwrap_or((0, 0));
    Some(Pe { bits, machine, sections, sum_at: at + 24 + 64, signed_at: at + 24 + dirs as u64 + 32, signature: (signature.0 as u64, signature.1 as u64), resources: dir(2).unwrap_or((0, 0)) })
}

impl Pe {
    pub fn has_section(&self, name: &str) -> bool { self.sections.iter().any(|s| s.name == name) }

    /// Each resource of a kind: its number and what's in it (the first language of each).
    fn resources(&self, s: &Source, kind: u32, most: usize) -> Vec<(u32, Vec<u8>)> {
        let at = self.resources.0;
        let Some(sec) = self.sections.iter().find(|x| at != 0 && at >= x.at && at - x.at < x.size.max(x.len)) else { return Vec::new() };
        let inside = (at - sec.at) as u64;
        let all = s.some(sec.from as u64 + inside, (sec.len as u64).saturating_sub(inside).min(160 << 20) as usize);
        let list = |from: usize| -> Vec<(u32, usize, bool)> {
            let n = u16_at(&all, from + 12).unwrap_or(0) as usize + u16_at(&all, from + 14).unwrap_or(0) as usize;
            (0..n.min(4096)).map_while(|i| Some((u32_at(&all, from + 16 + i * 8)?, u32_at(&all, from + 20 + i * 8)?))).map(|(id, to)| (id, (to & 0x7fff_ffff) as usize, to >> 31 == 1)).collect()
        };
        let mut out = Vec::new();
        for (_, names, _) in list(0).into_iter().filter(|e| e.0 == kind && e.2) {
            for (id, langs, folder) in list(names) {
                if out.len() >= most { return out }
                let Some((_, leaf, _)) = (if folder { list(langs).into_iter().find(|l| !l.2) } else { Some((0, langs, false)) }) else { continue };
                let (Some(place), Some(len)) = (u32_at(&all, leaf), u32_at(&all, leaf + 4)) else { continue };
                let Some(from) = place.checked_sub(at).map(|f| f as usize) else { continue };
                if let Some(d) = from.checked_add(len as usize).and_then(|to| all.get(from..to)) { out.push((id, d.to_vec())); }
            }
        }
        out
    }

    /// The pictures of its first icon, biggest first.
    pub fn icons(&self, s: &Source) -> Vec<RgbaImage> {
        let Some((_, group)) = self.resources(s, 14, 1).into_iter().next() else { return Vec::new() };
        let all: BTreeMap<u32, Vec<u8>> = self.resources(s, 3, 512).into_iter().collect();
        pictures(&group, 14, |e| all.get(&(u16_at(e, 12)? as u32)).map(Vec::as_slice))
    }

    pub fn words(&self, s: &Source) -> BTreeMap<String, String> {
        self.resources(s, 16, 1).first().map(|(_, d)| version(d)).unwrap_or_default()
    }
}

/// The pictures an icon's list names (`each` bytes an entry), one of each size, biggest first.
fn pictures<'a>(list: &'a [u8], each: usize, find: impl Fn(&'a [u8]) -> Option<&'a [u8]>) -> Vec<RgbaImage> {
    let n = u16_at(list, 4).unwrap_or(0).min(128) as usize;
    let mut best: BTreeMap<u32, (u16, RgbaImage)> = BTreeMap::new();
    for e in list.get(6..).unwrap_or(&[]).chunks_exact(each).take(n) {
        let (Some(data), Some(bits)) = (find(e), u16_at(e, 6)) else { continue };
        // (one picture in a file of its own, which is what an .ico is)
        let mut ico = vec![0, 0, 1, 0, 1, 0];
        ico.extend_from_slice(&e[..8]);
        ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
        ico.extend_from_slice(&22u32.to_le_bytes());
        ico.extend_from_slice(data);
        // (big ones are a .png of any kind inside, which the reader of .ico files is choosy about)
        let png = data.starts_with(b"\x89PNG");
        let Ok(Ok(p)) = std::panic::catch_unwind(|| if png { image::load_from_memory_with_format(data, image::ImageFormat::Png) } else { image::load_from_memory_with_format(&ico, image::ImageFormat::Ico) }) else { continue };
        let p = p.to_rgba8();
        let w = p.width();
        if w == 0 || w > 1024 || p.height() != w { continue }
        if best.get(&w).is_none_or(|b| b.0 < bits) { best.insert(w, (bits, p)); }
    }
    best.into_values().rev().map(|b| b.1).collect()
}

/// The pictures in an .ico file.
pub fn ico(b: &[u8]) -> Vec<RgbaImage> {
    pictures(b, 16, |e| { let (len, at) = (u32_at(e, 8)? as usize, u32_at(e, 12)? as usize); b.get(at..at.checked_add(len)?) })
}

/// The words of a VS_VERSIONINFO: each block is its length, its value's length, its kind, its name, its value and the blocks in it.
fn version(all: &[u8]) -> BTreeMap<String, String> {
    fn block(b: &[u8], deep: usize, out: &mut BTreeMap<String, String>) -> Option<usize> {
        let (len, value, kind) = (u16_at(b, 0)? as usize, u16_at(b, 2)? as usize, u16_at(b, 4)?);
        let b = b.get(..len)?;
        let name = wide(b.get(6..)?);
        let up = |n: usize| n.next_multiple_of(4);
        let from = up(6 + (name.encode_utf16().count() + 1) * 2);
        let bytes = if kind == 1 { value * 2 } else { value };
        if deep == 3 {
            let v = wide(b.get(from..(from + bytes).min(len)).unwrap_or(&[]));
            out.entry(name).or_insert_with(|| v.trim().to_string());
            return Some(len);
        }
        let mut at = up(from + if deep == 0 { value } else { 0 });
        // (VarFileInfo holds numbers, not words)
        while name != "VarFileInfo" && at + 6 <= len {
            let n = block(&b[at..], deep + 1, out)?;
            if n == 0 { break }
            at += up(n);
        }
        Some(len)
    }
    let mut out = BTreeMap::new();
    block(all, 0, &mut out);
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind { Program, Installer, Msi, Old(&'static str), Not }

/// Everything the install window says.
#[derive(Debug, Clone)]
pub struct Program {
    pub path: PathBuf,
    pub kind: Kind,
    pub name: String,
    pub version: String,
    pub maker: String,
    pub icons: Vec<RgbaImage>,
    pub bits: u8,
    pub size: u64,
    /// How much it says it takes once it's in (an .msi does).
    pub takes: Option<u64>,
}

/// What installer makers leave in what they make.
const MARKS: [&[u8]; 10] = [b"Inno Setup", b"Nullsoft.NSIS", b"NullsoftInst", b"InstallShield", b"WixBundle", b".wixburn", b"InstallAware", b"Setup Factory", b"Advanced Installer", b"Smart Install Maker"];

fn says_setup(t: &str) -> bool { t.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| matches!(w, "setup" | "install" | "installer" | "installation") || w.ends_with("setup") || w.ends_with("installer")) }

/// A name without what only installers have in it: "Sketcher Setup 4.2" is Sketcher.
pub fn plain_name(t: &str) -> String {
    let t = t.replace('_', " ");
    let drop = |w: &str| {
        let l = w.to_lowercase();
        let l = l.trim_matches(|c: char| !c.is_alphanumeric());
        matches!(l, "setup" | "install" | "installer" | "installation" | "x64" | "x86" | "win64" | "win32" | "amd64" | "64bit" | "32bit" | "64-bit" | "32-bit" | "bootstrapper") || is_version(l)
    };
    let words: Vec<String> = t.split(' ').filter(|w| !w.is_empty() && !drop(w)).map(|w| w.split('-').filter(|p| !drop(p)).collect::<Vec<_>>().join("-")).filter(|w| !w.is_empty()).collect();
    let mut name = words.join(" ");
    for end in ["Setup", "Installer", "setup", "installer"] { if let Some(r) = name.strip_suffix(end).filter(|r| r.len() > 2) { name = r.trim_end().to_string(); } }
    name.trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | ',' | '-')).chars().take(60).collect()
}

fn is_version(w: &str) -> bool { let w = w.strip_prefix('v').unwrap_or(w); w.contains('.') && w.chars().all(|c| c.is_ascii_digit() || c == '.') }

/// "4.2.0.0" is 4.2, and "4, 2, 0, 1" is 4.2.0.1.
fn plain_version(t: &str) -> String {
    let t = t.replace(", ", ".").replace(',', ".");
    let t = t.split_whitespace().next().unwrap_or("").trim_start_matches(['v', 'V']);
    if !t.starts_with(|c: char| c.is_ascii_digit()) { return String::new() }
    let mut p: Vec<&str> = t.split('.').collect();
    while p.len() > 2 && p.last().is_some_and(|l| l.chars().all(|c| c == '0')) { p.pop(); }
    let v = p.join(".");
    if v == "0.0" { String::new() } else { v.chars().take(24).collect() }
}

pub fn read(path: &Path) -> std::io::Result<Program> {
    let s = Source::open(path)?;
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut p = Program { path: path.into(), kind: Kind::Not, name: plain_name(&stem), version: String::new(), maker: String::new(), icons: Vec::new(), bits: 0, size: s.len, takes: None };
    if p.name.is_empty() { p.name = stem.clone(); }
    match front(&s) {
        Front::Not => {}
        Front::Old(w) => p.kind = Kind::Old(w),
        Front::Msi => if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("msi")) { p.kind = Kind::Msi; let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| package(path, &mut p))); },
        Front::Pe(pe) => {
            p.bits = pe.bits;
            let w = pe.words(&s);
            let get = |k: &str| w.get(k).map(String::as_str).unwrap_or("").trim().to_string();
            let (product, about) = (get("ProductName"), get("FileDescription"));
            let named = [&product, &about].into_iter().map(|t| plain_name(t)).find(|t| !t.is_empty());
            if let Some(n) = named { p.name = n; }
            p.version = [get("ProductVersion"), get("FileVersion")].iter().map(|v| plain_version(v)).find(|v| !v.is_empty()).unwrap_or_default();
            p.maker = get("CompanyName");
            p.icons = pe.icons(&s);
            let head = s.some(0, 6 << 20);
            let marked = MARKS.iter().any(|m| find(&head, m).is_some()) || pe.has_section(".wixburn") || pe.has_section(".ndata");
            p.kind = if marked || says_setup(&stem) || says_setup(&about) || says_setup(&get("OriginalFilename")) { Kind::Installer } else { Kind::Program };
        }
    }
    Ok(p)
}

pub fn find(all: &[u8], what: &[u8]) -> Option<usize> { all.windows(what.len().max(1)).position(|w| w == what) }

/// What an .msi's own tables say.
fn package(path: &Path, p: &mut Program) {
    let Ok(mut m) = msi::open(path) else { return };
    if let Some(n) = m.summary_info().subject().map(plain_name).filter(|n| !n.is_empty()) { p.name = n; }
    if let Some(a) = m.summary_info().author() { p.maker = a.trim().into(); }
    let mut icon = String::new();
    if let Ok(rows) = m.select_rows(msi::Select::table("Property")) {
        for r in rows {
            if r.len() < 2 { break }
            let (Some(k), Some(v)) = (r[0].as_str(), r[1].as_str()) else { continue };
            match k {
                "ProductName" => { let n = plain_name(v); if !n.is_empty() { p.name = n; } }
                "ProductVersion" => p.version = plain_version(v),
                "Manufacturer" => p.maker = v.trim().into(),
                "ARPPRODUCTICON" => icon = v.into(),
                _ => {}
            }
        }
    }
    if let Ok(rows) = m.select_rows(msi::Select::table("File")) {
        let all: u64 = rows.filter_map(|r| if r.has_column("FileSize") { r["FileSize"].as_int() } else { None }).map(|n| n.max(0) as u64).sum();
        p.takes = (all > 0).then_some(all);
    }
    let mut data = Vec::new();
    if !icon.is_empty() && let Ok(r) = m.read_stream(&format!("Icon.{icon}")) && r.take(32 << 20).read_to_end(&mut data).is_ok() {
        p.icons = ico(&data);
        if p.icons.is_empty() && data.starts_with(b"MZ") { p.icons = icons_of_bytes(&data); }
    }
}

fn icons_of_bytes(data: &[u8]) -> Vec<RgbaImage> {
    let at = std::env::temp_dir().join(format!("brackhorn-icon-{}", std::process::id()));
    let done = std::fs::write(&at, data).ok().and_then(|_| Source::open(&at).ok()).and_then(|s| if let Front::Pe(pe) = front(&s) { Some(pe.icons(&s)) } else { None });
    let _ = std::fs::remove_file(at);
    done.unwrap_or_default()
}

/// The icons of a program, or of an .ico.
pub fn icons(path: &Path) -> Vec<RgbaImage> {
    let Ok(s) = Source::open(path) else { return Vec::new() };
    match front(&s) { Front::Pe(pe) => pe.icons(&s), _ => ico(&s.some(0, 8 << 20)) }
}

/// A guard against cheating that only takes Windows itself, from the files beside a game. One whose maker switched it on for Linux comes with its
/// Linux part, and doesn't count.
pub fn guard(exe: &Path, top: &[PathBuf]) -> Option<&'static str> {
    for d in exe.ancestors().skip(1).take(4) {
        if top.iter().any(|t| t == d) || d.parent().is_none() { break }
        let names: Vec<String> = std::fs::read_dir(d).into_iter().flatten().flatten().take(4000).map(|e| e.file_name().to_string_lossy().to_lowercase()).collect();
        let has = |w: &str| names.iter().any(|n| n == w);
        let linux = |folder: &str, part: &str| std::fs::read_dir(d).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().to_lowercase() == folder)
            .flat_map(|e| walk(&e.path(), 3)).chain(names.iter().map(|n| d.join(n))).any(|f| f.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase().ends_with(part)));
        if has("vgk.sys") || has("riot vanguard") || has("vgc.exe") { return Some("Vanguard") }
        if (has("easyanticheat") || has("easyanticheat_eos_setup.exe") || has("easyanticheat_setup.exe") || has("start_protected_game.exe")) && !linux("easyanticheat", "easyanticheat_x64.so") && !linux("easyanticheat", "easyanticheat.so") { return Some("Easy Anti-Cheat") }
        if (has("battleye") || has("beservice.exe") || has("beservice_x64.exe")) && !linux("battleye", "beclient_x64.so") && !linux("battleye", "beclient.so") { return Some("BattlEye") }
    }
    None
}

/// Every file under a folder, not through links.
pub fn walk(d: &Path, deep: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        match e.file_type() { Ok(t) if t.is_dir() => if deep > 0 { out.extend(walk(&e.path(), deep - 1)); }, Ok(t) if t.is_file() => out.push(e.path()), _ => {} }
    }
    out
}

/// "was made in 1994": what the file's own date says, when that can be true.
pub fn year(path: &Path) -> Option<i32> {
    use chrono::Datelike;
    let t: chrono::DateTime<chrono::Local> = path.metadata().ok()?.modified().ok()?.into();
    Some(t.year()).filter(|y| (1981..2002).contains(y))
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The programs tests/make.sh makes; a PC that hasn't made them leaves these tests out.
    pub fn made(name: &str) -> Option<PathBuf> { let p = PathBuf::from(std::env::var_os("BRACKHORN_TEST_PROGRAMS")?).join(name); assert!(p.exists(), "{name} wasn't made"); Some(p) }

    #[test]
    fn names_and_versions_are_said_the_way_people_do() {
        for (t, n) in [("Sketcher Setup 4.2", "Sketcher"), ("sketcher-setup-4.2-x64", "sketcher"), ("VC_redist.x64", "VC redist.x64"), ("Red Arena", "Red Arena"), ("SketcherSetup", "Sketcher"), ("setup", ""), ("7-Zip", "7-Zip"), ("Red - Blue", "Red - Blue"), ("Sketcher - Setup", "Sketcher")] { assert_eq!(plain_name(t), n, "{t}"); }
        for (t, v) in [("4.2.0.0", "4.2"), ("4, 2, 0, 1", "4.2.0.1"), ("4.2", "4.2"), ("1.0.0.0", "1.0"), ("0.0.0.0", ""), ("", ""), ("next", ""), ("12", "12")] { assert_eq!(plain_version(t), v, "{t}"); }
        assert!(says_setup("Sketcher Setup 4.2") && says_setup("SketcherSetup") && !says_setup("Upset") && !says_setup("Sketcher"));
    }

    #[test]
    fn a_real_program_says_who_it_is() {
        let Some(f) = made("Sketcher Setup 4.2.exe") else { return };
        let p = read(&f).unwrap();
        assert_eq!((p.name.as_str(), p.version.as_str(), p.maker.as_str(), p.kind, p.bits), ("Sketcher", "4.2", "Northfield Software", Kind::Installer, 64));
        assert_eq!(p.icons.iter().map(|i| i.width()).collect::<Vec<_>>(), [256, 48, 32, 16]);
        let c = p.icons[0].get_pixel(128, 20).0;
        assert!(c[2] > c[0] && c[3] == 255, "the icon's own blue: {c:?}");
        let p = read(&made("Sketcher.exe").unwrap()).unwrap();
        assert_eq!((p.name.as_str(), p.kind), ("Sketcher", Kind::Program));
        let p = read(&made("Small 32.exe").unwrap()).unwrap();
        assert_eq!((p.name.as_str(), p.bits, p.icons.len(), p.maker.as_str()), ("Small 32", 32, 0, ""));
    }

    #[test]
    fn an_msi_says_who_it_is_and_how_much_it_takes() {
        let Some(f) = made("Plant Designer.msi") else { return };
        let p = read(&f).unwrap();
        assert_eq!((p.name.as_str(), p.version.as_str(), p.maker.as_str(), p.kind), ("Plant Designer", "20.26.1", "Northfield Software", Kind::Msi));
        assert!(p.takes.is_some_and(|t| t > 1000), "{:?}", p.takes);
    }

    #[test]
    fn damaged_files_never_stop_anything() {
        let d = std::env::temp_dir().join(format!("brackhorn-damaged-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("x.exe");
        let try_it = |b: &[u8], name: &str| { let f = d.join(name); std::fs::write(&f, b).unwrap(); let _ = read(&f); let _ = crate::sign::of(&f); };
        for b in [&b""[..], b"M", b"MZ", &[0x4d, 0x5a, 0xff, 0xff], &[0xff; 300]] { try_it(b, "x.exe"); try_it(b, "x.msi"); }
        std::fs::write(&f, b"hello").unwrap();
        assert_eq!(read(&f).unwrap().kind, Kind::Not);
        for (name, as_) in [("Sketcher Setup 4.2.exe", "x.exe"), ("Small 32.exe", "x.exe"), ("Plant Designer.msi", "x.msi")] {
            let Some(from) = made(name) else { continue };
            let good = std::fs::read(from).unwrap();
            for cut in [64, 128, 300, 512, 1024, 4096, good.len() / 2, good.len() - 10] { try_it(&good[..cut.min(good.len())], as_); }
            // (one byte in many places, each made the biggest it can be)
            let mut seed = 7u64;
            for _ in 0..400 {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                let mut b = good.clone();
                for k in 0..4 { let at = (seed >> (k * 8)) as usize % b.len().min(if k < 2 { 1024 } else { usize::MAX }); b[at] = if k % 2 == 0 { 0xff } else { (seed >> 40) as u8 }; }
                try_it(&b, as_);
            }
        }
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn old_ones_and_guards_are_known() {
        let d = std::env::temp_dir().join(format!("brackhorn-guard-{}", std::process::id()));
        std::fs::create_dir_all(d.join("Red Arena/EasyAntiCheat")).unwrap();
        let mut ne = vec![0u8; 0x80];
        ne[..2].copy_from_slice(b"MZ"); ne[0x3c] = 0x40; ne[0x40..0x42].copy_from_slice(b"NE");
        std::fs::write(d.join("OLDTOWN.EXE"), &ne).unwrap();
        assert_eq!(read(&d.join("OLDTOWN.EXE")).unwrap().kind, Kind::Old("Windows 3.1"));
        let exe = d.join("Red Arena/RedArena.exe");
        let top = [d.clone()];
        assert_eq!(guard(&exe, &top), Some("Easy Anti-Cheat"));
        std::fs::write(d.join("Red Arena/EasyAntiCheat/easyanticheat_x64.so"), "").unwrap();
        assert_eq!(guard(&exe, &top), None, "its maker lets it run here");
        std::fs::create_dir_all(d.join("Red Arena/BattlEye")).unwrap();
        assert_eq!(guard(&exe, &top), Some("BattlEye"));
        assert_eq!(guard(&d.join("x.exe"), &top), None);
        std::fs::remove_dir_all(d).unwrap();
    }
}
