//! Files' small windows, each its own: what's to know about something, and giving many things new names at once.
//! What was renamed is said on the way out (`from NUL to NUL`), so the window that opened this one can undo it.

use std::{
    fs, io::{Read, Write},
    os::unix::{ffi::{OsStrExt, OsStringExt}, fs::{MetadataExt, PermissionsExt}},
    path::{Path, PathBuf},
    sync::Arc,
};

use brackhorn_app::{Align, App, BTN_LEFT, Canvas, Ctx, Editor, Fonts, KeyEvent, Keysym, Pointer, Symbol, Weight};
use brackhorn_ui::{Color, palette::AppPalette};
use tiny_skia::Pixmap;

use crate::{kind::{self, Kind}, model::{self, AppEntry}, thumbs};

pub fn open(what: &str, paths: Vec<PathBuf>) {
    let paths: Vec<PathBuf> = paths.into_iter().filter(|p| fs::symlink_metadata(p).is_ok()).collect();
    if paths.is_empty() { return }
    if what == "--rename" { brackhorn_app::run(Rename::new(paths)) } else { brackhorn_app::run(Properties::new(paths)) }
}

fn say_moved(moved: &[(PathBuf, PathBuf)]) {
    let mut out = std::io::stdout().lock();
    for (from, to) in moved {
        for p in [from, to] {
            let _ = out.write_all(p.as_os_str().as_bytes());
            let _ = out.write_all(&[0]);
        }
    }
    let _ = out.flush();
}

pub fn read_moved(said: &[u8]) -> Vec<(PathBuf, PathBuf)> {
    let all: Vec<PathBuf> = said.split_inclusive(|b| *b == 0).filter(|p| p.ends_with(&[0])).map(|p| PathBuf::from(std::ffi::OsString::from_vec(p[..p.len() - 1].to_vec()))).collect();
    all.chunks_exact(2).map(|c| (c[0].clone(), c[1].clone())).collect()
}

/// Asks who and the password for another PC's folder, and says them on the way out to the window that asked, and nowhere else.
pub fn sign_in(args: &[String]) {
    let get = |i: usize| args.get(i).cloned().unwrap_or_default();
    let user = get(1);
    brackhorn_app::run(SignIn { at: usize::from(!user.is_empty()), name: get(0), why: get(2), fields: [Editor::at_end(user), Editor::at_end(String::new())], keep: true, f: brackhorn_app::fonts(), p: AppPalette::load(), hover: (-1.0, -1.0) })
}

struct SignIn { name: String, why: String, fields: [Editor; 2], at: usize, keep: bool, f: Arc<Fonts>, p: AppPalette, hover: (f32, f32) }

impl SignIn {
    fn field_at(i: usize, w: f32) -> Rect { (26.0, 104.0 + i as f32 * 70.0, w - 52.0, 40.0) }
    fn keep_at(w: f32) -> Rect { (26.0, 238.0, w - 52.0, 40.0) }
    fn buttons(&self, w: f32, h: f32) -> (Rect, Rect) {
        let (a, b) = (button_width(&self.f, "Open"), button_width(&self.f, "Cancel"));
        ((w - 26.0 - a, h - 56.0, a, 36.0), (w - 36.0 - a - b, h - 56.0, b, 36.0))
    }
    fn go(&mut self, ctx: &mut Ctx<Self>) {
        if self.fields[0].text.trim().is_empty() { self.at = 0; return }
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "{}\0{}\0{}\0", self.fields[0].text.trim(), self.fields[1].text.replace('\0', ""), u8::from(self.keep));
        let _ = out.flush();
        ctx.close();
    }
}

impl App for SignIn {
    fn app_id(&self) -> &'static str { "brackhorn-files" }
    fn title(&self) -> String { format!("Sign in to {}", self.name) }
    fn initial_size(&self) -> (u32, u32) { (460, 350) }
    fn min_size(&self) -> (u32, u32) { (380, 350) }
    fn palette_changed(&mut self, p: AppPalette) { self.p = p; }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (w, h) = (ctx.width, ctx.height);
        let look = Look { f: &self.f, p: &self.p, hover: self.hover };
        let (f, p) = (&*self.f, &self.p);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        c.text(f, &Canvas::ellipsize(f, &format!("Sign in to {}", self.name), 17.0, Weight::Medium, w - 52.0), 26.0, 32.0, 17.0, Weight::Medium, Align::Start, p.on_surface);
        c.text(f, &Canvas::ellipsize(f, &self.why, 12.5, Weight::Regular, w - 52.0), 26.0, 58.0, 12.5, Weight::Regular, Align::Start, p.on_surface_variant);
        for (i, t) in ["Who", "Password"].iter().enumerate() {
            let r = Self::field_at(i, w);
            c.text(f, t, r.0 + 2.0, r.1 - 13.0, 12.0, Weight::Regular, Align::Start, p.on_surface_variant);
            if i == 0 { look.field(c, r, &self.fields[0], self.at == 0); } else {
                // (only how many letters there are)
                look.field(c, r, &Editor::at_end("•".repeat(self.fields[1].text.chars().count())), self.at == 1);
            }
        }
        let k = Self::keep_at(w);
        c.text(f, "Keep it in this PC's keyring", k.0 + 2.0, k.1 + 20.0, 13.5, Weight::Regular, Align::Start, p.on_surface);
        let (sx, sy) = (k.0 + k.2 - 44.0, k.1 + 8.0);
        c.rounded_rect(sx, sy, 44.0, 24.0, 12.0, if self.keep { p.primary } else { p.surface_container_highest });
        c.circle(if self.keep { sx + 32.0 } else { sx + 12.0 }, sy + 12.0, 8.0, if self.keep { p.on_primary } else { p.on_surface_variant });
        let (open, cancel) = self.buttons(w, h);
        look.button(c, open, "Open", true, !self.fields[0].text.trim().is_empty());
        look.button(c, cancel, "Cancel", false, true);
    }

    fn key(&mut self, event: &KeyEvent, ctx: &mut Ctx<Self>) {
        let m = ctx.modifiers;
        match event.keysym {
            Keysym::Escape => ctx.close(),
            Keysym::Tab | Keysym::ISO_Left_Tab | Keysym::Up | Keysym::Down => self.at = 1 - self.at,
            Keysym::Return | Keysym::KP_Enter if self.at == 0 && self.fields[1].text.is_empty() => self.at = 1,
            Keysym::Return | Keysym::KP_Enter => self.go(ctx),
            Keysym::v | Keysym::V if m.ctrl => ctx.request_paste(),
            _ => text_key(&mut self.fields[self.at], event, m.ctrl, m.shift),
        }
        ctx.redraw();
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) { self.fields[self.at].insert(text.trim_end_matches('\n')); ctx.redraw(); }

    fn pointer(&mut self, event: Pointer, ctx: &mut Ctx<Self>) {
        match event {
            Pointer::Motion { x, y } => self.hover = (x, y),
            Pointer::Leave => self.hover = (-1.0, -1.0),
            Pointer::Press { x, y, button: BTN_LEFT } => {
                let (open, cancel) = self.buttons(ctx.width, ctx.height);
                if has(open, x, y) { self.go(ctx); } else if has(cancel, x, y) { ctx.close(); } else if has(Self::keep_at(ctx.width), x, y) { self.keep = !self.keep; }
                else if let Some(i) = (0..2).find(|i| has(Self::field_at(*i, ctx.width), x, y)) { self.at = i; }
            }
            _ => return,
        }
        ctx.redraw();
    }
}

// ---- what both draw ----------------------------------------------------------

type Rect = (f32, f32, f32, f32);

fn has((x, y, w, h): Rect, px: f32, py: f32) -> bool { px >= x && px < x + w && py >= y && py < y + h }

fn button_width(f: &Fonts, text: &str) -> f32 { (Canvas::text_width(f, text, 13.0, Weight::Medium) + 36.0).ceil() }

struct Look<'a> { f: &'a Fonts, p: &'a AppPalette, hover: (f32, f32) }

impl Look<'_> {
    fn card(&self, c: &mut Canvas, (x, y, w, h): Rect) { c.rounded_rect(x, y, w, h, 12.0, self.p.surface_container); }

    fn button(&self, c: &mut Canvas, r: Rect, text: &str, main: bool, can: bool) {
        let (mut bg, fg) = self.p.controls().button(can, main);
        // (only the one that does it is in the accent)
        let fg = if can && !main { bg = self.p.surface.layer(self.p.on_surface, 0.16); self.p.on_surface } else { fg };
        c.rounded_rect(r.0, r.1, r.2, r.3, r.3 / 2.0, bg);
        if can && has(r, self.hover.0, self.hover.1) { c.rounded_rect(r.0, r.1, r.2, r.3, r.3 / 2.0, fg.with_alpha(0.1)); }
        c.text(self.f, text, r.0 + r.2 / 2.0, r.1 + r.3 / 2.0, 13.0, Weight::Medium, Align::Center, fg);
    }

    /// A field, with the caret and what's chosen in it when it's the one typed in.
    fn field(&self, c: &mut Canvas, r: Rect, e: &Editor, on: bool) {
        brackhorn_app::text_goes(r.0, r.1, r.2, r.3);
        c.rounded_rect(r.0, r.1, r.2, r.3, 9.0, self.p.surface_container_highest);
        if on { c.rounded_rect_outline(r.0, r.1, r.2, r.3, 9.0, 2.0, self.p.primary); }
        let width = |s: &str| Canvas::text_width(self.f, s, 13.5, Weight::Regular);
        let mut start = 0;
        while start < e.cursor() && width(&e.text[start..e.cursor()]) > r.2 - 30.0 { start += e.text[start..].chars().next().map_or(1, char::len_utf8); }
        let (x, y) = (r.0 + 14.0, r.1 + r.3 / 2.0);
        if on {
            let s = e.selection();
            let (a, b) = (s.start.max(start), s.end.max(start));
            if a < b {
                let (l, w) = (width(&e.text[start..a]), width(&e.text[a..b]));
                c.rounded_rect(x + l, y - 10.0, w.min(r.2 - 24.0 - l), 20.0, 2.0, self.p.secondary_container);
            }
        }
        let shown = Canvas::ellipsize(self.f, &e.text[start..], 13.5, Weight::Regular, r.2 - 26.0);
        c.text(self.f, &shown, x, y, 13.5, Weight::Regular, Align::Start, self.p.on_surface);
        if on { c.rounded_rect(x + width(&e.text[start..e.cursor()]), y - 9.0, 1.5, 18.0, 0.0, self.p.primary); }
    }

    fn list(&self, c: &mut Canvas, r: Rect, names: &[String]) {
        let (x, y, w, h) = r;
        c.shadow(x, y, w, h, 8.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        c.rounded_rect(x, y, w, h, 8.0, self.p.surface_container);
        c.rounded_rect_outline(x, y, w, h, 8.0, 1.0, self.p.outline_variant.with_alpha(0.6));
        for (i, name) in names.iter().enumerate() {
            let row = (x + 4.0, y + 6.0 + i as f32 * 34.0, w - 8.0, 34.0);
            if has(row, self.hover.0, self.hover.1) { c.rounded_rect(row.0, row.1, row.2, row.3, 6.0, self.p.secondary_container.with_alpha(0.3)); }
            let text = Canvas::ellipsize(self.f, name, 13.0, Weight::Regular, w - 32.0);
            c.text(self.f, &text, x + 16.0, row.1 + 17.0, 13.0, Weight::Regular, Align::Start, self.p.on_surface);
        }
    }
}

/// Which line of a list is under the pointer.
fn list_at((x, y, w, _): Rect, many: usize, px: f32, py: f32) -> Option<usize> {
    let i = ((py - y - 6.0) / 34.0).floor();
    (px >= x && px < x + w && i >= 0.0 && (i as usize) < many).then_some(i as usize)
}

fn text_key(e: &mut Editor, event: &KeyEvent, ctrl: bool, shift: bool) {
    e.key(event.keysym, ctrl, shift);
    if !ctrl && let Some(t) = event.utf8.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) { e.insert(t); }
}

fn commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 { out.push(','); }
        out.push(ch);
    }
    out
}

fn date(t: std::io::Result<std::time::SystemTime>) -> Option<String> {
    let t: chrono::DateTime<chrono::Local> = t.ok()?.into();
    Some(t.format("%B %-d, %Y, %-I:%M %p").to_string())
}

// ---- properties ----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Can { Me, Read, All }

impl Can {
    const ALL: [Can; 3] = [Can::Me, Can::Read, Can::All];

    fn of(mode: u32) -> Can { if mode & 0o002 != 0 { Can::All } else if mode & 0o004 != 0 { Can::Read } else { Can::Me } }

    fn words(self) -> &'static str {
        match self { Can::Me => "Only you", Can::Read => "You can change it, others can only read it", Can::All => "Everybody can change it" }
    }

    /// The same right to run it (or to go into a folder) goes to whoever may read it.
    fn put(self, mode: u32) -> u32 {
        let x = mode & 0o100 != 0;
        let base = match self { Can::Me => 0o600, Can::Read => 0o644, Can::All => 0o666 };
        let run = match (x, self) { (false, _) => 0, (true, Can::Me) => 0o100, (true, _) => 0o111 };
        (mode & 0o7000) | base | run
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Open { With, Who }

struct Properties {
    paths: Vec<PathBuf>,
    kind: Kind,
    name: Editor,
    typing: bool,
    f: Arc<Fonts>,
    p: AppPalette,
    hover: (f32, f32),
    /// Where, size and dates; then what's in the picture, the song or the video.
    facts: Vec<(String, String)>,
    inside: Vec<(String, String)>,
    size: Option<(u64, u64)>,
    thumb: Option<Pixmap>,
    apps: Vec<AppEntry>,
    mime: String,
    mode: u32,
    mine: bool,
    sum: Option<Result<String, String>>,
    adding: bool,
    open: Option<Open>,
    said: String,
    moved: Vec<(PathBuf, PathBuf)>,
}

fn total(path: &Path, files: &mut u64, bytes: &mut u64) {
    let Ok(m) = fs::symlink_metadata(path) else { return };
    if m.is_dir() {
        for e in fs::read_dir(path).into_iter().flatten().flatten() { total(&e.path(), files, bytes); }
    } else {
        *files += 1;
        *bytes += m.len();
    }
}

impl Properties {
    fn new(paths: Vec<PathBuf>) -> Self {
        let one = &paths[0];
        let meta = fs::metadata(one).or_else(|_| fs::symlink_metadata(one));
        let mode = meta.as_ref().map_or(0, |m| m.permissions().mode());
        let is_dir = meta.as_ref().is_ok_and(|m| m.is_dir());
        let kind = kind::classify(one, is_dir, !is_dir && mode & 0o111 != 0);
        let mime = kind::mime(one, kind);
        let name = one.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
        let mut facts = Vec::new();
        if let Some(d) = one.parent() { facts.push(("Where".to_string(), d.display().to_string())); }
        facts.push(("Size".into(), String::new()));
        if paths.len() == 1 {
            if let Ok(to) = fs::read_link(one) { facts.push(("Leads to".into(), to.display().to_string())); }
            if let Ok(m) = &meta {
                facts.extend(date(m.modified()).map(|d| ("Changed".into(), d)));
                facts.extend(date(m.created()).map(|d| ("Made".into(), d)));
            }
        }
        // SAFETY: it only gives the number of who runs this.
        let me = unsafe { libc::geteuid() };
        Self {
            apps: if is_dir || paths.len() > 1 { Vec::new() } else { let all = model::load_apps(); model::apps_for(&all, &mime) },
            mine: meta.as_ref().is_ok_and(|m| m.uid() == me || me == 0),
            name: Editor::at_end(name),
            typing: false,
            f: brackhorn_app::fonts(),
            p: AppPalette::load(),
            hover: (-1.0, -1.0),
            facts, inside: Vec::new(), size: None, thumb: None, mime, mode, kind, sum: None, adding: false, open: None, said: String::new(), moved: Vec::new(), paths,
        }
    }

    fn one(&self) -> bool { self.paths.len() == 1 }
    fn file(&self) -> bool { self.one() && self.kind != Kind::Folder }

    /// The lines of the lower card: title, below it, and what's at the right.
    fn rows(&self) -> Vec<(&'static str, String, &'static str)> {
        let mut v = Vec::new();
        if !self.one() { return v }
        let own = |s: String| if self.mine { s } else { "It belongs to somebody else, so only they can change this".into() };
        if self.file() && !self.apps.is_empty() { v.push(("Opens with", String::new(), "with")); }
        v.push(("Who can use it", own(Can::of(self.mode).words().into()), "who"));
        if self.file() {
            v.push(("Can run as a program", if self.mine { String::new() } else { own(String::new()) }, "run"));
            let says = match &self.sum {
                Some(Ok(s)) => s.clone(),
                Some(Err(e)) => format!("Couldn't read it: {e}"),
                None if self.adding => "Reading it through…".into(),
                None => "To see that a download came through whole".into(),
            };
            v.push(("Checksum", says, "sum"));
        }
        v
    }

    fn button_text(&self, id: &str) -> String {
        match id {
            "with" => format!("{} ▾", self.apps.first().map(|a| a.name.as_str()).unwrap_or("Nothing yet")),
            "who" => "Change ▾".into(),
            "sum" => if matches!(self.sum, Some(Ok(_))) { "Copy" } else { "Work it out" }.into(),
            _ => "Done".into(),
        }
    }

    const PAD: f32 = 26.0;

    /// Every card's top and height, then the button's row.
    fn places(&self) -> (f32, f32, f32, f32) {
        let facts = 118.0;
        let inside = facts + self.facts.len() as f32 * 34.0 + 12.0 + 12.0;
        let rows = if self.inside.is_empty() { inside } else { inside + self.inside.len() as f32 * 34.0 + 12.0 + 12.0 };
        let done = rows + if self.rows().is_empty() { 0.0 } else { self.rows().len() as f32 * 62.0 + 12.0 };
        (facts, inside, rows, done)
    }

    fn height(&self) -> u32 { (self.places().3 + 56.0) as u32 }

    fn control(&self, i: usize, id: &str, w: f32) -> Rect {
        let y = self.places().2 + i as f32 * 62.0;
        if id == "run" { return (w - Self::PAD - 18.0 - 44.0, y + 19.0, 44.0, 24.0) }
        let bw = button_width(&self.f, &self.button_text(id));
        (w - Self::PAD - 18.0 - bw, y + 14.0, bw, 34.0)
    }

    fn done(&self, w: f32) -> Rect { let bw = button_width(&self.f, "Done"); (w - Self::PAD - bw, self.places().3 + 4.0, bw, 36.0) }

    fn name_at(w: f32) -> Rect { (Self::PAD + 102.0, 20.0, w - 2.0 * Self::PAD - 102.0, 38.0) }

    fn list_place(&self, open: Open, w: f32) -> (Rect, Vec<String>) {
        let names: Vec<String> = match open { Open::With => self.apps.iter().take(10).map(|a| a.name.clone()).collect(), Open::Who => Can::ALL.map(|c| c.words().to_string()).into() };
        let id = if open == Open::With { "with" } else { "who" };
        let i = self.rows().iter().position(|r| r.2 == id).unwrap_or(0);
        let b = self.control(i, id, w);
        let lw = names.iter().map(|n| Canvas::text_width(&self.f, n, 13.0, Weight::Regular) + 36.0).fold(b.2, f32::max).min(w - 40.0);
        let lh = names.len() as f32 * 34.0 + 12.0;
        let (h, below) = (self.height() as f32, b.1 + b.3 + 4.0);
        ((b.0 + b.2 - lw, if below + lh > h - 4.0 { (b.1 - lh - 4.0).max(4.0) } else { below }, lw, lh), names)
    }

    /// The new name, once Enter is pressed or the window's done.
    fn rename(&mut self) -> bool {
        self.typing = false;
        let old = self.paths[0].clone();
        let name = self.name.text.trim().to_string();
        let was = old.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if !self.one() || name == was || was.is_empty() { return true }
        let to = old.with_file_name(&name);
        let wrong = if name.is_empty() || name.contains('/') || name == "." || name == ".." { Some("That can't be a name".to_string()) }
            else if fs::symlink_metadata(&to).is_ok() { Some(format!("\"{name}\" is taken")) }
            else { fs::rename(&old, &to).err().map(|e| format!("Couldn't rename it: {e}")) };
        if let Some(w) = wrong {
            self.said = w;
            self.typing = true;
            return false;
        }
        self.said.clear();
        self.moved.push((old, to.clone()));
        self.paths[0] = to;
        true
    }

    fn finish(&mut self, ctx: &mut Ctx<Self>) {
        if self.rename() { ctx.close(); }
        ctx.redraw();
    }

    fn set_mode(&mut self, mode: u32) {
        match fs::set_permissions(&self.paths[0], fs::Permissions::from_mode(mode & 0o7777)) {
            Ok(()) => { self.mode = mode; self.said.clear(); }
            Err(e) => self.said = format!("Couldn't change it: {e}"),
        }
    }

    fn press(&mut self, x: f32, y: f32, ctx: &mut Ctx<Self>) {
        let w = ctx.width;
        if let Some(open) = self.open.take() {
            let (r, names) = self.list_place(open, w);
            if let Some(i) = list_at(r, names.len(), x, y) {
                match open {
                    Open::Who => self.set_mode(Can::ALL[i].put(self.mode)),
                    Open::With => {
                        let app = self.apps.remove(i);
                        if let Err(e) = model::set_default(&self.mime, &app.id) { self.said = format!("Couldn't keep that: {e}"); }
                        self.apps.insert(0, app);
                    }
                }
            }
            return;
        }
        if self.one() && has(Self::name_at(w), x, y) {
            if !self.typing { self.name = Editor::stem_selected(self.name.text.clone()); }
            self.typing = true;
            return;
        }
        if has(self.done(w), x, y) { return self.finish(ctx) }
        for (i, (_, _, id)) in self.rows().into_iter().enumerate() {
            if !has(self.control(i, id, w), x, y) { continue }
            match id {
                "with" => self.open = Some(Open::With),
                "who" if self.mine => self.open = Some(Open::Who),
                // (whoever may read it may run it)
                "run" if self.mine => self.set_mode(if self.mode & 0o100 != 0 { self.mode & !0o111 } else { self.mode | 0o100 | ((self.mode & 0o044) >> 2) }),
                "sum" => match &self.sum {
                    Some(Ok(s)) => { ctx.copy_text(s.clone()); self.said = "Copied".into(); }
                    _ if !self.adding => {
                        self.adding = true;
                        let (tx, path) = (ctx.sender(), self.paths[0].clone());
                        std::thread::spawn(move || {
                            let sum = checksum(&path);
                            let _ = tx.send(Box::new(move |me: &mut Self, ctx: &mut Ctx<Self>| { me.adding = false; me.sum = Some(sum); ctx.redraw(); }));
                        });
                    }
                    _ => {}
                },
                _ => {}
            }
        }
    }
}

fn checksum(path: &Path) -> Result<String, String> {
    use sha2::Digest;
    let mut f = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = sha2::Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        match f.read(&mut buf).map_err(|e| e.to_string())? { 0 => break, n => h.update(&buf[..n]) }
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

impl App for Properties {
    fn app_id(&self) -> &'static str { "brackhorn-files" }
    fn title(&self) -> String { "Properties".into() }
    fn initial_size(&self) -> (u32, u32) { (620, self.height()) }
    fn min_size(&self) -> (u32, u32) { (460, 300) }
    fn palette_changed(&mut self, p: AppPalette) { self.p = p; }

    fn started(&mut self, ctx: &mut Ctx<Self>) {
        let (tx, paths, kind, scale) = (ctx.sender(), self.paths.clone(), self.kind, ctx.scale);
        std::thread::spawn(move || {
            let one = (paths.len() == 1).then(|| paths[0].clone());
            if let Some(path) = &one {
                let inside = inside(path, kind);
                let thumb = if kind.thumbnailable() { thumbs::one(path, kind, (84.0 * scale) as u32) } else { None };
                let _ = tx.send(Box::new(move |me: &mut Self, ctx: &mut Ctx<Self>| {
                    me.inside = inside;
                    me.thumb = thumb;
                    ctx.request_size(620, me.height());
                    ctx.redraw();
                }));
            }
            let (mut files, mut bytes) = (0, 0);
            for p in &paths { total(p, &mut files, &mut bytes); }
            let _ = tx.send(Box::new(move |me: &mut Self, ctx: &mut Ctx<Self>| { me.size = Some((files, bytes)); ctx.redraw(); }));
        });
    }

    fn close_requested(&mut self, _: &mut Ctx<Self>) -> bool { say_moved(&std::mem::take(&mut self.moved)); true }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let w = ctx.width;
        let look = Look { f: &self.f, p: &self.p, hover: self.hover };
        let (f, p) = (&*self.f, &self.p);
        c.rounded_rect(0.0, 0.0, w, ctx.height, 0.0, p.surface);
        let pad = Self::PAD;
        match &self.thumb {
            Some(img) => {
                let s = 84.0 / (img.width().max(img.height()) as f32);
                let (tw, th) = (img.width() as f32 * s, img.height() as f32 * s);
                c.image_cover(img, pad + (84.0 - tw) / 2.0, 18.0 + (84.0 - th) / 2.0, tw, th, 6.0);
            }
            None => c.symbol(if self.kind == Kind::Folder || !self.one() { Symbol::Folder } else { Symbol::Document }, pad + 42.0, 60.0, 58.0, if self.kind == Kind::Folder { crate::ui::FOLDER_FRONT } else { p.on_surface_variant }),
        }
        let (files, bytes) = self.size.unwrap_or_default();
        if self.one() {
            look.field(c, Self::name_at(w), &self.name, self.typing);
        } else {
            c.text(f, &format!("{} items", self.paths.len()), pad + 104.0, 40.0, 17.0, Weight::Medium, Align::Start, p.on_surface);
        }
        let short = if self.size.is_none() { "working out the size…".into() } else { model::human_size(bytes) };
        let what = if self.one() { format!("{}, {short}", if self.kind == Kind::Image { "Picture" } else { self.kind.label() }) } else { short };
        let (line, color) = if self.said.is_empty() { (what, p.on_surface_variant) } else { (self.said.clone(), p.primary) };
        c.text(f, &Canvas::ellipsize(f, &line, 12.5, Weight::Regular, w - pad * 2.0 - 106.0), pad + 106.0, 76.0, 12.5, Weight::Regular, Align::Start, color);
        let (facts, inside, rows_at, _) = self.places();
        let whole = match self.size {
            None => "Working it out…".to_string(),
            Some(_) if self.one() && self.kind != Kind::Folder => format!("{} ({} bytes)", model::human_size(bytes), commas(bytes)),
            Some(_) => format!("{} in {} file{}", model::human_size(bytes), commas(files), if files == 1 { "" } else { "s" }),
        };
        for (top, list) in [(facts, &self.facts), (inside, &self.inside)] {
            if list.is_empty() { continue }
            look.card(c, (pad, top, w - pad * 2.0, list.len() as f32 * 34.0 + 12.0));
            for (i, (k, v)) in list.iter().enumerate() {
                let y = top + 23.0 + i as f32 * 34.0;
                if i > 0 { c.rounded_rect(pad + 18.0, y - 17.0, w - pad * 2.0 - 36.0, 1.0, 0.0, p.outline_variant.with_alpha(0.5)); }
                c.text(f, k, pad + 18.0, y, 12.5, Weight::Regular, Align::Start, p.on_surface_variant);
                let v = if k == "Size" { &whole } else { v };
                c.text(f, &Canvas::ellipsize(f, v, 12.5, Weight::Regular, w - pad * 2.0 - 160.0), pad + 140.0, y, 12.5, Weight::Regular, Align::Start, p.on_surface);
            }
        }
        let rows = self.rows();
        if !rows.is_empty() { look.card(c, (pad, rows_at, w - pad * 2.0, rows.len() as f32 * 62.0)); }
        for (i, (title, sub, id)) in rows.iter().enumerate() {
            let y = rows_at + i as f32 * 62.0;
            if i > 0 { c.rounded_rect(pad + 18.0, y, w - pad * 2.0 - 36.0, 1.0, 0.0, p.outline_variant.with_alpha(0.5)); }
            let r = self.control(i, id, w);
            c.text(f, title, pad + 18.0, y + if sub.is_empty() { 31.0 } else { 22.0 }, 14.0, Weight::Medium, Align::Start, p.on_surface);
            c.text(f, &Canvas::ellipsize(f, sub, 12.0, Weight::Regular, r.0 - pad - 32.0), pad + 18.0, y + 41.0, 12.0, Weight::Regular, Align::Start, p.on_surface_variant);
            match *id {
                "run" => c.toggle(r.0, r.1, self.mode & 0o100 != 0, self.mine, has(r, self.hover.0, self.hover.1), p.controls()),
                _ => look.button(c, r, &self.button_text(id), false, (*id != "who" || self.mine) && (*id != "sum" || !self.adding)),
            }
        }
        look.button(c, self.done(w), "Done", true, true);
        if let Some(open) = self.open {
            let (r, names) = self.list_place(open, w);
            look.list(c, r, &names);
        }
    }

    fn key(&mut self, event: &KeyEvent, ctx: &mut Ctx<Self>) {
        let m = ctx.modifiers;
        match event.keysym {
            Keysym::Escape if self.open.is_some() => self.open = None,
            Keysym::Escape if self.typing => {
                self.typing = false;
                self.said.clear();
                self.name = Editor::at_end(self.paths[0].file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default());
            }
            Keysym::Escape => { say_moved(&std::mem::take(&mut self.moved)); ctx.close(); }
            Keysym::Return | Keysym::KP_Enter if self.typing => { self.rename(); }
            Keysym::Return | Keysym::KP_Enter => self.finish(ctx),
            Keysym::F2 if self.one() => { self.name = Editor::stem_selected(self.name.text.clone()); self.typing = true; }
            Keysym::v | Keysym::V if m.ctrl && self.typing => ctx.request_paste(),
            Keysym::c | Keysym::C if m.ctrl && self.typing => ctx.copy_text(self.name.selected_text()),
            _ if self.typing => text_key(&mut self.name, event, m.ctrl, m.shift),
            _ => {}
        }
        ctx.redraw();
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) { if self.typing { self.name.insert(&text); ctx.redraw(); } }

    fn pointer(&mut self, event: Pointer, ctx: &mut Ctx<Self>) {
        match event {
            Pointer::Motion { x, y } => self.hover = (x, y),
            Pointer::Leave => self.hover = (-1.0, -1.0),
            Pointer::Press { x, y, button: BTN_LEFT } => self.press(x, y, ctx),
            _ => return,
        }
        ctx.redraw();
    }
}

impl Drop for Properties { fn drop(&mut self) { say_moved(&self.moved); } }

/// What's in it: how big a picture is and what took it, how long a song or a video is.
fn inside(path: &Path, kind: Kind) -> Vec<(String, String)> {
    let mut v = Vec::new();
    match kind {
        Kind::Image => {
            if let Ok((w, h)) = image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(image::ImageError::IoError).and_then(|r| r.into_dimensions()) {
                v.push(("Picture".into(), format!("{w} × {h}, {}", megapixels(w, h))));
            }
            let mut head = Vec::new();
            if fs::File::open(path).and_then(|f| f.take(256 * 1024).read_to_end(&mut head)).is_ok()
                && let Some(words) = camera(&head)
            {
                v.push(("Camera".into(), words));
            }
        }
        Kind::Audio => {
            use lofty::{file::{AudioFile, TaggedFileExt}, tag::Accessor};
            if let Ok(t) = lofty::read_from_path(path) {
                if let Some(tag) = t.primary_tag().or_else(|| t.first_tag()) {
                    v.extend(tag.title().map(|x| ("Song".into(), x.to_string())));
                    v.extend(tag.artist().map(|x| ("By".into(), x.to_string())));
                    v.extend(tag.album().map(|x| ("Album".into(), x.to_string())));
                }
                v.push(("Length".into(), length(t.properties().duration().as_secs())));
            }
        }
        Kind::Video => {
            let out = std::process::Command::new("ffprobe").args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height:format=duration", "-of", "default=nw=1"]).arg(path).output();
            let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
            let get = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).map(str::to_string);
            if let (Some(w), Some(h)) = (get("width"), get("height")) { v.push(("Video".into(), format!("{w} × {h}"))); }
            if let Some(s) = get("duration").and_then(|d| d.parse::<f64>().ok()) { v.push(("Length".into(), length(s as u64))); }
        }
        _ => {}
    }
    v
}

fn length(s: u64) -> String { if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) } }

fn megapixels(w: u32, h: u32) -> String {
    let mp = w as f64 * h as f64 / 1e6;
    if mp >= 1.0 { format!("{} megapixels", (mp * 10.0).round() / 10.0) } else { format!("{} pixels", commas(w as u64 * h as u64)) }
}

/// The camera's own words from a photo's EXIF: what took it, how open, how long.
fn camera(jpeg: &[u8]) -> Option<String> {
    let at = jpeg.windows(6).position(|w| w == b"Exif\0\0")? + 6;
    let t = &jpeg[at..];
    let little = match t.get(..2)? { b"II" => true, b"MM" => false, _ => return None };
    let u16_ = |o: usize| t.get(o..o + 2).map(|b| if little { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) });
    let u32_ = |o: usize| t.get(o..o + 4).map(|b| { let b = [b[0], b[1], b[2], b[3]]; if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) } });
    // One thing by its number: where its value is, and how long it is.
    let find = |dir: usize, tag: u16| -> Option<(usize, usize)> {
        for i in 0..u16_(dir)? as usize {
            let e = dir + 2 + i * 12;
            if u16_(e)? == tag { return Some((e + 8, u32_(e + 4)? as usize)); }
        }
        None
    };
    let text = |dir: usize, tag: u16| -> Option<String> {
        let (at, n) = find(dir, tag)?;
        let from = if n > 4 { u32_(at)? as usize } else { at };
        let s = String::from_utf8_lossy(t.get(from..from.checked_add(n)?)?).trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
        (!s.is_empty()).then_some(s)
    };
    let part = |dir: usize, tag: u16| -> Option<f64> {
        let from = u32_(find(dir, tag)?.0)? as usize;
        let (a, b) = (u32_(from)?, u32_(from + 4)?);
        (a > 0 && b > 0).then(|| a as f64 / b as f64)
    };
    let main = u32_(4)? as usize;
    let mut out: Vec<String> = text(main, 0x0110).into_iter().collect();
    if let Some(more) = find(main, 0x8769).and_then(|(at, _)| u32_(at)).map(|x| x as usize) {
        out.extend(part(more, 0x829d).map(|f| format!("f/{}", (f * 10.0).round() / 10.0)));
        out.extend(part(more, 0x829a).map(|s| if s < 0.5 { format!("1/{} s", (1.0 / s).round()) } else { format!("{} s", (s * 10.0).round() / 10.0) }));
    }
    (!out.is_empty()).then(|| out.join(", "))
}

// ---- many names at once ----------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Way { Numbers, Replace, Add, Case }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Case { Lower, Upper, Words }

#[derive(Clone)]
struct How { way: Way, one: String, two: String, digits: usize, case: Case }

fn split_name(name: &str) -> (&str, &str) {
    match name.rfind('.') { Some(i) if i > 0 => name.split_at(i), _ => (name, "") }
}

fn new_name(name: &str, is_dir: bool, i: usize, how: &How) -> String {
    let (stem, end) = if is_dir { (name, "") } else { split_name(name) };
    match how.way {
        Way::Numbers => {
            let n = how.two.trim().parse::<usize>().unwrap_or(1) + i;
            let base = how.one.trim();
            format!("{base}{}{n:0w$}{end}", if base.is_empty() { "" } else { " " }, w = how.digits)
        }
        Way::Replace if how.one.is_empty() => name.into(),
        Way::Replace => format!("{}{end}", stem.replace(&how.one, &how.two)),
        Way::Add => format!("{}{stem}{}{end}", how.one, how.two),
        Way::Case => {
            let s = match how.case {
                Case::Lower => stem.to_lowercase(),
                Case::Upper => stem.to_uppercase(),
                Case::Words => {
                    let mut up = true;
                    stem.chars().map(|c| { let r: String = if up { c.to_uppercase().collect() } else { c.to_lowercase().collect() }; up = !c.is_alphanumeric() && c != '\''; r }).collect()
                }
            };
            format!("{s}{end}")
        }
    }
}

/// Why these names can't be given, in words, or nothing.
fn wrong(paths: &[PathBuf], names: &[String]) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    for (p, n) in paths.iter().zip(names) {
        if n.trim().is_empty() || n.contains('/') || n == "." || n == ".." { return Some("One of these can't be a name.".into()) }
        if n.len() > 255 { return Some("One of these names is too long.".into()) }
        let to = p.with_file_name(n);
        if !seen.insert(to.clone()) { return Some(format!("Two of them would be called \"{n}\".")) }
        if to != *p && fs::symlink_metadata(&to).is_ok() && !paths.contains(&to) { return Some(format!("There's already something called \"{n}\".")) }
    }
    None
}

/// Gives the names, by way of names nobody uses, so two can also change places. If one fails, all are put back.
fn rename_all(paths: &[PathBuf], names: &[String]) -> Result<Vec<(PathBuf, PathBuf)>, String> {
    if let Some(w) = wrong(paths, names) { return Err(w) }
    let todo: Vec<(PathBuf, PathBuf)> = paths.iter().zip(names).map(|(p, n)| (p.clone(), p.with_file_name(n))).filter(|(a, b)| a != b).collect();
    let between = |i: usize, p: &Path| p.with_file_name(format!(".renaming-{}-{i}", std::process::id()));
    let mut away = 0;
    let mut failed = None;
    for (i, (from, _)) in todo.iter().enumerate() {
        if let Err(e) = fs::rename(from, between(i, from)) { failed = Some(e); break }
        away += 1;
    }
    let mut there = 0;
    if failed.is_none() {
        for (i, (from, to)) in todo.iter().enumerate() {
            if let Err(e) = fs::rename(between(i, from), to) { failed = Some(e); break }
            there += 1;
        }
    }
    let Some(e) = failed else { return Ok(todo) };
    for (i, (from, to)) in todo.iter().enumerate().take(there) { let _ = fs::rename(to, between(i, from)); }
    for (i, (from, _)) in todo.iter().enumerate().take(away) { let _ = fs::rename(between(i, from), from); }
    Err(format!("Nothing was renamed: {e}"))
}

struct Rename {
    paths: Vec<PathBuf>,
    dirs: Vec<bool>,
    way: Way,
    fields: [Editor; 2],
    at: usize,
    digits: usize,
    case: Case,
    names: Vec<String>,
    wrong: Option<String>,
    scroll: f32,
    open: bool,
    f: Arc<Fonts>,
    p: AppPalette,
    hover: (f32, f32),
}

const WAYS: [(Way, &str); 4] = [(Way::Numbers, "A name and numbers"), (Way::Replace, "Find and replace"), (Way::Add, "Add to the name"), (Way::Case, "Upper and lower case")];
const CASES: [(Case, &str); 3] = [(Case::Lower, "all small letters"), (Case::Upper, "ALL CAPITALS"), (Case::Words, "Every Word With A Capital")];
const ROW: f32 = 34.0;

impl Rename {
    fn new(mut paths: Vec<PathBuf>) -> Self {
        paths.sort_by(|a, b| model::natural_cmp(&a.file_name().unwrap_or_default().to_string_lossy(), &b.file_name().unwrap_or_default().to_string_lossy()));
        let mut r = Self {
            dirs: paths.iter().map(|p| p.is_dir()).collect(),
            way: Way::Numbers, fields: [Editor::at_end(String::new()), Editor::at_end("1".into())], at: 0, digits: 2.max(paths.len().to_string().len()), case: Case::Words,
            names: Vec::new(), wrong: None, scroll: 0.0, open: false, f: brackhorn_app::fonts(), p: AppPalette::load(), hover: (-1.0, -1.0), paths,
        };
        // (the folder's own name is a good start)
        let folder = r.paths[0].parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        r.fields[0] = Editor::new(folder);
        r.look();
        r
    }

    fn look(&mut self) {
        let how = How { way: self.way, one: self.fields[0].text.clone(), two: self.fields[1].text.clone(), digits: self.digits, case: self.case };
        self.names = self.paths.iter().zip(&self.dirs).enumerate().map(|(i, (p, d))| new_name(&p.file_name().unwrap_or_default().to_string_lossy(), *d, i, &how)).collect();
        self.wrong = wrong(&self.paths, &self.names);
    }

    fn choose(&mut self, way: Way) {
        if way == self.way { return }
        self.way = way;
        self.at = 0;
        self.fields = [Editor::at_end(String::new()), Editor::at_end(if way == Way::Numbers { "1".into() } else { String::new() })];
        self.look();
    }

    fn ways(&self) -> Vec<(Rect, Way, &'static str)> {
        let mut x = 26.0;
        WAYS.iter().map(|(way, text)| { let w = Canvas::text_width(&self.f, text, 13.0, Weight::Medium) + 32.0; let r = (x, 18.0, w, 36.0); x += w; (r, *way, *text) }).collect()
    }

    fn cases(&self) -> Vec<(Rect, Case, &'static str)> {
        let mut x = 26.0;
        CASES.iter().map(|(case, text)| { let w = button_width(&self.f, text); let r = (x, 86.0, w, 36.0); x += w + 10.0; (r, *case, *text) }).collect()
    }

    /// The fields of this way: what they're called and where they are.
    fn inputs(&self, w: f32) -> Vec<(Rect, &'static str)> {
        let all = w - 52.0;
        match self.way {
            Way::Numbers => { let s = 150.0; vec![((26.0, 88.0, all - 2.0 * s - 24.0, 38.0), "Name"), ((26.0 + all - 2.0 * s - 12.0, 88.0, s, 38.0), "Numbers start at")] }
            Way::Replace => vec![((26.0, 88.0, (all - 12.0) / 2.0, 38.0), "Find"), ((26.0 + (all + 12.0) / 2.0, 88.0, (all - 12.0) / 2.0, 38.0), "Put in its place")],
            Way::Add => vec![((26.0, 88.0, (all - 12.0) / 2.0, 38.0), "Before the name"), ((26.0 + (all + 12.0) / 2.0, 88.0, (all - 12.0) / 2.0, 38.0), "After the name")],
            Way::Case => Vec::new(),
        }
    }

    fn digits_at(&self, w: f32) -> Option<Rect> { (self.way == Way::Numbers).then_some((w - 26.0 - 150.0, 88.0, 150.0, 38.0)) }

    fn digit_words() -> [String; 4] { ["1, 2, 3", "01, 02, 03", "001, 002, 003", "0001, 0002, 0003"].map(String::from) }

    fn table(&self, h: f32) -> (f32, f32) { (144.0, (h - 144.0 - 98.0).max(60.0)) }

    fn buttons(&self, w: f32, h: f32) -> (Rect, Rect) {
        let (a, b) = (button_width(&self.f, "Rename"), button_width(&self.f, "Cancel"));
        ((w - 26.0 - a, h - 52.0, a, 36.0), (w - 26.0 - a - 10.0 - b, h - 52.0, b, 36.0))
    }

    fn changes(&self) -> bool { self.paths.iter().zip(&self.names).any(|(p, n)| p.file_name().unwrap_or_default().to_string_lossy() != *n) }

    fn go(&mut self, ctx: &mut Ctx<Self>) {
        if self.wrong.is_some() || !self.changes() { return }
        match rename_all(&self.paths, &self.names) {
            Ok(moved) => { say_moved(&moved); ctx.close(); }
            Err(e) => self.wrong = Some(e),
        }
    }

    fn clamp(&mut self, h: f32) { self.scroll = self.scroll.clamp(0.0, (self.paths.len() as f32 * ROW - (self.table(h).1 - 38.0)).max(0.0)); }
}

impl App for Rename {
    fn app_id(&self) -> &'static str { "brackhorn-files" }
    fn title(&self) -> String { format!("Rename {} items", self.paths.len()) }
    fn initial_size(&self) -> (u32, u32) { (820, (144.0 + 98.0 + 42.0 + self.paths.len().min(10) as f32 * ROW) as u32) }
    fn min_size(&self) -> (u32, u32) { (680, 380) }
    fn palette_changed(&mut self, p: AppPalette) { self.p = p; }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (w, h) = (ctx.width, ctx.height);
        self.clamp(h);
        let look = Look { f: &self.f, p: &self.p, hover: self.hover };
        let (f, p) = (&*self.f, &self.p);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        // The list first, so what's scrolled out of it goes under the rest.
        let (top, th) = self.table(h);
        look.card(c, (26.0, top, w - 52.0, th));
        let half = (w - 52.0) / 2.0;
        for (i, (path, new)) in self.paths.iter().zip(&self.names).enumerate() {
            let y = top + 38.0 + i as f32 * ROW - self.scroll;
            if y + ROW < top || y > top + th { continue }
            let was = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            c.rounded_rect(44.0, y, w - 88.0, 1.0, 0.0, p.outline_variant.with_alpha(0.5));
            c.text(f, &Canvas::ellipsize(f, &was, 12.5, Weight::Regular, half - 50.0), 44.0, y + ROW / 2.0, 12.5, Weight::Regular, Align::Start, p.on_surface_variant);
            c.symbol(Symbol::ArrowRight, 26.0 + half - 6.0, y + ROW / 2.0, 13.0, p.primary);
            c.text(f, &Canvas::ellipsize(f, new, 12.5, Weight::Regular, half - 40.0), 26.0 + half + 14.0, y + ROW / 2.0, 12.5, Weight::Regular, Align::Start, if was == *new { p.on_surface_variant } else { p.on_surface });
        }
        c.rounded_rect(0.0, 0.0, w, top, 0.0, p.surface);
        c.rounded_rect(0.0, top + th, w, h - top - th, 0.0, p.surface);
        c.corners_rect(26.0, top, w - 52.0, 38.0, [12.0, 12.0, 0.0, 0.0], p.surface_container);
        c.text(f, "Now", 44.0, top + 20.0, 12.0, Weight::Medium, Align::Start, p.on_surface_variant);
        c.text(f, "After", 26.0 + half + 14.0, top + 20.0, 12.0, Weight::Medium, Align::Start, p.on_surface_variant);

        let ways = self.ways();
        let last = ways.last().map_or(0.0, |(r, ..)| r.0 + r.2);
        c.rounded_rect(26.0, 18.0, last - 26.0, 36.0, 10.0, p.surface_container_highest);
        for (i, (r, way, text)) in ways.iter().enumerate() {
            let on = *way == self.way;
            let (fill, fg) = if on { p.accent_fill() } else { (p.surface_container_highest, p.on_surface) };
            if on || has(*r, self.hover.0, self.hover.1) {
                c.segment_rect(r.0, r.1, r.2, r.3, i == 0, i == ways.len() - 1, if on { fill } else { p.on_surface.with_alpha(0.08) });
            }
            c.text(f, text, r.0 + r.2 / 2.0, r.1 + 18.0, 13.0, if on { Weight::Medium } else { Weight::Regular }, Align::Center, fg);
        }
        for (i, (r, name)) in self.inputs(w).iter().enumerate() {
            c.text(f, name, r.0 + 2.0, r.1 - 13.0, 12.0, Weight::Regular, Align::Start, p.on_surface_variant);
            look.field(c, *r, &self.fields[i], self.at == i);
        }
        for (r, case, text) in self.cases().into_iter().filter(|_| self.way == Way::Case) { look.button(c, r, text, case == self.case, true); }
        if let Some(r) = self.digits_at(w) {
            c.text(f, "Digits", r.0 + 2.0, r.1 - 13.0, 12.0, Weight::Regular, Align::Start, p.on_surface_variant);
            c.rounded_rect(r.0, r.1, r.2, r.3, 9.0, p.surface_container_highest);
            c.text(f, &Self::digit_words()[self.digits.clamp(1, 4) - 1], r.0 + 14.0, r.1 + 19.0, 13.0, Weight::Regular, Align::Start, p.on_surface);
            c.symbol(Symbol::ChevronDown, r.0 + r.2 - 18.0, r.1 + 19.0, 12.0, p.on_surface_variant);
        }
        let says = match &self.wrong {
            Some(w) => w.as_str(),
            None if !self.changes() => "Nothing changes yet.",
            None => "None of these names is taken. Ctrl Z in Files puts the old ones back.",
        };
        c.text(f, says, 28.0, h - 76.0, 12.5, Weight::Regular, Align::Start, if self.wrong.is_some() { p.error } else { p.on_surface_variant });
        let (go, cancel) = self.buttons(w, h);
        look.button(c, cancel, "Cancel", false, true);
        look.button(c, go, "Rename", true, self.wrong.is_none() && self.changes());
        if let Some(r) = self.digits_at(w).filter(|_| self.open) { look.list(c, (r.0, r.1 + 42.0, r.2, 4.0 * 34.0 + 12.0), &Self::digit_words()); }
    }

    fn key(&mut self, event: &KeyEvent, ctx: &mut Ctx<Self>) {
        let m = ctx.modifiers;
        match event.keysym {
            Keysym::Escape if self.open => self.open = false,
            Keysym::Escape => ctx.close(),
            Keysym::Return | Keysym::KP_Enter => self.go(ctx),
            Keysym::Tab | Keysym::ISO_Left_Tab => self.at = 1 - self.at,
            _ if self.way == Way::Case => {}
            Keysym::v | Keysym::V if m.ctrl => ctx.request_paste(),
            Keysym::c | Keysym::C if m.ctrl => ctx.copy_text(self.fields[self.at].selected_text()),
            _ => { text_key(&mut self.fields[self.at], event, m.ctrl, m.shift); self.look(); }
        }
        ctx.redraw();
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) {
        self.fields[self.at].insert(&text);
        self.look();
        ctx.redraw();
    }

    fn pointer(&mut self, event: Pointer, ctx: &mut Ctx<Self>) {
        let (w, h) = (ctx.width, ctx.height);
        match event {
            Pointer::Motion { x, y } => self.hover = (x, y),
            Pointer::Leave => self.hover = (-1.0, -1.0),
            Pointer::Scroll { dy, discrete, .. } => {
                self.scroll += if discrete != 0 { discrete as f32 * 48.0 } else { dy };
                self.clamp(h);
            }
            Pointer::Press { x, y, button: BTN_LEFT } => {
                if let Some(r) = self.digits_at(w) {
                    if std::mem::take(&mut self.open) {
                        if let Some(i) = list_at((r.0, r.1 + 42.0, r.2, 0.0), 4, x, y) { self.digits = i + 1; self.look(); }
                        return ctx.redraw();
                    }
                    if has(r, x, y) { self.open = true; }
                }
                if let Some((_, way, _)) = self.ways().into_iter().find(|(r, ..)| has(*r, x, y)) { self.choose(way); }
                else if let Some((_, case, _)) = self.cases().into_iter().find(|(r, ..)| self.way == Way::Case && has(*r, x, y)) { self.case = case; self.look(); }
                else if let Some(i) = self.inputs(w).iter().position(|(r, _)| has(*r, x, y)) { self.at = i; self.fields[i] = Editor::new(self.fields[i].text.clone()); }
                let (go, cancel) = self.buttons(w, h);
                if has(go, x, y) { self.go(ctx); } else if has(cancel, x, y) { ctx.close(); }
            }
            _ => return,
        }
        ctx.redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn how(way: Way, one: &str, two: &str) -> How { How { way, one: one.into(), two: two.into(), digits: 2, case: Case::Words } }

    #[test]
    fn names_are_made_each_way_and_keep_what_kind_they_are() {
        for (name, way, new) in [
            ("a.jpg", how(Way::Numbers, "Fall trip", "9"), "Fall trip 09.jpg"),
            ("lake one.lake.jpg", how(Way::Replace, "lake", "river"), "river one.river.jpg"),
            ("a.jpg", how(Way::Replace, "jpg", "png"), "a.jpg"),
            ("a.jpg", how(Way::Add, "old ", " copy"), "old a copy.jpg"),
            ("don't STOP me_now.MP4", how(Way::Case, "", ""), "Don't Stop Me_Now.MP4"),
            (".hidden", how(Way::Add, "", "x"), ".hiddenx"),
        ] { assert_eq!(new_name(name, false, 0, &way), new); }
        assert_eq!(new_name("v1.2", true, 0, &how(Way::Add, "", "x")), "v1.2x");
    }

    #[test]
    fn two_can_change_places_and_nothing_is_written_over() {
        let d = std::env::temp_dir().join(format!("brackhorn-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        for n in ["a", "b", "c"] { fs::write(d.join(n), n).unwrap(); }
        let ab = [d.join("a"), d.join("b")];
        let moved = rename_all(&ab, &["b".into(), "a".into()]).unwrap();
        assert_eq!(moved.len(), 2);
        assert_eq!((fs::read_to_string(d.join("a")).unwrap(), fs::read_to_string(d.join("b")).unwrap()), ("b".into(), "a".into()));
        assert!(rename_all(&ab, &["c".into(), "x".into()]).unwrap_err().contains("already"));
        assert!(rename_all(&ab, &["y".into(), "y".into()]).unwrap_err().contains("Two of them"));
        assert_eq!(fs::read_dir(&d).unwrap().count(), 3);
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn what_was_renamed_is_read_back_whatever_is_in_a_name() {
        let said = b"/a\nb\0/c d\0/half".to_vec();
        assert_eq!(read_moved(&said), [(PathBuf::from("/a\nb"), PathBuf::from("/c d"))]);
    }

    #[test]
    fn who_can_use_it_keeps_what_runs_running() {
        assert_eq!(Can::Me.put(0o100755), 0o700);
        assert_eq!(Can::Read.put(0o600), 0o644);
        assert_eq!(Can::All.put(0o755), 0o777);
        assert!(Can::of(0o644) == Can::Read && Can::of(0o600) == Can::Me && Can::of(0o666) == Can::All);
    }

    #[test]
    fn a_photo_tells_what_took_it() {
        // a tiny EXIF: the model, and an f-number and a time in the part it points to
        let mut t = b"II*\0\x08\0\0\0".to_vec();
        let entry = |t: &mut Vec<u8>, tag: u16, kind: u16, n: u32, v: u32| { t.extend(tag.to_le_bytes()); t.extend(kind.to_le_bytes()); t.extend(n.to_le_bytes()); t.extend(v.to_le_bytes()); };
        t.extend(2u16.to_le_bytes());
        entry(&mut t, 0x0110, 2, 8, 38);
        entry(&mut t, 0x8769, 4, 1, 46);
        t.extend(0u32.to_le_bytes());
        t.extend(b"Phone 9\0");
        t.extend(2u16.to_le_bytes());
        entry(&mut t, 0x829a, 5, 1, 76);
        entry(&mut t, 0x829d, 5, 1, 84);
        t.extend(0u32.to_le_bytes());
        for n in [1u32, 120, 18, 10] { t.extend(n.to_le_bytes()); }
        let mut jpeg = b"\xff\xd8\xff\xe1\0\0Exif\0\0".to_vec();
        jpeg.extend(t);
        assert_eq!(camera(&jpeg).unwrap(), "Phone 9, f/1.8, 1/120 s");
        assert_eq!(camera(b"\xff\xd8nothing"), None);
        assert_eq!((commas(4412306), megapixels(4032, 3024), length(3725)), ("4,412,306".into(), "12.2 megapixels".into(), "1:02:05".into()));
    }
}
