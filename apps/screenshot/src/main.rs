//! Brackhorn Screenshot: takes a picture of a part, a window, the screen or a whole long page, and marks it: cutting, drawing,
//! arrows, boxes, words, blurring and numbers.

mod ask;
mod marks;

use std::{io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Arc, time::{Duration, Instant, SystemTime}};

use ask::{Mode, Said};
use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, Canvas, Color, Ctx, Fonts, KeyEvent, Keysym, Placement, Pointer, Symbol, Weight, kept, seg};
use image::RgbaImage;
use marks::{Kind, Mark, Sheet, Spot};
use tiny_skia::Pixmap;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Tool { Cut, Pen, Arrow, Box, Text, Blur, Number }

const TOOLS: [(Tool, &str); 7] = [(Tool::Cut, "Crop"), (Tool::Pen, "Pen"), (Tool::Arrow, "Arrow"), (Tool::Box, "Box"), (Tool::Text, "Words"), (Tool::Blur, "Blur"), (Tool::Number, "Numbers")];
const COLORS: [Color; 6] = [Color::rgba(0.980, 0.392, 0.055, 1.0), Color::rgba(0.898, 0.282, 0.302, 1.0), Color::rgba(0.275, 0.655, 0.345, 1.0), Color::rgba(0.247, 0.553, 0.878, 1.0), Color::rgba(1.0, 1.0, 1.0, 1.0), Color::rgba(0.07, 0.07, 0.075, 1.0)];
const WAITS: [&str; 3] = ["No", "3 s", "10 s"];
const TOP: f32 = 52.0;
const BAR: f32 = 66.0;
const LATELY: f32 = 152.0;
const CLEAR: Color = Color::rgba(0.0, 0.0, 0.0, 0.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit { Tool(Tool), Color(usize), Undo, Words, Copy, Save, Mode(usize), Wait(usize), Take, Folder, Lately(usize), Keep, ThrowAway, Stay }

#[derive(Clone, Copy, Debug)]
struct Rect { x: f32, y: f32, w: f32, h: f32 }

impl Rect { fn has(self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h } }

/// What to go on with once it's known what happens to the marks.
#[derive(Clone, Debug, PartialEq)]
enum Leave { Close, Take, Open(PathBuf) }

struct Photo {
    path: PathBuf,
    whole: Arc<RgbaImage>,
    sheet: Sheet,
    marks: Vec<Mark>,
    /// How many marks there were when it was saved.
    saved: usize,
    cut: (u32, u32, u32, u32),
}

/// A mark that's being made.
struct Making { kind: Kind, down: bool }

struct Pending { path: PathBuf, asked: Instant, answered: bool }
struct Small { path: PathBuf, picture: Pixmap }

struct Screenshot {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    photo: Option<Photo>,
    loading: bool,
    making: Option<Making>,
    tool: Tool,
    color: usize,
    mode: usize,
    wait: usize,
    /// Seconds that are left before it's taken, and which countdown that is.
    counting: Option<(u32, u64)>,
    turn: u64,
    pending: Option<Pending>,
    lately: Vec<Small>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    /// Where Tab is.
    focus: Option<Hit>,
    /// None shows all of it.
    zoom: Option<f32>,
    off: Spot,
    leaving: Option<Leave>,
    busy: bool,
    message: Option<(String, bool, u64)>,
    open_first: Option<PathBuf>,
}

fn now() -> (String, String) { let t = chrono::Local::now(); (t.format("%b %-d %-I.%M %p").to_string(), t.format("%b %-d").to_string()) }

fn load(path: &Path) -> Result<RgbaImage, String> { image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(|e| e.to_string())?.decode().map(|i| i.into_rgba8()).map_err(|e| e.to_string()) }

fn png(img: &RgbaImage) -> Result<Vec<u8>, String> { let mut out = Vec::new(); img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).map_err(|e| e.to_string())?; Ok(out) }

/// Whole or not at all.
fn write(img: &RgbaImage, path: &Path) -> Result<(), String> {
    let part = path.with_file_name(format!(".{}.part", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let done = png(img).and_then(|b| std::fs::write(&part, b).and_then(|_| std::fs::rename(&part, path)).map_err(|e| e.to_string()));
    if done.is_err() { let _ = std::fs::remove_file(&part); }
    done
}

/// The words in a picture. (small letters are read better when they're bigger)
fn words(img: &RgbaImage) -> Result<String, String> {
    let (w, h) = img.dimensions();
    let big = if w.max(h) < 2500 { image::imageops::resize(img, w * 2, h * 2, image::imageops::FilterType::CatmullRom) } else { img.clone() };
    let bytes = png(&big)?;
    let mut child = Command::new("tesseract").args(["stdin", "stdout", "--psm", "3"]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|_| "What reads words isn't installed here".to_string())?;
    let mut to = child.stdin.take().ok_or("It can't be read")?;
    let give = std::thread::spawn(move || { let _ = to.write_all(&bytes); });
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    let _ = give.join();
    let text = String::from_utf8_lossy(&out.stdout).replace('\u{c}', "");
    let text = text.trim();
    if text.is_empty() { Err("There are no words in it".into()) } else { Ok(text.to_string()) }
}

/// The newest pictures in the folder.
fn newest(folder: &Path, most: usize) -> Vec<PathBuf> {
    let mut all: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| ["png", "jpg", "jpeg", "webp"].iter().any(|k| e.eq_ignore_ascii_case(k))) && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().take(most).map(|(_, p)| p).collect()
}

fn open_beside(name: &str, what: &Path) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe.parent().map(|d| d.join(name)).filter(|p| p.is_file()).unwrap_or_else(|| name.into());
    let mut child = Command::new(app).arg(what).stdin(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

impl Screenshot {
    fn new(open_first: Option<PathBuf>) -> Self {
        let k = kept::load("screenshot");
        Screenshot {
            palette: AppPalette::load(), fonts: brackhorn_app::fonts(), photo: None, loading: false, making: None, tool: TOOLS[kept::choice(&k, "tool", 7, 2)].0, color: kept::choice(&k, "color", 6, 0), mode: kept::choice(&k, "mode", 4, 0), wait: kept::choice(&k, "wait", 3, 0), counting: None, turn: 0, pending: None,
            lately: Vec::new(), hover: None, pressed: None, focus: None, zoom: None, off: (0.0, 0.0), leaving: None, busy: false, message: None, open_first,
        }
    }

    fn say(&mut self, text: impl Into<String>, wrong: bool, ctx: &mut Ctx<Self>) {
        self.turn += 1;
        let turn = self.turn;
        self.message = Some((text.into(), wrong, turn));
        ctx.redraw();
        ctx.after(Duration::from_secs(if wrong { 8 } else { 4 }), move |a: &mut Self, ctx: &mut Ctx<Self>| if a.message.as_ref().is_some_and(|m| m.2 == turn) { a.message = None; ctx.redraw(); });
    }

    // Where everything is.

    fn can(&self, hit: Hit) -> bool {
        if self.leaving.is_some() { return !self.busy && matches!(hit, Hit::Keep | Hit::ThrowAway | Hit::Stay); }
        let waits = self.pending.is_some() || self.counting.is_some();
        match hit {
            Hit::Tool(_) | Hit::Color(_) => true,
            Hit::Undo => self.making.is_some() || self.photo.as_ref().is_some_and(|p| !p.marks.is_empty()),
            Hit::Words | Hit::Copy => self.photo.is_some() && !self.busy,
            Hit::Save => self.changed() && !self.busy,
            Hit::Mode(_) | Hit::Wait(_) => !waits,
            // (while it counts, it stops that)
            Hit::Take => self.pending.is_none() && !self.busy,
            Hit::Folder => true,
            Hit::Lately(_) => !waits && !self.busy,
            Hit::Keep | Hit::ThrowAway | Hit::Stay => false,
        }
    }

    fn word_w(&self, text: &str) -> f32 { Canvas::text_width(&self.fonts, text, 14.0, Weight::Medium) }

    fn places(&self, w: f32, h: f32) -> Vec<(Hit, Rect)> {
        let mut all = Vec::new();
        let tight = w < 960.0;
        let (each, dot) = if tight { (38.0, 27.0) } else { (48.0, 32.0) };
        let mut x = if tight { 8.0 } else { 12.0 };
        for (t, _) in TOOLS { all.push((Hit::Tool(t), Rect { x, y: 7.0, w: each - 6.0, h: 38.0 })); x += each; }
        x += if tight { 4.0 } else { 10.0 };
        for i in 0..COLORS.len() { all.push((Hit::Color(i), Rect { x, y: 10.0, w: dot, h: 32.0 })); x += dot; }
        if self.leaving.is_some() {
            let mut right = w - 14.0;
            for (hit, text) in [(Hit::Keep, "Save"), (Hit::ThrowAway, "Throw away"), (Hit::Stay, "Go back")] { let bw = self.word_w(text) + 34.0; right -= bw; all.push((hit, Rect { x: right, y: 7.0, w: bw, h: 38.0 })); right -= 6.0; }
        } else {
            let mut right = w - 14.0;
            let slack = if tight { 18.0 } else { 26.0 };
            for (hit, bw) in [(Hit::Save, self.word_w("Save") + 40.0), (Hit::Copy, self.word_w("Copy") + slack), (Hit::Words, self.word_w("Copy the words") + slack), (Hit::Undo, 38.0)] { right -= bw; all.push((hit, Rect { x: right, y: 7.0, w: bw, h: 38.0 })); right -= 3.0; }
        }
        let y = h - LATELY - BAR + 14.0;
        let mut x = 18.0;
        for (i, sw) in seg::widths(&self.fonts, &Mode::NAMES).into_iter().enumerate() { all.push((Hit::Mode(i), Rect { x, y, w: sw, h: 37.0 })); x += sw; }
        let take = self.word_w(self.take_word()) + 42.0;
        let mut x = w - 18.0 - take;
        all.push((Hit::Take, Rect { x, y, w: take, h: 37.0 }));
        x -= 12.0 + seg::width(&self.fonts, &WAITS);
        for (i, sw) in seg::widths(&self.fonts, &WAITS).into_iter().enumerate() { all.push((Hit::Wait(i), Rect { x, y, w: sw, h: 37.0 })); x += sw; }
        let fw = Canvas::text_width(&self.fonts, "Open the folder", 14.5, Weight::Regular) + 12.0;
        all.push((Hit::Folder, Rect { x: w - 12.0 - fw, y: h - LATELY + 8.0, w: fw, h: 28.0 }));
        let each = (w - 36.0 - 5.0 * 12.0) / 6.0;
        for i in 0..self.lately.len() { all.push((Hit::Lately(i), Rect { x: 18.0 + i as f32 * (each + 12.0), y: h - LATELY + 41.0, w: each, h: 96.0 })); }
        all
    }

    fn take_word(&self) -> &'static str { if self.counting.is_some() { "Don't" } else { "Take it" } }

    fn hit(&self, x: f32, y: f32, ctx: &Ctx<Self>) -> Option<Hit> { self.places(ctx.width, ctx.height).into_iter().find(|(h, r)| r.has(x, y) && self.can(*h)).map(|(h, _)| h) }

    fn view(&self, ctx: &Ctx<Self>) -> Rect { Rect { x: 0.0, y: TOP, w: ctx.width, h: (ctx.height - TOP - BAR - LATELY).max(40.0) } }

    /// How big a picture's pixel is, and where what's kept of it begins. A long page fills the width and is gone through.
    fn fit(&self, ctx: &Ctx<Self>) -> (f32, f32, f32) {
        let v = self.view(ctx);
        let Some(p) = &self.photo else { return (1.0, v.x, v.y) };
        let (w, h) = (p.cut.2 as f32, p.cut.3 as f32);
        let edge = 26.0_f32.min(v.h * 0.06);
        let (rw, rh) = (v.w - edge * 2.0, v.h - edge * 2.0);
        let whole = (rw / w).min(rh / h);
        let auto = if h * (rw / w) > rh * 3.0 { (rw * 0.8 / w).min(1.0 / ctx.scale) } else { whole.min(1.0 / ctx.scale) };
        let k = self.zoom.unwrap_or(auto).max(0.01);
        let place = |size: f32, room: f32, from: f32, off: f32| if size <= room { from + (room - size) / 2.0 } else { from + edge - off.clamp(0.0, size - room + edge * 2.0) };
        (k, place(w * k, v.w, v.x, self.off.0), place(h * k, v.h, v.y, self.off.1))
    }

    fn hold_off(&mut self, ctx: &Ctx<Self>) {
        let (k, _, _) = self.fit(ctx);
        let v = self.view(ctx);
        if let Some(p) = &self.photo {
            let most = |size: f32, room: f32| if size <= room { 0.0 } else { size - room + 52.0_f32.min(v.h * 0.12) };
            self.off = (self.off.0.clamp(0.0, most(p.cut.2 as f32 * k, v.w)), self.off.1.clamp(0.0, most(p.cut.3 as f32 * k, v.h)));
        }
    }

    /// From the window to the picture.
    fn spot(&self, x: f32, y: f32, ctx: &Ctx<Self>) -> Option<Spot> {
        let p = self.photo.as_ref()?;
        let (k, l, t) = self.fit(ctx);
        Some((p.cut.0 as f32 + (x - l) / k, p.cut.1 as f32 + (y - t) / k))
    }

    /// The part of the picture that's in sight.
    fn sight(&self, ctx: &Ctx<Self>) -> Option<Rect> {
        let (p, v) = (self.photo.as_ref()?, self.view(ctx));
        let (k, l, t) = self.fit(ctx);
        let (x0, y0) = (l.max(v.x).round(), t.max(v.y).round());
        let (x1, y1) = ((l + p.cut.2 as f32 * k).min(v.x + v.w).round(), (t + p.cut.3 as f32 * k).min(v.y + v.h).round());
        (x1 > x0 && y1 > y0).then_some(Rect { x: x0, y: y0, w: x1 - x0, h: y1 - y0 })
    }

    fn place(&mut self, ctx: &mut Ctx<Self>) {
        self.hold_off(ctx);
        let (k, l, t) = self.fit(ctx);
        let (Some(p), Some(s)) = (&self.photo, self.sight(ctx)) else { return ctx.place_picture(None) };
        let src = ((p.cut.0 as f32 + (s.x - l) / k) as f64, (p.cut.1 as f32 + (s.y - t) / k) as f64, (s.w / k) as f64, (s.h / k) as f64);
        let (sx, sy) = (src.0.max(0.0), src.1.max(0.0));
        let src = (sx, sy, src.2.min(p.whole.width() as f64 - sx), src.3.min(p.whole.height() as f64 - sy));
        ctx.place_picture(Some(Placement { src, dst: (s.x as i32, s.y as i32, s.w as i32, s.h as i32), rotation: 0, below: true }));
    }

    fn show(&mut self, ctx: &mut Ctx<Self>) {
        if let Some(p) = &self.photo { ctx.set_picture(p.sheet.pixels(), p.whole.width(), p.whole.height()); }
        self.place(ctx);
        ctx.redraw();
    }

    // Marks.

    fn changed(&self) -> bool { self.typed() || self.photo.as_ref().is_some_and(|p| p.marks.len() != p.saved) }
    fn typed(&self) -> bool { matches!(&self.making, Some(Making { kind: Kind::Text(_, t), .. }) if !t.trim().is_empty()) }

    /// A line is as thick on a small picture as on a big one, as it's seen.
    fn thick(&self, ctx: &Ctx<Self>) -> f32 { (4.0 / self.fit(ctx).0).clamp(2.0, 40.0) }

    fn made(&mut self, kind: Kind, ctx: &mut Ctx<Self>) {
        let mark = Mark { kind, color: COLORS[self.color], thick: self.thick(ctx) };
        let fonts = self.fonts.clone();
        let Some(p) = &mut self.photo else { return };
        p.sheet.put(&fonts, &mark);
        let crop = matches!(mark.kind, Kind::Cut(..));
        p.marks.push(mark);
        p.cut = marks::cut(&p.marks, p.whole.width(), p.whole.height());
        if crop { (self.zoom, self.off) = (None, (0.0, 0.0)); }
        self.show(ctx);
    }

    /// Words that were being typed are put down.
    fn put_down(&mut self, ctx: &mut Ctx<Self>) {
        let typed = self.typed();
        if let Some(Making { kind, .. }) = self.making.take() && typed { self.made(kind, ctx); }
        ctx.redraw();
    }

    fn undo(&mut self, ctx: &mut Ctx<Self>) {
        if self.making.take().is_some() { return ctx.redraw(); }
        let fonts = self.fonts.clone();
        let Some(p) = &mut self.photo else { return };
        if p.marks.pop().is_none() { return; }
        // (what was saved with it isn't the same any more)
        if p.marks.len() < p.saved { p.saved = usize::MAX; }
        p.sheet = Sheet::new(&p.whole);
        for m in &p.marks { p.sheet.put(&fonts, m); }
        p.cut = marks::cut(&p.marks, p.whole.width(), p.whole.height());
        self.show(ctx);
    }

    fn begin(&mut self, x: f32, y: f32, ctx: &mut Ctx<Self>) {
        let was_typing = matches!(self.making, Some(Making { kind: Kind::Text(..), .. }));
        self.put_down(ctx);
        let Some(s) = self.spot(x, y, ctx) else { return };
        let kind = match self.tool {
            Tool::Cut => Kind::Cut(s, s),
            Tool::Pen => Kind::Pen(vec![s]),
            Tool::Arrow => Kind::Arrow(vec![s]),
            Tool::Box => Kind::Box(s, s),
            Tool::Blur => Kind::Blur(s, s),
            // A press beside words that are being typed only ends them.
            Tool::Text if was_typing => return,
            Tool::Text => Kind::Text((s.0, s.1 - marks::text_size(self.thick(ctx)) / 2.0), String::new()),
            Tool::Number => { let n = self.photo.as_ref().map_or(1, |p| marks::next_number(&p.marks)); return self.made(Kind::Number(s, n), ctx); }
        };
        self.making = Some(Making { down: !matches!(kind, Kind::Text(..)), kind });
        ctx.redraw();
    }

    fn go_on(&mut self, x: f32, y: f32, ctx: &mut Ctx<Self>) {
        let (k, square) = (self.fit(ctx).0, ctx.modifiers.shift);
        let Some(s) = self.spot(x, y, ctx) else { return };
        let Some(Making { kind, down: true }) = &mut self.making else { return };
        match kind {
            Kind::Pen(way) | Kind::Arrow(way) => if way.last().is_none_or(|l| (l.0 - s.0).hypot(l.1 - s.1) * k > 1.5) { way.push(s); },
            Kind::Box(a, b) | Kind::Blur(a, b) | Kind::Cut(a, b) => *b = if square { let d = (s.0 - a.0).abs().max((s.1 - a.1).abs()); (a.0 + d.copysign(s.0 - a.0), a.1 + d.copysign(s.1 - a.1)) } else { s },
            _ => {}
        }
        ctx.redraw();
    }

    fn finish(&mut self, ctx: &mut Ctx<Self>) {
        if !self.making.as_ref().is_some_and(|m| m.down) { return; }
        let k = self.fit(ctx).0;
        let Some(Making { kind, .. }) = self.making.take() else { return };
        // A press alone makes a dot with the pen and nothing with the others.
        let enough = |a: Spot, b: Spot| (a.0 - b.0).abs() * k > 5.0 && (a.1 - b.1).abs() * k > 5.0;
        let good = match &kind {
            Kind::Arrow(way) => way.len() > 1 && (way[0].0 - way[way.len() - 1].0).hypot(way[0].1 - way[way.len() - 1].1) * k > 10.0,
            Kind::Box(a, b) | Kind::Blur(a, b) => enough(*a, *b),
            Kind::Cut(a, b) => enough(*a, *b) && self.photo.as_ref().is_some_and(|p| marks::inside(*a, *b, p.whole.width(), p.whole.height()).is_some()),
            _ => true,
        };
        // (nothing outlasts an earlier crop)
        let kind = match (kind, &self.photo) {
            (Kind::Cut(a, b), Some(p)) => { let (x, y, w, h) = p.cut; let hold = |s: Spot| (s.0.clamp(x as f32, (x + w) as f32), s.1.clamp(y as f32, (y + h) as f32)); Kind::Cut(hold(a), hold(b)) }
            (k, _) => k,
        };
        if good { self.made(kind, ctx); } else { ctx.redraw(); }
    }

    // Taking, opening and keeping.

    fn leave(&mut self, how: Leave, ctx: &mut Ctx<Self>) {
        if self.changed() { self.put_down(ctx); self.leaving = Some(how); return ctx.redraw(); }
        self.making = None;
        self.go(how, ctx);
    }

    fn go(&mut self, how: Leave, ctx: &mut Ctx<Self>) {
        match how { Leave::Close => ctx.close(), Leave::Take => self.count(ctx), Leave::Open(p) => self.open(p, ctx) }
    }

    fn count(&mut self, ctx: &mut Ctx<Self>) {
        self.turn += 1;
        let (turn, seconds) = (self.turn, [0, 3, 10][self.wait]);
        if seconds == 0 { return self.take(ctx); }
        self.counting = Some((seconds, turn));
        self.tick(turn, ctx);
    }

    fn tick(&mut self, turn: u64, ctx: &mut Ctx<Self>) {
        ctx.redraw();
        ctx.after(Duration::from_secs(1), move |a: &mut Self, ctx: &mut Ctx<Self>| {
            let Some((left, t)) = a.counting.filter(|c| c.1 == turn) else { return };
            if left > 1 { a.counting = Some((left - 1, t)); a.tick(turn, ctx); } else { a.counting = None; a.take(ctx); }
        });
    }

    /// Gets out of the way, and asks once it's gone.
    fn take(&mut self, ctx: &mut Ctx<Self>) {
        let path = ask::new_path(&ask::folder(), Mode::ALL[self.mode], &now().0);
        self.pending = Some(Pending { path, asked: Instant::now(), answered: false });
        self.message = None;
        ctx.hide();
        ctx.after(Duration::from_millis(350), |a: &mut Self, ctx: &mut Ctx<Self>| {
            let Some(p) = &mut a.pending else { return };
            p.asked = Instant::now();
            let _ = std::fs::remove_file(ask::status_path(&p.path));
            if let Err(e) = ask::ask(&p.path, Mode::ALL[a.mode]) { a.pending = None; a.back(ctx); return a.say(format!("It couldn't be taken: {e}"), true, ctx); }
            a.poll(ctx);
        });
    }

    fn back(&mut self, ctx: &mut Ctx<Self>) {
        ctx.show();
        ctx.after(Duration::from_millis(60), |a: &mut Self, ctx: &mut Ctx<Self>| a.show(ctx));
    }

    fn poll(&mut self, ctx: &mut Ctx<Self>) {
        let Some(p) = &mut self.pending else { return };
        let at = ask::status_path(&p.path);
        let what = ask::said(&std::fs::read_to_string(&at).unwrap_or_default(), p.asked.elapsed(), p.answered);
        if matches!(what, Said::Nothing | Said::Choosing) {
            p.answered |= what == Said::Choosing;
            return ctx.after(Duration::from_millis(120), |a: &mut Self, ctx: &mut Ctx<Self>| a.poll(ctx));
        }
        let _ = std::fs::remove_file(at);
        let path = self.pending.take().unwrap().path;
        self.back(ctx);
        match what {
            Said::Saved => { self.open(path, ctx); self.look(ctx); }
            Said::Error(e) => self.say(format!("It couldn't be taken: {e}"), true, ctx),
            _ => {}
        }
        ctx.redraw();
    }

    fn open(&mut self, path: PathBuf, ctx: &mut Ctx<Self>) {
        self.loading = true;
        self.making = None;
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let got = load(&path);
            let _ = sender.send(Box::new(move |a: &mut Self, ctx: &mut Ctx<Self>| {
                a.loading = false;
                match got {
                    Ok(img) => {
                        let (w, h) = img.dimensions();
                        ctx.set_title(ask::title(&path, &now().1));
                        a.photo = Some(Photo { path, sheet: Sheet::new(&img), whole: Arc::new(img), marks: Vec::new(), saved: 0, cut: (0, 0, w, h) });
                        (a.zoom, a.off) = (None, (0.0, 0.0));
                        a.show(ctx);
                    }
                    Err(e) => a.say(format!("It can't be opened: {e}"), true, ctx),
                }
                ctx.redraw();
            }));
        });
        ctx.redraw();
    }

    fn look(&mut self, ctx: &mut Ctx<Self>) {
        let (sender, scale) = (ctx.sender(), ctx.scale.max(1.0));
        std::thread::spawn(move || {
            let all: Vec<Small> = newest(&ask::folder(), 6).into_iter().filter_map(|path| {
                let img = load(&path).ok()?;
                let (w, h) = img.dimensions();
                // A long page shows its beginning.
                let part = image::imageops::crop_imm(&img, 0, 0, w, h.min(w)).to_image();
                let k = (340.0 * scale / w as f32).min(1.0);
                let small = image::imageops::thumbnail(&part, ((w as f32 * k) as u32).max(1), ((h.min(w) as f32 * k) as u32).max(1));
                let (sw, sh) = small.dimensions();
                let mut data = small.into_raw();
                for px in data.chunks_exact_mut(4).filter(|p| p[3] < 255) { let a = px[3] as u16; for v in &mut px[..3] { *v = (*v as u16 * a / 255) as u8; } }
                Some(Small { path, picture: Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(sw, sh)?)? })
            }).collect();
            let _ = sender.send(Box::new(move |a: &mut Self, ctx: &mut Ctx<Self>| { a.lately = all; ctx.redraw(); }));
        });
    }

    fn save(&mut self, ctx: &mut Ctx<Self>) {
        self.put_down(ctx);
        let Some(p) = &self.photo else { return };
        if self.busy { return; }
        self.busy = true;
        let (img, path, n, sender) = (p.sheet.picture(p.cut), p.path.clone(), p.marks.len(), ctx.sender());
        std::thread::spawn(move || {
            let done = write(&img, &path);
            let _ = sender.send(Box::new(move |a: &mut Self, ctx: &mut Ctx<Self>| {
                a.busy = false;
                match done {
                    Ok(()) => {
                        if let Some(p) = a.photo.as_mut().filter(|p| p.path == path) { p.saved = n; }
                        a.look(ctx);
                        match a.leaving.take() { Some(how) => a.go(how, ctx), None => a.say("Saved in Pictures › Screenshots", false, ctx) }
                    }
                    Err(e) => { a.leaving = None; a.say(format!("It isn't saved: {e}"), true, ctx); }
                }
                ctx.redraw();
            }));
        });
        ctx.redraw();
    }

    /// Does something with the picture as it's seen, away from the window's own thread.
    fn with<T: Send + 'static>(&mut self, work: impl FnOnce(RgbaImage) -> Result<T, String> + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Ctx<Self>) + Send + 'static, ctx: &mut Ctx<Self>) {
        self.put_down(ctx);
        let Some(p) = &self.photo else { return };
        self.busy = true;
        let (img, sender) = (p.sheet.picture(p.cut), ctx.sender());
        std::thread::spawn(move || {
            let done = work(img);
            let _ = sender.send(Box::new(move |a: &mut Self, ctx: &mut Ctx<Self>| { a.busy = false; match done { Ok(t) => then(a, t, ctx), Err(e) => a.say(e, true, ctx) } ctx.redraw(); }));
        });
        ctx.redraw();
    }

    fn act(&mut self, hit: Hit, ctx: &mut Ctx<Self>) {
        if !self.can(hit) { return; }
        match hit {
            Hit::Tool(t) => { self.put_down(ctx); self.tool = t; }
            Hit::Color(i) => self.color = i,
            Hit::Undo => self.undo(ctx),
            Hit::Words => self.with(|i| words(&i), |a, text, ctx| { let n = text.split_whitespace().count(); ctx.copy_text(text); a.say(if n == 1 { "1 word is copied".into() } else { format!("{n} words are copied") }, false, ctx); }, ctx),
            Hit::Copy => self.with(|i| png(&i), |a, bytes, ctx| { ctx.copy_data(vec![("image/png".into(), Arc::new(bytes))]); a.say("Copied", false, ctx); }, ctx),
            Hit::Save => self.save(ctx),
            Hit::Mode(i) => self.mode = i,
            Hit::Wait(i) => self.wait = i,
            Hit::Take if self.counting.is_some() => self.counting = None,
            Hit::Take => self.leave(Leave::Take, ctx),
            Hit::Folder => { let _ = std::fs::create_dir_all(ask::folder()); if let Err(e) = open_beside("brackhorn-files", &ask::folder()) { self.say(format!("The folder can't be opened: {e}"), true, ctx); } }
            Hit::Lately(i) => if let Some(s) = self.lately.get(i) { let p = s.path.clone(); self.leave(Leave::Open(p), ctx); },
            Hit::Keep => self.save(ctx),
            Hit::ThrowAway => if let Some(how) = self.leaving.take() { if let Some(p) = &mut self.photo { p.saved = p.marks.len(); } self.go(how, ctx); },
            Hit::Stay => self.leaving = None,
        }
        if matches!(hit, Hit::Tool(_) | Hit::Color(_) | Hit::Mode(_) | Hit::Wait(_)) {
            let tool = TOOLS.iter().position(|t| t.0 == self.tool);
            kept::save("screenshot", serde_json::json!({ "tool": tool, "color": self.color, "mode": self.mode, "wait": self.wait }));
        }
        ctx.redraw();
    }

    fn draw_making(&self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (Some(m), Some(p), Some(s)) = (&self.making, &self.photo, self.sight(ctx)) else { return };
        let (k, l, t) = self.fit(ctx);
        let to = |q: Spot| (l + (q.0 - p.cut.0 as f32) * k, t + (q.1 - p.cut.1 as f32) * k);
        let white = Color::rgba(1.0, 1.0, 1.0, 1.0);
        match &m.kind {
            Kind::Cut(a, b) => {
                let [x0, y0, x1, y1] = marks::sides(to(*a), to(*b));
                let (x0, x1) = (x0.clamp(s.x, s.x + s.w), x1.clamp(s.x, s.x + s.w));
                let (y0, y1) = (y0.clamp(s.y, s.y + s.h), y1.clamp(s.y, s.y + s.h));
                let dim = Color::rgba(0.02, 0.01, 0.03, 0.6);
                c.rounded_rect(s.x, s.y, s.w, y0 - s.y, 0.0, dim);
                c.rounded_rect(s.x, y1, s.w, s.y + s.h - y1, 0.0, dim);
                c.rounded_rect(s.x, y0, x0 - s.x, y1 - y0, 0.0, dim);
                c.rounded_rect(x1, y0, s.x + s.w - x1, y1 - y0, 0.0, dim);
                c.rounded_rect_outline(x0, y0, x1 - x0, y1 - y0, 0.0, 2.0, white);
            }
            Kind::Blur(a, b) => {
                let [x0, y0, x1, y1] = marks::sides(to(*a), to(*b));
                c.rounded_rect(x0, y0, x1 - x0, y1 - y0, 3.0, Color::rgba(0.5, 0.5, 0.53, 0.75));
                c.rounded_rect_outline(x0, y0, x1 - x0, y1 - y0, 3.0, 1.0, white);
            }
            kind => {
                let mark = Mark { kind: kind.clone(), color: COLORS[self.color], thick: self.thick(ctx) };
                marks::draw(c, &self.fonts, &mark, k, to);
                if let Kind::Text(at, words) = kind {
                    let (at, size) = (to(*at), marks::text_size(mark.thick) * k);
                    let lines: Vec<&str> = words.split('\n').collect();
                    let wide = lines.iter().map(|l| Canvas::text_width(&self.fonts, l, size, Weight::Medium)).fold(0.0, f32::max);
                    let last = Canvas::text_width(&self.fonts, lines[lines.len() - 1], size, Weight::Medium);
                    let (y, tall) = ((lines.len() - 1) as f32 * size * 1.25, lines.len() as f32 * size * 1.25);
                    c.rounded_rect_outline(at.0 - 8.0, at.1 - 6.0, wide.max(size) + 18.0, tall + 8.0, 5.0, 1.0, COLORS[self.color].with_alpha(0.55));
                    c.rounded_rect(at.0 + last + 2.0, at.1 + y, 2.0, size, 0.0, COLORS[self.color]);
                }
            }
        }
    }

    fn draw_hit(&self, c: &mut Canvas, hit: Hit, r: Rect) {
        let (f, p) = (&*self.fonts, &self.palette);
        let (can, hot) = (self.can(hit), self.hover == Some(hit) && self.can(hit));
        let fade = if can { 1.0 } else { 0.4 };
        let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        match hit {
            Hit::Tool(t) => {
                let on = self.tool == t;
                if on { c.rounded_rect(r.x, r.y, r.w, r.h, 9.0, p.primary_container); } else if hot { c.rounded_rect(r.x, r.y, r.w, r.h, 9.0, p.on_surface.with_alpha(0.08)); }
                tool_icon(c, f, t, cx, cy, if on { p.on_primary_container } else { p.on_surface });
            }
            Hit::Color(i) => {
                c.circle(cx, cy, 10.0, COLORS[i]);
                if i == 5 || (i == 4 && p.surface.contrasting_text() != COLORS[4]) { c.rounded_rect_outline(cx - 10.0, cy - 10.0, 20.0, 20.0, 10.0, 1.0, p.outline_variant); }
                if self.color == i { c.rounded_rect_outline(cx - 14.0, cy - 14.0, 28.0, 28.0, 14.0, 2.0, p.on_surface); } else if hot { c.rounded_rect_outline(cx - 13.0, cy - 13.0, 26.0, 26.0, 13.0, 1.0, p.on_surface_variant); }
            }
            Hit::Undo => { if hot { c.rounded_rect(r.x, r.y, r.w, r.h, 9.0, p.on_surface.with_alpha(0.08)); } c.symbol(Symbol::Undo, cx, cy, 17.0, p.on_surface.with_alpha(fade)); }
            Hit::Words | Hit::Copy | Hit::Stay | Hit::ThrowAway => {
                if hot { c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, p.on_surface.with_alpha(0.08)); }
                c.text(f, match hit { Hit::Words => "Copy the words", Hit::Copy => "Copy", Hit::Stay => "Go back", _ => "Throw away" }, cx, cy, 14.0, Weight::Medium, Align::Center, p.on_surface.with_alpha(fade));
            }
            Hit::Save | Hit::Keep | Hit::Take => {
                let (bg, fg) = p.accent_fill();
                c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, if hot { bg.layer(fg, 0.1) } else { bg }.with_alpha(fade));
                c.text(f, if hit == Hit::Take { self.take_word() } else { "Save" }, cx, cy, 14.5, Weight::Medium, Align::Center, fg.with_alpha(fade));
            }
            Hit::Folder => { c.text(f, "Open the folder", r.x + r.w - 6.0, cy, 14.5, Weight::Regular, Align::End, if hot { p.on_surface } else { p.on_surface_variant }); }
            Hit::Lately(i) => if let Some(s) = self.lately.get(i) {
                c.image_cover(&s.picture, r.x, r.y, r.w, r.h, 8.0);
                let here = self.photo.as_ref().is_some_and(|p| p.path == s.path);
                c.rounded_rect_outline(r.x, r.y, r.w, r.h, 8.0, if here || hot { 2.0 } else { 1.0 }, if here { p.primary_container } else if hot { p.on_surface_variant } else { p.outline_variant });
            },
            Hit::Mode(_) | Hit::Wait(_) => {}
        }
        if self.focus == Some(hit) && can { c.rounded_rect_outline(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0, 11.0, 2.0, p.on_surface); }
    }
}

fn tool_icon(c: &mut Canvas, f: &Fonts, t: Tool, x: f32, y: f32, k: Color) {
    let mut lines = |all: &[[f32; 4]], w: f32| for l in all { c.line(x + l[0], y + l[1], x + l[2], y + l[3], w, k); };
    match t {
        Tool::Cut => lines(&[[-7.0, -3.0, -7.0, -7.0], [-7.0, -7.0, -3.0, -7.0], [3.0, -7.0, 7.0, -7.0], [7.0, -7.0, 7.0, -3.0], [7.0, 3.0, 7.0, 7.0], [7.0, 7.0, 3.0, 7.0], [-3.0, 7.0, -7.0, 7.0], [-7.0, 7.0, -7.0, 3.0]], 1.6),
        Tool::Pen => lines(&[[-7.0, 7.0, -6.0, 2.5], [-6.0, 2.5, 3.5, -7.0], [3.5, -7.0, 7.0, -3.5], [7.0, -3.5, -2.5, 6.0], [-2.5, 6.0, -7.0, 7.0], [1.0, -4.5, 4.5, -1.0]], 1.6),
        Tool::Arrow => lines(&[[-6.5, 6.5, 6.0, -6.0], [-1.0, -6.5, 6.5, -6.5], [6.5, -6.5, 6.5, 1.0]], 2.0),
        Tool::Box => c.rounded_rect_outline(x - 8.5, y - 5.5, 17.0, 11.0, 2.0, 1.6, k),
        Tool::Text => lines(&[[-6.0, -7.0, 6.0, -7.0], [0.0, -7.0, 0.0, 7.0]], 2.0),
        Tool::Blur => for i in 0..4 { for j in 0..4 { c.rounded_rect(x - 8.0 + i as f32 * 4.0, y - 8.0 + j as f32 * 4.0, 4.0, 4.0, 0.0, k.with_alpha([0.9, 0.3, 0.6, 0.15][((i * 3 + j * 5) % 4) as usize])); } },
        Tool::Number => { c.rounded_rect_outline(x - 10.0, y - 10.0, 20.0, 20.0, 10.0, 1.6, k); c.text(f, "1", x, y, 13.0, Weight::Medium, Align::Center, k); }
    }
}

impl App for Screenshot {
    fn app_id(&self) -> &'static str { "brackhorn-screenshot" }
    fn title(&self) -> String { "Screenshot".into() }
    fn initial_size(&self) -> (u32, u32) { (1000, 830) }
    fn initial_size_within(&self, bounds: Option<(u32, u32)>, _: f32) -> (u32, u32) {
        let (w, h) = self.initial_size();
        bounds.map_or((w, h), |b| (w.min((b.0 as f32 * 0.94) as u32).max(760), h.min((b.1 as f32 * 0.92) as u32).max(440)))
    }
    fn min_size(&self) -> (u32, u32) { (760, 440) }
    fn palette_changed(&mut self, palette: AppPalette) { self.palette = palette; }
    fn started(&mut self, ctx: &mut Ctx<Self>) {
        self.look(ctx);
        if let Some(p) = self.open_first.take() { self.open(p, ctx); }
    }
    fn close_requested(&mut self, ctx: &mut Ctx<Self>) -> bool { self.leave(Leave::Close, ctx); false }
    fn resized(&mut self, ctx: &mut Ctx<Self>) { self.place(ctx); }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (w, h, p, f) = (ctx.width, ctx.height, &self.palette, &*self.fonts);
        let v = self.view(ctx);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        if let Some(s) = self.sight(ctx) { c.replace_rect(s.x, s.y, s.w, s.h, CLEAR); } else {
            let (one, two) = if self.loading { ("Opening it…", "") } else { ("Take a picture, or choose one from below", "Then you can cut it, draw on it, and hide what nobody should see") };
            c.text(f, one, w / 2.0, v.y + v.h / 2.0 - 12.0, 17.0, Weight::Medium, Align::Center, p.on_surface);
            c.text(f, two, w / 2.0, v.y + v.h / 2.0 + 14.0, 14.0, Weight::Regular, Align::Center, p.on_surface_variant);
        }
        self.draw_making(c, ctx);
        if let Some(text) = self.counting.map(|(n, _)| format!("In {n}")).or(self.message.as_ref().map(|m| m.0.clone())) {
            let text = Canvas::ellipsize(f, &text, 14.0, Weight::Medium, w - 80.0);
            let tw = Canvas::text_width(f, &text, 14.0, Weight::Medium) + 36.0;
            let (x, y) = ((w - tw) / 2.0, v.y + v.h - 52.0);
            c.shadow(x, y, tw, 38.0, 19.0, 6.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
            c.rounded_rect(x, y, tw, 38.0, 19.0, p.surface_container_highest);
            c.text(f, &text, w / 2.0, y + 19.0, 14.0, Weight::Medium, Align::Center, if self.message.as_ref().is_some_and(|m| m.1) && self.counting.is_none() { p.error } else { p.on_surface });
        }
        c.rounded_rect(0.0, 0.0, w, TOP, 0.0, p.surface_container);
        c.rounded_rect(0.0, TOP - 1.0, w, 1.0, 0.0, p.outline_variant);
        let low = h - LATELY - BAR;
        c.rounded_rect(0.0, low, w, h - low, 0.0, p.surface_container_low);
        c.rounded_rect(0.0, low, w, 1.0, 0.0, p.outline_variant);
        c.rounded_rect(0.0, low + BAR, w, 1.0, 0.0, p.outline_variant);
        let places = self.places(w, h);
        let hover = |of: fn(Hit) -> Option<usize>| self.hover.and_then(of);
        let sy = low + 14.0;
        seg::draw(c, f, p, 18.0, sy, 37.0, &Mode::NAMES, self.mode, hover(|h| if let Hit::Mode(i) = h { Some(i) } else { None }), self.can(Hit::Mode(0)));
        if let Some((_, r)) = places.iter().find(|(h, _)| *h == Hit::Wait(0)) {
            c.text(f, "Wait", r.x - 12.0, sy + 18.5, 15.0, Weight::Regular, Align::End, p.on_surface);
            seg::draw(c, f, p, r.x, sy, 37.0, &WAITS, self.wait, hover(|h| if let Hit::Wait(i) = h { Some(i) } else { None }), self.can(Hit::Wait(0)));
        }
        c.text(f, "Taken lately", 18.0, h - LATELY + 22.0, 15.0, Weight::Medium, Align::Start, p.on_surface);
        if self.lately.is_empty() { c.text(f, "Pictures you take are kept in Pictures › Screenshots.", 18.0, h - LATELY + 66.0, 14.0, Weight::Regular, Align::Start, p.on_surface_variant); }
        if self.leaving.is_some() {

            c.text(f, "Keep what you drew?", 18.0, TOP / 2.0, 15.0, Weight::Medium, Align::Start, p.on_surface);

        }
        for (hit, r) in places.iter().filter(|(h, _)| self.leaving.is_none() || !matches!(h, Hit::Tool(_) | Hit::Color(_))) { self.draw_hit(c, *hit, *r); }
        // What a tool is, under it.
        if let Some(Hit::Tool(t)) = self.hover && self.leaving.is_none() && self.making.is_none() && let Some((_, r)) = places.iter().find(|(h, _)| *h == Hit::Tool(t)) {
            let name = TOOLS.iter().find(|x| x.0 == t).unwrap().1;
            let tw = Canvas::text_width(f, name, 13.0, Weight::Regular) + 20.0;
            let x = (r.x + r.w / 2.0 - tw / 2.0).max(6.0);
            c.rounded_rect(x, TOP + 5.0, tw, 28.0, 7.0, p.surface_container_highest);
            c.text(f, name, x + tw / 2.0, TOP + 19.0, 13.0, Weight::Regular, Align::Center, p.on_surface);
        }
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let (ctrl, shift) = (ctx.modifiers.ctrl, ctx.modifiers.shift);
        if self.leaving.is_some() && matches!(e.keysym, Keysym::Escape) { return self.act(Hit::Stay, ctx); }
        match e.keysym {
            Keysym::z | Keysym::Z if ctrl => return self.act(Hit::Undo, ctx),
            Keysym::s | Keysym::S if ctrl => return self.act(if self.leaving.is_some() { Hit::Keep } else { Hit::Save }, ctx),
            Keysym::C if ctrl => return self.act(Hit::Words, ctx),
            Keysym::c if ctrl => return self.act(Hit::Copy, ctx),
            Keysym::v | Keysym::V if ctrl => return ctx.request_paste(),
            Keysym::_0 if ctrl => { self.zoom = None; self.place(ctx); return ctx.redraw(); }
            Keysym::plus | Keysym::equal | Keysym::KP_Add if ctrl => return self.zoom_by(1.25, ctx.width / 2.0, TOP + self.view(ctx).h / 2.0, ctx),
            Keysym::minus | Keysym::KP_Subtract if ctrl => return self.zoom_by(0.8, ctx.width / 2.0, TOP + self.view(ctx).h / 2.0, ctx),
            _ => {}
        }
        if let Some(Making { kind: Kind::Text(_, text), .. }) = &mut self.making && self.leaving.is_none() {
            match e.keysym {
                Keysym::Escape => self.making = None,
                Keysym::BackSpace => { text.pop(); }
                Keysym::Return | Keysym::KP_Enter if shift => text.push('\n'),
                Keysym::Return | Keysym::KP_Enter => self.put_down(ctx),
                _ => if let Some(t) = e.utf8.as_deref().filter(|t| !ctrl && !t.chars().any(char::is_control)) { text.push_str(t); },
            }
            return ctx.redraw();
        }
        match e.keysym {
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let all: Vec<Hit> = self.places(ctx.width, ctx.height).into_iter().map(|(h, _)| h).filter(|h| self.can(*h)).collect();
                if all.is_empty() { return; }
                let at = self.focus.and_then(|f| all.iter().position(|h| *h == f));
                let back = shift || e.keysym == Keysym::ISO_Left_Tab;
                self.focus = Some(all[match at { Some(i) if back => (i + all.len() - 1) % all.len(), Some(i) => (i + 1) % all.len(), None if back => all.len() - 1, None => 0 }]);
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => if let Some(h) = self.focus { self.act(h, ctx) } else if e.keysym != Keysym::space { self.act(if self.leaving.is_some() { Hit::Keep } else { Hit::Take }, ctx) },
            Keysym::Escape if self.counting.is_some() => self.counting = None,
            Keysym::Escape if self.making.is_some() => self.making = None,
            Keysym::Escape if self.focus.is_some() => self.focus = None,
            Keysym::Escape => self.leave(Leave::Close, ctx),
            Keysym::Down | Keysym::Up | Keysym::Page_Down | Keysym::Page_Up => {
                let by = if matches!(e.keysym, Keysym::Page_Down | Keysym::Page_Up) { self.view(ctx).h * 0.9 } else { 60.0 };
                self.off.1 += if matches!(e.keysym, Keysym::Down | Keysym::Page_Down) { by } else { -by };
                self.place(ctx);
            }
            k => if let Some(i) = [Keysym::_1, Keysym::_2, Keysym::_3, Keysym::_4, Keysym::_5, Keysym::_6, Keysym::_7].iter().position(|n| *n == k).filter(|_| !ctrl) { self.act(Hit::Tool(TOOLS[i].0), ctx); },
        }
        ctx.redraw();
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) {
        if let Some(Making { kind: Kind::Text(_, t), .. }) = &mut self.making { t.push_str(&text.replace("\r\n", "\n").replace('\t', " ")); ctx.redraw(); }
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        match ev {
            Pointer::Motion { x, y } => {
                if self.making.as_ref().is_some_and(|m| m.down) { return self.go_on(x, y, ctx); }
                let now = self.hit(x, y, ctx);
                if now != self.hover { self.hover = now; ctx.redraw(); }
            }
            Pointer::Press { x, y, button: BTN_LEFT } => {
                self.focus = None;
                self.pressed = self.hit(x, y, ctx);
                // A mark may begin a bit beside the picture, so its edge is easy to reach.
                if self.pressed.is_none() && self.leaving.is_none() && self.view(ctx).has(x, y) && self.sight(ctx).is_some_and(|s| Rect { x: s.x - 20.0, y: s.y - 20.0, w: s.w + 40.0, h: s.h + 40.0 }.has(x, y)) { self.begin(x, y, ctx); }
                ctx.redraw();
            }
            Pointer::Release { x, y, button: BTN_LEFT } => {
                if self.making.as_ref().is_some_and(|m| m.down) { self.go_on(x, y, ctx); return self.finish(ctx); }
                let up = self.hit(x, y, ctx);
                if let Some(h) = self.pressed.take().filter(|h| Some(*h) == up) { self.act(h, ctx); }
            }
            Pointer::Scroll { x, y, dx, dy, .. } if self.photo.is_some() && self.view(ctx).has(x, y) => {
                if ctx.modifiers.ctrl { return self.zoom_by(if dy < 0.0 { 1.12 } else { 1.0 / 1.12 }, x, y, ctx); }
                self.off = (self.off.0 + dx, self.off.1 + dy);
                self.place(ctx);
                ctx.redraw();
            }
            Pointer::Leave => { self.hover = None; ctx.redraw(); }
            _ => {}
        }
    }
}

impl Screenshot {
    /// What's under (x, y) stays there.
    fn zoom_by(&mut self, by: f32, x: f32, y: f32, ctx: &mut Ctx<Self>) {
        let Some(s) = self.spot(x, y, ctx) else { return };
        let k = (self.fit(ctx).0 * by).clamp(0.05, 16.0);
        self.zoom = Some(k);
        if let Some(p) = &self.photo {
            let (v, edge) = (self.view(ctx), 26.0_f32.min(self.view(ctx).h * 0.06));
            self.off = ((s.0 - p.cut.0 as f32) * k - (x - v.x) + edge, (s.1 - p.cut.1 as f32) * k - (y - v.y) + edge);
        }
        self.place(ctx);
        ctx.redraw();
    }
}

fn main() { brackhorn_app::run(Screenshot::new(std::env::args_os().nth(1).map(PathBuf::from).filter(|p| p.is_file()))); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_lies_over_anything_else_at_any_size() {
        let mut a = Screenshot::new(None);
        a.lately = (0..6).map(|i| Small { path: format!("/{i}").into(), picture: Pixmap::new(4, 4).unwrap() }).collect();
        for asks in [None, Some(Leave::Close)] {
            a.leaving = asks;
            for (w, h) in [(760.0, 440.0), (853.0, 533.0), (1000.0, 830.0), (2560.0, 1400.0)] {
                let all: Vec<_> = a.places(w, h).into_iter().filter(|(h, _)| a.leaving.is_none() || !matches!(h, Hit::Tool(_) | Hit::Color(_))).collect();
                for (i, (hit, r)) in all.iter().enumerate() {
                    assert!(r.x >= 0.0 && r.y >= 0.0 && r.x + r.w <= w && r.y + r.h <= h, "{hit:?} at {w} by {h}: {r:?}");
                    for (other, o) in &all[i + 1..] { assert!(r.x + r.w <= o.x + 0.5 || o.x + o.w <= r.x + 0.5 || r.y + r.h <= o.y || o.y + o.h <= r.y, "{hit:?} and {other:?} at {w} by {h}"); }
                }
            }
        }
    }

    #[test]
    fn what_can_be_pressed() {
        let mut a = Screenshot::new(None);
        assert!(!a.can(Hit::Save) && !a.can(Hit::Undo) && !a.can(Hit::Copy) && a.can(Hit::Take) && !a.can(Hit::Keep));
        let img = RgbaImage::from_pixel(300, 200, image::Rgba([9, 9, 9, 255]));
        a.photo = Some(Photo { path: "/a.png".into(), sheet: Sheet::new(&img), whole: Arc::new(img), marks: Vec::new(), saved: 0, cut: (0, 0, 300, 200) });
        assert!(a.can(Hit::Copy) && !a.can(Hit::Save));
        a.making = Some(Making { kind: Kind::Text((1.0, 1.0), "Be home".into()), down: false });
        assert!(a.can(Hit::Save) && a.can(Hit::Undo) && a.changed());
        a.leaving = Some(Leave::Close);
        assert!(a.can(Hit::Keep) && a.can(Hit::ThrowAway) && !a.can(Hit::Save) && !a.can(Hit::Take));
    }

    #[test]
    fn the_newest_come_first() {
        let d = std::env::temp_dir().join(format!("brackhorn-shots-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        for (i, n) in ["old.png", "new.jpg", ".hidden.png", "words.txt"].iter().enumerate() {
            let f = std::fs::File::create(d.join(n)).unwrap();
            f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 + i as u64)).unwrap();
        }
        assert_eq!(newest(&d, 6), [d.join("new.jpg"), d.join("old.png")]);
        assert!(newest(&d.join("nothing"), 6).is_empty());
        std::fs::remove_dir_all(d).unwrap();
    }
}
