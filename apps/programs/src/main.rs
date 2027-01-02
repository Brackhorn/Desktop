//! `brackhorn-programs FILE.exe` (or .msi): what you see after a double-click. An installer is asked about first; a program opens right away.
//!
//!     brackhorn-programs FILE              opens it, or asks whether to install it
//!     brackhorn-programs --once FILE       runs it once, and keeps nothing of it
//!     brackhorn-programs --run ID [--entry N] [FILE…]   starts one that's here (what Start does)

#[allow(dead_code)]
#[path = "../../settings/src/icon.rs"]
mod icon;
mod window;

use std::{path::{Path, PathBuf}, sync::Arc};

use brackhorn_programs::{file::{self, Kind, Program}, human, install, parts, run::{self, Can, Need, What}, sign::{self, Signed}, space::{self, Files, Record, Way}, tool, way};
use tiny_skia::Pixmap;
use window::{Act, View, Window, line, pixmap, show};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let whole = |p: &String| std::fs::canonicalize(p.strip_prefix("file://").unwrap_or(p)).unwrap_or_else(|_| PathBuf::from(p));
    space::tidy();
    match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["--run", id, rest @ ..] => {
            let (entry, files) = match rest { ["--entry", n, files @ ..] => (n.parse().unwrap_or(0), files), files => (0, files) };
            go_on(id, entry, files.iter().map(|f| whole(&f.to_string())).collect());
        }
        ["--once", _] => open(&whole(&args[1]), true),
        [f] if !f.starts_with("--") => open(&whole(&args[0]), false),
        // (without a program to open: the ones that are here)
        [] => { if let Some(s) = tool("brackhorn-settings") { let _ = std::process::Command::new(s).arg("apps").status(); } }
        _ => { eprintln!("brackhorn-programs [--once] FILE.exe|.msi\nbrackhorn-programs --run ID [--entry N] [FILE…]"); std::process::exit(2) }
    }
}

fn say(title: &str, head: Option<(Option<Pixmap>, String, String)>, text: &str) {
    show(View { title: title.into(), width: 640.0, head, text: vec![(text.into(), false)], buttons: vec![(Act::Close, "Close", false)], ..View::default() }, None, None);
}

fn picture(p: &Program) -> Option<Pixmap> { p.icons.first().and_then(pixmap) }

fn from_whom(p: &Program, s: &Signed) -> String {
    match s {
        // (who signed it is known; who the file says made it is only said)
        Signed::By(who) => format!("From {who}, signed. Made for Windows."),
        Signed::Unknown(who) => format!("It says it’s from {who}, but nobody vouches for that. Made for Windows."),
        Signed::No if p.maker.is_empty() => "It doesn’t say who made it, and isn’t signed. Made for Windows.".into(),
        Signed::No => format!("From {}, not signed. Made for Windows.", p.maker),
    }
}

fn open(path: &Path, once: bool) {
    let p = match file::read(path) { Ok(p) => p, Err(e) => return say("This doesn’t open", None, &format!("{} can’t be read: {e}", path.display())) };
    let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    match p.kind {
        Kind::Not => return say("This isn’t a Windows program", None, &format!("{name} ends like one, but what’s in it is something else, or it’s damaged. If it was downloaded, downloading it again can help.")),
        Kind::Old(of) => {
            let made = file::year(path).map_or(String::new(), |y| format!("It was made in {y}. "));
            return say("This is for very old Windows", Some((None, p.name.clone(), format!("Made for {of}"))), &format!("{made}Brackhorn can’t run programs this old yet. Nothing was changed."));
        }
        _ => {}
    }
    if let Some(g) = file::guard(path, &run::tops()) { return cant(&p, g) }
    if p.kind == Kind::Program && !once {
        // One that needs no installing opens right away.
        let r = match space::of_file(path) { Some(r) => r, None => match keep(&p, run::look(path, p.kind), false) { Ok(r) => r, Err(e) => return say("This can’t open here", Some((picture(&p), title(&p), from_whom(&p, &sign::of(path)))), &e) } };
        return go_on(&r.id, 0, Vec::new());
    }
    let can = if once { Some(run::look(path, p.kind)) } else { None };
    let (can, act) = match can { Some(c) => (c, Act::Once), None => ask(&p) };
    match act {
        Act::Once => only_once(&p, can),
        Act::Install => put_in(&p, can),
        _ => {}
    }
}

fn title(p: &Program) -> String { if p.version.is_empty() || p.name.ends_with(&p.version) { p.name.clone() } else { format!("{} {}", p.name, p.version) } }

/// What was found out about whether it runs, as the window says it.
fn works(c: &Can) -> window::Line {
    match c.way {
        Some(Way::Ours) if !c.missing.is_empty() => line("ok", "It should work here", "It runs on Brackhorn itself. If that isn’t enough, it goes on with Proton by itself."),
        Some(Way::Ours) => line("ok", "It works here", "It runs on Brackhorn itself. Nothing else is needed."),
        Some(Way::Proton) => line("ok", "It should work here", "It runs with Proton, another way that’s already on this PC. It takes longer to start."),
        None => line("help", "It can’t run here yet", &match c.missing.len() {
            0 => "Nothing on this PC runs this kind of program.".into(),
            n => format!("It asks for {n} thing{} Brackhorn doesn’t have yet. An update can bring {}.", if n == 1 { "" } else { "s" }, if n == 1 { "it" } else { "them" }),
        }),
    }
}

fn install_view(p: &Program, who: &str, can: Option<&Can>) -> View {
    let room = match p.takes { Some(t) => format!("Takes {}", human(t)), None => format!("Takes {} or more", human(p.size)) };
    View {
        title: "Install this program?".into(), width: 640.0, head: Some((picture(p), title(p), who.into())), text: Vec::new(),
        lines: vec![can.map_or_else(|| line("find", "Looking whether it works here", "This takes a moment"), works), line("server", &room, "Kept in Program Files, apart from your other programs"), line("folder", "Can use your files", "Like any app. It can’t change Brackhorn or other programs.")],
        buttons: vec![(Act::Close, "Cancel", false), (Act::Once, "Only run it once", false), (Act::Install, "Install", true)],
        wait: can.is_none_or(|c| c.way.is_none()),
    }
}

fn ask(p: &Program) -> (Can, Act) {
    let found = Arc::new(std::sync::Mutex::new(Can { way: None, missing: Vec::new() }));
    let (path, kind, kept, prog) = (p.path.clone(), p.kind, found.clone(), p.clone());
    let begins = Box::new(move |_: &mut Window, ctx: &mut brackhorn_app::Ctx<Window>| {
        let to = ctx.sender();
        std::thread::spawn(move || {
            // (who signed it takes reading it all; whether it works, asking our layer)
            let who = from_whom(&prog, &sign::of(&path));
            let c = run::look(&path, kind);
            *kept.lock().unwrap() = c.clone();
            let _ = to.send(Box::new(move |w: &mut Window, ctx: &mut brackhorn_app::Ctx<Window>| { let (focus_on, v) = (w.view.title.clone(), install_view(&prog, &who, Some(&c))); w.view = View { title: focus_on, ..v }; w.changed(ctx); }));
        });
    });
    let who = if p.maker.is_empty() { "Made for Windows.".to_string() } else { format!("From {}. Made for Windows.", p.maker) };
    let act = show(install_view(p, &who, None), Some(begins), None);
    let c = found.lock().unwrap().clone();
    (c, act)
}

/// A room for it, and what's remembered.
fn keep(p: &Program, can: Can, once: bool) -> Result<Record, String> {
    let Some(way) = can.way else { return Err(works(&can).sub) };
    let mut r = Record::new(&p.name);
    if once { r.id = format!("once-{}", std::process::id()); } else {
        // (another program of the same name gets a number; the same one again keeps its room)
        for n in 2.. {
            match space::load(&r.id)? { Some(old) if p.kind == Kind::Program || (!old.maker.is_empty() && !p.maker.is_empty() && old.maker != p.maker) => r.id = format!("{}-{n}", space::id_of(&p.name)), Some(old) => { r = old; break } None => break }
        }
    }
    (r.version, r.maker, r.from, r.bits) = (p.version.clone(), p.maker.clone(), p.path.to_string_lossy().into_owned(), p.bits);
    if !r.picked { r.way = way; }
    if p.kind == Kind::Program { r.entries = vec![space::Entry { name: p.name.clone(), exe: r.from.clone(), ..Default::default() }]; }
    space::save(&r)?;
    if !once { install::put_icons(&run::entry_id(&r.id, 0), &p.icons); }
    Ok(r)
}

fn only_once(p: &Program, can: Can) {
    let head = || Some((picture(p), title(p), String::new()));
    let r = match keep(p, can, true) { Ok(r) => r, Err(e) => return say("This can’t open here", head(), &e) };
    let what = || if p.kind == Kind::Program { What::Open { entry: 0, files: Vec::new() } } else { What::Install(p.path.clone()) };
    let mut done = run::start(&r.id, what(), Files::All);
    if let Ok(e) = &done && let Some(m) = missed(e) && way::other(&r, &m, (0, 0)) {
        if let Ok(e) = done { e.let_go(); }
        if p.kind != Kind::Program { way::clear(&r); }
        done = run::start(&r.id, what(), Files::All);
    }
    match done {
        Ok(e) => { let bad = e.crashed; e.wait_for_the_rest(); if bad { say(&format!("{} closed by itself", p.name), head(), "It stopped working. Nothing of it was kept."); } }
        Err(e) => say("It didn’t start", head(), &e),
    }
    space::forget(&r.id);
}

/// What it stopped on, when that's something our layer doesn't have. (A part its maker gives away is offered instead.)
fn missed(e: &run::Ended) -> Option<String> { match run::need(&e.said) { Need::Ours(w) if e.crashed => Some(w), _ => None } }

fn put_in(p: &Program, can: Can) {
    let new = space::of_file(&p.path).is_none() && space::load(&space::id_of(&p.name)).ok().flatten().is_none();
    put_in_as(p, can, new);
}

/// `new`: nothing of it was here before this, so nothing stays when it goes wrong.
fn put_in_as(p: &Program, can: Can, new: bool) {
    let head = || Some((picture(p), title(p), String::new()));
    let r = match keep(p, can, false) { Ok(r) => r, Err(e) => return say("It wasn’t installed", head(), &e) };
    let mut end = match run::start(&r.id, What::Install(p.path.clone()), Files::All) { Ok(e) => Some(e), Err(e) => { if new { space::forget(&r.id); } return say("It wasn’t installed", head(), &e) } };
    if let Some(m) = end.as_ref().and_then(missed) && way::other(&r, &m, (0, 0)) {
        // (from the beginning, the other way: half of it is no use)
        if let Some(e) = end.take() { e.let_go(); }
        if new { way::clear(&r); }
        return put_in_as(p, Can { way: Some(Way::Proton), missing: Vec::new() }, new);
    }
    match install::done(&r.id, &p.path) {
        Ok((r, desktop)) => {
            let text = if desktop { "It’s in Start, and on the desktop" } else { "It’s in Start" };
            let icon = run::entry_id(&r.id, 0);
            let icon = install::icon_file(&icon).map_or(icon, |f| f.to_string_lossy().into_owned());
            let id = r.id.clone();
            // (what the installer opened itself goes on meanwhile)
            let rest = end.take();
            let _going = std::thread::spawn(move || if let Some(e) = rest { e.wait_for_the_rest(); });
            if run::tell(&icon, &format!("{} is installed", r.name), text, Some("Open")) { go_on(&id, 0, Vec::new()); }
            let _ = _going.join();
        }
        Err(why) => {
            // It was stopped on the way, or it went wrong: nothing half done stays.
            let (bad, said) = end.as_ref().map_or((false, String::new()), |e| (e.crashed, e.said.clone()));
            if let Some(e) = end.take() { if !bad { e.wait_for_the_rest(); } }
            if bad { crashed(&r, &said, Some(p)); }
            if new && space::load(&r.id).ok().flatten().is_some_and(|r| r.entries.is_empty()) { space::forget(&r.id); }
            if !bad { say("Nothing was installed", head(), &format!("{why} Opening it again starts over.")); }
        }
    }
}

/// What it may use of yours this time, when it has to ask.
fn allowed(r: &Record) -> Option<Files> {
    if r.files != Files::Ask { return Some(r.files) }
    let head = Some((icon_of(r), r.title(), "You said it has to ask each time.".to_string()));
    let v = View {
        title: format!("Which files may {} use?", r.name), width: 640.0, head,
        lines: vec![line("folder", "All", "Everything in your folder and on other drives").button(Act::All, "Allow", false), line("doc", "Only Documents", "Nothing else of yours can be seen").button(Act::Documents, "Allow", false), line("lock", "None", "Only what it keeps itself, and a file it’s opened with").button(Act::Nothing, "Open it", true)],
        buttons: vec![(Act::Close, "Cancel", false)], ..View::default()
    };
    match show(v, None, None) { Act::All => Some(Files::All), Act::Documents => Some(Files::Documents), Act::Nothing => Some(Files::None), _ => None }
}

fn icon_of(r: &Record) -> Option<Pixmap> { Pixmap::load_png(install::icon_file(&run::entry_id(&r.id, 0))?).ok() }

/// Opens one that's here, and again for as long as somebody mends it.
fn go_on(id: &str, entry: usize, files: Vec<PathBuf>) {
    loop {
        let r = match space::load(id) { Ok(Some(r)) => r, Ok(None) => return say("This program isn’t here any more", None, "It was uninstalled. Its installer puts it back."), Err(e) => return say("This doesn’t open", None, &e) };
        if let Some(g) = file::guard(Path::new(r.exe()), &run::tops()) { return if let Ok(p) = file::read(Path::new(r.exe())) { cant(&p, g) } }
        let r = way::before(r);
        let Some(may) = allowed(&r) else { return };
        let began = std::time::Instant::now();
        match run::start(id, What::Open { entry, files: files.clone() }, may) {
            Ok(e) if missed(&e).is_some_and(|m| way::other(&r, &m, (1, 1))) => e.let_go(),
            Ok(e) if e.crashed => { let said = e.said.clone(); drop(e); if !crashed(&r, &said, None) { return } }
            Ok(e) => {
                // (one that only starts the real program ends well, and that one stops)
                let said = e.wait_for_the_rest();
                let last = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
                match run::need(last) { Need::Ours(m) if began.elapsed().as_secs() < 15 && way::other(&r, &m, (1, 0)) => {} _ => return }
            }
            Err(e) => return say(&format!("{} didn’t open", r.name), Some((icon_of(&r), r.title(), String::new())), &e),
        }
    }
}

/// How the window about one that closed by itself looks. `size`: how big the part it needs is, when its maker said.
fn crash_view(r: &Record, need: &Need, another: bool, send: bool, size: Option<u64>) -> View {
    let mut v = View { title: format!("{} closed by itself", r.name), width: 760.0, buttons: vec![(Act::Close, "Close", false)], ..View::default() };
    match need {
        Need::Part(p) => {
            v.text = vec![("It needs a part that wasn’t there yet: ".into(), false), (p.name.into(), true), (".".into(), false)];
            v.lines.push(line("down", &format!("Get it and open {} again", r.name), &format!("{}rom Microsoft. Kept with {}, so nothing else changes.", size.map_or("F".into(), |s| format!("{}, f", human(s))), r.name)).button(Act::Fix, "Fix it", true));
        }
        Need::Ours(w) => v.text = vec![("It asked for something Brackhorn can’t do yet: ".into(), false), (w.clone(), true), (".".into(), false)],
        Need::Unknown => v.text = vec![("It stopped working, and didn’t say why.".into(), false)],
    }
    if another { v.lines.push(line("pc", "Open it another way", "Slower to start, but it runs nearly everything").button(Act::Another, "Try it", !matches!(need, Need::Part(_)))); }
    if send { v.lines.push(line("doc", "Send the log", "So it can be mended for everybody. Personal details are taken out first.").button(Act::Send, "Send", false)); }
    v
}

/// The window about one that closed by itself. True: it's to be opened again. `p`: it was its installer.
fn crashed(r: &Record, said: &str, p: Option<&Program>) -> bool {
    let need = run::need(said);
    let another = r.way == Way::Ours && run::ways().contains(&Way::Proton);
    let log = run::for_sending(r);
    let (r2, need2) = (r.clone(), need.clone());
    let begins = Box::new(move |_: &mut Window, ctx: &mut brackhorn_app::Ctx<Window>| if let Need::Part(part) = need2 {
        let to = ctx.sender();
        std::thread::spawn(move || if let Some(s) = parts::size(part, r2.bits) { let _ = to.send(Box::new(move |w: &mut Window, ctx: &mut brackhorn_app::Ctx<Window>| {
            if let Some(l) = w.view.lines.iter_mut().find(|l| l.can && matches!(l.button, Some((Act::Fix, ..)))) { l.sub = format!("{}, from Microsoft. Kept with {}, so nothing else changes.", human(s), r2.name); }
            w.changed(ctx);
        })); });
    });
    let (r3, need3) = (r.clone(), need.clone());
    let does: window::Does = Box::new(move |a, w, ctx| {
        // (the line whose button was pressed says how it goes)
        fn on(w: &mut Window, a: Act, sub: &str, can: bool) { if let Some(l) = w.view.lines.iter_mut().find(|l| l.button.is_some_and(|b| b.0 == a)) { l.sub = sub.into(); l.can = can; } }
        let to = ctx.sender();
        match (a, &need3) {
            (Act::Fix, Need::Part(part)) => {
                on(w, a, "Getting it…", false);
                let (part, r) = (*part, r3.clone());
                std::thread::spawn(move || {
                    let t2 = to.clone();
                    let whole = parts::size(part, r.bits);
                    let done = parts::get(part, &r, |n| { let t = match whole { Some(all) => format!("Getting it, {} of {}", human(n), human(all)), None => format!("Getting it, {}", human(n)) }; let _ = t2.send(Box::new(move |w: &mut Window, ctx: &mut brackhorn_app::Ctx<Window>| { on(w, Act::Fix, &t, false); w.changed(ctx); })); });
                    let _ = to.send(Box::new(move |w: &mut Window, ctx: &mut brackhorn_app::Ctx<Window>| match done { Ok(()) => w.end(Act::Fix, ctx), Err(e) => { on(w, Act::Fix, &e, true); w.changed(ctx); } }));
                });
            }
            (Act::Send, _) => {
                on(w, a, "Sending it…", false);
                let log = log.clone();
                std::thread::spawn(move || { let (said, again) = send(&log); let _ = to.send(Box::new(move |w: &mut Window, ctx: &mut brackhorn_app::Ctx<Window>| { on(w, Act::Send, &said, again); w.changed(ctx); })); });
            }
            _ => w.end(a, ctx),
        }
    });
    match show(crash_view(r, &need, another, tool(SEND).is_some(), None), Some(begins), Some(does)) {
        Act::Fix => match p { Some(p) => { put_in(p, Can { way: Some(r.way), missing: Vec::new() }); false } None => true },
        Act::Another => {
            if let Err(e) = space::change(&r.id, |r| (r.way, r.picked) = (Way::Proton, true)) { say("It stays as it was", None, &e); return false }
            match p { Some(p) => { put_in(p, Can { way: Some(Way::Proton), missing: Vec::new() }); false } None => true }
        }
        _ => false,
    }
}

const SEND: &str = "hearth-send-logs";

/// Sends it the way the system sends logs; what came of it, and whether trying again makes sense.
fn send(log: &str) -> (String, bool) {
    let Some(t) = tool(SEND) else { return ("What sends logs isn’t on this PC.".into(), false) };
    match std::process::Command::new(t).arg(log).stdin(std::process::Stdio::null()).output() {
        Ok(o) if o.status.success() => {
            let said = String::from_utf8_lossy(&o.stdout).into_owned();
            (said.split_once("code:").and_then(|c| c.1.split_whitespace().next()).map_or("Sent. Thank you.".into(), |c| format!("Sent. Its code is {c}.")), false)
        }
        _ => ("It couldn’t be sent. Is this PC online?".into(), true),
    }
}

fn cant_view(p: &Program, browser: bool) -> View {
    let mut v = View {
        title: "This one can’t run on Brackhorn".into(), width: 800.0, head: Some((picture(p), p.name.clone(), "A game with its own guard against cheating".into())),
        text: vec![("Its guard only accepts Windows running directly on the PC. Getting around it can get your account banned, so Brackhorn doesn’t try.".into(), false)],
        buttons: vec![(Act::Close, "Close", false)], ..View::default()
    };
    if browser { v.lines.push(line("cast", "Play it over the internet", "If a game streaming service you have offers it").button(Act::Look, "Look", false)); }
    v
}

fn cant(p: &Program, guard: &str) {
    eprintln!("{}: {guard}", p.path.display());
    if show(cant_view(p, tool("xdg-open").is_some()), None, None) == Act::Look && let Some(t) = tool("xdg-open") {
        let words: String = format!("{} GeForce NOW OR \"Xbox Cloud Gaming\" OR \"Amazon Luna\"", p.name).bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        let _ = std::process::Command::new(t).arg(format!("https://duckduckgo.com/?q={words}")).status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use brackhorn_app::{App, AppPalette, Canvas, Color};

    fn program(name: &str, maker: &str, color: [u8; 3]) -> Program {
        // (the rounded square with its letter that the boards draw for it)
        let mut c = Canvas::new(128.0, 128.0, 2.0);
        c.rounded_rect(0.0, 0.0, 128.0, 128.0, 30.0, Color::from_u8(color[0], color[1], color[2]));
        c.text(&brackhorn_app::fonts(), &name[..1], 64.0, 64.0, 70.0, brackhorn_app::Weight::Medium, brackhorn_app::Align::Center, Color::from_u8(255, 255, 255));
        let i = image::RgbaImage::from_fn(256, 256, |x, y| { let p = c.pixmap.pixel(x, y).unwrap().demultiply(); image::Rgba([p.red(), p.green(), p.blue(), p.alpha()]) });
        Program { path: "/x/Sketcher Setup 4.2.exe".into(), kind: Kind::Installer, name: name.into(), version: if name == "Sketcher" { "4.2".into() } else { String::new() }, maker: maker.into(), icons: vec![i], bits: 64, size: 38 << 20, takes: Some(210 << 20) }
    }

    fn all() -> Vec<(&'static str, View)> {
        let p = program("Sketcher", "Northfield Software", [0x2f, 0x8f, 0xd8]);
        let who = from_whom(&p, &Signed::By("Northfield Software".into()));
        let ours = Can { way: Some(Way::Ours), missing: vec![] };
        let r = Record::new("Sketcher");
        let part = run::need("couldn't find msvcp140.dll");
        vec![
            ("install", install_view(&p, &who, Some(&ours))),
            ("install-looking", install_view(&p, "From Northfield Software. Made for Windows.", None)),
            ("install-other-way", install_view(&Program { takes: None, ..p.clone() }, &from_whom(&p, &Signed::Unknown("Northfield Software".into())), Some(&Can { way: Some(Way::Proton), missing: vec![] }))),
            ("install-may-go-on", install_view(&p, &who, Some(&Can { way: Some(Way::Ours), missing: vec!["user32 PaintDesktop".into()] }))),
            ("install-not-yet", install_view(&p, &from_whom(&p, &Signed::No), Some(&Can { way: None, missing: vec!["user32 A".into(); 12] }))),
            ("closed-by-itself", crash_view(&r, &part, true, true, Some(14 << 20))),
            ("closed-unknown", crash_view(&r, &Need::Ours("kernel32 CreateFooW".into()), true, false, None)),
            ("guard", cant_view(&program("Red Arena", "", [0xb8, 0x32, 0x27]), true)),
        ]
    }

    /// The windows as pictures, for looking at beside what was approved: BRACKHORN_PROGRAMS_PICTURES=folder.
    #[test]
    fn pictures() {
        let Some(dir) = std::env::var_os("BRACKHORN_PROGRAMS_PICTURES").map(PathBuf::from) else { return };
        std::fs::create_dir_all(&dir).unwrap();
        let hex = |h: &str| Color::from_hex(h).unwrap();
        for (name, v) in all() {
            for (end, by) in [("", 1.5f32), ("-small", 1.0)] {
                let mut p = AppPalette::load();
                (p.surface, p.on_surface, p.on_surface_variant) = (hex("#1f1f21"), hex("#ececee"), hex("#a3a3a8"));
                (p.primary_container, p.on_primary_container, p.primary) = (hex("#f7630c"), hex("#1b0b02"), hex("#f7630c"));
                let w = if end.is_empty() { v.width } else { 420.0 };
                let mut win = Window::new(v.clone());
                win.colors(p);
                let h = win.height(w) as f32;
                let mut c = Canvas::new(w, h, by);
                win.picture(&mut c, w, h);
                c.pixmap.save_png(dir.join(format!("programs-{name}{end}.png"))).unwrap();
            }
        }
    }

    #[test]
    fn every_button_is_in_the_window_and_over_nothing() {
        for (name, v) in all() {
            for w in [v.width, 420.0] {
                let win = Window::new(v.clone());
                let (h, all) = (win.height(w) as f32, win.places_for_tests(w));
                for (i, a) in all.iter().enumerate() {
                    assert!(a.0 >= 0.0 && a.1 >= 0.0 && a.0 + a.2 <= w && a.1 + a.3 <= h, "{name} at {w}: {a:?}");
                    for b in &all[i + 1..] { assert!(a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1, "{name} at {w}: {a:?} {b:?}"); }
                }
            }
        }
        assert_eq!(Window::new(all().remove(0).1).title(), "Install this program?");
    }

    #[test]
    fn who_its_from_is_never_said_to_be_sure_when_it_isnt() {
        let p = program("Sketcher", "Microsoft", [0; 3]);
        assert_eq!(from_whom(&p, &Signed::By("Northfield Software".into())), "From Northfield Software, signed. Made for Windows.");
        assert!(from_whom(&p, &Signed::No).contains("not signed"));
        assert!(from_whom(&p, &Signed::Unknown("Microsoft".into())).contains("nobody vouches"));
    }
}
