//! Which way a program is run, so that nobody has to pick one. Brackhorn's own goes first, also when a few functions are missing that a program can begin
//! without: many are named in a program and never used. When it stops because of one, it's opened with Proton right away, that's remembered for this
//! program as it is now, and it's tried again once Brackhorn's own has got newer. What somebody picked stays, and so does what runs well.
//! What a program keeps (settings, saved games) goes along whenever the way changes.

use std::{fs, io::{self, Write}, path::{Component, Path, PathBuf}};

use crate::{file, parts, registry, run, space::{self, Record, Tried, Way}, tool};

/// More missing ones than this, and it isn't tried: one of them is used sooner or later.
const FEW: usize = 12;

/// What nearly every program asks for before anything of it can be seen (without the A or W at the end).
const BEGIN: &[&str] = &[
    // the program and its memory
    "GetStartupInfo", "GetCommandLine", "CommandLineToArgv", "GetModuleHandle", "GetModuleHandleEx", "GetModuleFileName", "GetProcAddress", "LoadLibrary", "LoadLibraryEx", "GetEnvironmentStrings", "GetVersion", "GetVersionEx", "GetSystemInfo",
    "GetNativeSystemInfo", "HeapCreate", "HeapAlloc", "HeapSize", "HeapReAlloc", "HeapFree", "GetProcessHeap", "VirtualAlloc", "VirtualProtect", "VirtualQuery", "TlsAlloc", "TlsGetValue", "TlsSetValue", "FlsAlloc", "FlsGetValue", "FlsSetValue",
    "InitializeCriticalSection", "InitializeCriticalSectionEx", "InitializeCriticalSectionAndSpinCount", "EnterCriticalSection", "LeaveCriticalSection", "InitializeSListHead", "InitOnceExecuteOnce", "InitOnceBeginInitialize", "InitializeSRWLock", "AcquireSRWLockExclusive",
    "SetUnhandledExceptionFilter", "AddVectoredExceptionHandler", "RtlCaptureContext", "RtlLookupFunctionEntry", "RtlVirtualUnwind", "RtlAddFunctionTable", "IsProcessorFeaturePresent", "IsDebuggerPresent", "QueryPerformanceCounter",
    "QueryPerformanceFrequency", "GetSystemTimeAsFileTime", "GetTickCount", "GetTickCount64", "GetCurrentProcess", "GetCurrentProcessId", "GetCurrentThreadId", "GetLastError", "SetLastError", "EncodePointer", "DecodePointer", "GetStdHandle", "GetFileType",
    "GetACP", "GetCPInfo", "MultiByteToWideChar", "WideCharToMultiByte", "CreateMutex", "CreateEvent", "SetErrorMode", "ExitProcess",
    // a window, and what comes to it
    "RegisterClass", "RegisterClassEx", "CreateWindow", "CreateWindowEx", "DefWindowProc", "ShowWindow", "UpdateWindow", "GetMessage", "PeekMessage", "TranslateMessage", "DispatchMessage", "PostQuitMessage", "DialogBoxParam", "DialogBoxIndirectParam", "CreateDialogParam",
    "CreateDialogIndirectParam", "LoadIcon", "LoadCursor", "LoadImage", "LoadString", "LoadAccelerators", "LoadMenu", "TranslateAccelerator", "AdjustWindowRect", "AdjustWindowRectEx", "GetClientRect", "SetWindowPos", "SetWindowLong", "GetWindowLong", "SetWindowLongPtr",
    "GetWindowLongPtr", "GetSystemMetrics", "SystemParametersInfo", "SetProcessDPIAware", "BeginPaint", "EndPaint", "GetDC", "ReleaseDC", "GetStockObject", "GetDeviceCaps", "CreateFontIndirect", "CreateCompatibleDC", "SelectObject",
    "InitCommonControls", "InitCommonControlsEx", "CoInitialize", "CoInitializeEx", "OleInitialize", "CoCreateInstance", "SHGetFolderPath", "SHGetKnownFolderPath",
    // a game's pictures
    "Direct3DCreate9", "Direct3DCreate9Ex", "Direct3DCreate8", "D3D10CreateDevice", "D3D11CreateDevice", "D3D11CreateDeviceAndSwapChain", "D3D12CreateDevice", "CreateDXGIFactory", "CreateDXGIFactory1", "CreateDXGIFactory2", "wglCreateContext", "wglMakeCurrent",
    "ChoosePixelFormat", "SetPixelFormat", "SwapBuffers", "DirectDrawCreate", "DirectDrawCreateEx", "DirectInput8Create",
];

/// Whether a program can't begin without this one ("user32 PaintDesktop", as our layer names it).
fn to_begin(said: &str) -> bool {
    let (dll, name) = said.split_once(' ').unwrap_or((said, ""));
    let dll = dll.to_lowercase();
    // (a number doesn't say what it is; what begins with ? is C++'s, and may be a thing and not a function: nobody notices when that's read)
    if name.is_empty() || name.starts_with(['#', '?']) || parts::of(&dll).is_some() { return true }
    // (how the C library begins, and the things in it that are read, not called)
    let c = dll.contains("msvcr") || dll.contains("ucrt") || dll.contains("-crt-");
    if c && (dll.contains("-crt-runtime") || dll.contains("-crt-startup") || ["__", "_init", "_config", "_set_app", "_get_init", "_acmdln", "_wcmdln", "_fmode", "_commode", "_iob", "_environ", "_wenviron", "_adjust_fdiv", "_onexit", "_except_handler"].iter().any(|p| name.starts_with(p)) || ["malloc", "free", "calloc", "realloc", "memcpy", "memset", "strlen", "exit", "atexit"].contains(&name)) { return true }
    BEGIN.contains(&name) || name.strip_suffix(['A', 'W']).is_some_and(|n| BEGIN.contains(&n))
}

/// Whether Brackhorn's own is tried although these are missing.
pub fn worth(missing: &[String]) -> bool { !missing.is_empty() && missing.len() <= FEW && !missing.iter().any(|m| to_begin(m)) }

/// The same one, as it's named before ("user32 PaintDesktop") and when it was asked for ("PaintDesktop (USER32.dll)").
fn same(before: &str, asked: &str) -> bool { before.split_whitespace().nth(1).is_some_and(|b| Some(b) == asked.split_whitespace().next()) }

/// Our layer as it is now: another one has another number.
fn layer() -> String {
    use sha2::Digest;
    let b = tool(run::OURS).and_then(|t| fs::read(t).ok()).unwrap_or_default();
    sha2::Sha256::digest(&b).iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// A program as it is now: an update of it is another.
fn mark(exe: &Path) -> String {
    use std::os::unix::fs::MetadataExt;
    exe.metadata().map_or(String::new(), |m| format!("{}-{}", m.len(), m.mtime()))
}

/// Whether the way may change by itself: nobody picked one, and it has no guard against cheating.
fn free(r: &Record) -> bool { !r.picked && (r.exe().is_empty() || file::guard(Path::new(r.exe()), &run::tops()).is_none()) }

/// Just before it opens: one that Brackhorn's own once stopped on is tried with it again, when that or the program has changed since.
pub fn before(r: Record) -> Record {
    let Some(t) = r.tried.clone().filter(|_| r.way == Way::Proton && free(&r) && run::ways().contains(&Way::Ours)) else { return r };
    let exe = PathBuf::from(r.exe());
    // (one that Proton put in belongs there: what its installer wrote down is there too)
    if !exe.is_file() || r.prefixes().iter().any(|p| exe.starts_with(p)) { return r }
    let now = Tried { layer: layer(), program: mark(&exe), missing: t.missing.clone() };
    if now == t { return r }
    let again = match run::ask(&exe) { Some((0, _)) => true, Some((3, m)) => worth(&m) && !m.iter().any(|m| same(m, &t.missing)), _ => false };
    space::change(&r.id, |r| if !r.picked { r.tried = Some(now); if again { r.way = Way::Ours; } }).unwrap_or(r)
}

/// It stopped because this is missing. True: from now on it's opened with Proton. `counted`: how many
/// times used and closed by itself that was written down as.
pub fn other(r: &Record, missing: &str, counted: (u64, u64)) -> bool {
    if r.way != Way::Ours || !free(r) || !run::ways().contains(&Way::Proton) { return false }
    let t = Tried { layer: layer(), program: mark(Path::new(r.exe())), missing: missing.into() };
    let mut did = false;
    let kept = space::change(&r.id, |r| if !r.picked {
        did = true;
        (r.way, r.tried) = (Way::Proton, Some(t));
        // (nobody saw it close: it's the same opening that goes on)
        (r.used, r.closed) = (r.used.saturating_sub(counted.0), r.closed.saturating_sub(counted.1));
    });
    kept.is_ok() && did
}

// ---- what it keeps goes along ---------------------------------------------------

/// A folder in its room, made when it isn't there. None when a link is on the way: the program can have put one there that leads out of its room, and this
/// isn't done in its box.
pub fn own(space: &Path, d: &Path, make: bool) -> Option<PathBuf> {
    let mut at = space.to_path_buf();
    for c in d.strip_prefix(space).ok()?.components() {
        let Component::Normal(c) = c else { return None };
        at.push(c);
        match at.symlink_metadata() { Ok(m) if m.is_dir() => {} Err(e) if make && e.kind() == io::ErrorKind::NotFound => fs::create_dir(&at).ok()?, _ => return None }
    }
    Some(at)
}

/// Copies what's newer there. What it takes the place of is kept in `old`.
fn copy(space: &Path, from: &Path, to: &Path, old: &Path, top: bool) -> io::Result<()> {
    let Some(from) = own(space, from, false) else { return Ok(()) };
    for e in fs::read_dir(from)?.flatten() {
        let (name, t) = (e.file_name(), e.file_type()?);
        // (Microsoft's holds the Start menu, each way's own; what's in Programs is opened where it is)
        if top && ["microsoft", "temp", "programs", "crashdumps"].contains(&name.to_string_lossy().to_lowercase().as_str()) { continue }
        if t.is_dir() { copy(space, &e.path(), &to.join(&name), &old.join(&name), false)?; continue }
        if !t.is_file() { continue }
        let Some(d) = own(space, to, true) else { return Ok(()) };
        let (at, m) = (d.join(&name), e.metadata()?);
        match at.symlink_metadata() {
            Ok(n) if !n.is_file() || n.modified()? >= m.modified()? => continue,
            Ok(_) => match own(space, old, true) { Some(o) => fs::rename(&at, o.join(&name))?, None => continue },
            Err(_) => {}
        }
        let part = d.join(format!(".{}.part", name.to_string_lossy()));
        let _ = fs::remove_file(&part);
        let done = fs::copy(e.path(), &part).and_then(|_| fs::File::open(&part)?.set_modified(m.modified()?)).and_then(|_| fs::rename(&part, &at));
        if done.is_err() { let _ = (fs::remove_file(&part), fs::rename(old.join(&name), &at)); }
        // (one that nobody may read stays where it is)
        if let Err(e) = done && e.kind() != io::ErrorKind::PermissionDenied { return Err(e) }
    }
    Ok(())
}

/// Where Proton has it; when it never had it, a place is made, the way its helper makes one.
fn prefix(r: &Record, make: bool) -> io::Result<Option<PathBuf>> {
    if let Some(a) = run::proton_app(r) { return Ok(Some(a.1.join("prefix"))) }
    if !make { return Ok(None) }
    let name: String = r.name.chars().filter(|c| c.is_alphanumeric() || " .()+&-".contains(*c)).take(60).collect();
    let name = match name.trim_matches([' ', '.']) { "" => r.id.clone(), n => n.into() };
    let Some(p) = own(&r.space(), &r.space().join("Proton").join(&name).join("prefix"), true) else { return Err(io::Error::other("a link is in the way")) };
    fs::write(p.with_file_name("hearth-app.json"), serde_json::to_string_pretty(&serde_json::json!({ "name": name, "id": r.id, "source": r.from, "exe": r.exe(), "installer": false })).map_err(io::Error::other)?)?;
    Ok(Some(p))
}

/// What one way takes over from another's registry when it starts: this file, which Proton's own `reg import` reads (run.rs).
pub fn to_import(r: &Record) -> PathBuf { r.space().join("carried.reg") }

/// What it keeps goes from the way it was run to the one it's run in now. Nothing of it may be running.
pub fn carry(r: &Record, was: Way) -> io::Result<()> {
    let s = r.space();
    let Some(p) = prefix(r, r.way == Way::Proton)? else { return Ok(()) };
    let users = p.join("drive_c/users");
    let you = fs::read_dir(&users).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().eq_ignore_ascii_case("public")).map(|e| e.path()).min_by_key(|u| !u.ends_with("steamuser")).unwrap_or_else(|| users.join("steamuser"));
    let old = s.join("before").join(r.way.word());
    if let Some(o) = own(&s, &old, false) { fs::remove_dir_all(o)?; }
    for d in ["AppData/Roaming", "AppData/Local", "AppData/LocalLow", "ProgramData"] {
        let (ours, protons) = if d == "ProgramData" { (s.join("C").join(d), p.join("drive_c").join(d)) } else { (s.join(d), you.join(d)) };
        let (from, to) = if was == Way::Ours { (ours, protons) } else { (protons, ours) };
        copy(&s, &from, &to, &old.join(d), true)?;
    }
    let reg = s.join("registry");
    if r.way == Way::Proton {
        // (where it was put in, it's found: C:\Program Files\…)
        for d in ["Program Files", "Program Files (x86)"] {
            let (Some(from), Some(to)) = (own(&s, &s.join("C").join(d), false), own(&s, &p.join("drive_c").join(d), true)) else { continue };
            for e in fs::read_dir(from)?.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && !e.file_name().eq_ignore_ascii_case("common files")) {
                let at = to.join(e.file_name());
                if at.symlink_metadata().is_err() { std::os::unix::fs::symlink(e.path(), at)?; }
            }
        }
        let text: String = ["machine.reg", "user.reg"].iter().filter_map(|f| plain(&s, &reg.join(f))).map(|t| registry::theirs(&t)).collect();
        if !text.is_empty() {
            let b: Vec<u8> = [0xff, 0xfe].into_iter().chain(format!("{}\r\n\r\n{text}", registry::HEAD).encode_utf16().flat_map(u16::to_le_bytes)).collect();
            fs::write(to_import(r), b)?;
        }
    } else if let Some(reg) = own(&s, &reg, true) {
        let _ = fs::remove_file(to_import(r));
        for (theirs, hive, f) in [("user.reg", "HKEY_CURRENT_USER", "user.reg"), ("system.reg", "HKEY_LOCAL_MACHINE", "machine.reg")] {
            let add = plain(&s, &p.join(theirs)).map(|t| registry::from_proton(&t, hive)).unwrap_or_default();
            let now = match plain(&s, &reg.join(f)) { Some(t) => t, None if reg.join(f).symlink_metadata().is_err() => format!("{}\n", registry::HEAD), None => continue };
            // (a damaged one is for our layer to put aside)
            if add.is_empty() || !now.starts_with(registry::HEAD) { continue }
            let part = s.join(format!("{f}.part"));
            let mut o = fs::File::create(&part)?;
            o.write_all(format!("{}\n\n{add}", now.trim_end()).as_bytes())?;
            o.sync_all()?;
            fs::rename(&part, reg.join(f))?;
        }
    }
    Ok(())
}

/// A file of its room as text, not through a link.
fn plain(space: &Path, f: &Path) -> Option<String> {
    own(space, f.parent()?, false)?;
    if !f.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() < 256 << 20) { return None }
    String::from_utf8(fs::read(f).ok()?).ok()
}

/// What an installer left half done goes, before it's started the other way.
pub fn clear(r: &Record) { for d in ["C", "AppData", "Desktop", "Public", "registry"] { if let Some(d) = own(&r.space(), &r.space().join(d), false) { let _ = fs::remove_dir_all(d); } } }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_few_that_it_can_begin_without_are_no_reason_not_to_try() {
        let w = |m: &[&str]| worth(&m.iter().map(|m| m.to_string()).collect::<Vec<_>>());
        for m in [&["user32 PaintDesktop"][..], &["kernel32 GetSystemPowerStatus", "winspool.drv EnumPrintersW"], &["ucrtbase _fdopen"]] { assert!(w(m), "{m:?}"); }
        for m in [&[][..], &["user32 PaintDesktop"; FEW + 1], &["user32 CreateWindowExW"], &["user32 PaintDesktop", "kernel32 GetStartupInfoA"], &["comctl32 #17"], &["msvcp140 ?cout@std@@3V"], &["vcruntime140 memmove"], &["msvcrt __getmainargs"], &["api-ms-win-crt-runtime-l1-1-0 _crt_atexit"], &["d3d11 D3D11CreateDevice"], &["odd"]] { assert!(!w(m), "{m:?}"); }
        assert!(same("user32 PaintDesktop", "PaintDesktop (USER32.dll)") && !same("user32 PaintDesktop", "PaintDesk (USER32.dll)"));
    }

    /// (its room is where everybody's are: a name of its own, and it's taken away after)
    #[test]
    fn what_it_keeps_goes_along_and_never_out_of_its_room() {
        let mut r = Record::new(&format!("carry test {}", std::process::id()));
        let s = r.space();
        let _ = fs::remove_dir_all(&s);
        let put = |f: &str, t: &str, at: u64| { let f = s.join(f); fs::create_dir_all(f.parent().unwrap()).unwrap(); fs::write(&f, t).unwrap(); fs::File::options().write(true).open(&f).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at)).unwrap(); };
        put("AppData/Roaming/North/settings.ini", "one", 1000);
        put("AppData/Roaming/Microsoft/x", "x", 1000);
        put("C/Program Files/Sketcher/Sketcher.exe", "x", 1000);
        put("registry/user.reg", "Windows Registry Editor Version 5.00\n\n[HKEY_CURRENT_USER\\Software\\North]\n\"Zoom\"=\"3 é\"\n", 1000);
        r.way = Way::Proton;
        carry(&r, Way::Ours).unwrap();
        let p = run::proton_app(&r).unwrap().1.join("prefix");
        let there = p.join("drive_c/users/steamuser/AppData/Roaming");
        assert_eq!(fs::read_to_string(there.join("North/settings.ini")).unwrap(), "one");
        assert!(!there.join("Microsoft").exists() && p.join("drive_c/Program Files/Sketcher/Sketcher.exe").is_file());
        let b = fs::read(to_import(&r)).unwrap();
        assert!(registry::read(&b, "").iter().any(|k| k.path == "HKEY_CURRENT_USER\\Software\\North" && k.get("Zoom") == "3 é"), "{}", String::from_utf8_lossy(&b));
        // Used there, and back again: the newer ones come along, and the ones they take the place of are kept.
        let back = |f: &str| p.strip_prefix(&s).unwrap().join(f).to_string_lossy().into_owned();
        put(&back("drive_c/users/steamuser/AppData/Roaming/North/settings.ini"), "two", 2000);
        put(&back("drive_c/users/steamuser/AppData/Roaming/North/level 9.sav"), "won", 2000);
        put(&back("user.reg"), "WINE REGISTRY Version 2\n\n[Software\\\\North] 17\n#time=1\n\"Zoom\"=\"4\"\n\n[Software\\\\Wine] 17\n\"a\"=\"b\"\n", 2000);
        r.way = Way::Ours;
        carry(&r, Way::Proton).unwrap();
        for (f, t) in [("AppData/Roaming/North/settings.ini", "two"), ("AppData/Roaming/North/level 9.sav", "won"), ("before/ours/AppData/Roaming/North/settings.ini", "one")] { assert_eq!(fs::read_to_string(s.join(f)).unwrap(), t, "{f}"); }
        let t = fs::read_to_string(s.join("registry/user.reg")).unwrap();
        assert!(t.ends_with("[HKEY_CURRENT_USER\\Software\\North]\n\"Zoom\"=\"4\"\n") && !t.contains("Wine") && !to_import(&r).exists(), "{t}");
        // A link it put in the way leads nowhere.
        let out = std::env::temp_dir().join(format!("brackhorn-out-{}", std::process::id()));
        fs::create_dir_all(&out).unwrap();
        fs::remove_dir_all(s.join("AppData/Roaming")).unwrap();
        std::os::unix::fs::symlink(&out, s.join("AppData/Roaming")).unwrap();
        carry(&r, Way::Proton).unwrap();
        assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
        fs::remove_dir_all(out).unwrap();
        fs::remove_dir_all(s).unwrap();
    }
}
