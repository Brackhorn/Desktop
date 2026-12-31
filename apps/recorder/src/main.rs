//! Brackhorn Recorder: the screen, a window or a part of it, with the PC's sound and the microphone on tracks of their own;
//! voice memos; and keeping the last while, to save when something happened.

mod ask;

use std::{path::{Path, PathBuf}, process::{Command, Stdio}, sync::Arc, time::{Duration, Instant, SystemTime}};

use ask::{Chosen, Memo};
use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, Canvas, Color, Ctx, Fonts, KeyEvent, Keysym, Pointer, Symbol, Weight, desk, kept, seg};
use serde_json::{Value, json};
use tiny_skia::Pixmap;

const WHAT: [&str; 3] = ["Screen", "Window", "A part"];
const SOUND: [&str; 4] = ["PC", "Microphone", "Both", "None"];
const KEEP: [&str; 2] = ["MP4", "MKV"];
const GOOD: [&str; 3] = ["Small", "Good", "Best"];
const LONG: [&str; 4] = ["30 s", "1 min", "5 min", "10 min"];
const SECONDS: [u64; 4] = [30, 60, 300, 600];
const ALL: f32 = 806.0;
const EDGE: f32 = 26.0;
const ROW: f32 = 62.0;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Hit { Start, Pause, Stop, What(usize), Sound(usize), Keep(usize), Good(usize), Replay, Long(usize), Memo, Folder, Lately(usize) }

#[derive(Clone, Copy, Debug)]
struct Rect { x: f32, y: f32, w: f32, h: f32 }
impl Rect { fn has(self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h } }

/// What's being recorded, as the desktop says it.
#[derive(Default)]
struct Now { path: PathBuf, token: String, title: String, seconds: f64, bytes: u64, size: (u64, u64), fps: u64, paused: bool, asked: Option<Instant>, without: &'static str }

enum Doing { Nothing, Choosing { asked: Instant, answered: bool }, Counting { left: u32, start: Value, turn: u64 }, Recording(Now), Saving { path: PathBuf, since: Instant }, Memo(Memo), MemoSaving }

struct Small { path: PathBuf, name: String, picture: Option<Pixmap>, sound: bool }

struct Recorder {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    what: usize,
    sound: usize,
    keep: usize,
    good: usize,
    /// None until the desktop has said it.
    replay: Option<bool>,
    long: Option<usize>,
    setting: bool,
    doing: Doing,
    turn: u64,
    lately: Vec<Small>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    focus: Option<Hit>,
    scroll: f32,
    message: Option<(String, bool)>,
    closing: bool,
}

fn now() -> String { chrono::Local::now().format("%b %-d %-I.%M %p").to_string() }
fn clock(s: f64) -> String { let s = s as u64; if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{:02}:{:02}", s / 60, s % 60) } }
fn weight(b: u64) -> String { let mb = b as f64 / 1e6; if mb < 0.95 { format!("{:.0} KB", b as f64 / 1e3) } else if mb >= 1000.0 { format!("{:.1} GB", mb / 1000.0) } else if mb >= 10.0 { format!("{mb:.0} MB") } else { format!("{mb:.1} MB") } }

fn said(n: &Now) -> String {
    let name = if n.title.is_empty() { "The screen" } else { &n.title };
    if n.size.0 == 0 { return name.into(); }
    format!("{name}, {} × {}, {} a second, {}{}", n.size.0, n.size.1, n.fps, weight(n.bytes), n.without)
}

fn newest(folder: &Path, most: usize) -> Vec<PathBuf> {
    let mut all: Vec<(SystemTime, PathBuf)> = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| ["mp4", "mkv", "webm", "m4a"].iter().any(|k| e.eq_ignore_ascii_case(k))) && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p))).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().take(most).map(|(_, p)| p).collect()
}

/// "Last minute, Dec 31 9.12 PM" is said as "Last minute, 9:12 PM" today.
fn shown(path: &Path, today: &str) -> String {
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let Some((what, when)) = stem.rsplit_once(", ").filter(|(_, w)| w.ends_with('M') || w.contains("AM ") || w.contains("PM ")) else { return stem };
    format!("{what}, {}", when.strip_prefix(today).map(str::trim_start).unwrap_or(when).replacen('.', ":", 1))
}

fn picture_of(path: &Path) -> Option<Pixmap> {
    let take = |at: &str| -> Option<Vec<u8>> {
        let out = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-ss", at, "-i"]).arg(path).args(["-frames:v", "1", "-vf", "scale=480:-2", "-f", "image2pipe", "-c:v", "png", "-"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        (!out.stdout.is_empty()).then_some(out.stdout)
    };
    let img = image::load_from_memory(&take("1").or_else(|| take("0"))?).ok()?.into_rgba8();
    let (w, h) = img.dimensions();
    Pixmap::from_vec(img.into_raw(), tiny_skia::IntSize::from_wh(w, h)?)
}

fn open(what: &Path, with: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let app = exe.parent().map(|d| d.join(with)).filter(|p| p.is_file()).unwrap_or_else(|| with.into());
    let mut child = Command::new(app).arg(what).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    std::thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}

impl Recorder {
    fn new() -> Self {
        let k = kept::load("recorder");
        Recorder {
            palette: AppPalette::load(), fonts: brackhorn_app::fonts(), what: kept::choice(&k, "what", 3, 0), sound: kept::choice(&k, "sound", 4, 0), keep: kept::choice(&k, "keep", 2, 0), good: kept::choice(&k, "good", 3, 1),
            replay: None, long: None, setting: false, doing: Doing::Nothing, turn: 0, lately: Vec::new(), hover: None, pressed: None, focus: None, scroll: 0.0, message: None, closing: false,
        }
    }

    fn idle(&self) -> bool { matches!(self.doing, Doing::Nothing) }

    fn can(&self, hit: Hit) -> bool {
        match hit {
            Hit::Start => self.idle(),
            Hit::Pause => matches!(self.doing, Doing::Recording(_) | Doing::Memo(_)),
            Hit::Stop => matches!(self.doing, Doing::Recording(_) | Doing::Memo(_) | Doing::Counting { .. }),
            Hit::What(_) | Hit::Sound(_) | Hit::Keep(_) | Hit::Good(_) | Hit::Memo => self.idle(),
            Hit::Replay => self.replay.is_some() && !self.setting,
            Hit::Long(_) => self.replay == Some(true) && !self.setting,
            Hit::Folder | Hit::Lately(_) => true,
        }
    }

    /// The rows from the top on: what they say, and what's at their end.
    fn rows(&self) -> [(&'static str, &'static str); 7] {
        [("What", if self.what == 0 { "The screen the pointer is on" } else { "Choose it with the mouse when you start" }), ("Sound", if self.sound == 2 { "Each on a track of its own" } else { "" }),
         ("Keep it as", if self.keep == 0 { "MP4 opens everywhere" } else { "MKV holds up better when the power goes" }), ("How good", ""),
         ("Instant replay", "Always keeps the last while in memory. Windows key, Alt and R saves it."), ("How long", ""), ("Only the microphone", "A voice memo, without a picture")]
    }

    fn button_w(&self, text: &str) -> f32 { (Canvas::text_width(&self.fonts, text, 15.0, Weight::Medium) + 40.0).round() }

    fn places(&self, w: f32) -> Vec<(Hit, Rect)> {
        let mut all = Vec::new();
        let (left, right) = self.edges(w);
        let top = -self.scroll;
        let mut end = right - 20.0;
        let mut put = |hit, bw: f32| { end -= bw; all.push((hit, Rect { x: end, y: top + 50.0, w: bw, h: 37.0 })); end -= 12.0; };
        match &self.doing {
            Doing::Nothing | Doing::Choosing { .. } => put(Hit::Start, self.button_w("Start")),
            Doing::Counting { .. } => put(Hit::Stop, self.button_w("Don't")),
            Doing::Saving { .. } | Doing::MemoSaving => {}
            _ => { put(Hit::Stop, self.button_w("Stop")); put(Hit::Pause, self.button_w("Go on") + 16.0); }
        }
        let y = |i: usize| top + 131.0 + i as f32 * ROW + 12.0;
        let mut segs = |i: usize, names: &[&str], of: fn(usize) -> Hit| {
            let mut x = right - seg::width(&self.fonts, names);
            for (n, sw) in seg::widths(&self.fonts, names).into_iter().enumerate() { all.push((of(n), Rect { x, y: y(i), w: sw, h: 37.0 })); x += sw; }
        };
        segs(0, &WHAT, Hit::What); segs(1, &SOUND, Hit::Sound); segs(2, &KEEP, Hit::Keep); segs(3, &GOOD, Hit::Good); segs(5, &LONG, Hit::Long);
        all.push((Hit::Replay, Rect { x: right - 52.0, y: y(4) + 2.0, w: 52.0, h: 32.0 }));
        let bw = self.button_w("Record");
        all.push((Hit::Memo, Rect { x: right - bw, y: y(6), w: bw, h: 37.0 }));
        let low = top + 131.0 + 7.0 * ROW + 22.0;
        let fw = Canvas::text_width(&self.fonts, "Videos › Recordings", 14.5, Weight::Regular) + 8.0;
        all.push((Hit::Folder, Rect { x: right - fw, y: low, w: fw, h: 28.0 }));
        let each = (right - left - 24.0) / 3.0;
        for i in 0..self.lately.len() { all.push((Hit::Lately(i), Rect { x: left + i as f32 * (each + 12.0), y: low + 36.0, w: each, h: 114.0 })); }
        all
    }

    /// It doesn't get wider than reads well.
    fn edges(&self, w: f32) -> (f32, f32) { let wide = (w - EDGE * 2.0).min(820.0); ((w - wide) / 2.0, (w + wide) / 2.0) }

    fn hold(&mut self, ctx: &Ctx<Self>) { self.scroll = self.scroll.clamp(0.0, (ALL - ctx.height).max(0.0)); }
    fn hit(&self, x: f32, y: f32, ctx: &Ctx<Self>) -> Option<Hit> { self.places(ctx.width).into_iter().find(|(h, r)| r.has(x, y) && self.can(*h)).map(|(h, _)| h) }

    fn keep_choices(&self) { kept::save("recorder", json!({ "what": self.what, "sound": self.sound, "keep": self.keep, "good": self.good })); }

    // Recording.

    fn start(&mut self, ctx: &mut Ctx<Self>) {
        self.message = None;
        if self.what == 0 { return self.count(json!({ "what": "screen", "title": "" }), "Screen", ctx); }
        self.doing = Doing::Choosing { asked: Instant::now(), answered: false };
        ctx.hide();
        ctx.after(Duration::from_millis(350), |a: &mut Self, ctx: &mut Ctx<Self>| {
            if let Err(e) = ask::choose(a.what == 1) { ctx.show(); return a.wrong(e, ctx); }
            a.doing = Doing::Choosing { asked: Instant::now(), answered: false };
            a.choose(ctx);
        });
    }

    fn choose(&mut self, ctx: &mut Ctx<Self>) {
        let Doing::Choosing { asked, answered } = &mut self.doing else { return };
        match ask::chosen() {
            Chosen::Waiting(yes) => {
                *answered |= yes;
                if !*answered && asked.elapsed() > Duration::from_secs(10) { ctx.show(); return self.wrong("The desktop doesn't answer. Try it again.".into(), ctx); }
                ctx.after(Duration::from_millis(120), |a: &mut Self, ctx: &mut Ctx<Self>| a.choose(ctx));
            }
            Chosen::Not => { ctx.show(); self.doing = Doing::Nothing; ctx.redraw(); }
            Chosen::Wrong(e) => { ctx.show(); self.wrong(e, ctx); }
            Chosen::This { place, window, title } => {
                ctx.show();
                if self.what == 1 { let Some(id) = window else { return self.wrong("That window isn't open any more".into(), ctx) }; self.count(json!({ "what": "window", "window": id, "title": title }), "Window", ctx); }
                else { self.count(json!({ "what": "part", "part": place, "title": "Part of the screen" }), "Part of the screen", ctx); }
            }
        }
    }

    fn wrong(&mut self, why: String, ctx: &mut Ctx<Self>) {
        self.doing = Doing::Nothing;
        self.message = Some((why, true));
        if self.closing { ctx.close(); }
        ctx.redraw();
    }

    /// Three, two, one.
    fn count(&mut self, mut start: Value, kind: &str, ctx: &mut Ctx<Self>) {
        let title = start["title"].as_str().unwrap_or_default().to_string();
        let name = ask::name(if kind == "Window" { &title } else { "" }, kind, &now());
        let path = ask::free(&ask::folder(), &name, ["mp4", "mkv"][self.keep]);
        let token = format!("{}-{}", std::process::id(), SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_nanos());
        for (k, v) in [("command", json!("start")), ("path", json!(path)), ("token", json!(token)), ("pid", json!(std::process::id())), ("fps", json!(if self.good == 0 { 30 } else { 60 })),
            ("quality", json!(["small", "good", "best"][self.good])), ("audio", json!(["pc", "microphone", "both", "none"][self.sound]))] { start[k] = v; }
        self.turn += 1;
        self.doing = Doing::Counting { left: 3, start, turn: self.turn };
        self.tick(self.turn, ctx);
    }

    fn tick(&mut self, at: u64, ctx: &mut Ctx<Self>) {
        ctx.redraw();
        ctx.after(Duration::from_secs(1), move |a: &mut Self, ctx: &mut Ctx<Self>| {
            let Doing::Counting { left, start, turn } = &mut a.doing else { return };
            if *turn != at { return; }
            *left -= 1;
            if *left > 0 { return a.tick(at, ctx); }
            let mut start = std::mem::take(start);
            // What isn't there isn't recorded, and it says so.
            let (pc, mic) = (matches!(start["audio"].as_str(), Some("pc" | "both")), matches!(start["audio"].as_str(), Some("microphone" | "both")));
            let (has_pc, has_mic) = (pc && ask::there("sink"), mic && ask::there("source"));
            let without = match (pc && !has_pc, mic && !has_mic) { (true, true) => ". There's no sound here", (true, false) => ". Nothing here plays sound", (false, true) => ". There's no microphone", _ => "" };
            start["audio"] = json!(match (has_pc, has_mic) { (true, true) => "both", (true, false) => "pc", (false, true) => "microphone", _ => "none" });
            if let Err(e) = ask::recorder(&start) { return a.wrong(e, ctx); }
            let word = |k: &str| start[k].as_str().unwrap_or_default().to_string();
            a.doing = Doing::Recording(Now { path: word("path").into(), token: word("token"), title: word("title"), asked: Some(Instant::now()), without, ..Now::default() });
            a.follow(ctx);
        });
    }

    fn follow(&mut self, ctx: &mut Ctx<Self>) {
        let path = match &self.doing { Doing::Recording(n) => n.path.clone(), Doing::Saving { path, .. } => path.clone(), _ => return };
        let status = ask::status(&path);
        match status.as_ref().and_then(|s| s["state"].as_str()) {
            Some("saved") => { let _ = std::fs::remove_file(ask::status_path(&path)); self.done(&path, ctx); return; }
            Some("error") => { let _ = std::fs::remove_file(ask::status_path(&path)); let why = status.unwrap()["message"].as_str().unwrap_or("It didn't work").to_string(); return self.wrong(why, ctx); }
            Some("saving") => if !matches!(self.doing, Doing::Saving { .. }) { self.doing = Doing::Saving { path, since: Instant::now() }; },
            Some(state) => if let (Doing::Recording(n), Some(s)) = (&mut self.doing, &status) {
                let num = |k: &str| s[k].as_u64().unwrap_or(0);
                (n.seconds, n.bytes, n.size, n.fps, n.paused, n.asked) = (s["seconds"].as_f64().unwrap_or(0.0), num("bytes"), (num("width"), num("height")), num("fps"), state == "paused", None);
            },
            None => if let Doing::Recording(Now { asked: Some(t), .. }) = &self.doing && t.elapsed() > Duration::from_secs(8) { return self.wrong("The desktop doesn't answer. Try it again.".into(), ctx); },
        }
        if let Doing::Saving { since, .. } = &self.doing && since.elapsed() > Duration::from_secs(600) { return self.wrong("It's taking too long. It may still show up in Videos › Recordings.".into(), ctx); }
        ctx.redraw();
        ctx.after(Duration::from_millis(250), |a: &mut Self, ctx: &mut Ctx<Self>| a.follow(ctx));
    }

    fn done(&mut self, path: &Path, ctx: &mut Ctx<Self>) {
        self.doing = Doing::Nothing;
        self.message = Some((format!("Saved: {}", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), false));
        self.look(ctx);
        if self.closing { ctx.close(); }
        ctx.redraw();
    }

    fn stop(&mut self, ctx: &mut Ctx<Self>) {
        match std::mem::replace(&mut self.doing, Doing::Nothing) {
            Doing::Recording(n) => {
                let sent = ask::recorder(&json!({ "command": "stop", "token": n.token }));
                self.doing = Doing::Saving { path: n.path, since: Instant::now() };
                if let Err(e) = sent { self.wrong(e, ctx); }
            }
            Doing::Memo(m) => {
                self.doing = Doing::MemoSaving;
                let sender = ctx.sender();
                std::thread::spawn(move || {
                    let done = m.finish();
                    let _ = sender.send(Box::new(move |a: &mut Self, ctx: &mut Ctx<Self>| match done { Ok(p) => a.done(&p, ctx), Err(e) => a.wrong(e, ctx) }));
                });
            }
            Doing::Counting { .. } => {}
            other => self.doing = other,
        }
        ctx.redraw();
    }

    fn pause(&mut self, ctx: &mut Ctx<Self>) {
        let mut wrong = None;
        match &mut self.doing {
            Doing::Recording(n) => { n.paused = !n.paused; wrong = ask::recorder(&json!({ "command": if n.paused { "pause" } else { "go-on" }, "token": n.token })).err(); }
            Doing::Memo(m) => if m.paused() { wrong = m.go_on().err(); } else { m.pause(); },
            _ => {}
        }
        if let Some(e) = wrong { self.message = Some((e, true)); }
        ctx.redraw();
    }

    fn memo(&mut self, ctx: &mut Ctx<Self>) {
        self.message = None;
        let to = ask::folder();
        if !ask::there("source") { return self.wrong("There's no microphone here. Plug one in, or choose one in Settings › Sound.".into(), ctx); }
        let begun = std::fs::create_dir_all(&to).map_err(|e| e.to_string()).and_then(|_| Memo::begin(ask::free(&to, &format!("Voice memo, {}", now()), "m4a")));
        match begun { Ok(m) => { self.doing = Doing::Memo(m); self.listen(ctx); } Err(e) => self.wrong(e, ctx) }
    }

    fn listen(&mut self, ctx: &mut Ctx<Self>) {
        let Doing::Memo(m) = &mut self.doing else { return };
        if m.broke() { return self.stop(ctx); }
        ctx.redraw();
        ctx.after(Duration::from_millis(250), |a: &mut Self, ctx: &mut Ctx<Self>| a.listen(ctx));
    }

    // Instant replay is the desktop's: it goes on when this is closed.

    fn ask_replay(&mut self, set: Option<(&'static str, Value)>, ctx: &mut Ctx<Self>) {
        self.setting = true;
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let wrong = set.and_then(|(what, to)| desk::set_to(what, to).err());
            let is = desk::now();
            let _ = sender.send(Box::new(move |a: &mut Self, ctx: &mut Ctx<Self>| {
                a.setting = false;
                let r = is.as_ref().map(|v| &v["replay"]);
                a.replay = r.and_then(|r| r["on"].as_bool());
                a.long = r.and_then(|r| r["seconds"].as_u64()).and_then(|s| SECONDS.iter().position(|x| *x == s));
                if let Some(e) = wrong { a.message = Some((e, true)); }
                ctx.redraw();
            }));
        });
    }

    fn look(&mut self, ctx: &mut Ctx<Self>) {
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let today = chrono::Local::now().format("%b %-d").to_string();
            let all: Vec<Small> = newest(&ask::folder(), 3).into_iter().map(|path| { let sound = path.extension().is_some_and(|e| e == "m4a"); Small { name: shown(&path, &today), picture: if sound { None } else { picture_of(&path) }, sound, path } }).collect();
            let _ = sender.send(Box::new(move |a: &mut Self, ctx: &mut Ctx<Self>| { a.lately = all; ctx.redraw(); }));
        });
    }

    fn act(&mut self, hit: Hit, ctx: &mut Ctx<Self>) {
        if !self.can(hit) { return; }
        match hit {
            Hit::Start => self.start(ctx),
            Hit::Pause => self.pause(ctx),
            Hit::Stop => self.stop(ctx),
            Hit::What(i) => { self.what = i; self.keep_choices(); }
            Hit::Sound(i) => { self.sound = i; self.keep_choices(); }
            Hit::Keep(i) => { self.keep = i; self.keep_choices(); }
            Hit::Good(i) => { self.good = i; self.keep_choices(); }
            Hit::Replay => { let on = self.replay != Some(true); self.replay = Some(on); self.ask_replay(Some(("replay", json!(on))), ctx); }
            Hit::Long(i) => { self.long = Some(i); self.ask_replay(Some(("replay-seconds", json!(SECONDS[i]))), ctx); }
            Hit::Memo => self.memo(ctx),
            Hit::Folder => { let _ = std::fs::create_dir_all(ask::folder()); if let Err(e) = open(&ask::folder(), "brackhorn-files") { self.message = Some((format!("The folder can't be opened: {e}"), true)); } }
            Hit::Lately(i) => if let Some(s) = self.lately.get(i) && let Err(e) = open(&s.path, if s.sound { "xdg-open" } else { "brackhorn-videos" }) { self.message = Some((format!("It can't be opened: {e}"), true)); },
        }
        ctx.redraw();
    }

    fn card(&self) -> (String, String, bool) {
        let wait = |t: &str| ("00:00".to_string(), t.to_string(), false);
        match &self.doing {
            Doing::Nothing => match &self.message { Some((m, _)) => wait(m), None => wait("It counts to three before it starts") },
            Doing::Choosing { .. } => wait("Choose it with the mouse"),
            Doing::Counting { left, start, .. } => (format!("In {left}"), Some(start["title"].as_str().unwrap_or_default()).filter(|t| !t.is_empty()).unwrap_or("The screen").into(), false),
            Doing::Recording(n) => (clock(n.seconds), if n.paused { format!("Paused. {}", said(n)) } else { said(n) }, !n.paused),
            Doing::Saving { .. } | Doing::MemoSaving => wait("Saving it…"),
            Doing::Memo(m) => (clock(m.seconds()), format!("{}Voice memo, {}", if m.paused() { "Paused. " } else { "" }, weight(m.bytes())), !m.paused()),
        }
    }
}

impl App for Recorder {
    fn app_id(&self) -> &'static str { "brackhorn-recorder" }
    fn title(&self) -> String { "Recorder".into() }
    fn initial_size(&self) -> (u32, u32) { (660, ALL as u32) }
    fn initial_size_within(&self, bounds: Option<(u32, u32)>, _: f32) -> (u32, u32) { bounds.map_or((660, ALL as u32), |b| (660, (ALL as u32).min((b.1 as f32 * 0.92) as u32).max(360))) }
    fn min_size(&self) -> (u32, u32) { (620, 360) }
    fn palette_changed(&mut self, palette: AppPalette) { self.palette = palette; }
    fn started(&mut self, ctx: &mut Ctx<Self>) { self.look(ctx); self.ask_replay(None, ctx); }
    fn resized(&mut self, ctx: &mut Ctx<Self>) { self.hold(ctx); }
    /// What's being recorded is saved before it closes.
    fn close_requested(&mut self, ctx: &mut Ctx<Self>) -> bool {
        match self.doing { Doing::Recording(_) | Doing::Memo(_) => { self.closing = true; self.stop(ctx); false } Doing::Saving { .. } | Doing::MemoSaving => { self.closing = true; false } _ => true }
    }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (w, h, p, f) = (ctx.width, ctx.height, &self.palette, &*self.fonts);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        let (left, right) = self.edges(w);
        let top = -self.scroll;
        let places = self.places(w);
        c.rounded_rect(left, top + 22.0, right - left, 92.0, 14.0, p.surface_container);
        let (time, text, live) = self.card();
        let red = Color::rgba(0.898, 0.282, 0.302, 1.0);
        if live { c.circle(left + 28.0, top + 68.0, 14.0, red.with_alpha(0.28)); }
        c.circle(left + 28.0, top + 68.0, 8.0, if live { red } else { p.outline });
        c.text(f, &time, left + 54.0, top + 59.0, 31.0, Weight::Medium, Align::Start, p.on_surface);
        let room = places.iter().filter(|(h, _)| matches!(h, Hit::Start | Hit::Pause | Hit::Stop)).map(|(_, r)| r.x).fold(right - 14.0, f32::min) - left - 68.0;
        let wrong = self.idle() && self.message.as_ref().is_some_and(|m| m.1);
        let lines = Canvas::wrap(f, &text, 13.5, Weight::Regular, room, 2);
        for (i, l) in lines.iter().enumerate() { c.text(f, l, left + 54.0, top + if lines.len() > 1 { 82.0 } else { 86.0 } + i as f32 * 16.0, 13.5, Weight::Regular, Align::Start, if wrong { p.error } else { p.on_surface_variant }); }
        for (i, (name, more)) in self.rows().iter().enumerate() {
            let y = top + 131.0 + i as f32 * ROW;
            c.rounded_rect(left, y, right - left, 1.0, 0.0, p.outline_variant.with_alpha(0.6));
            c.text(f, name, left, y + if more.is_empty() { 31.0 } else { 23.0 }, 15.0, Weight::Medium, Align::Start, p.on_surface);
            c.text(f, more, left, y + 41.5, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
        }
        let hover = |of: fn(Hit) -> Option<usize>| self.hover.and_then(of);
        let place = |hit: Hit| places.iter().find(|(h, _)| *h == hit).map(|(_, r)| *r).unwrap();
        let mut row = |hit: Hit, names: &[&str], on: usize, over: Option<usize>| { let r = place(hit); seg::draw(c, f, p, r.x, r.y, r.h, names, on, over, self.can(hit)); };
        row(Hit::What(0), &WHAT, self.what, hover(|h| if let Hit::What(i) = h { Some(i) } else { None }));
        row(Hit::Sound(0), &SOUND, self.sound, hover(|h| if let Hit::Sound(i) = h { Some(i) } else { None }));
        row(Hit::Keep(0), &KEEP, self.keep, hover(|h| if let Hit::Keep(i) = h { Some(i) } else { None }));
        row(Hit::Good(0), &GOOD, self.good, hover(|h| if let Hit::Good(i) = h { Some(i) } else { None }));
        row(Hit::Long(0), &LONG, self.long.unwrap_or(usize::MAX), hover(|h| if let Hit::Long(i) = h { Some(i) } else { None }));
        let r = place(Hit::Replay);
        c.toggle(r.x, r.y, self.replay == Some(true), self.replay.is_some(), self.hover == Some(Hit::Replay), p.controls());
        for (hit, r) in &places {
            let (can, hot) = (self.can(*hit), self.hover == Some(*hit));
            let fade = if can { 1.0 } else { 0.4 };
            let (accent, on) = p.accent_fill();
            let button = match hit {
                Hit::Start => Some(("Start", accent, on)),
                Hit::Stop => Some((if matches!(self.doing, Doing::Counting { .. }) { "Don't" } else { "Stop" }, accent, on)),
                Hit::Pause => Some((if matches!(&self.doing, Doing::Recording(Now { paused: true, .. })) || matches!(&self.doing, Doing::Memo(m) if m.paused()) { "Go on" } else { "Pause" }, p.surface_container_highest, p.on_surface)),
                Hit::Memo => Some(("Record", p.surface_container_highest, p.on_surface)),
                _ => None,
            };
            if let Some((name, bg, fg)) = button {
                c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, if hot { bg.layer(fg, 0.1) } else { bg }.with_alpha(fade));
                let (mut cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                if name == "Pause" { cx += 8.0; let x = cx - Canvas::text_width(f, name, 15.0, Weight::Medium) / 2.0 - 13.0; c.rounded_rect(x, cy - 5.0, 3.0, 10.0, 0.5, fg); c.rounded_rect(x + 5.0, cy - 5.0, 3.0, 10.0, 0.5, fg); }
                c.text(f, name, cx, cy, 15.0, Weight::Medium, Align::Center, fg.with_alpha(fade));
            }
            match hit {
                Hit::Folder => { c.text(f, "Recorded lately", left, r.y + 14.0, 15.0, Weight::Medium, Align::Start, p.on_surface); c.text(f, "Videos › Recordings", right, r.y + 14.0, 14.5, Weight::Regular, Align::End, if hot { p.on_surface } else { p.on_surface_variant }); if self.lately.is_empty() { c.text(f, "What you record is kept there.", left, r.y + 52.0, 14.0, Weight::Regular, Align::Start, p.on_surface_variant); } }
                Hit::Lately(i) => if let Some(s) = self.lately.get(*i) {
                    c.rounded_rect(r.x, r.y, r.w, 88.0, 9.0, p.surface_container_highest);
                    if let Some(pic) = &s.picture { c.image_cover(pic, r.x, r.y, r.w, 88.0, 9.0); c.circle(r.x + r.w / 2.0, r.y + 44.0, 18.0, Color::rgba(0.0, 0.0, 0.0, 0.38)); }
                    c.symbol(if s.sound { Symbol::Music } else { Symbol::Play }, r.x + r.w / 2.0, r.y + 44.0, 22.0, if s.picture.is_some() { Color::rgba(1.0, 1.0, 1.0, 0.95) } else { p.on_surface });
                    if hot { c.rounded_rect_outline(r.x, r.y, r.w, 88.0, 9.0, 2.0, p.on_surface_variant); }
                    c.text(f, &Canvas::ellipsize(f, &s.name, 13.0, Weight::Medium, r.w), r.x, r.y + 102.0, 13.0, Weight::Medium, Align::Start, p.on_surface);
                },
                _ => {}
            }
            if self.focus == Some(*hit) && can { c.rounded_rect_outline(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0, 13.0, 2.0, p.on_surface); }
        }
        if ALL > h { let tall = (h * h / ALL).max(40.0); c.rounded_rect(w - 7.0, 2.0 + (h - tall - 4.0) * self.scroll / (ALL - h), 4.0, tall, 2.0, p.outline.with_alpha(0.7)); }
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        match e.keysym {
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let all: Vec<(Hit, Rect)> = self.places(ctx.width).into_iter().filter(|(h, _)| self.can(*h)).collect();
                if all.is_empty() { return; }
                let back = ctx.modifiers.shift || e.keysym == Keysym::ISO_Left_Tab;
                let at = self.focus.and_then(|f| all.iter().position(|(h, _)| *h == f));
                let (hit, r) = all[match at { Some(i) if back => (i + all.len() - 1) % all.len(), Some(i) => (i + 1) % all.len(), None if back => all.len() - 1, None => 0 }];
                self.focus = Some(hit);
                // (it's brought into sight)
                if r.y < 12.0 { self.scroll += r.y - 12.0; } else if r.y + r.h > ctx.height - 12.0 { self.scroll += r.y + r.h - ctx.height + 12.0; }
                self.hold(ctx);
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => { let h = self.focus.unwrap_or(if self.idle() { Hit::Start } else { Hit::Stop }); self.act(h, ctx); }
            Keysym::p | Keysym::P => self.act(Hit::Pause, ctx),
            Keysym::Escape if self.focus.is_some() => self.focus = None,
            Keysym::Escape if matches!(self.doing, Doing::Counting { .. }) => self.stop(ctx),
            Keysym::Escape if self.idle() => ctx.close(),
            Keysym::Down | Keysym::Page_Down => { self.scroll += 80.0; self.hold(ctx); }
            Keysym::Up | Keysym::Page_Up => { self.scroll -= 80.0; self.hold(ctx); }
            _ => {}
        }
        ctx.redraw();
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        match ev {
            Pointer::Motion { x, y } => { let now = self.hit(x, y, ctx); if now == self.hover { return; } self.hover = now; }
            Pointer::Press { x, y, button: BTN_LEFT } => { self.focus = None; self.pressed = self.hit(x, y, ctx); }
            Pointer::Release { x, y, button: BTN_LEFT } => { let up = self.hit(x, y, ctx); if let Some(h) = self.pressed.take().filter(|h| Some(*h) == up) { self.act(h, ctx); } }
            Pointer::Scroll { dy, .. } => { self.scroll += dy; self.hold(ctx); }
            Pointer::Leave => self.hover = None,
            _ => {}
        }
        ctx.redraw();
    }
}

fn main() { brackhorn_app::run(Recorder::new()); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_lies_over_anything_else() {
        let mut a = Recorder::new();
        a.lately = (0..3).map(|i| Small { path: format!("/{i}").into(), name: "Red Road".into(), picture: None, sound: false }).collect();
        for doing in [Doing::Nothing, Doing::Recording(Now::default()), Doing::Saving { path: "/".into(), since: Instant::now() }] {
            a.doing = doing;
            for w in [620.0, 660.0, 1600.0] {
                let all = a.places(w);
                for (i, (hit, r)) in all.iter().enumerate() {
                    assert!(r.x >= 0.0 && r.x + r.w <= w && r.y + r.h <= ALL, "{hit:?} at {w}: {r:?}");
                    for (other, o) in &all[i + 1..] { assert!(r.x + r.w <= o.x + 0.5 || o.x + o.w <= r.x + 0.5 || r.y + r.h <= o.y || o.y + o.h <= r.y, "{hit:?} and {other:?} at {w}"); }
                }
                // What a row says fits beside its choices.
                for (i, (_, more)) in a.rows().iter().enumerate() {
                    let y = 131.0 + i as f32 * ROW;
                    let first = all.iter().filter(|(_, r)| r.y > y && r.y < y + ROW).map(|(_, r)| r.x).fold(w, f32::min);
                    assert!(a.edges(w).0 + Canvas::text_width(&a.fonts, more, 13.0, Weight::Regular) < first, "{more} at {w}");
                }
            }
        }
    }

    #[test]
    fn what_it_says() {
        assert_eq!((clock(134.6), clock(3725.0), weight(184_200_000), weight(1_250_000), weight(2_340_000_000)), ("02:14".into(), "1:02:05".into(), "184 MB".into(), "1.2 MB".into(), "2.3 GB".into()));
        assert_eq!(said(&Now { title: "Red Road".into(), size: (1920, 1080), fps: 60, bytes: 184_000_000, ..Now::default() }), "Red Road, 1920 × 1080, 60 a second, 184 MB");
        assert_eq!(shown(Path::new("/v/Last minute, Dec 31 9.12 PM.mp4"), "Dec 31"), "Last minute, 9:12 PM");
        assert_eq!(shown(Path::new("/v/Last minute, Dec 31 9.12 PM 2.mp4"), "Jan 1"), "Last minute, Dec 31 9:12 PM 2");
        assert_eq!(shown(Path::new("/v/Red Road, v1.2.mp4"), "Jan 1"), "Red Road, v1.2");
    }

    #[test]
    fn only_what_makes_sense_can_be_pressed() {
        let mut a = Recorder::new();
        assert!(a.can(Hit::Start) && a.can(Hit::Memo) && !a.can(Hit::Pause) && !a.can(Hit::Stop) && !a.can(Hit::Replay));
        a.replay = Some(false);
        assert!(a.can(Hit::Replay) && !a.can(Hit::Long(1)));
        a.doing = Doing::Recording(Now::default());
        assert!(!a.can(Hit::What(1)) && !a.can(Hit::Memo) && a.can(Hit::Pause) && a.can(Hit::Stop));
    }
}
