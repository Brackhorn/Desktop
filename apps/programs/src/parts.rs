//! Parts many programs need and their makers give away: Microsoft's C++ parts. Fix it gets them from Microsoft, sees that it's really theirs, and
//! puts them with the one program that asked.

use std::{fs, io::{Cursor, Read}, path::{Path, PathBuf}, process::{Command, Stdio}};

use crate::{file::{Front, Source, front}, sign::{self, Signed}, space::Record, tool, way};

#[derive(Debug, PartialEq)]
pub struct Part {
    pub name: &'static str,
    /// What its files' names begin with.
    files: &'static [&'static str],
    from: [&'static str; 2],
}

/// The addresses are the ones Microsoft's page "Latest supported Visual C++ Redistributable downloads" gives.
static PARTS: [Part; 2] = [
    Part { name: "Microsoft’s C++ parts, 2015 to 2022", files: &["vcruntime140", "msvcp140", "concrt140", "vccorlib140", "mfc140"], from: ["https://aka.ms/vs/17/release/vc_redist.x64.exe", "https://aka.ms/vs/17/release/vc_redist.x86.exe"] },
    Part { name: "Microsoft’s C++ parts, 2013", files: &["msvcr120", "msvcp120", "vccorlib120", "mfc120"], from: ["https://aka.ms/highdpimfc2013x64enu", "https://aka.ms/highdpimfc2013x86enu"] },
];

/// The part a line of what was said is about.
pub fn of(low: &str) -> Option<&'static Part> { PARTS.iter().find(|p| p.files.iter().any(|f| low.contains(f))) }

fn from(p: &Part, bits: u8) -> String {
    let u = p.from[usize::from(bits == 32)];
    // (a test has them nearer; who signed it is looked at all the same)
    match std::env::var("BRACKHORN_PARTS_FROM") { Ok(near) => format!("{near}/{}", u.rsplit('/').next().unwrap_or("")), Err(_) => u.into() }
}

fn curl() -> Result<Command, String> {
    let mut c = Command::new(tool("curl").ok_or("curl isn’t on this PC, so nothing can be fetched.")?);
    c.args(["-fsSL", "--connect-timeout", "15", "--retry", "2"]).stdin(Stdio::null()).stderr(Stdio::piped());
    Ok(c)
}

/// How big the download is, when its maker says.
pub fn size(p: &Part, bits: u8) -> Option<u64> {
    let o = curl().ok()?.args(["-I", "-m", "20"]).arg(from(p, bits)).output().ok()?;
    String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| l.to_lowercase().strip_prefix("content-length:")?.trim().parse().ok()).next_back().filter(|n| *n > 1000)
}

/// Gets it and puts it with the program. `how_far` hears how many bytes are here.
pub fn get(p: &Part, r: &Record, how_far: impl Fn(u64)) -> Result<(), String> {
    let bits = if r.bits == 32 { 32 } else { 64 };
    let to = std::env::temp_dir().join(format!("brackhorn-part-{}.exe", std::process::id()));
    let done = (|| {
        let mut c = curl()?.args(["-m", "1800", "-o"]).arg(&to).arg(from(p, bits)).spawn().map_err(|e| e.to_string())?;
        loop {
            match c.try_wait().map_err(|e| e.to_string())? {
                Some(s) if s.success() => break,
                Some(_) => return Err("It couldn’t be fetched from Microsoft. Is this PC online?".to_string()),
                None => { how_far(to.metadata().map_or(0, |m| m.len())); std::thread::sleep(std::time::Duration::from_millis(200)); }
            }
        }
        match sign::of(&to) { Signed::By(who) if who == "Microsoft Corporation" => {}, other => return Err(format!("What came isn’t signed by Microsoft ({}), so it wasn’t used.", match other { Signed::By(w) | Signed::Unknown(w) => w, Signed::No => "nobody’s name is on it".into() })) }
        let all = fs::read(&to).map_err(|e| e.to_string())?;
        put(p, r, bits, &all)
    })();
    let _ = fs::remove_file(&to);
    done
}

fn put(p: &Part, r: &Record, bits: u8, all: &[u8]) -> Result<(), String> {
    let mut found = Vec::new();
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| look_in(all, p, 0, &mut found)));
    found.retain(|(name, data)| right(name, data, bits));
    if found.is_empty() { return Err("The part wasn’t in what Microsoft sent.".into()) }
    for d in places(r, bits) {
        // (never through a link out of its room)
        if way::own(&r.space(), &d, true).is_none() { continue }
        for (name, data) in &found {
            // (one the program brought itself stays)
            let at = d.join(name);
            if at.exists() { continue }
            let part = d.join(format!(".{name}.part"));
            fs::write(&part, data).and_then(|_| fs::rename(&part, &at)).map_err(|e| format!("There’s no room for it: {e}"))?;
        }
    }
    Ok(())
}

/// A .dll for a program of that many bits.
fn right(name: &str, data: &[u8], bits: u8) -> bool {
    let at = std::env::temp_dir().join(format!("brackhorn-{}-{name}", std::process::id()));
    let ok = fs::write(&at, data).is_ok() && Source::open(&at).is_ok_and(|s| matches!(front(&s), Front::Pe(pe) if pe.bits == bits));
    let _ = fs::remove_file(at);
    ok
}

/// Beside the program when that's in its own room, else in a folder of the room where the layer looks too.
fn places(r: &Record, bits: u8) -> Vec<PathBuf> {
    let exe = Path::new(r.exe());
    let mut v: Vec<PathBuf> = Vec::new();
    if exe.starts_with(r.space()) { v.extend(exe.parent().map(PathBuf::from)); } else {
        let d = r.space().join("parts");
        let _ = way::own(&r.space(), &d, true);
        // (the layer looks in one folder: what's in the system's own is there too)
        for e in std::env::var_os("BRACKHORN_DLLS").and_then(|s| fs::read_dir(s).ok()).into_iter().flatten().flatten() { let _ = std::os::unix::fs::symlink(e.path(), d.join(e.file_name())); }
        v.push(d);
    }
    for p in r.prefixes() { v.push(p.join("drive_c/windows").join(if bits == 32 && p.join("drive_c/windows/syswow64").is_dir() { "syswow64" } else { "system32" })); }
    v
}

/// The part's files in an installer made of cabinets ([MS-CAB]) in cabinets, some of them in .msi files.
fn look_in(all: &[u8], p: &Part, deep: usize, out: &mut Vec<(String, Vec<u8>)>) {
    if deep > 4 { return }
    let mut at = 0;
    while let Some(i) = crate::file::find(&all[at..], b"MSCF\0\0\0\0") {
        let from = at + i;
        at = from + 8;
        let Some(size) = crate::file::u32_at(all, from + 8).map(|s| s as usize).filter(|s| *s > 36) else { continue };
        let Some(one) = from.checked_add(size).and_then(|to| all.get(from..to)) else { continue };
        let Ok(mut c) = cab::Cabinet::new(Cursor::new(one)) else { continue };
        at = from + size;
        let names: Vec<String> = c.folder_entries().flat_map(|f| f.file_entries().map(|e| e.name().to_string()).collect::<Vec<_>>()).collect();
        for n in names {
            let Ok(f) = c.read_file(&n) else { continue };
            let mut data = Vec::new();
            if f.take(256 << 20).read_to_end(&mut data).is_err() { continue }
            match called(&n, p) {
                Some(name) => if !out.iter().any(|o| o.0 == name && o.1 == data) { out.push((name, data)); },
                None => inside(&data, p, deep, out),
            }
        }
    }
}

fn inside(data: &[u8], p: &Part, deep: usize, out: &mut Vec<(String, Vec<u8>)>) {
    if data.starts_with(b"MSCF") { return look_in(data, p, deep + 1, out) }
    if !data.starts_with(&[0xd0, 0xcf, 0x11, 0xe0]) { return }
    let Ok(mut c) = cfb::CompoundFile::open(Cursor::new(data)) else { return };
    let streams: Vec<PathBuf> = c.walk().filter(|e| e.is_stream() && e.len() > 36).map(|e| e.path().to_path_buf()).collect();
    for s in streams {
        let mut b = Vec::new();
        if c.open_stream(&s).is_ok_and(|s| s.take(256 << 20).read_to_end(&mut b).is_ok()) && b.starts_with(b"MSCF") { look_in(&b, p, deep + 1, out); }
    }
}

/// "msvcp140.dll_amd64" and "F_CENTRAL_msvcp120_x64" are msvcp140.dll and msvcp120.dll.
fn called(n: &str, p: &Part) -> Option<String> {
    let low = n.to_lowercase();
    let low = low.rsplit(['\\', '/']).next()?;
    let at = p.files.iter().filter_map(|f| low.find(f)).min()?;
    let rest = &low[at..];
    let stem = match rest.find(".dll") { Some(e) => &rest[..e], None => { let mut s = rest; for end in ["_x64", "_x86", "_amd64"] { s = s.strip_suffix(end).unwrap_or(s); } s } };
    (!stem.is_empty() && stem.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then(|| format!("{stem}.dll"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn cabinet(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut b = cab::CabinetBuilder::new();
        let f = b.add_folder(cab::CompressionType::MsZip);
        for (n, _) in files { f.add_file(*n); }
        let mut w = b.build(Cursor::new(Vec::new())).unwrap();
        let mut i = 0;
        while let Some(mut f) = w.next_file().unwrap() { f.write_all(files[i].1).unwrap(); i += 1; }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn the_part_is_found_however_deep_it_lies() {
        let p = of("couldn't find msvcp140.dll").unwrap();
        for (n, c) in [("msvcp140.dll_amd64", Some("msvcp140.dll")), ("vcruntime140_1.dll", Some("vcruntime140_1.dll")), ("F_CENTRAL_msvcp140_x64", Some("msvcp140.dll")), ("readme.txt", None), ("a10", None)] { assert_eq!(called(n, p).as_deref(), c, "{n}"); }
        let inner = cabinet(&[("msvcp140.dll_amd64", b"one"), ("vcruntime140.dll_amd64", b"two"), ("license.txt", b"x")]);
        let outer = cabinet(&[("u1", b"ui"), ("a10", &inner)]);
        let exe = [&b"MZ some program MSCF\0\0\0\0\xff\xff\xff\xff"[..], &cabinet(&[("u0", b"<BurnManifest/>")]), &outer, b"and a signature"].concat();
        let mut out = Vec::new();
        look_in(&exe, p, 0, &mut out);
        out.sort();
        assert_eq!(out, [("msvcp140.dll".to_string(), b"one".to_vec()), ("vcruntime140.dll".into(), b"two".to_vec())]);
        for cut in (0..exe.len()).step_by(7) { let _ = std::panic::catch_unwind(|| look_in(&exe[..cut], p, 0, &mut Vec::new())); }
    }
}
