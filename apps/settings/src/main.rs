//! Brackhorn Settings: everything about this PC in one window. The sections are down the side, with a search over them;
//! each page is cards of rows (page.rs) and shows how things are right now, never a saved guess.

mod bar;
mod desk;
mod display;
mod icon;
mod input;
mod nav;
mod page;
mod panel;
mod personal;
mod programs;
mod tool;
mod updates;

use std::{sync::Arc, time::{Duration, Instant}};

use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, Canvas, Color, Ctx, Editor, Fonts, KeyEvent, Keysym, Pointer, Weight};
use serde_json::{Value, json};

use display::{Ask, Display};
use nav::SECTIONS;
use page::{BUTTON_H, Block, Did, Kind, Layout, Look, Rect, draw_control, row};

#[derive(Debug, Clone, Copy, PartialEq)]
enum Focus { Search, Side(usize), Page(usize) }

#[derive(Debug, Clone, PartialEq)]
enum Hot { Search, Side(usize), Control(usize), Item(usize), Screen(usize), Keep, Back, Yes, No, Field }

/// A list that's open: of which control, where, and how far it's scrolled.
struct Open { id: String, rect: Rect, names: Vec<String>, at: Option<usize>, hot: usize, top: usize }

/// A question a page has: a name or a password to type, or just yes or no.
struct Dialog { id: String, title: String, text: String, ok: String, field: Option<Editor>, secret: bool, hint: String, only: bool }

struct Settings {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    /// What the desktop says; None until it has answered.
    desk: Option<Value>,
    lost: bool,
    display: Display,
    updates: updates::Updates,
    input: input::Input,
    papers: Vec<String>,
    panel: panel::Panel,
    programs: programs::Programs,
    dialog: Option<Dialog>,
    section: usize,
    search: Editor,
    focus: Focus,
    /// Keys or a controller were used last: what has the focus is shown.
    keys: bool,
    hot: Option<Hot>,
    down: f32,
    side_down: f32,
    list: Option<Open>,
    /// A slider being dragged, and when the desktop was last told.
    slide: Option<(String, f32, Instant)>,
    /// A screen being dragged on the board: which, and where it was taken hold of.
    drag: Option<(String, f32, f32)>,
    wrong: Option<(String, Instant)>,
    /// When the new resolution goes back by itself.
    trial: Option<(u64, Instant)>,
    tools: Tools,
}

/// Which programs a page can open are on this PC.
#[derive(Clone, Copy, Default)]
struct Tools { cooler: bool, before: bool }

fn on_path(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).chain(["/usr/libexec/hearth/apps".into()]).any(|d| d.join(name).is_file()))
}
impl Tools {
    fn look() -> Tools { Tools { cooler: on_path(COOLER), before: on_path(BEFORE) } }
}

/// The Settings from before this one: the pages that aren't in here yet are still there.
const COOLER: &str = "hearth-cooler-screen-app";
const BEFORE: &str = "hearth-settings-app";
fn page_before(section: &str) -> &str {
    match section {
        "sound" => "system", "printers" => "bluetooth", "input" => "bluetooth", "access" => "accessibility", "remote" => "remote", "lights" => "g15", "help" => "help",
        other => other,
    }
}

fn start(program: &str, args: &[&str]) -> Result<(), String> {
    let there = std::path::Path::new("/usr/libexec/hearth/apps").join(program);
    let program = if there.is_file() { there } else { program.into() };
    match std::process::Command::new(&program).args(args).stdin(std::process::Stdio::null()).spawn() {
        Ok(mut child) => { std::thread::spawn(move || child.wait()); Ok(()) }
        Err(e) => Err(format!("{} didn't open: {e}", program.display())),
    }
}

/// Another of the desktop's own programs, which stand beside this one.
fn beside(name: &str) -> String { brackhorn_programs::tool(name).map_or(name.into(), |p| p.to_string_lossy().into_owned()) }

const SIDE: f32 = 256.0;
const SIDE_SMALL: f32 = 60.0;
const SIDE_ROW: f32 = 36.0;
const SIDE_TOP: f32 = 64.0;
const ITEM: f32 = 34.0;

/// Seconds since 1970.
fn clock() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }

impl Settings {
    fn new(section: usize) -> Settings {
        Settings {
            palette: AppPalette::load(), fonts: brackhorn_app::fonts(), desk: None, lost: false, display: Display::default(), updates: updates::Updates::default(), input: input::Input::default(), papers: Vec::new(), panel: panel::Panel::default(), programs: programs::Programs::default(), dialog: None, section, search: Editor::new(String::new()),
            focus: Focus::Side(section), keys: false, hot: None, down: 0.0, side_down: 0.0, list: None, slide: None, drag: None, wrong: None, trial: None, tools: Tools::look(),
        }
    }

    fn small(w: f32) -> bool { w < 760.0 }
    fn side(w: f32) -> f32 { if Self::small(w) { SIDE_SMALL } else { SIDE } }

    /// The sections shown, each with where it stands (before scrolling), and how long the list is.
    fn side_rows(&self) -> (Vec<(usize, f32)>, f32) {
        let shown = nav::find(&self.search.text);
        let searching = !self.search.text.trim().is_empty();
        let (mut y, mut ours, mut out) = (SIDE_TOP, false, Vec::new());
        for i in shown {
            if SECTIONS[i].ours && !ours && !searching { y += 30.0; ours = true; }
            out.push((i, y));
            y += SIDE_ROW;
        }
        (out, y + 12.0)
    }

    fn blocks(&self) -> Vec<Block> {
        let s = &SECTIONS[self.section];
        match s.id {
            "personalization" | "bar" | "input" | "display" | "notices" if self.desk.is_none() => if self.lost {
                vec![Block::Card(vec![row("The desktop doesn't answer", "Settings asks it again every few seconds. Signing out and in helps if this stays.").icon("pc")])]
            } else { vec![] },
            "bar" => self.desk.as_ref().map(bar::blocks).unwrap_or_default(),
            "personalization" => self.desk.as_ref().map(|d| personal::blocks(d, &self.papers)).unwrap_or_default(),
            "input" => self.desk.as_ref().map(|d| self.input.blocks(d)).unwrap_or_default(),
            "apps" => if let Some(page) = self.programs.page() { page } else if self.panel.behind().is_empty() { self.programs.among(self.panel.blocks()) } else { self.panel.blocks() },
            id if panel::PAGES.contains(&id) => self.panel.blocks(),
            "display" => match &self.desk {
                Some(desk) => self.display.blocks(desk, self.tools.cooler),
                None => vec![],
            },
            "notices" => self.desk.as_ref().map(|d| vec![Block::Card(vec![row("Quiet", "Nothing pops up. What programs say still lands on the bell on the bar.").icon("moon").switch("quiet", d["quiet"] == true)])]).unwrap_or_default(),
            "updates" => self.updates.blocks(clock()),
            _ => vec![Block::Card(vec![row(s.name, "This page is still in the Settings from before.").icon(s.icon).button("open-before", "Open it there").off_unless(self.tools.before, "This page isn't here yet.")])],
        }
    }

    fn page_rect(w: f32) -> (f32, f32) {
        let side = Self::side(w);
        let pad = if Self::small(w) { 18.0 } else { 34.0 };
        let width = (w - side - pad * 2.0).min(1000.0).max(120.0);
        (side + ((w - side - width) / 2.0).max(pad).min(if w - side - width > 400.0 { f32::MAX } else { pad }), width)
    }

    fn layout(&self, w: f32) -> Layout {
        let (x, width) = Self::page_rect(w);
        page::lay_out(&self.fonts, &self.blocks(), x, width)
    }

    /// Where the page's first card starts, before scrolling.
    fn head(&self) -> f32 { 76.0 + if self.wrong.is_some() { 58.0 } else { 0.0 } }

    fn list_rect(&self, h: f32) -> Option<(Rect, usize)> {
        let o = self.list.as_ref()?;
        let fits = (((h - 24.0) / ITEM) as usize).clamp(1, 9).min(o.names.len());
        let tall = fits as f32 * ITEM + 12.0;
        let below = o.rect.y + o.rect.h + 6.0;
        let y = if below + tall <= h - 6.0 { below } else { (o.rect.y - 6.0 - tall).max(6.0) };
        Some((Rect { x: o.rect.x, y, w: o.rect.w, h: tall }, fits))
    }

    fn keep_rects(w: f32, h: f32) -> (Rect, Rect, Rect) {
        let bw = (w - 32.0).min(440.0);
        let b = Rect { x: (w - bw) / 2.0, y: (h - 180.0) / 2.0, w: bw, h: 180.0 };
        let half = (bw - 58.0) / 2.0;
        (b, Rect { x: b.x + 24.0, y: b.y + 120.0, w: half, h: BUTTON_H }, Rect { x: b.x + 34.0 + half, y: b.y + 120.0, w: half, h: BUTTON_H })
    }

    fn at(&self, x: f32, y: f32, w: f32, h: f32) -> Option<Hot> {
        if let Some(d) = &self.dialog {
            let (_, field, no, yes) = self.dialog_rects(d, w, h);
            return if yes.has(x, y) { Some(Hot::Yes) } else if !d.only && no.has(x, y) { Some(Hot::No) } else if d.field.is_some() && field.has(x, y) { Some(Hot::Field) } else { None };
        }
        if self.trial.is_some() {
            let (_, back, keep) = Self::keep_rects(w, h);
            return if keep.has(x, y) { Some(Hot::Keep) } else if back.has(x, y) { Some(Hot::Back) } else { None };
        }
        if let Some((r, _)) = self.list_rect(h) {
            let o = self.list.as_ref()?;
            let i = o.top + ((y - r.y - 6.0) / ITEM).max(0.0) as usize;
            return (r.has(x, y) && i < o.names.len()).then_some(Hot::Item(i));
        }
        let side = Self::side(w);
        if x < side {
            if y < SIDE_TOP - 6.0 { return Some(Hot::Search); }
            return self.side_rows().0.into_iter().find(|(_, sy)| (y + self.side_down - sy).clamp(0.0, SIDE_ROW - 0.01) == y + self.side_down - sy).map(|(i, _)| Hot::Side(i));
        }
        let l = self.layout(w);
        let py = y + self.down - self.head();
        if let Some(i) = l.controls.iter().position(|p| p.rect.has(x, py)) { return Some(Hot::Control(i)); }
        l.screens.iter().rposition(|(_, r)| r.has(x, py)).map(Hot::Screen)
    }

    fn go(&mut self, section: usize, ctx: &mut Ctx<Self>) {
        if section != self.section { self.section = section; self.down = 0.0; self.display.moving = None; self.input.shortcuts = false; self.programs.open = None; self.wrong = None; self.arrived(ctx); }
        self.list = None;
        self.tools = Tools::look();
    }

    /// A page that asks for what it shows does so when it's opened.
    fn arrived(&mut self, ctx: &mut Ctx<Self>) {
        if SECTIONS[self.section].id == "updates" && !self.updates.at_it() { self.look_for_updates(ctx); }
        let id = SECTIONS[self.section].id;
        if panel::PAGES.contains(&id) { self.open_panel(id, ctx); } else { self.panel.close(); }
        if id == "apps" { self.look_at_programs(ctx); }
        if id == "personalization" { self.papers = personal::papers(); self.make_thumbs(ctx); }
        if id == "input" && self.input.layouts.is_empty() {
            self.input.layouts = std::fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").map(|t| input::layouts(&t)).unwrap_or_default();
        }
    }

    /// Windows programs as they are now, and again every few seconds while the page is open; how much room each takes is added up beside the window.
    fn look_at_programs(&mut self, ctx: &mut Ctx<Self>) {
        self.programs.look();
        self.hold(ctx.width, ctx.height);
        self.programs.round += 1;
        let (to, all, round) = (ctx.sender(), self.programs.all(), self.programs.round);
        std::thread::spawn(move || {
            for r in all {
                let size = brackhorn_programs::space::size(&r);
                let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| { s.programs.sized(r.id, size); ctx.redraw(); }));
            }
            std::thread::sleep(Duration::from_secs(4));
            let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| if SECTIONS[s.section].id == "apps" && s.programs.round == round { s.look_at_programs(ctx); ctx.redraw(); }));
        });
    }

    fn programs_did(&mut self, id: &str, did: &Did, ctx: &mut Ctx<Self>) -> Result<(), String> {
        use programs::Ask;
        let was = self.programs.open.clone();
        let asked = self.programs.did(id, did);
        if self.programs.open != was { self.down = 0.0; self.focus = Focus::Page(0); }
        match asked {
            Ask::Nothing | Ask::Back => {}
            Ask::Open(id) => return start(&beside("brackhorn-programs"), &["--run", &id]),
            Ask::Show(folder) => return start(&beside("brackhorn-files"), &[&folder]),
            Ask::Say(why) => return Err(why),
            Ask::Sure(id, title, text, ok) => { self.dialog = Some(Dialog { id: id.into(), title, text, ok, field: None, secret: false, hint: String::new(), only: false }); self.list = None; }
            Ask::Problems(r) => {
                let to = ctx.sender();
                std::thread::spawn(move || {
                    let found = brackhorn_programs::run::problems(&r);
                    let (title, text) = if found.is_empty() { ("Nothing wrong was found".to_string(), format!("{} is all there, and it asks for nothing that’s missing.", r.name)) } else { ("This was found".to_string(), found.join("\n")) };
                    let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| { s.dialog = Some(Dialog { id: "win-found".into(), title, text, ok: "Close".into(), field: None, secret: false, hint: String::new(), only: true }); ctx.redraw(); }));
                });
            }
        }
        Ok(())
    }

    fn open_panel(&mut self, id: &str, ctx: &mut Ctx<Self>) {
        let to = ctx.sender();
        self.panel.open(id, move |number, said| to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| if s.panel.number == number && !s.panel.page.is_empty() { s.panel_said(said, ctx); })).is_ok());
    }

    fn panel_said(&mut self, said: Option<Value>, ctx: &mut Ctx<Self>) {
        use panel::Said;
        let w = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_string();
        let was = self.panel.behind().to_string();
        let heard = self.panel.heard(said);
        // (another page starts at its top)
        if self.panel.behind() != was { self.down = 0.0; self.focus = Focus::Page(0); }
        let opened = match heard {
            Said::Meter => Ok(()),
            Said::Page => { self.hold(ctx.width, ctx.height); Ok(()) }
            Said::Say(why) => { self.say(why, ctx); Ok(()) }
            Said::Dialog(v) => {
                let field = v["field"].is_object().then(|| Editor::at_end(w(&v["field"], "value")));
                self.dialog = Some(Dialog { id: w(&v, "id"), title: w(&v, "title"), text: w(&v, "text"), ok: w(&v, "ok"), secret: v["field"]["secret"] == true, hint: w(&v["field"], "hint"), only: v["only"] == true, field });
                self.list = None;
                Ok(())
            }
            Said::Pick(v) => {
                let kinds: Vec<String> = v["kinds"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(String::from)).collect();
                let (id, title, ok) = (w(&v, "id"), w(&v, "title"), w(&v, "ok"));
                self.pick_file(title, ok, kinds, ctx, move |s, path, _| s.panel.tell(json!({ "id": id, "path": path })));
                Ok(())
            }
            Said::Run(run) => match run.split_first() { Some((p, a)) => start(p, &a.iter().map(String::as_str).collect::<Vec<_>>()), None => Ok(()) },
            Said::Copy(text, words) => { ctx.copy_text(text); self.say(words, ctx); Ok(()) }
            Said::Before(page) => start(BEFORE, &["--page", &page]),
            Said::Nothing => Ok(()),
        };
        if let Err(why) = opened { self.say(why, ctx); }
        ctx.redraw();
    }

    fn pick_file(&mut self, title: String, ok: String, kinds: Vec<String>, ctx: &mut Ctx<Self>, then: impl FnOnce(&mut Settings, String, &mut Ctx<Settings>) + Send + 'static) {
        let to = ctx.sender();
        std::thread::spawn(move || {
            let picked = personal::pick(&title, &ok, &kinds.iter().map(String::as_str).collect::<Vec<_>>());
            let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| match picked {
                Ok(Some(path)) => then(s, path, ctx),
                Ok(None) => {}
                Err(why) => s.say(why, ctx),
            }));
        });
    }

    /// The wallpapers' small pictures, made beside the window so it opens at once.
    fn make_thumbs(&mut self, ctx: &mut Ctx<Self>) {
        let mut want = self.papers.clone();
        if let Some(d) = &self.desk { want.extend(personal::shown(d, &self.papers).0); }
        want.retain(|p| !page::has_thumb(p));
        want.dedup();
        if want.is_empty() { return; }
        let to = ctx.sender();
        std::thread::spawn(move || for p in want {
            let made = page::thumb(&p);
            let _ = to.send(Box::new(move |_: &mut Settings, ctx: &mut Ctx<Settings>| { page::keep_thumb(p, made); ctx.redraw(); }));
        });
    }

    fn answer(&mut self, yes: bool, ctx: &mut Ctx<Self>) {
        let Some(d) = self.dialog.take() else { return };
        if d.id.starts_with("win-") {
            if yes && let Err(why) = self.programs.sure(&d.id) { self.say(why, ctx); }
            self.hold(ctx.width, ctx.height);
            return ctx.redraw();
        }
        if yes { self.panel.tell(match d.field { Some(f) => json!({ "id": d.id, "text": f.text }), None => json!({ "id": d.id, "yes": true }) }); } else { self.panel.tell(json!({ "id": d.id, "no": true })); }
        ctx.redraw();
    }

    fn dialog_rects(&self, d: &Dialog, w: f32, h: f32) -> (Rect, Rect, Rect, Rect) {
        let bw = (w - 32.0).min(460.0);
        let lines = self.dialog_lines(d, bw).len() as f32;
        let above = 64.0 + lines * 20.0;
        let bh = above + if d.field.is_some() { 56.0 } else { 0.0 } + 20.0 + BUTTON_H + 22.0;
        let b = Rect { x: (w - bw) / 2.0, y: ((h - bh) / 2.0).max(8.0), w: bw, h: bh };
        let half = (bw - 58.0) / 2.0;
        let y = b.y + bh - 22.0 - BUTTON_H;
        (b, Rect { x: b.x + 24.0, y: b.y + above + 8.0, w: bw - 48.0, h: 40.0 }, Rect { x: b.x + 24.0, y, w: half, h: BUTTON_H }, Rect { x: b.x + 34.0 + half, y, w: half, h: BUTTON_H })
    }

    fn dialog_lines(&self, d: &Dialog, w: f32) -> Vec<String> { d.text.lines().flat_map(|l| page::wrap(&self.fonts, l, 14.0, w - 48.0)).collect() }

    fn draw_dialog(&self, c: &mut Canvas, look: &Look, w: f32, h: f32) {
        let Some(d) = &self.dialog else { return };
        let f = &self.fonts;
        let (b, field, no, yes) = self.dialog_rects(d, w, h);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.55));
        c.rounded_rect(b.x, b.y, b.w, b.h, 14.0, look.card);
        c.rounded_rect_outline(b.x, b.y, b.w, b.h, 14.0, 1.0, look.line);
        c.text(f, &Canvas::ellipsize(f, &d.title, 19.0, Weight::Medium, b.w - 48.0), b.x + 24.0, b.y + 36.0, 19.0, Weight::Medium, Align::Start, look.text);
        for (i, l) in self.dialog_lines(d, b.w).iter().enumerate() { c.text(f, l, b.x + 24.0, b.y + 68.0 + i as f32 * 20.0, 14.0, Weight::Regular, Align::Start, look.soft); }
        if let Some(e) = &d.field {
            if d.secret { Editor::at_end("•".repeat(e.text.chars().count())).draw_at(c, f, &self.palette, field.x, field.y, field.w); } else { e.draw_at(c, f, &self.palette, field.x, field.y, field.w); }
            if e.text.is_empty() { c.text(f, &d.hint, field.x + 18.0, field.y + 19.0, 14.0, Weight::Regular, Align::Start, look.soft); }
        }
        for (r, t, main, hot) in [(no, "Cancel", false, Hot::No), (yes, d.ok.as_str(), true, Hot::Yes)] {
            if d.only && hot == Hot::No { continue; }
            let (bg, fg) = if main { (look.accent, look.on_accent) } else { (look.button, look.text) };
            c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, if self.hot == Some(hot) { bg.layer(fg, 0.1) } else { bg });
            c.text(f, t, r.x + r.w / 2.0, r.y + r.h / 2.0, 14.0, Weight::Medium, Align::Center, fg);
        }
    }

    fn look_for_updates(&mut self, ctx: &mut Ctx<Self>) {
        self.updates.looking();
        let to = ctx.sender();
        updates::look(true, move |news| { let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| s.updates_said(news, None, ctx))); });
    }

    fn updates_said(&mut self, news: updates::News, why: Option<String>, ctx: &mut Ctx<Self>) {
        let (words, again) = self.updates.heard(news);
        if again { self.look_for_updates(ctx); }
        if let Some(w) = why.or(words) { self.say(w, ctx); }
        self.hold(ctx.width, ctx.height);
        ctx.redraw();
    }

    fn updates_did(&mut self, id: &str, did: &Did, ctx: &mut Ctx<Self>) -> Result<(), String> {
        use updates::Ask;
        let to = ctx.sender();
        match self.updates.did(id, did) {
            Ask::Look => self.look_for_updates(ctx),
            Ask::Run(what) => {
                let with_os = self.updates.with_os();
                self.updates.running(&what);
                updates::run(what, with_os, move |news| { let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| s.updates_said(news, None, ctx))); });
            }
            Ask::Set(what, on) => updates::set(what, on, move |news, why| { let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| s.updates_said(news, why, ctx))); }),
            Ask::Open(program, args) => return start(program, &args.iter().map(String::as_str).collect::<Vec<_>>()),
            Ask::Keep(on) => updates::keep(on, move |news| { let _ = to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| s.updates_said(news, None, ctx))); }),
            Ask::Restart => return start("systemctl", &["reboot"]),
            Ask::Nothing => {}
        }
        Ok(())
    }

    fn say(&mut self, why: String, ctx: &mut Ctx<Self>) {
        self.wrong = Some((why, Instant::now()));
        ctx.after(Duration::from_secs(9), |s: &mut Settings, ctx| if s.wrong.as_ref().is_some_and(|w| w.1.elapsed() >= Duration::from_millis(8900)) { s.wrong = None; ctx.redraw(); });
        ctx.redraw();
    }

    fn ask(&mut self, what: &str, screen: &str, value: Value, ctx: &mut Ctx<Self>) {
        let back = ctx.sender();
        desk::set(what, screen, value, move |why| { let _ = back.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| s.say(why, ctx))); });
    }

    fn did(&mut self, id: &str, did: Did, ctx: &mut Ctx<Self>) {
        self.wrong = None;
        let opened = match id {
            "cooler" => start(COOLER, &[]),
            id if SECTIONS[self.section].id == "updates" => self.updates_did(id, &did, ctx),
            id if SECTIONS[self.section].id == "apps" && (id.starts_with("win") || self.programs.open.is_some()) => self.programs_did(id, &did, ctx),
            "panel-again" => { self.open_panel(SECTIONS[self.section].id, ctx); Ok(()) }
            id if panel::PAGES.contains(&SECTIONS[self.section].id) => { self.panel.did(id, &did); Ok(()) }
            id if SECTIONS[self.section].id == "personalization" => {
                match self.desk.as_ref().map(|d| personal::did(d, &self.papers, id, &did)) {
                    Some(personal::Ask::Set(what, v)) => self.ask(what, "", v, ctx),
                    Some(personal::Ask::Pick) => self.pick_file("Pick a wallpaper".into(), "Use it".into(), ["*.jpg", "*.jpeg", "*.png", "*.webp"].map(String::from).to_vec(), ctx, |s, path, ctx| s.ask("wallpaper", "", json!(path), ctx)),
                    _ => {}
                }
                Ok(())
            }
            id if SECTIONS[self.section].id == "bar" => { if let personal::Ask::Set(what, v) = bar::did(id, &did) { self.ask(what, "", v, ctx); } Ok(()) }
            id if SECTIONS[self.section].id == "input" => {
                let open = self.input.shortcuts;
                if let input::Ask::Set(what, v) = self.input.did(id, &did) { self.ask(what, "", v, ctx); }
                if open != self.input.shortcuts { self.down = 0.0; self.focus = Focus::Page(0); }
                Ok(())
            }
            "quiet" => { if let Did::Switched(on) = did { self.ask("quiet", "", json!(on), ctx); } Ok(()) }
            "open-before" => start(BEFORE, &["--page", page_before(SECTIONS[self.section].id)]),
            _ => {
                if let Some(desk) = self.desk.clone()
                    && let Ask::Set(what, screen, value) = self.display.did(&desk, id, &did)
                {
                    self.ask(what, &screen, value, ctx);
                }
                Ok(())
            }
        };
        if let Err(why) = opened { self.say(why, ctx); }
        ctx.redraw();
    }

    /// A control was used with a click or a key, `x` where along it.
    fn use_control(&mut self, i: usize, x: Option<f32>, ctx: &mut Ctx<Self>) {
        let l = self.layout(ctx.width);
        let Some(p) = l.controls.get(i).filter(|p| p.control.on) else { return };
        let (id, r) = (p.control.id.clone(), p.rect);
        match &p.control.kind {
            Kind::Button { .. } | Kind::Go | Kind::Back => self.did(&id, Did::Pressed, ctx),
            Kind::Switch(on) => self.did(&id, Did::Switched(!on), ctx),
            Kind::Choice { names, at } => {
                let to = match x { Some(x) => Layout::segment(&self.fonts, names, r.x, x), None => Some(at.map_or(0, |a| (a + 1) % names.len())) };
                if let Some(to) = to.filter(|t| Some(*t) != *at) { self.did(&id, Did::Chose(to), ctx); }
            }
            Kind::Colors { list, at } => {
                let to = match x { Some(x) => Layout::color(list.len(), r.x, x), None => Some(at.map_or(0, |a| (a + 1) % list.len().max(1))) };
                if let Some(to) = to.filter(|t| Some(*t) != *at) { self.did(&id, Did::Chose(to), ctx); }
            }
            Kind::Picture { chosen, .. } => if !chosen { self.did(&id, Did::Pressed, ctx); },
            Kind::Meter(_) | Kind::Note(_) => {}
            Kind::List { names, at } => {
                let y = r.y - self.down + self.head();
                let top = at.unwrap_or(0).saturating_sub(4).min(names.len().saturating_sub(9));
                self.list = Some(Open { id, rect: Rect { y, ..r }, names: names.clone(), at: *at, hot: at.unwrap_or(0), top });
            }
            Kind::Slider { .. } => if let Some(x) = x {
                let v = page::along(&r, x);
                self.slide = Some((id.clone(), v, Instant::now()));
                self.did(&id, Did::Slid(v, false), ctx);
            },
        }
        ctx.redraw();
    }

    /// Left or right on a control that has steps. False when it hasn't.
    fn step(&mut self, i: usize, by: i32, ctx: &mut Ctx<Self>) -> bool {
        let l = self.layout(ctx.width);
        let Some(p) = l.controls.get(i).filter(|p| p.control.on) else { return false };
        let id = p.control.id.clone();
        match &p.control.kind {
            Kind::Choice { names, at } => {
                let to = at.map_or(0, |a| a as i32 + by);
                if to >= 0 && (to as usize) < names.len() && Some(to as usize) != *at { self.did(&id, Did::Chose(to as usize), ctx); }
                true
            }
            Kind::Colors { list, at } => {
                let to = at.map_or(0, |a| a as i32 + by);
                if to >= 0 && (to as usize) < list.len() && Some(to as usize) != *at { self.did(&id, Did::Chose(to as usize), ctx); }
                true
            }
            Kind::Picture { .. } => {
                let there = |k: usize| l.controls.get(k).is_some_and(|p| matches!(p.control.kind, Kind::Picture { .. }));
                if let Some(k) = i.checked_add_signed(by as isize).filter(|k| there(*k)) { self.focus = Focus::Page(k); }
                true
            }
            Kind::Slider { at, .. } => { self.did(&id, Did::Slid((at + by as f32 * 0.05).clamp(0.0, 1.0), true), ctx); true }
            _ => false,
        }
    }

    fn pick(&mut self, i: usize, ctx: &mut Ctx<Self>) {
        let Some(o) = self.list.take() else { return };
        if o.at != Some(i) { self.did(&o.id, Did::Chose(i), ctx); }
        ctx.redraw();
    }

    fn keep(&mut self, keep: bool, ctx: &mut Ctx<Self>) {
        self.trial = None;
        self.ask("mode-keep", "", json!(keep), ctx);
        ctx.redraw();
    }

    /// What has the focus is brought into sight.
    fn show_focus(&mut self, w: f32, h: f32) {
        match self.focus {
            Focus::Side(i) => if let Some((_, y)) = self.side_rows().0.into_iter().find(|(k, _)| *k == i) {
                self.side_down = self.side_down.clamp((y + SIDE_ROW + 12.0 - h).max(0.0), (y - SIDE_TOP - 34.0).max(0.0).max((y + SIDE_ROW + 12.0 - h).max(0.0)));
            },
            Focus::Page(i) => if let Some(p) = self.layout(w).controls.get(i) {
                let (top, end) = (p.rect.y + self.head() - 90.0, p.rect.y + p.rect.h + self.head() + 30.0);
                self.down = self.down.min(top.max(0.0)).max(end - h);
            },
            Focus::Search => {}
        }
        self.hold(w, h);
    }

    fn hold(&mut self, w: f32, h: f32) {
        self.down = self.down.min(self.head() + self.layout(w).height + 24.0 - h).max(0.0);
        self.side_down = self.side_down.min(self.side_rows().1 - h).max(0.0);
    }

    fn heard(&mut self, said: Option<Value>, ctx: &mut Ctx<Self>) {
        match said {
            None => { let was = std::mem::replace(&mut self.lost, true); if self.desk.take().is_none() && was { return; } }
            Some(v) if v["is"] == "desk" => {
                self.lost = false;
                let number = v["trial"]["number"].as_u64();
                match number {
                    Some(n) if self.trial.is_none_or(|t| t.0 != n) => {
                        self.trial = Some((n, Instant::now() + Duration::from_secs_f64(v["trial"]["seconds"].as_f64().unwrap_or(15.0))));
                        self.list = None;
                        Self::tick(n, ctx);
                    }
                    None => self.trial = None,
                    _ => {}
                }
                self.desk = Some(v);
                if SECTIONS[self.section].id == "personalization" { self.make_thumbs(ctx); }
            }
            Some(_) => return,
        }
        ctx.redraw();
    }

    fn tick(n: u64, ctx: &mut Ctx<Self>) {
        ctx.after(Duration::from_secs(1), move |s: &mut Settings, ctx| if s.trial.is_some_and(|t| t.0 == n) { ctx.redraw(); Self::tick(n, ctx); });
    }

    fn draw_list(&self, c: &mut Canvas, look: &Look, h: f32) {
        let (Some(o), Some((r, fits))) = (&self.list, self.list_rect(h)) else { return };
        c.shadow(r.x, r.y, r.w, r.h, 14.0, 6.0, Color::rgba(0.0, 0.0, 0.0, 0.5));
        c.rounded_rect(r.x, r.y, r.w, r.h, 14.0, look.card.layer(look.text, 0.05));
        c.rounded_rect_outline(r.x, r.y, r.w, r.h, 14.0, 1.0, look.line);
        for (k, i) in (o.top..(o.top + fits).min(o.names.len())).enumerate() {
            let y = r.y + 6.0 + k as f32 * ITEM;
            let chosen = o.at == Some(i);
            if chosen { c.rounded_rect(r.x + 6.0, y, r.w - 12.0, ITEM, 9.0, look.accent); } else if o.hot == i { c.rounded_rect(r.x + 6.0, y, r.w - 12.0, ITEM, 9.0, look.button); }
            if chosen && o.hot == i && self.keys { c.rounded_rect_outline(r.x + 6.0, y, r.w - 12.0, ITEM, 9.0, 2.0, look.text); }
            let t = Canvas::ellipsize(&self.fonts, &o.names[i], 14.0, Weight::Medium, r.w - 34.0);
            c.text(&self.fonts, &t, r.x + 18.0, y + ITEM / 2.0, 14.0, Weight::Medium, Align::Start, if chosen { look.on_accent } else { look.text });
        }
        if o.names.len() > fits {
            let bar = (r.h - 20.0) * fits as f32 / o.names.len() as f32;
            let y = r.y + 10.0 + (r.h - 20.0 - bar) * o.top as f32 / (o.names.len() - fits) as f32;
            c.rounded_rect(r.x + r.w - 5.0, y, 3.0, bar, 1.5, look.text.with_alpha(0.35));
        }
    }

    fn draw_keep(&self, c: &mut Canvas, look: &Look, w: f32, h: f32) {
        let Some((_, until)) = self.trial else { return };
        let f = &self.fonts;
        let (b, back, keep) = Self::keep_rects(w, h);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.55));
        c.rounded_rect(b.x, b.y, b.w, b.h, 14.0, look.card);
        c.rounded_rect_outline(b.x, b.y, b.w, b.h, 14.0, 1.0, look.line);
        c.text(f, "Keep it like this?", b.x + 24.0, b.y + 36.0, 19.0, Weight::Medium, Align::Start, look.text);
        let left = until.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u32;
        for (i, l) in page::wrap(f, &format!("The screen goes back to how it was in {left} {}.", if left == 1 { "second" } else { "seconds" }), 14.0, b.w - 48.0).iter().enumerate() {
            c.text(f, l, b.x + 24.0, b.y + 68.0 + i as f32 * 20.0, 14.0, Weight::Regular, Align::Start, look.soft);
        }
        for (r, t, main, hot) in [(back, "Go back", false, Hot::Back), (keep, "Keep it", true, Hot::Keep)] {
            let (bg, fg) = if main { (look.accent, look.on_accent) } else { (look.button, look.text) };
            c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, if self.hot == Some(hot) { bg.layer(fg, 0.1) } else { bg });
            c.text(f, t, r.x + r.w / 2.0, r.y + r.h / 2.0, 14.0, Weight::Medium, Align::Center, fg);
        }
    }

    fn picture(&self, c: &mut Canvas, w: f32, h: f32) {
        let (p, f) = (&self.palette, &self.fonts);
        let look = Look::of(p);
        c.clear(look.back);
        // The page.
        let (l, head) = (self.layout(w), self.head());
        let (x, width) = Self::page_rect(w);
        c.text(f, SECTIONS[self.section].name, x, 42.0 - self.down, 26.0, Weight::Medium, Align::Start, look.text);
        if let Some((why, _)) = &self.wrong {
            let y = 70.0 - self.down;
            c.rounded_rect(x, y, width, 46.0, 12.0, if why.starts_with("Copied: ") { look.button } else { look.back.layer(p.error, 0.22) });
            c.text(f, &Canvas::ellipsize(f, why, 14.0, Weight::Medium, width - 36.0), x + 18.0, y + 23.0, 14.0, Weight::Medium, Align::Start, look.text);
        }
        let dy = head - self.down;
        l.draw(c, f, p, &look, dy, h);
        for (i, (name, r)) in l.screens.iter().enumerate() {
            let held = self.drag.as_ref().is_some_and(|d| &d.0 == name);
            let bg = if held || self.hot == Some(Hot::Screen(i)) { look.chosen.layer(look.text, 0.08) } else { look.chosen };
            c.rounded_rect(r.x + 1.0, r.y + 1.0 + dy, r.w - 2.0, r.h - 2.0, 8.0, bg);
            c.rounded_rect_outline(r.x + 1.0, r.y + 1.0 + dy, r.w - 2.0, r.h - 2.0, 8.0, 2.0, look.accent);
            let full = self.desk.as_ref().and_then(|d| d["screens"].as_array()?.iter().find(|s| s["name"] == **name).map(display::name)).unwrap_or_default();
            c.text(f, &Canvas::ellipsize(f, &full, 14.0, Weight::Medium, r.w - 16.0), r.x + r.w / 2.0, r.y + r.h / 2.0 - 8.0 + dy, 14.0, Weight::Medium, Align::Center, look.text);
            c.text(f, &Canvas::ellipsize(f, name, 12.0, Weight::Regular, r.w - 16.0), r.x + r.w / 2.0, r.y + r.h / 2.0 + 11.0 + dy, 12.0, Weight::Regular, Align::Center, look.soft);
        }
        for (i, placed) in l.controls.iter().enumerate() {
            if placed.rect.y + dy > h || placed.rect.y + placed.rect.h + dy < 0.0 { continue; }
            draw_control(c, f, p, &look, placed, dy, self.hot == Some(Hot::Control(i)), self.keys && self.focus == Focus::Page(i) && self.list.is_none());
        }
        let long = head + l.height + 24.0;
        if long > h + 1.0 {
            let bar = (h - 12.0) * h / long;
            c.rounded_rect(w - 7.0, 6.0 + (h - 12.0 - bar) * self.down / (long - h), 4.0, bar, 2.0, look.text.with_alpha(0.28));
        }
        // The side.
        let (side, small) = (Self::side(w), Self::small(w));
        c.rounded_rect(0.0, 0.0, side, h, 0.0, look.side);
        let (rows, _) = self.side_rows();
        let searching = !self.search.text.trim().is_empty();
        if !searching && let Some((_, y)) = rows.iter().find(|(i, _)| SECTIONS[*i].ours) {
            let y = y - 14.0 - self.side_down;
            if small { c.rounded_rect(14.0, y, side - 28.0, 1.0, 0.0, look.line); } else { c.text(f, "Brackhorn", 24.0, y, 12.5, Weight::Medium, Align::Start, look.soft); }
        }
        for (i, y) in &rows {
            let y = y - self.side_down;
            if y > h || y + SIDE_ROW < 0.0 { continue; }
            let r = Rect { x: 10.0, y: y + 1.0, w: side - 20.0, h: SIDE_ROW - 2.0 };
            let chosen = *i == self.section;
            if chosen { c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, look.chosen); } else if self.hot == Some(Hot::Side(*i)) { c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, look.text.with_alpha(0.07)); }
            if self.keys && self.focus == Focus::Side(*i) { c.rounded_rect_outline(r.x, r.y, r.w, r.h, r.h / 2.0, 2.0, look.text); }
            let ink = if chosen { look.text } else { look.text.with_alpha(0.9) };
            icon::draw(c, SECTIONS[*i].icon, if small { side / 2.0 } else { 34.0 }, y + SIDE_ROW / 2.0, 21.0, ink);
            if !small { c.text(f, SECTIONS[*i].name, 57.0, y + SIDE_ROW / 2.0, 14.5, Weight::Medium, Align::Start, ink); }
        }
        if rows.is_empty() && !small { c.text(f, "Nothing by that name", 24.0, SIDE_TOP + 18.0, 14.0, Weight::Regular, Align::Start, look.soft); }
        c.rounded_rect(0.0, 0.0, side, SIDE_TOP - 6.0, 0.0, look.side);
        let field = Rect { x: 10.0, y: 14.0, w: side - 20.0, h: 36.0 };
        if small && self.focus != Focus::Search {
            icon::draw(c, "find", side / 2.0, 32.0, 21.0, look.text);
        } else if self.focus == Focus::Search {
            self.search.draw_at(c, f, p, field.x, field.y, if small { (w - 20.0).min(260.0) } else { field.w });
        } else {
            c.rounded_rect(field.x, field.y, field.w, field.h, 18.0, look.field);
            c.rounded_rect_outline(field.x, field.y, field.w, field.h, 18.0, 1.0, look.line);
            icon::draw(c, "find", field.x + 21.0, 32.0, 18.0, look.soft);
            brackhorn_app::text_goes(field.x, field.y, field.w, field.h);
            let t = if searching { self.search.text.as_str() } else { "Find a setting" };
            c.text(f, &Canvas::ellipsize(f, t, 14.0, Weight::Regular, field.w - 56.0), field.x + 40.0, 32.0, 14.0, Weight::Regular, Align::Start, if searching { look.text } else { look.soft });
        }
        self.draw_list(c, &look, h);
        self.draw_keep(c, &look, w, h);
        self.draw_dialog(c, &look, w, h);
    }
}

impl App for Settings {
    fn app_id(&self) -> &'static str { "brackhorn-settings" }
    fn title(&self) -> String { "Settings".into() }
    fn initial_size(&self) -> (u32, u32) { (1180, 860) }
    fn initial_size_within(&self, bounds: Option<(u32, u32)>, _: f32) -> (u32, u32) {
        let (w, h) = self.initial_size();
        bounds.filter(|b| b.0 > 0 && b.1 > 0).map_or((w, h), |(bw, bh)| (w.min(bw * 9 / 10), h.min(bh * 9 / 10)))
    }
    fn min_size(&self) -> (u32, u32) { (420, 320) }

    fn started(&mut self, ctx: &mut Ctx<Self>) {
        let to = ctx.sender();
        desk::listen(move |said| to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| s.heard(said, ctx))).is_ok());
        self.arrived(ctx);
        // The other pages are got ready beside this one, so each is there when it's clicked on ("needs to load the setting when clicked on instantly").
        let to = ctx.sender();
        panel::Panel::warm(move |v| to.send(Box::new(move |s: &mut Settings, ctx: &mut Ctx<Settings>| if s.panel.first(&v) { s.hold(ctx.width, ctx.height); ctx.redraw(); })).is_ok());
        if !self.updates.at_it() { self.look_for_updates(ctx); }
    }
    fn resized(&mut self, ctx: &mut Ctx<Self>) { self.list = None; self.hold(ctx.width, ctx.height); }
    fn palette_changed(&mut self, palette: AppPalette) { self.palette = palette; }
    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) { self.hold(ctx.width, ctx.height); self.picture(c, ctx.width, ctx.height); }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        self.keys = true;
        ctx.redraw();
        let (ctrl, shift) = (ctx.modifiers.ctrl, ctx.modifiers.shift);
        let enter = matches!(e.keysym, Keysym::Return | Keysym::KP_Enter | Keysym::space);
        if let Some(d) = &mut self.dialog {
            match e.keysym {
                Keysym::Escape => self.answer(false, ctx),
                Keysym::Return | Keysym::KP_Enter => self.answer(true, ctx),
                k => if let Some(field) = &mut d.field {
                    match e.utf8.as_deref().filter(|t| !ctrl && !t.is_empty() && !t.chars().any(char::is_control)) { Some(t) => field.insert(t), None => field.key(k, ctrl, shift) }
                },
            }
            return;
        }
        if self.trial.is_some() {
            match e.keysym { Keysym::Escape => self.keep(false, ctx), Keysym::Return | Keysym::KP_Enter => self.keep(true, ctx), _ => {} }
            return;
        }
        if let Some((_, fits)) = self.list_rect(ctx.height) {
            let Some(o) = &mut self.list else { return };
            match e.keysym {
                Keysym::Up => o.hot = o.hot.saturating_sub(1),
                Keysym::Down => o.hot = (o.hot + 1).min(o.names.len() - 1),
                Keysym::Home => o.hot = 0,
                Keysym::End => o.hot = o.names.len() - 1,
                Keysym::Escape | Keysym::Left | Keysym::Tab => { self.list = None; return; }
                _ if enter => { let i = o.hot; return self.pick(i, ctx); }
                // (a letter goes to the next name that starts with it)
                _ => if let Some(t) = e.utf8.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control)).map(str::to_lowercase) {
                    let n = o.names.len();
                    if let Some(i) = (1..=n).map(|k| (o.hot + k) % n).find(|i| o.names[*i].to_lowercase().starts_with(&t)) { o.hot = i; }
                }
            }
            o.top = o.top.min(o.hot).max((o.hot + 1).saturating_sub(fits));
            return;
        }
        if ctrl && e.keysym == Keysym::f { self.focus = Focus::Search; return; }
        let sections: Vec<usize> = self.side_rows().0.into_iter().map(|r| r.0).collect();
        let many = self.layout(ctx.width).controls.len();
        let near = sections.iter().position(|i| *i == self.section).or((!sections.is_empty()).then_some(0)).map_or(Focus::Search, |i| Focus::Side(sections[i]));
        let back = e.keysym == Keysym::ISO_Left_Tab || (e.keysym == Keysym::Tab && shift);
        match self.focus {
            Focus::Search => match e.keysym {
                Keysym::Escape if !self.search.text.is_empty() => { self.search = Editor::new(String::new()); }
                Keysym::Escape => self.focus = near,
                Keysym::Return | Keysym::KP_Enter => if let Some(&i) = sections.first() { self.go(i, ctx); self.focus = Focus::Side(i); },
                Keysym::Down => if let Some(&i) = sections.first() { self.focus = Focus::Side(i); },
                Keysym::Tab | Keysym::ISO_Left_Tab => self.focus = if back && many > 0 { Focus::Page(many - 1) } else { near },
                k => match e.utf8.as_deref().filter(|t| !ctrl && !t.is_empty() && !t.chars().any(char::is_control)) {
                    Some(t) => self.search.insert(t),
                    None => self.search.key(k, ctrl, shift),
                },
            },
            Focus::Side(i) => {
                let at = sections.iter().position(|s| *s == i).unwrap_or(0);
                match e.keysym {
                    Keysym::Up if at == 0 => self.focus = Focus::Search,
                    Keysym::Up => { self.focus = Focus::Side(sections[at - 1]); self.go(sections[at - 1], ctx); }
                    Keysym::Down => if let Some(&n) = sections.get(at + 1) { self.focus = Focus::Side(n); self.go(n, ctx); },
                    Keysym::Right | Keysym::Tab if !back && many > 0 => { self.go(i, ctx); self.focus = Focus::Page(0); }
                    Keysym::Tab | Keysym::ISO_Left_Tab => self.focus = Focus::Search,
                    _ if enter => { self.go(i, ctx); if many > 0 { self.focus = Focus::Page(0); } }
                    // Typing goes to the search from here.
                    _ => if let Some(t) = e.utf8.as_deref().filter(|t| !ctrl && !t.is_empty() && !t.chars().any(char::is_control)) { self.focus = Focus::Search; self.search.insert(t); },
                }
            }
            Focus::Page(i) => match e.keysym {
                Keysym::Left => if !self.step(i, -1, ctx) { self.focus = near; },
                Keysym::Right => { self.step(i, 1, ctx); }
                Keysym::Escape if self.display.moving.take().is_some() => {}
                Keysym::Escape if self.input.shortcuts => { self.input.shortcuts = false; self.focus = Focus::Page(0); }
                Keysym::Escape if self.programs.open.take().is_some() => { self.down = 0.0; self.focus = Focus::Page(0); }
                Keysym::Escape => self.focus = near,
                Keysym::Up => self.focus = Focus::Page(i.saturating_sub(1)),
                Keysym::Down => self.focus = Focus::Page((i + 1).min(many.saturating_sub(1))),
                _ if back => self.focus = if i == 0 { near } else { Focus::Page(i - 1) },
                Keysym::Tab => self.focus = if i + 1 < many { Focus::Page(i + 1) } else { Focus::Search },
                _ if enter => self.use_control(i, None, ctx),
                _ => {}
            },
        }
        if let Focus::Page(i) = self.focus { let many = self.layout(ctx.width).controls.len(); if i >= many { self.focus = if many > 0 { Focus::Page(many - 1) } else { near }; } }
        self.show_focus(ctx.width, ctx.height);
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) {
        let text = text.trim_end_matches('\n');
        match self.dialog.as_mut() {
            Some(d) => if let Some(e) = &mut d.field { e.insert(text); },
            None => { self.focus = Focus::Search; self.search.insert(text); }
        }
        ctx.redraw();
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        let (w, h) = (ctx.width, ctx.height);
        match ev {
            Pointer::Motion { x, y } => {
                if let Some((id, _, told)) = self.slide.clone() {
                    if let Some(p) = self.layout(w).controls.iter().find(|p| p.control.id == id) {
                        let v = page::along(&p.rect, x);
                        let now = told.elapsed() > Duration::from_millis(70);
                        self.slide = Some((id.clone(), v, if now { Instant::now() } else { told }));
                        if now { self.did(&id, Did::Slid(v, false), ctx); }
                    }
                    return;
                }
                if let Some((name, gx, gy)) = self.drag.clone() {
                    let l = self.layout(w);
                    let top = self.down - self.head();
                    let r = l.screens.iter().find(|s| s.0 == name).map(|s| s.1);
                    if let (Some(r), Some(places)) = (r, &mut self.display.moving) && let Some(p) = places.iter_mut().find(|p| p.0 == name) {
                        // (the board follows what's on it, so it's moved by what the pointer moved, not set to a place)
                        p.1 += (x - gx - r.x) * l.board;
                        p.2 += (y + top - gy - r.y) * l.board;
                    }
                    return ctx.redraw();
                }
                let hot = self.at(x, y, w, h);
                if hot != self.hot { if let (Some(Hot::Item(i)), Some(o)) = (&hot, &mut self.list) { o.hot = *i; } self.hot = hot; ctx.redraw(); }
            }
            Pointer::Leave => { self.hot = None; ctx.redraw(); }
            Pointer::Press { x, y, button: BTN_LEFT } => {
                self.keys = false;
                match self.at(x, y, w, h) {
                    Some(Hot::Yes) => self.answer(true, ctx),
                    Some(Hot::No) => self.answer(false, ctx),
                    Some(Hot::Field) => {}
                    _ if self.dialog.is_some() => {}
                    Some(Hot::Keep) => self.keep(true, ctx),
                    Some(Hot::Back) => self.keep(false, ctx),
                    Some(Hot::Item(i)) => self.pick(i, ctx),
                    _ if self.list.is_some() => self.list = None,
                    Some(Hot::Search) => self.focus = Focus::Search,
                    Some(Hot::Side(i)) => { self.go(i, ctx); self.focus = Focus::Side(i); }
                    Some(Hot::Control(i)) => { self.focus = Focus::Page(i); self.use_control(i, Some(x), ctx); }
                    Some(Hot::Screen(i)) => if let Some((name, r)) = self.layout(w).screens.get(i) { self.drag = Some((name.clone(), x - r.x, y + self.down - self.head() - r.y)); },
                    None => if self.focus == Focus::Search { self.focus = Focus::Side(self.section); },
                }
                ctx.redraw();
            }
            Pointer::Release { .. } => {
                if let Some((id, v, _)) = self.slide.take() { self.did(&id, Did::Slid(v, true), ctx); }
                if let Some((name, ..)) = self.drag.take() {
                    let at = self.display.moving.as_ref().and_then(|p| p.iter().find(|p| p.0 == name)).map(|p| (p.1, p.2));
                    if let Some((px, py)) = at { self.display.drop_screen(&name, px, py); }
                    ctx.redraw();
                }
            }
            Pointer::Scroll { x, dy, .. } => {
                if let Some((_, fits)) = self.list_rect(h) {
                    if let Some(o) = &mut self.list { o.top = (o.top as i32 + dy.signum() as i32).clamp(0, o.names.len().saturating_sub(fits) as i32) as usize; }
                } else if self.trial.is_none() {
                    if x < Self::side(w) { self.side_down += dy; } else { self.down += dy; }
                    self.hold(w, h);
                }
                ctx.redraw();
            }
            _ => {}
        }
    }
}

fn main() {
    // `brackhorn-settings updates` (or brackhorn-settings:updates, from a link) opens on that page.
    let asked = std::env::args().nth(1).unwrap_or_default();
    let asked = asked.rsplit(':').next().unwrap_or("").trim_matches('/').to_lowercase();
    // (`brackhorn-settings program=sketcher`: that program's own page)
    let program = asked.strip_prefix("program=").map(String::from);
    let asked = if program.is_some() { "apps".to_string() } else { asked };
    let section = nav::index(&asked).or_else(|| nav::find(&asked).first().copied().filter(|_| !asked.is_empty())).or_else(|| nav::index("display")).unwrap_or(0);
    let mut settings = Settings::new(if asked == "shortcuts" { nav::index("input").unwrap_or(section) } else { section });
    settings.input.shortcuts = asked == "shortcuts";
    settings.programs.open = program;
    brackhorn_app::run(settings);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(section: &str) -> Settings {
        let mut s = Settings::new(nav::index(section).unwrap());
        s.desk = Some(display::example());
        s.tools = Tools { cooler: true, before: true };
        let (i, desk) = input::example();
        s.input = i;
        s.papers = personal::example();
        let more = desk.as_object().unwrap().clone();
        let d = s.desk.as_mut().unwrap().as_object_mut().unwrap();
        d.extend(more);
        d.insert("look".into(), json!({ "is": "dark", "accent": "#F7630C", "wallpaper": "/usr/share/brackhorn/wallpaper.jpg", "see_through": 20, "movement": "normal" }));
        d.insert("start".into(), json!({ "look": "lumen", "size": "big", "lately": true }));
        d.insert("bar".into(), json!({ "edge": "bottom", "hide": false, "middle": false, "size": "normal", "names": "never", "together": true, "every_screen": true, "end": true, "meters": true, "pictures": true, "numbers": true }));
        s
    }

    #[test]
    fn everything_drawn_can_be_clicked_where_its_drawn() {
        for (section, (w, h)) in ["display", "personalization", "bar", "input", "apps"].into_iter().flat_map(|s| [(1180.0, 860.0), (700.0, 500.0), (430.0, 330.0)].map(|z| (s, z))) {
            let mut s = with(section);
            if section == "apps" { s.programs = programs::Programs::example(); s.programs.open = Some("sketcher".into()); }
            let n = s.layout(w).controls.len();
            assert!(n >= 8);
            for i in 0..n {
                s.focus = Focus::Page(i);
                s.show_focus(w, h);
                let r = s.layout(w).controls[i].rect;
                let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0 - s.down + s.head());
                assert!(y > 0.0 && y < h, "{w}: control {i} isn't in sight");
                assert_eq!(s.at(x, y, w, h), Some(Hot::Control(i)), "{w}: control {i}");
            }
            for (i, _) in SECTIONS.iter().enumerate() {
                s.focus = Focus::Side(i);
                s.show_focus(w, h);
                let y = s.side_rows().0.iter().find(|r| r.0 == i).unwrap().1 - s.side_down + SIDE_ROW / 2.0;
                assert_eq!(s.at(30.0, y, w, h), Some(Hot::Side(i)), "{w}: {}", SECTIONS[i].name);
            }
        }
    }

    #[test]
    fn a_list_near_the_bottom_opens_upwards_and_stays_in_the_window() {
        let mut s = with("display");
        s.list = Some(Open { id: "size".into(), rect: Rect { x: 500.0, y: 450.0, w: 200.0, h: 36.0 }, names: (0..20).map(|i| i.to_string()).collect(), at: None, hot: 0, top: 0 });
        let (r, fits) = s.list_rect(500.0).unwrap();
        assert!(r.y >= 0.0 && r.y + r.h <= 450.0 && fits == 9, "{r:?}");
        assert_eq!(s.at(550.0, r.y + 10.0, 1180.0, 500.0), Some(Hot::Item(0)));
    }

    /// The pages as pictures, for looking at beside what was approved: BRACKHORN_SETTINGS_PAGES=folder.
    #[test]
    fn pictures() {
        let Some(dir) = std::env::var_os("BRACKHORN_SETTINGS_PAGES").map(std::path::PathBuf::from) else { return };
        std::fs::create_dir_all(&dir).unwrap();
        // (the desktop's own colours: dark, with its orange)
        let hex = |h: &str| Color::from_hex(h).unwrap();
        let with = |section: &str| {
            let mut s = with(section);
            let p = &mut s.palette;
            (p.surface, p.on_surface, p.on_surface_variant) = (hex("#1f1f21"), hex("#ececee"), hex("#a3a3a8"));
            (p.primary_container, p.on_primary_container, p.primary, p.error) = (hex("#f7630c"), hex("#1b0b02"), hex("#f7630c"), hex("#ff6b5e"));
            (p.surface_container_highest, p.outline, p.outline_variant) = (hex("#3a3a3e"), hex("#85858c"), hex("#46464c"));
            s
        };
        let shot = |s: &Settings, name: &str, w: f32, h: f32, scale: f32| {
            let mut c = Canvas::new(w, h, scale);
            s.picture(&mut c, w, h);
            c.pixmap.save_png(dir.join(format!("settings-{name}.png"))).unwrap();
        };
        let mut s = with("display");
        shot(&s, "display", 1240.0, 930.0, 1.5);
        shot(&s, "display-small", 700.0, 520.0, 1.5);
        s.did_for_pictures("move");
        shot(&s, "display-move", 1240.0, 700.0, 1.0);
        let mut s = with("display");
        s.trial = Some((1, Instant::now() + Duration::from_secs(12)));
        shot(&s, "display-keep", 1240.0, 700.0, 1.0);
        let mut s = with("updates");
        s.updates = updates::example();
        shot(&s, "updates", 1240.0, 930.0, 1.5);
        shot(&s, "updates-small", 700.0, 520.0, 1.5);
        for (name, first) in [("updates-keep", false), ("updates-kept", true)] {
            s.updates.heard(updates::News::Beside(json!({ "beside": true, "first": first }), None));
            shot(&s, name, 1240.0, 930.0, 1.5);
        }
        s.updates.heard(updates::News::Beside(json!({ "beside": false }), None));
        s.updates.running("");
        s.updates.heard(updates::News::Line(json!({ "app": "brackhorn-desktop", "state": "downloading", "pct": 40 })));
        shot(&s, "updates-running", 1240.0, 930.0, 1.0);
        for (i, p) in personal::example().into_iter().enumerate() {
            let file = std::env::var_os("BRACKHORN_WALLPAPERS").map(std::path::PathBuf::from).and_then(|d| { let mut l: Vec<_> = std::fs::read_dir(d).ok()?.flatten().map(|e| e.path()).collect(); l.sort(); l.get(i).cloned() });
            page::keep_thumb(p, file.and_then(|f| page::thumb(&f.to_string_lossy())));
        }
        let mut s = with("personalization");
        shot(&s, "personalization", 1240.0, 930.0, 1.5);
        shot(&s, "personalization-small", 520.0, 620.0, 1.5);
        s.keys = true;
        s.focus = Focus::Page(1);
        shot(&s, "personalization-keys", 1240.0, 930.0, 1.0);
        shot(&with("bar"), "bar", 1240.0, 930.0, 1.5);
        let mut s = with("input");
        shot(&s, "input", 1240.0, 1180.0, 1.5);
        s.desk.as_mut().unwrap()["input"]["pad"] = false.into();
        shot(&s, "input-no-controller", 1240.0, 1180.0, 1.0);
        s.input.shortcuts = true;
        shot(&s, "input-shortcuts", 1240.0, 700.0, 1.0);
        // The pages hearth-pc-panel makes, from what it says about a made-up PC (written by its own test).
        for (id, said) in [("system", include_str!("example/system.json")), ("printers", include_str!("example/printers.json")), ("apps", include_str!("example/apps.json")), ("accounts", include_str!("example/accounts.json")), ("time", include_str!("example/time.json")), ("access", include_str!("example/access.json")), ("privacy", include_str!("example/privacy.json")), ("sound", include_str!("example/sound.json")), ("network", include_str!("example/network.json")), ("bluetooth", include_str!("example/bluetooth.json")), ("ai", include_str!("example/ai.json")), ("game", include_str!("example/game.json")), ("remote", include_str!("example/remote.json")), ("devices", include_str!("example/devices.json")), ("help", include_str!("example/help.json")), ("lights", include_str!("example/lights.json")), ("server", include_str!("example/server.json"))] {
            let mut s = with(id);
            s.panel = panel::Panel::example(id, &serde_json::from_str::<Value>(said).unwrap()["blocks"]);
            s.panel.heard(Some(json!({ "is": "meter", "id": "hears", "at": 0.625 })));
            shot(&s, id, 1240.0, 930.0, 1.5);
        }
        let mut s = with("apps");
        s.panel = panel::Panel::example("apps", &serde_json::from_str::<Value>(include_str!("example/apps.json")).unwrap()["blocks"]);
        s.programs = programs::Programs::example();
        shot(&s, "apps-windows", 1240.0, 930.0, 1.5);
        s.programs.open = Some("sketcher".into());
        shot(&s, "program", 1240.0, 957.0, 1.5);
        shot(&s, "program-small", 520.0, 900.0, 1.5);
        for (name, said) in [("folders", include_str!("example/server-folders.json")), ("drives", include_str!("example/server-drives.json")), ("apps", include_str!("example/server-apps.json")), ("house", include_str!("example/server-house.json")), ("rules", include_str!("example/server-rules.json"))] {
            let mut s = with("server");
            s.panel = panel::Panel::example("server", &serde_json::from_str::<Value>(said).unwrap()["blocks"]);
            shot(&s, &format!("server-{name}"), 1240.0, 930.0, 1.5);
        }
        let mut s = with("system");
        s.dialog = Some(Dialog { id: "x".into(), title: "Join Home 5G".into(), text: "Type its password. It's on the router, or ask whoever set it up.".into(), ok: "Join".into(), field: Some(Editor::at_end("secret12".into())), secret: true, hint: "Password".into(), only: false });
        shot(&s, "dialog", 1240.0, 700.0, 1.0);
    }

    impl Settings {
        fn did_for_pictures(&mut self, id: &str) { let desk = self.desk.clone().unwrap(); self.display.did(&desk, id, &Did::Pressed); }
    }
}
