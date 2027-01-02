//! The small panels that open from the bar or from a shortcut, one at a time: the calendar on the clock, the volume of every app with what's
//! playing, what was copied lately, and emoji. Each is drawn in one go, and while it's drawn it says where what can be pressed is.

use std::{
    collections::HashMap,
    io::{Read, Write},
    os::{fd::{AsFd, OwnedFd}, unix::fs::OpenOptionsExt},
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

use brackhorn_ui::{Color, canvas::{Align, Canvas, Fonts, Symbol, Weight, emoji_picture}};
use chrono::{Datelike, Local, NaiveDate, NaiveTime, TimeZone};
use serde_json::{Value, json};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::{Kind, memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement}}},
    input::keyboard::Keysym,
    output::Output,
    reexports::calloop::{channel, timer::{TimeoutAction, Timer}},
    utils::{Logical, Point, Rectangle, Size, Transform},
    wayland::selection::data_device::{request_data_device_client_selection, set_data_device_selection},
};

mod links;
mod peek;
mod quick;

use crate::{render::BrackhornElement, state::Brackhorn, theme::Palette, config::Edge};

/// Something copied: every form of it another program may ask for.
pub struct Clip { pub forms: Vec<(String, Vec<u8>)>, what: What, pinned: bool }

enum What { Text(String), Link(String), Picture(Option<Arc<tiny::Pixmap>>), Files(Vec<String>) }

use resvg::tiny_skia as tiny;

#[derive(Debug, Clone, PartialEq)]
pub enum Fly { Calendar { month: i32 }, Sound { outputs: bool }, Clips { at: usize }, Emoji { find: String, group: usize, at: usize, scroll: usize }, Wifi { asks: Option<String>, scroll: usize }, Bluetooth, Battery, Bell { scroll: usize }, Peek { windows: Vec<usize>, app: String, name: String }, Tray, Quick }

#[derive(Debug, Clone, PartialEq)]
enum Spot { Peek(usize), PeekClose(usize), Tray(usize), Link(links::Tap), Month(i32), Clock, Mute, Volume, App(u64), AppMute(u64), Outputs, Output(String), SoundSettings, Song(&'static str), Clip(usize), Pin(usize), Clear, Group(usize), Emoji(usize), Nothing }

#[derive(Debug, Clone, PartialEq)]
pub struct Playing { pub id: u64, pub name: String, icon: String, volume: f32, pub muted: bool, pub pid: Option<i32> }

#[derive(Debug, Clone, PartialEq, Default)]
struct Song { bus: String, title: String, by: String, playing: bool, at: f32, art: String }

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SoundNow { apps: Vec<Playing>, outputs: Vec<(String, String)>, output: String, song: Option<Song> }

pub enum News { Sound(SoundNow), Copied(Vec<(String, Vec<u8>)>), Art(String, Option<tiny::Pixmap>), Link(links::Said) }

enum Do { Look, Volume(u64, f32), Mute(u64), Output(String), Song(String, &'static str) }

struct Shown { key: String, buffer: MemoryRenderBuffer, size: (f32, f32), spots: Vec<((f32, f32, f32, f32), Spot)> }

#[derive(Default)]
pub struct Flyouts {
    open: Option<Fly>,
    output: String,
    /// The middle of what it belongs to, for the ones that open where the work is.
    near: Point<f64, Logical>,
    hover: Option<Spot>,
    /// How often the pointer came to rest somewhere: only the last one counts.
    rests: u64,
    drag: Option<Spot>,
    shown: Option<Shown>,
    sound: SoundNow,
    art: Option<(String, Option<Arc<tiny::Pixmap>>)>,
    work: Option<mpsc::Sender<Do>>,
    news: Option<channel::Sender<News>>,
    clips: Vec<Arc<Clip>>,
    lately: Vec<char>,
    links: links::Links,
}

const MOST: usize = 40;
const COLUMNS: usize = 7;
const ROWS: usize = 6;
const GROUPS: [(&str, char); 6] = [("Lately", 'l'), ("Faces", 'f'), ("People", 'p'), ("Nature", 'n'), ("Food", 'o'), ("Things", 't')];

struct Emoji { ch: char, group: char, name: &'static str, words: &'static str }

fn emoji() -> &'static [Emoji] {
    static ALL: std::sync::OnceLock<Vec<Emoji>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| include_str!("../assets/emoji.tsv").lines().filter_map(|l| {
        let mut p = l.split('\t');
        Some(Emoji { ch: p.next()?.chars().next()?, group: p.next()?.chars().next()?, name: p.next()?, words: p.next().unwrap_or("") })
    }).collect())
}

fn found(find: &str, group: usize, lately: &[char]) -> Vec<&'static Emoji> {
    let typed: Vec<String> = find.to_lowercase().split_whitespace().map(String::from).collect();
    if typed.is_empty() {
        if group == 0 { return lately.iter().filter_map(|c| emoji().iter().find(|e| e.ch == *c)).collect() }
        return emoji().iter().filter(|e| e.group == GROUPS[group].1).collect();
    }
    let mut v: Vec<(bool, &Emoji)> = emoji().iter().filter(|e| typed.iter().all(|w| e.name.split(' ').chain(e.words.split(' ')).any(|x| x.starts_with(w.as_str()))))
        .map(|e| (!typed.iter().all(|w| e.words.split(' ').any(|x| x == w)), e)).collect();
    v.sort_by_key(|(far, _)| *far);
    v.into_iter().map(|(_, e)| e).collect()
}

/// When the next alarm rings, from the clock app's own list.
fn next_alarm(clock: &Value, now: chrono::DateTime<Local>) -> Option<chrono::DateTime<Local>> {
    clock["alarms"].as_array()?.iter().filter(|a| a["enabled"] == true).filter_map(|a| {
        let time = NaiveTime::parse_from_str(a["time"].as_str()?, "%H:%M").ok()?;
        let days: Vec<u64> = a["days"].as_array().map(|d| d.iter().filter_map(Value::as_u64).collect()).unwrap_or_default();
        (0..8).map(|i| now.date_naive() + chrono::Days::new(i)).filter(|d| {
            if days.is_empty() { a["date"].as_str().is_none_or(|x| NaiveDate::parse_from_str(x, "%Y-%m-%d").is_ok_and(|x| x == *d)) } else { days.contains(&(d.weekday().num_days_from_sunday() as u64)) }
        }).filter_map(|d| Local.from_local_datetime(&d.and_time(time)).earliest()).find(|t| *t > now)
    }).min()
}

/// The first day shown and the month's name, `month` months from now.
fn month_at(today: NaiveDate, month: i32, monday: bool) -> (NaiveDate, NaiveDate) {
    let n = today.year() * 12 + today.month0() as i32 + month;
    let first = NaiveDate::from_ymd_opt(n.div_euclid(12), n.rem_euclid(12) as u32 + 1, 1).unwrap_or(today);
    (first - chrono::Days::new((if monday { first.weekday().num_days_from_monday() } else { first.weekday().num_days_from_sunday() }) as u64), first)
}

fn pictured(what: &[(String, Vec<u8>)]) -> Option<What> {
    let get = |m: &str| what.iter().find(|(k, _)| k.starts_with(m)).map(|(_, v)| v);
    if let Some(v) = get("text/uri-list") {
        let files: Vec<String> = String::from_utf8_lossy(v).lines().filter_map(|l| Some(l.trim().strip_prefix("file://")?.rsplit('/').next()?.replace("%20", " "))).collect();
        if !files.is_empty() { return Some(What::Files(files)) }
    }
    if let Some(v) = get("image/png") {
        let img = image::load_from_memory(v).ok()?.thumbnail(360, 180).to_rgba8();
        let (w, h) = img.dimensions();
        let mut p = tiny::Pixmap::new(w, h)?;
        for (to, from) in p.pixels_mut().iter_mut().zip(img.pixels()) { *to = tiny::ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply(); }
        return Some(What::Picture(Some(Arc::new(p))));
    }
    let text = String::from_utf8_lossy(get("text/plain").or_else(|| get("UTF8_STRING"))?).into_owned();
    if text.trim().is_empty() { return None }
    let one = text.trim();
    let link = !one.contains(char::is_whitespace) && (one.starts_with("http://") || one.starts_with("https://"));
    Some(if link { What::Link(one.split_once("://").map_or(one, |x| x.1).trim_end_matches('/').to_string()) } else { What::Text(text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()) })
}

/// Which forms of what was copied are kept. Nothing at all of what a password keeper copied.
pub fn wanted(mimes: &[String]) -> Vec<String> {
    let has = |m: &str| mimes.iter().any(|x| x == m);
    if mimes.iter().any(|m| m.to_lowercase().contains("password")) { return Vec::new() }
    if has("text/uri-list") { return ["text/uri-list", "x-special/gnome-copied-files", "text/plain;charset=utf-8", "text/plain"].into_iter().filter(|m| has(m)).map(String::from).collect() }
    if has("image/png") { return vec!["image/png".into()] }
    ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"].into_iter().find(|m| has(m)).map(|m| vec![m.to_string()]).unwrap_or_default()
}

fn sinks(text: &str) -> Vec<Playing> {
    let v: Value = serde_json::from_str(text).unwrap_or_default();
    v.as_array().into_iter().flatten().filter_map(|a| {
        let p = &a["properties"];
        let s = |k: &str| p[k].as_str().filter(|x| !x.is_empty()).map(String::from);
        let loud: Vec<f32> = a["volume"].as_object()?.values().filter_map(|c| c["value_percent"].as_str()?.trim_end_matches('%').parse().ok()).collect();
        Some(Playing {
            id: a["index"].as_u64()?,
            name: s("application.name").or_else(|| s("node.name")).or_else(|| s("media.name")).unwrap_or_else(|| "An app".into()),
            icon: s("application.icon_name").or_else(|| s("application.process.binary")).unwrap_or_default(),
            volume: loud.iter().copied().fold(0.0, f32::max) / 100.0,
            muted: a["mute"] == true,
            pid: s("application.process.id").and_then(|p| p.parse().ok()),
        })
    }).collect()
}

fn ran(args: &[&str]) -> String {
    Command::new("pactl").args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stderr(Stdio::null()).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

fn song(c: &zbus::blocking::Connection) -> Option<Song> {
    use zbus::{blocking::{Proxy, fdo::DBusProxy}, zvariant::{OwnedValue, Value as V}};
    let names = DBusProxy::new(c).ok()?.list_names().ok()?;
    let mut best: Option<Song> = None;
    for bus in names.iter().map(|n| n.to_string()).filter(|n| n.starts_with("org.mpris.MediaPlayer2.")) {
        let Ok(p) = Proxy::new(c, bus.clone(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") else { continue };
        let status: String = p.get_property("PlaybackStatus").unwrap_or_default();
        if status != "Playing" && status != "Paused" { continue }
        let meta: HashMap<String, OwnedValue> = p.get_property("Metadata").unwrap_or_default();
        let text = |k: &str| match meta.get(k).map(|v| &**v) {
            Some(V::Str(s)) => s.to_string(),
            Some(V::Array(a)) => a.iter().filter_map(|x| if let V::Str(s) = x { Some(s.to_string()) } else { None }).collect::<Vec<_>>().join(", "),
            _ => String::new(),
        };
        let long = match meta.get("mpris:length").map(|v| &**v) { Some(V::I64(n)) => *n as f32, Some(V::U64(n)) => *n as f32, _ => 0.0 };
        let at: i64 = p.get_property("Position").unwrap_or(0);
        let s = Song { title: text("xesam:title"), by: text("xesam:artist"), playing: status == "Playing", at: if long > 0.0 { (at as f32 / long).clamp(0.0, 1.0) } else { 0.0 }, art: text("mpris:artUrl"), bus };
        if s.title.is_empty() { continue }
        if s.playing { return Some(s) }
        best.get_or_insert(s);
    }
    best
}

/// The media keys: for what plays now, or what played last.
pub fn media(what: &'static str) {
    std::thread::spawn(move || {
        let Ok(c) = zbus::blocking::Connection::session() else { return };
        if let Some(s) = song(&c) { let _ = c.call_method(Some(s.bus.as_str()), "/org/mpris/MediaPlayer2", Some("org.mpris.MediaPlayer2.Player"), what, &()); }
    });
}

/// Everything about sound that can take a moment, away from the desktop's own thread.
fn worker(rx: mpsc::Receiver<Do>, tx: channel::Sender<News>) {
    let bus = zbus::blocking::Connection::session().ok();
    let mut art = String::new();
    while let Ok(first) = rx.recv() {
        // Of a slider that's being moved only where it is now counts.
        let mut todo = vec![first];
        todo.extend(rx.try_iter());
        let mut last: HashMap<u64, f32> = HashMap::new();
        for d in &todo { if let Do::Volume(id, v) = d { last.insert(*id, *v); } }
        for (id, v) in last { ran(&["set-sink-input-volume", &id.to_string(), &format!("{}%", (v * 100.0).round())]); }
        for d in &todo {
            match d {
                Do::Mute(id) => { ran(&["set-sink-input-mute", &id.to_string(), "toggle"]); }
                Do::Output(name) => { ran(&["set-default-sink", name]); }
                Do::Song(to, what) => if let Some(c) = &bus { let _ = c.call_method(Some(to.as_str()), "/org/mpris/MediaPlayer2", Some("org.mpris.MediaPlayer2.Player"), *what, &()); },
                Do::Look | Do::Volume(..) => {}
            }
        }
        // (a volume just set is where the hand is, not what's read back)
        if todo.iter().all(|d| matches!(d, Do::Volume(..))) { continue }
        let outputs: Value = serde_json::from_str(&ran(&["-f", "json", "list", "sinks"])).unwrap_or_default();
        let now = SoundNow {
            apps: sinks(&ran(&["-f", "json", "list", "sink-inputs"])),
            outputs: outputs.as_array().into_iter().flatten().filter_map(|o| Some((o["name"].as_str()?.to_string(), o["description"].as_str()?.to_string()))).collect(),
            output: ran(&["get-default-sink"]).trim().to_string(),
            song: bus.as_ref().and_then(song),
        };
        let url = now.song.as_ref().map(|s| s.art.clone()).unwrap_or_default();
        if tx.send(News::Sound(now)).is_err() { return }
        if url != art {
            art = url.clone();
            // (only pictures already on this PC: nothing is fetched)
            let p = url.strip_prefix("file://").and_then(|p| image::open(p.replace("%20", " ")).ok()).and_then(|i| {
                let i = i.thumbnail_exact(168, 168).to_rgba8();
                let mut p = tiny::Pixmap::new(168, 168)?;
                for (to, from) in p.pixels_mut().iter_mut().zip(i.pixels()) { *to = tiny::ColorU8::from_rgba(from[0], from[1], from[2], from[3]).premultiply(); }
                Some(p)
            });
            let _ = tx.send(News::Art(url, p));
        }
    }
}

fn state_file(name: &str) -> std::path::PathBuf { crate::config::state_dir().join(name) }

/// Only this person may read it.
fn keep(name: &str, v: &Value) {
    let path = state_file(name);
    let temp = path.with_extension("tmp");
    let _ = std::fs::create_dir_all(crate::config::state_dir());
    if std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&temp).and_then(|mut f| f.write_all(v.to_string().as_bytes())).is_ok() { let _ = std::fs::rename(temp, path); }
}

fn kept(name: &str) -> Value { std::fs::read_to_string(state_file(name)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default() }

pub fn install(state: &mut Brackhorn) {
    let (tx, rx) = channel::channel();
    let _ = state.loop_handle.insert_source(rx, |event, _, state| if let channel::Event::Msg(news) = event { state.fly_news(news); });
    let (work, todo) = mpsc::channel();
    let tell = tx.clone();
    let _ = std::thread::Builder::new().name("brackhorn-flyouts".into()).spawn(move || worker(todo, tell));
    links::install(state, tx.clone());
    state.fly.news = Some(tx);
    state.fly.work = Some(work);
    state.fly.lately = kept("emoji.json").as_array().into_iter().flatten().filter_map(|c| c.as_str()?.chars().next()).collect();
    if state.fly.lately.is_empty() { state.fly.lately = "😀😂🥰😎🤔😭👍🙏🔥🎉❤💯".chars().collect(); }
    state.fly.clips = kept("copied-pins.json").as_array().into_iter().flatten().filter_map(|t| {
        let forms = vec![("text/plain;charset=utf-8".to_string(), t.as_str()?.as_bytes().to_vec())];
        Some(Arc::new(Clip { what: pictured(&forms)?, forms, pinned: true }))
    }).collect();
}

/// What a flyout is drawn with.
struct Pen<'a> { c: Canvas, f: &'a Fonts, p: &'a Palette, hover: &'a Option<Spot>, spots: Vec<((f32, f32, f32, f32), Spot)> }

impl Pen<'_> {
    fn new<'a>(w: f32, h: f32, scale: f32, f: &'a Fonts, p: &'a Palette, hover: &'a Option<Spot>) -> Pen<'a> {
        let mut c = Canvas::new(w, h, scale);
        c.rounded_rect(0.0, 0.0, w, h, 14.0, p.surface);
        c.rounded_rect_outline(0.0, 0.0, w, h, 14.0, 1.0, p.outline_variant);
        Pen { c, f, p, hover, spots: Vec::new() }
    }
    fn text(&mut self, t: &str, x: f32, y: f32, size: f32, w: Weight, a: Align, c: Color) { self.c.text(self.f, t, x, y, size, w, a, c); }
    fn cut(&self, t: &str, size: f32, w: Weight, most: f32) -> String { Canvas::ellipsize(self.f, t, size, w, most) }
    fn over(&self, s: &Spot) -> bool { self.hover.as_ref() == Some(s) }
    fn spot(&mut self, r: (f32, f32, f32, f32), s: Spot) { self.spots.push((r, s)); }
    fn button(&mut self, x: f32, y: f32, t: &str, s: Spot) -> f32 {
        let w = (Canvas::text_width(self.f, t, 13.0, Weight::Medium) + 34.0).ceil();
        self.c.rounded_rect(x, y, w, 34.0, 17.0, self.p.surface.layer(self.p.on_surface, if self.over(&s) { 0.24 } else { 0.16 }));
        self.text(t, x + w / 2.0, y + 17.0, 13.0, Weight::Medium, Align::Center, self.p.on_surface);
        self.spot((x, y, w, 34.0), s);
        w
    }
    fn slider(&mut self, x: f32, y: f32, w: f32, at: f32, on: bool) {
        let col = if on { self.p.primary } else { self.p.surface.layer(self.p.on_surface, 0.45) };
        self.c.rounded_rect(x, y - 3.0, w, 6.0, 3.0, self.p.on_surface.with_alpha(0.2));
        let at = at.clamp(0.0, 1.0);
        self.c.rounded_rect(x, y - 3.0, (w * at).max(6.0), 6.0, 3.0, col);
        self.c.circle(x + w * at, y, 9.0, col);
    }
}

const TRACK: (f32, f32) = (176.0, 214.0);
/// The sliders' place on the quick panel.
const QUICK: (f32, f32) = (66.0, 284.0);

impl Brackhorn {
    pub fn fly_open(&self) -> bool { self.fly.open.is_some() }
    pub fn fly_quick(&self) -> bool { matches!(self.fly.open, Some(Fly::Quick)) }

    pub fn fly_toggle(&mut self, what: Fly) {
        let same = self.fly.open.as_ref().is_some_and(|o| std::mem::discriminant(o) == std::mem::discriminant(&what));
        self.fly_close();
        if same || self.locked || self.greeter.is_some() || self.auth.is_some() { return }
        self.ui.close_all();
        let pointer = self.pointer.current_location();
        let front = matches!(what, Fly::Clips { .. } | Fly::Emoji { .. }).then(|| self.focused_window()).flatten();
        let near = front.as_ref().and_then(|w| self.frame_rect(w)).map(|r| r.to_f64()).map(|r| r.loc + Point::from((r.size.w / 2.0, r.size.h / 2.0))).unwrap_or(pointer);
        let Some(output) = self.output_under(near).or_else(|| self.outputs.first().cloned()) else { return };
        self.fly.output = output.name();
        self.fly.near = near;
        let sound = matches!(what, Fly::Sound { .. });
        self.fly.open = Some(what.clone());
        self.links_open(&what);
        if sound {
            self.fly_do(Do::Look);
            // What plays changes by itself while it's looked at.
            let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, state| {
                if !matches!(state.fly.open, Some(Fly::Sound { .. })) { return TimeoutAction::Drop }
                if state.fly.drag.is_none() { state.fly_do(Do::Look); }
                TimeoutAction::ToDuration(Duration::from_secs(1))
            });
        }
        self.queue_redraw_all();
    }

    pub fn fly_close(&mut self) {
        self.fly.open = None;
        self.fly.shown = None;
        self.fly.hover = None;
        self.fly.drag = None;
        self.links_close();
        self.queue_redraw_all();
    }

    pub fn playing_now(&self) -> Vec<Playing> { self.fly.sound.apps.clone() }
    /// Where sound can go, each by its id and its name, and where it goes now.
    pub fn outputs_now(&self) -> (Vec<(String, String)>, String) { (self.fly.sound.outputs.clone(), self.fly.sound.output.clone()) }
    pub fn look_at_sound(&self) { self.fly_do(Do::Look); }
    pub fn play_on(&self, output: String) { self.fly_do(Do::Output(output)); }
    pub fn mute_apps(&self, ids: &[u64]) { for id in ids { self.fly_do(Do::Mute(*id)); } }

    /// The start menu's music tile has the song that plays, with its picture.
    fn start_hears(&mut self) {
        let art = self.fly.sound.song.as_ref().and_then(|s| self.fly.art.as_ref().filter(|a| a.0 == s.art).and_then(|a| a.1.clone()));
        self.ui.start_song = self.fly.sound.song.as_ref().map(|s| crate::ui::launcher::Song { title: s.title.clone(), playing: s.playing, art });
        if self.ui.launcher.is_open() { self.ui.mark_dirty(); }
    }

    /// Pauses what plays, or goes to the next one.
    pub fn song_do(&self, what: &'static str) { if let Some(s) = &self.fly.sound.song { self.fly_do(Do::Song(s.bus.clone(), what)); } }

    pub fn copy_words(&mut self, text: &str) {
        let clip = Arc::new(Clip { forms: vec![("text/plain;charset=utf-8".into(), text.as_bytes().to_vec())], what: What::Text(String::new()), pinned: false });
        self.set_copied(clip);
    }

    fn fly_do(&self, d: Do) { if let Some(w) = &self.fly.work { let _ = w.send(d); } }

    fn fly_news(&mut self, news: News) {
        match news {
            News::Sound(s) => { if self.fly.drag.is_some() { return } if s == self.fly.sound { return } self.fly.sound = s; self.start_hears(); self.refresh_menu(); }
            News::Link(said) => self.links_news(said),
            News::Art(url, p) => { self.fly.art = Some((url, p.map(Arc::new))); self.start_hears(); }
            News::Copied(forms) => {
                let Some(what) = pictured(&forms) else { return };
                // The same thing again is the newest one, not a second one.
                let was = self.fly.clips.iter().position(|c| c.forms.first().map(|f| &f.1) == forms.first().map(|f| &f.1)).map(|i| self.fly.clips.remove(i));
                self.fly.clips.insert(0, Arc::new(Clip { forms, what, pinned: was.is_some_and(|c| c.pinned) }));
                while self.fly.clips.len() > MOST { let Some(i) = self.fly.clips.iter().rposition(|c| !c.pinned) else { break }; self.fly.clips.remove(i); }
            }
        }
        self.queue_redraw_all();
    }

    /// Something was copied. It's read once the program that has it is ready to be asked.
    pub fn copied(&mut self, mimes: Vec<String>, from_x11: bool) {
        let forms = wanted(&mimes);
        if forms.is_empty() || self.locked { return }
        self.loop_handle.insert_idle(move |state| {
            let mut pipes = Vec::new();
            for m in forms {
                let Ok((read, write)) = std::io::pipe() else { return };
                let write = OwnedFd::from(write);
                let asked = if from_x11 {
                    state.xwm.as_mut().is_some_and(|x| x.send_selection(smithay::wayland::selection::SelectionTarget::Clipboard, m.clone(), write).is_ok())
                } else { request_data_device_client_selection(&state.seat, m.clone(), write).is_ok() };
                if asked { pipes.push((m, read)); }
            }
            let Some(tx) = state.fly.news.clone() else { return };
            let _ = state.display_handle.flush_clients();
            let _ = std::thread::Builder::new().name("brackhorn-copied".into()).spawn(move || {
                let mut got = Vec::new();
                for (m, pipe) in pipes {
                    let mut v = Vec::new();
                    // (a picture can be big; anything bigger isn't kept)
                    if pipe.take(24 << 20).read_to_end(&mut v).is_ok() && !v.is_empty() && v.len() < 24 << 20 { got.push((m, v)); }
                }
                if !got.is_empty() { let _ = tx.send(News::Copied(got)); }
            });
        });
    }

    /// Makes it what's copied now, and puts it where the person is typing.
    fn fly_paste(&mut self, clip: Arc<Clip>, back: Option<Arc<Clip>>) {
        self.set_copied(clip);
        self.fly_close();
        let terminal = self.focused_window().is_some_and(|w| crate::handlers::xdg::window_app_id(&w).to_lowercase().contains("term"));
        let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(80)), move |_, _, state| {
            state.press_paste(terminal);
            TimeoutAction::Drop
        });
        // An emoji is only passing through: what was copied before is what's copied after.
        if let Some(b) = back {
            let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(900)), move |_, _, state| { state.set_copied(b.clone()); TimeoutAction::Drop });
        }
    }

    /// Puts words where the person is typing that no key of theirs has. What was copied before is what's copied after.
    pub fn paste_text(&mut self, text: &str) {
        let clip = Arc::new(Clip { forms: vec![("text/plain;charset=utf-8".into(), text.as_bytes().to_vec())], what: What::Text(String::new()), pinned: false });
        self.fly_paste(clip, self.fly.clips.first().cloned());
    }

    fn set_copied(&mut self, clip: Arc<Clip>) {
        let mut mimes: Vec<String> = clip.forms.iter().map(|f| f.0.clone()).collect();
        if mimes.iter().any(|m| m.starts_with("text/plain") || m == "UTF8_STRING") { for m in ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING", "TEXT"] { if !mimes.iter().any(|x| x == m) { mimes.push(m.into()); } } }
        if let Some(x) = self.xwm.as_mut() { let _ = x.new_selection(smithay::wayland::selection::SelectionTarget::Clipboard, Some(mimes.clone())); }
        set_data_device_selection(&self.display_handle, &self.seat, mimes, Some(clip));
    }

    /// Gives a program what it asks for of something kept here.
    pub fn give_copied(clip: &Arc<Clip>, mime: &str, fd: OwnedFd) {
        let text = |m: &str| m.starts_with("text/plain") || matches!(m, "UTF8_STRING" | "STRING" | "TEXT");
        let Some(i) = clip.forms.iter().position(|f| f.0 == mime).or_else(|| clip.forms.iter().position(|f| text(mime) && text(&f.0))) else { return };
        let clip = clip.clone();
        let _ = std::thread::Builder::new().name("brackhorn-paste".into()).spawn(move || { let _ = std::fs::File::from(fd).write_all(&clip.forms[i].1); });
    }

    fn fly_output(&self) -> Option<Output> { self.outputs.iter().find(|o| o.name() == self.fly.output).or(self.outputs.first()).cloned() }

    /// Where it is, once it's been drawn.
    fn fly_rect(&self) -> Option<Rectangle<f64, Logical>> {
        let (open, shown, output) = (self.fly.open.as_ref()?, self.fly.shown.as_ref()?, self.fly_output()?);
        let area = self.work_area(&output).to_f64();
        let (w, h) = (shown.size.0 as f64, shown.size.1 as f64);
        let (right, low) = (area.loc.x + area.size.w - w - 12.0, area.loc.y + area.size.h - h - 12.0);
        let loc = match open {
            Fly::Calendar { .. } | Fly::Sound { .. } | Fly::Quick => match self.ui.edge { Edge::Top => (right, area.loc.y + 12.0), Edge::Left => (area.loc.x + 12.0, low), _ => (right, low) },
            // Above its own sign on the bar, as far as the screen goes.
            Fly::Wifi { .. } | Fly::Bluetooth | Fly::Battery | Fly::Bell { .. } | Fly::Peek { .. } | Fly::Tray => {
                let (x, y) = ((self.fly.near.x - w / 2.0).clamp(area.loc.x + 12.0, right.max(area.loc.x + 12.0)), (self.fly.near.y - h / 2.0).clamp(area.loc.y + 12.0, low.max(area.loc.y + 12.0)));
                match self.ui.edge { Edge::Top => (x, area.loc.y + 12.0), Edge::Left => (area.loc.x + 12.0, y), Edge::Right => (right, y), Edge::Bottom => (x, low) }
            }
            _ => ((self.fly.near.x - w / 2.0).clamp(area.loc.x + 12.0, right.max(area.loc.x + 12.0)), (self.fly.near.y - h / 2.0).clamp(area.loc.y + 12.0, low.max(area.loc.y + 12.0))),
        };
        Some(Rectangle::new(loc.into(), Size::from((w, h))))
    }

    pub fn fly_has(&self, pos: Point<f64, Logical>) -> bool { self.fly_rect().is_some_and(|r| r.contains(pos)) }

    fn fly_spot(&self, pos: Point<f64, Logical>) -> Option<Spot> {
        let r = self.fly_rect().filter(|r| r.contains(pos))?;
        let (x, y) = ((pos.x - r.loc.x) as f32, (pos.y - r.loc.y) as f32);
        // (the last drawn is on top)
        self.fly.shown.as_ref()?.spots.iter().rev().find(|((sx, sy, w, h), _)| x >= *sx && x < sx + w && y >= *sy && y < sy + h).map(|s| s.1.clone())
    }

    pub fn fly_moved(&mut self, pos: Point<f64, Logical>) {
        if self.fly.open.is_none() { return }
        if self.fly.drag.is_some() { return self.fly_slide(pos) }
        let hover = self.fly_spot(pos);
        if hover != self.fly.hover {
            match (&mut self.fly.open, &hover) {
                (Some(Fly::Clips { at }), Some(Spot::Clip(i))) => *at = *i,
                (Some(Fly::Emoji { at, .. }), Some(Spot::Emoji(i))) => *at = *i,
                _ => {}
            }
            self.fly.hover = hover;
            self.queue_redraw_all();
        }
    }

    fn fly_slide(&mut self, pos: Point<f64, Logical>) {
        let Some(r) = self.fly_rect() else { return };
        let track = match (&self.fly.open, &self.fly.drag) { (Some(Fly::Quick), Some(Spot::Volume)) => (QUICK.0, QUICK.1 - 26.0), (Some(Fly::Quick), _) => QUICK, _ => TRACK };
        let v = (((pos.x - r.loc.x) as f32 - track.0) / track.1).clamp(0.0, 1.0);
        match self.fly.drag.clone() {
            Some(Spot::Volume) => self.set_volume(v, true),
            Some(Spot::Link(links::Tap::Bright)) => self.links_slide(v),
            Some(Spot::App(id)) => {
                if let Some(a) = self.fly.sound.apps.iter_mut().find(|a| a.id == id) { a.volume = v; }
                self.fly_do(Do::Volume(id, v));
            }
            _ => {}
        }
        self.queue_redraw_all();
    }

    pub fn fly_released(&mut self) {
        // (kept once, where the hand let go)
        if self.fly.drag.take() == Some(Spot::Link(links::Tap::Bright)) { self.config.save(); }
    }

    pub fn fly_click(&mut self) {
        let pos = self.pointer.current_location();
        let Some(spot) = self.fly_spot(pos) else { return };
        match spot {
            Spot::Month(by) => if let Some(Fly::Calendar { month }) = &mut self.fly.open { *month = if by == 0 { 0 } else { (*month + by).clamp(-1200, 1200) }; },
            Spot::Clock => { self.fly_close(); crate::session::spawn("hearth-time || brackhorn-settings time"); }
            Spot::Mute => if let Some((v, m)) = self.ui.volume { self.ui.volume = Some((v, !m)); if let Some(a) = self.audio.as_mut() { a.send(crate::audio::AudioCmd::ToggleMute); } self.ui.mark_dirty(); },
            Spot::Volume | Spot::App(_) | Spot::Link(links::Tap::Bright) => { self.fly.drag = Some(spot); self.fly_slide(pos); }
            Spot::AppMute(id) => { if let Some(a) = self.fly.sound.apps.iter_mut().find(|a| a.id == id) { a.muted = !a.muted; } self.fly_do(Do::Mute(id)); }
            Spot::Outputs => if let Some(Fly::Sound { outputs }) = &mut self.fly.open { *outputs = !*outputs; },
            Spot::Output(name) => { self.fly_do(Do::Output(name)); if let Some(Fly::Sound { outputs }) = &mut self.fly.open { *outputs = false; } }
            Spot::SoundSettings => { self.fly_close(); crate::session::spawn("brackhorn-settings sound"); }
            Spot::Song(what) => if let Some(s) = &self.fly.sound.song { self.fly_do(Do::Song(s.bus.clone(), what)); },
            Spot::Link(tap) => self.links_tap(tap),
            Spot::Clip(i) => self.fly_take_clip(i),
            Spot::Pin(i) => self.fly_pin(i),
            Spot::Clear => { self.fly.clips.retain(|c| c.pinned); if let Some(Fly::Clips { at }) = &mut self.fly.open { *at = 0; } }
            Spot::Group(i) => if let Some(Fly::Emoji { find, group, at, scroll }) = &mut self.fly.open { find.clear(); (*group, *at, *scroll) = (i, 0, 0); },
            Spot::Emoji(i) => self.fly_take_emoji(i),
            Spot::Peek(id) => self.peek_pressed(id, false),
            Spot::PeekClose(id) => self.peek_pressed(id, true),
            Spot::Tray(i) => { self.fly_close(); self.tray_pressed(i); }
            Spot::Nothing => {}
        }
        self.queue_redraw_all();
    }

    fn fly_take_clip(&mut self, i: usize) {
        if let Some(c) = self.fly.clips.get(i).cloned() { self.fly.clips.remove(i); self.fly.clips.insert(0, c.clone()); self.fly_paste(c, None); }
    }

    fn fly_pin(&mut self, i: usize) {
        let Some(c) = self.fly.clips.get(i) else { return };
        let Some(what) = pictured(&c.forms) else { return };
        self.fly.clips[i] = Arc::new(Clip { forms: c.forms.clone(), what, pinned: !c.pinned });
        // Pinned words are there after a restart too; pictures and files only until then.
        let text: Vec<String> = self.fly.clips.iter().filter(|c| c.pinned && matches!(c.what, What::Text(_) | What::Link(_))).filter_map(|c| String::from_utf8(c.forms.first()?.1.clone()).ok()).collect();
        keep("copied-pins.json", &json!(text));
    }

    fn fly_take_emoji(&mut self, i: usize) {
        let Some(Fly::Emoji { find, group, .. }) = &self.fly.open else { return };
        let Some(ch) = found(find, *group, &self.fly.lately).get(i).map(|e| e.ch) else { return };
        self.fly.lately.retain(|c| *c != ch);
        self.fly.lately.insert(0, ch);
        self.fly.lately.truncate(COLUMNS * ROWS);
        keep("emoji.json", &json!(self.fly.lately.iter().map(|c| c.to_string()).collect::<Vec<_>>()));
        // (a heart is only red with the sign that says so)
        let text = if matches!(ch, '❤' | '☀' | '☁' | '❄' | '✌' | '🌶' | '🛠' | '🏕' | '🖥' | '🛣' | '🕷' | '🏍' | '🏎' | '🎖' | '🛡' | '🕊' | '🐿' | '🌪' | '👁') { format!("{ch}\u{fe0f}") } else { ch.to_string() };
        let clip = Arc::new(Clip { forms: vec![("text/plain;charset=utf-8".into(), text.into_bytes())], what: What::Text(String::new()), pinned: false });
        self.fly_paste(clip, self.fly.clips.first().cloned());
    }

    pub fn fly_scroll(&mut self, steps: i32) {
        match &mut self.fly.open {
            Some(Fly::Calendar { month }) => *month += steps.signum(),
            Some(Fly::Clips { at }) => *at = (*at as i32 + steps.signum()).clamp(0, self.fly.clips.len().max(1) as i32 - 1) as usize,
            Some(Fly::Emoji { find, group, scroll, .. }) => {
                let rows = found(find, *group, &self.fly.lately).len().div_ceil(COLUMNS);
                *scroll = (*scroll as i32 + steps.signum()).clamp(0, rows.saturating_sub(ROWS) as i32) as usize;
            }
            Some(Fly::Wifi { .. } | Fly::Bell { .. }) => self.links_scroll(steps),
            _ => return,
        }
        self.queue_redraw_all();
    }

    /// A key while one is open. True when it was meant for it.
    pub fn fly_key(&mut self, sym: Keysym, plain: bool, down: bool) -> bool {
        if self.fly.open.is_none() || self.locked || self.auth.is_some() { return false }
        if !down || !plain { return false }
        // (what only came up by itself doesn't take anybody's keys)
        if matches!(self.fly.open, Some(Fly::Peek { .. })) { return false }
        if sym != Keysym::Escape && self.links_key_down(sym) { self.queue_redraw_all(); return true }
        let by = match sym { Keysym::Left => -1, Keysym::Right => 1, Keysym::Up => -(COLUMNS as i32), Keysym::Down => COLUMNS as i32, _ => 0 };
        let done = match (&mut self.fly.open, sym) {
            (_, Keysym::Escape) => { self.fly_close(); true }
            (Some(Fly::Calendar { month }), _) if by != 0 => { *month += if by.abs() == 1 { by } else { 12 * by.signum() }; true }
            (Some(Fly::Clips { at }), Keysym::Up | Keysym::Down) => { *at = (*at as i32 + by.signum()).clamp(0, self.fly.clips.len().max(1) as i32 - 1) as usize; true }
            (Some(Fly::Clips { at }), Keysym::Return | Keysym::KP_Enter) => { let i = *at; self.fly_take_clip(i); true }
            (Some(Fly::Clips { at }), Keysym::Delete) => { let i = *at; if i < self.fly.clips.len() { self.fly.clips.remove(i); } *at = i.min(self.fly.clips.len().saturating_sub(1)); true }
            (Some(Fly::Emoji { find, group, at, scroll }), _) => {
                let n = found(find, *group, &self.fly.lately).len();
                match sym {
                    _ if by != 0 && n > 0 => {
                        *at = (*at as i32 + by).clamp(0, n as i32 - 1) as usize;
                        let row = *at / COLUMNS;
                        *scroll = (*scroll).clamp(row.saturating_sub(ROWS - 1), row);
                    }
                    Keysym::Return | Keysym::KP_Enter => { let i = *at; self.fly_take_emoji(i); }
                    Keysym::BackSpace => { find.pop(); (*at, *scroll) = (0, 0); }
                    _ => match sym.key_char().filter(|c| !c.is_control()) { Some(c) if find.chars().count() < 40 => { find.push(c); (*at, *scroll) = (0, 0); } _ => return false },
                }
                true
            }
            _ => false,
        };
        if done { self.queue_redraw_all(); }
        done
    }

    pub fn fly_elements(&mut self, output: &Output) -> Vec<BrackhornElement> {
        if self.fly.open.is_some() && (self.locked || self.greeter.is_some() || self.auth.is_some()) { self.fly_close(); }
        let Some(open) = self.fly.open.clone() else { return Vec::new() };
        if self.fly_output().as_ref() != Some(output) { return Vec::new() }
        let scale = output.current_scale().fractional_scale();
        let now = Local::now();
        let ours = if matches!(open, Fly::Wifi { .. } | Fly::Bluetooth | Fly::Battery | Fly::Bell { .. } | Fly::Quick) { self.links_key() } else { self.peek_key() };
        let key = format!("{ours} {scale} {open:?} {:?} {} {:?} {:?} {} {} {:?} {}", self.fly.hover, now.format("%F %H:%M"), self.ui.volume, self.fly.sound, self.fly.art.as_ref().map_or("", |a| &a.0), self.fly.clips.len(), self.fly.clips.iter().map(|c| (Arc::as_ptr(c) as usize, c.pinned)).collect::<Vec<_>>(), self.ui.palette.primary.hex());
        if self.fly.shown.as_ref().is_none_or(|s| s.key != key) {
            // (their pictures are looked for before anything is drawn)
            if matches!(open, Fly::Sound { .. }) {
                for a in self.fly.sound.apps.clone() {
                    if let Some(n) = self.ui.icon_for_app_id(&a.icon).or_else(|| self.ui.icon_for_app_id(&a.name.to_lowercase())) { self.ui.icons.get(&n, (22.0 * scale).round() as u32); }
                }
            }
            self.links_pictures(&open, scale as f32);
            self.peek_pictures(scale as f32);
            if open == Fly::Tray { self.ui.tray_icons((20.0 * scale as f32).ceil() as u32); }
            let (f, p) = (self.ui.fonts.clone(), self.ui.palette.clone());
            let pen = match &open {
                Fly::Calendar { month } => self.draw_calendar(*month, now, scale as f32, &f, &p),
                Fly::Sound { outputs } => self.draw_sound(*outputs, scale as f32, &f, &p),
                Fly::Clips { at } => self.draw_clips(*at, scale as f32, &f, &p),
                Fly::Emoji { find, group, at, scroll } => self.draw_emoji(find, *group, *at, *scroll, scale as f32, &f, &p),
                Fly::Peek { windows, app, name } => self.draw_peek(windows, app, name, scale as f32, &f, &p),
                Fly::Tray => self.draw_tray(scale as f32, &f, &p),
                other => self.draw_links(other, scale as f32, &f, &p),
            };
            let (pw, ph) = pen.c.physical_size();
            let buffer = MemoryRenderBuffer::from_slice(pen.c.pixmap.data(), Fourcc::Abgr8888, (pw, ph), 1, Transform::Normal, None);
            let spots = pen.spots;
            self.fly.shown = Some(Shown { key, buffer, size: ((pw as f64 / scale) as f32, (ph as f64 / scale) as f32), spots });
        }
        let (Some(r), Some(geo)) = (self.fly_rect(), self.output_geometry(output)) else { return Vec::new() };
        // (nothing to show yet, or not any more)
        if matches!(open, Fly::Peek { .. }) && r.size.h < 30.0 { return Vec::new() }
        let mut out = self.peek_elements(output, r);
        let Some(shown) = self.fly.shown.as_ref() else { return Vec::new() };
        out.extend(MemoryRenderBufferRenderElement::from_buffer(self.backend.renderer(), (r.loc - geo.loc.to_f64()).to_physical(scale), &shown.buffer, None, None, Some(r.size.to_i32_round()), Kind::Unspecified)
            .map(BrackhornElement::Memory));
        out
    }

    fn draw_calendar<'a>(&'a self, month: i32, now: chrono::DateTime<Local>, scale: f32, f: &'a Fonts, p: &'a Palette) -> Pen<'a> {
        let (w, h) = (380.0, 466.0);
        let mut d = Pen::new(w, h, scale, f, p, &self.fly.hover);
        let (text, soft) = (p.on_surface, p.on_surface_variant);
        d.text(&now.format(&crate::config::hours("%-I:%M %p")).to_string(), 22.0, 36.0, 30.0, Weight::Medium, Align::Start, text);
        d.text(&now.format("%A, %B %-d, %Y").to_string(), 22.0, 66.0, 13.5, Weight::Regular, Align::Start, soft);
        d.spot((14.0, 14.0, w - 28.0, 66.0), Spot::Month(0));
        let today = now.date_naive();
        let (mut day, first) = month_at(today, month, crate::config::monday());
        d.text(&first.format("%B %Y").to_string(), 22.0, 106.0, 14.5, Weight::Medium, Align::Start, text);
        for (x, by, symbol) in [(w - 76.0, -1, Symbol::ArrowLeft), (w - 38.0, 1, Symbol::ArrowRight)] {
            if d.over(&Spot::Month(by)) { d.c.circle(x, 106.0, 16.0, text.with_alpha(0.12)); }
            d.c.symbol(symbol, x, 106.0, 15.0, text);
            d.spot((x - 18.0, 88.0, 36.0, 36.0), Spot::Month(by));
        }
        let step = (w - 32.0) / 7.0;
        let monday = crate::config::monday();
        for (i, n) in ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"].iter().cycle().skip(monday as usize).take(7).enumerate() { d.text(n, 16.0 + step * (i as f32 + 0.5), 140.0, 12.0, Weight::Regular, Align::Center, soft); }
        for i in 0..42 {
            let (x, y) = (16.0 + step * ((i % 7) as f32 + 0.5), 172.0 + (i / 7) as f32 * 40.0);
            let (is, here) = (day == today, day.month() == first.month());
            if is { d.c.circle(x, y, 18.0, p.primary); }
            d.text(&day.day().to_string(), x, y, 13.5, if is { Weight::Medium } else { Weight::Regular }, Align::Center, if is { p.on_primary } else { text.with_alpha(if here { 1.0 } else { 0.35 }) });
            day = day.succ_opt().unwrap_or(day);
        }
        d.c.rounded_rect(16.0, h - 54.0, w - 32.0, 1.0, 0.0, p.outline_variant);
        let config = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
        let clock: Value = std::fs::read_to_string(config.join("hearth-clock/clock.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        let says = match next_alarm(&clock, now) {
            None => "No alarm is set".to_string(),
            Some(t) if (t.date_naive() - today).num_days() <= 1 => format!("Next alarm: {}", t.format(&crate::config::hours("%-I:%M %p"))),
            Some(t) => format!("Next alarm: {}", t.format(&crate::config::hours("%A, %-I:%M %p"))),
        };
        if d.over(&Spot::Clock) { d.c.rounded_rect(8.0, h - 48.0, w - 16.0, 40.0, 10.0, text.with_alpha(0.08)); }
        d.text(&says, 22.0, h - 28.0, 13.5, Weight::Regular, Align::Start, text);
        d.text("Clock", w - 40.0, h - 28.0, 13.5, Weight::Regular, Align::End, soft);
        d.c.symbol(Symbol::ChevronRight, w - 27.0, h - 28.0, 12.0, soft);
        d.spot((8.0, h - 48.0, w - 16.0, 40.0), Spot::Clock);
        d
    }

    fn draw_sound<'a>(&'a self, outputs: bool, scale: f32, f: &'a Fonts, p: &'a Palette) -> Pen<'a> {
        let s = &self.fly.sound;
        let apps = &s.apps[..s.apps.len().min(7)];
        let song = if s.song.is_some() { 116.0 } else { 0.0 };
        let list = if outputs { s.outputs.len().min(6) as f32 * 38.0 + 8.0 } else { 0.0 };
        let (w, h) = (460.0, 18.0 + song + 50.0 + 13.0 + apps.len().max(1) as f32 * 48.0 + 13.0 + list + 34.0 + 18.0);
        let mut d = Pen::new(w, h, scale, f, p, &self.fly.hover);
        let (text, soft) = (p.on_surface, p.on_surface_variant);
        let mut y = 18.0;
        if let Some(g) = &s.song {
            d.c.rounded_rect(16.0, y, w - 32.0, 104.0, 12.0, p.surface_container);
            match self.fly.art.as_ref().filter(|a| a.0 == g.art).and_then(|a| a.1.as_ref()) {
                Some(a) => d.c.image_cover(a, 28.0, y + 12.0, 80.0, 80.0, 8.0),
                None => { d.c.rounded_rect(28.0, y + 12.0, 80.0, 80.0, 8.0, p.surface_container_highest); d.c.symbol(Symbol::Music, 68.0, y + 52.0, 34.0, soft); }
            }
            let title = d.cut(&g.title, 14.0, Weight::Medium, w - 160.0);
            d.text(&title, 124.0, y + 21.0, 14.0, Weight::Medium, Align::Start, text);
            let by = d.cut(&g.by, 12.5, Weight::Regular, w - 160.0);
            d.text(&by, 124.0, y + 40.0, 12.5, Weight::Regular, Align::Start, soft);
            d.c.rounded_rect(124.0, y + 54.0, w - 156.0, 4.0, 2.0, text.with_alpha(0.2));
            d.c.rounded_rect(124.0, y + 54.0, ((w - 156.0) * g.at).max(4.0), 4.0, 2.0, p.primary);
            let middle = 124.0 + (w - 156.0) / 2.0;
            for (x, what) in [(middle - 50.0, "Previous"), (middle, "PlayPause"), (middle + 50.0, "Next")] {
                d.song_button(x, y + 81.0, what, g.playing);
            }
            y += song;
        }
        let row = |d: &mut Pen, y: f32, name: &str, v: f32, muted: bool, slide: Spot, mute: Spot, icon: Option<tiny::Pixmap>, symbol: Symbol| {
            if d.over(&mute) { d.c.circle(33.0, y, 17.0, text.with_alpha(0.12)); }
            match icon { Some(i) if !muted => d.c.image(&i, 22.0, y - 11.0, 22.0, 22.0, 1.0), _ => d.c.symbol(if muted { Symbol::VolumeMute } else { symbol }, 33.0, y, 20.0, if muted { soft } else { text }) }
            let n = d.cut(name, 13.5, Weight::Regular, TRACK.0 - 74.0);
            d.text(&n, 56.0, y, 13.5, Weight::Regular, Align::Start, text);
            d.slider(TRACK.0, y, TRACK.1, if muted { 0.0 } else { v }, !muted);
            d.text(&format!("{}", if muted { 0 } else { (v * 100.0).round() as i32 }), w - 24.0, y, 13.0, Weight::Regular, Align::End, soft);
            d.spot((TRACK.0 - 12.0, y - 18.0, TRACK.1 + 24.0, 36.0), slide);
            d.spot((12.0, y - 20.0, 40.0, 40.0), mute);
        };
        let (v, m) = self.ui.volume.unwrap_or((0.0, true));
        row(&mut d, y + 25.0, if self.ui.volume.is_some() { "Everything" } else { "No speakers" }, v, m, Spot::Volume, Spot::Mute, None, Symbol::Volume);
        y += 50.0;
        d.c.rounded_rect(16.0, y + 5.0, w - 32.0, 1.0, 0.0, p.outline_variant);
        y += 13.0;
        if apps.is_empty() {
            d.text("No app is playing anything now", w / 2.0, y + 24.0, 13.0, Weight::Regular, Align::Center, soft);
            y += 48.0;
        }
        for a in apps {
            let icon = self.ui.icon_for_app_id(&a.icon).or_else(|| self.ui.icon_for_app_id(&a.name.to_lowercase())).and_then(|n| self.ui.icons.seen(&n, (22.0 * scale).round() as u32));
            row(&mut d, y + 24.0, &a.name, a.volume, a.muted, Spot::App(a.id), Spot::AppMute(a.id), icon, Symbol::Music);
            y += 48.0;
        }
        d.c.rounded_rect(16.0, y + 5.0, w - 32.0, 1.0, 0.0, p.outline_variant);
        y += 13.0;
        if outputs {
            for (name, words) in s.outputs.iter().take(6) {
                let (spot, on) = (Spot::Output(name.clone()), *name == s.output);
                if on || d.over(&spot) { d.c.rounded_rect(16.0, y, w - 32.0, 36.0, 10.0, if on { p.secondary_container } else { text.with_alpha(0.08) }); }
                let t = d.cut(words, 13.0, Weight::Regular, w - 64.0);
                d.text(&t, 32.0, y + 18.0, 13.0, if on { Weight::Medium } else { Weight::Regular }, Align::Start, text);
                d.spot((16.0, y, w - 32.0, 36.0), spot);
                y += 38.0;
            }
            y += 8.0;
        }
        let now = s.outputs.iter().find(|o| o.0 == s.output).map_or("Speakers", |o| o.1.as_str());
        let now = d.cut(now, 13.0, Weight::Medium, 200.0);
        let bw = d.button(16.0, y, &format!("{now} {}", if outputs { "▴" } else { "▾" }), Spot::Outputs);
        d.button(16.0 + bw + 10.0, y, "Sound settings", Spot::SoundSettings);
        d
    }

    fn draw_clips<'a>(&'a self, at: usize, scale: f32, f: &'a Fonts, p: &'a Palette) -> Pen<'a> {
        // As many as fit, the chosen one among them.
        const MOST_H: f32 = 420.0;
        let tall = |c: &Clip| if matches!(c.what, What::Picture(_)) { 112.0 } else { 58.0 };
        let clips = &self.fly.clips;
        let mut from = 0;
        while from < at && clips[from..=at.min(clips.len().saturating_sub(1))].iter().map(|c| tall(c) + 8.0).sum::<f32>() > MOST_H { from += 1; }
        let mut h = 0.0;
        let shown: Vec<usize> = (from..clips.len()).take_while(|i| { h += tall(&clips[*i]) + 8.0; h <= MOST_H }).collect();
        let list: f32 = shown.iter().map(|i| tall(&clips[*i]) + 8.0).sum();
        let (w, h) = (400.0, 56.0 + if clips.is_empty() { 70.0 } else { list } + 38.0);
        let mut d = Pen::new(w, h, scale, f, p, &self.fly.hover);
        let (text, soft) = (p.on_surface, p.on_surface_variant);
        d.text("Copied lately", 18.0, 29.0, 15.5, Weight::Medium, Align::Start, text);
        if clips.iter().any(|c| !c.pinned) {
            d.text("Clear all", w - 18.0, 29.0, 13.0, Weight::Regular, Align::End, if d.over(&Spot::Clear) { text } else { soft });
            d.spot((w - 88.0, 12.0, 80.0, 34.0), Spot::Clear);
        }
        let mut y = 56.0;
        if clips.is_empty() { d.text("What you copy is here, until you clear it", w / 2.0, y + 32.0, 13.0, Weight::Regular, Align::Center, soft); y += 70.0; }
        for i in shown {
            let (c, th) = (&clips[i], tall(&clips[i]));
            d.c.rounded_rect(14.0, y, w - 28.0, th, 10.0, p.surface_container);
            if i == at { d.c.rounded_rect_outline(14.0, y, w - 28.0, th, 10.0, 2.0, p.primary); }
            d.spot((14.0, y, w - 28.0, th), Spot::Clip(i));
            let (kind, words) = match &c.what {
                What::Text(t) => ("Text".to_string(), t.clone()),
                What::Link(t) => ("Link".into(), t.clone()),
                What::Picture(_) => ("Picture".into(), String::new()),
                What::Files(v) if v.len() == 1 => ("1 file".into(), v[0].clone()),
                What::Files(v) => (format!("{} files", v.len()), format!("{} and {} more", v[0], v.len() - 1)),
            };
            d.text(&kind, 28.0, y + 17.0, 11.5, Weight::Regular, Align::Start, soft);
            let words = d.cut(&words, 14.0, Weight::Regular, w - 100.0);
            d.text(&words, 28.0, y + 38.0, 14.0, Weight::Regular, Align::Start, text);
            if let What::Picture(Some(img)) = &c.what {
                let s = (150.0 / img.width() as f32).min(74.0 / img.height() as f32);
                d.c.image_cover(img, 28.0, y + 28.0, img.width() as f32 * s, img.height() as f32 * s, 6.0);
            }
            let pin = Spot::Pin(i);
            if d.over(&pin) { d.c.circle(w - 38.0, y + th / 2.0, 15.0, text.with_alpha(0.12)); }
            d.c.symbol(Symbol::Pin, w - 38.0, y + th / 2.0, 17.0, if c.pinned { p.primary } else { text.with_alpha(0.45) });
            d.spot((w - 56.0, y + th / 2.0 - 18.0, 36.0, 36.0), pin);
            y += th + 8.0;
        }
        d.text("Windows key and V. Passwords are never kept here.", 18.0, h - 20.0, 12.0, Weight::Regular, Align::Start, soft);
        d
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_emoji<'a>(&'a self, find: &str, group: usize, at: usize, scroll: usize, scale: f32, f: &'a Fonts, p: &'a Palette) -> Pen<'a> {
        const CELL: (f32, f32) = (61.0, 54.0);
        let (w, h) = (16.0 * 2.0 + CELL.0 * COLUMNS as f32, 112.0 + CELL.1 * ROWS as f32 + 38.0);
        let mut d = Pen::new(w, h, scale, f, p, &self.fly.hover);
        let (text, soft) = (p.on_surface, p.on_surface_variant);
        d.c.rounded_rect(16.0, 16.0, w - 32.0, 38.0, 19.0, p.surface_container_lowest);
        d.c.rounded_rect_outline(16.0, 16.0, w - 32.0, 38.0, 19.0, 2.0, p.primary);
        d.c.symbol(Symbol::Search, 36.0, 35.0, 16.0, soft);
        let typed = d.cut(if find.is_empty() { "Find an emoji" } else { find }, 14.0, Weight::Regular, w - 90.0);
        d.text(&typed, 54.0, 35.0, 14.0, Weight::Regular, Align::Start, if find.is_empty() { soft } else { text });
        let caret = if find.is_empty() { 0.0 } else { Canvas::text_width(f, &typed, 14.0, Weight::Regular) };
        d.c.rounded_rect(53.0 + caret, 26.0, 1.5, 18.0, 0.0, p.primary);
        let mut x = 16.0;
        for (i, (name, _)) in GROUPS.iter().enumerate() {
            let gw = Canvas::text_width(f, name, 12.5, Weight::Medium) + 24.0;
            let on = find.is_empty() && i == group;
            d.c.rounded_rect(x, 66.0, gw, 30.0, 15.0, if on { p.primary } else { p.surface.layer(text, if d.over(&Spot::Group(i)) { 0.2 } else { 0.11 }) });
            d.text(name, x + gw / 2.0, 81.0, 12.5, if on { Weight::Medium } else { Weight::Regular }, Align::Center, if on { p.on_primary } else { text });
            d.spot((x, 66.0, gw, 30.0), Spot::Group(i));
            x += gw + 6.0;
        }
        let all = found(find, group, &self.fly.lately);
        if all.is_empty() { d.text("Nothing by that name", w / 2.0, 220.0, 13.5, Weight::Regular, Align::Center, soft); }
        for (n, e) in all.iter().enumerate().skip(scroll * COLUMNS).take(COLUMNS * ROWS) {
            let i = n - scroll * COLUMNS;
            let (cx, cy) = (16.0 + (i % COLUMNS) as f32 * CELL.0, 106.0 + (i / COLUMNS) as f32 * CELL.1);
            if n == at { d.c.rounded_rect(cx + 2.0, cy, CELL.0 - 4.0, CELL.1 - 2.0, 10.0, text.with_alpha(0.14)); }
            if let Some(img) = emoji_picture(e.ch) {
                let s = 30.0 / img.width().max(img.height()) as f32;
                let (iw, ih) = (img.width() as f32 * s, img.height() as f32 * s);
                d.c.image_cover(&img, cx + (CELL.0 - iw) / 2.0, cy + (CELL.1 - ih) / 2.0, iw, ih, 0.0);
            } else {
                d.text(&e.ch.to_string(), cx + CELL.0 / 2.0, cy + CELL.1 / 2.0, 24.0, Weight::Regular, Align::Center, text);
            }
            d.spot((cx, cy, CELL.0, CELL.1), Spot::Emoji(n));
        }
        let rows = all.len().div_ceil(COLUMNS);
        if rows > ROWS {
            let (th, full) = (CELL.1 * ROWS as f32, rows as f32);
            d.c.rounded_rect(w - 9.0, 106.0 + th * scroll as f32 / full, 4.0, th * ROWS as f32 / full, 2.0, text.with_alpha(0.3));
        }
        let name = all.get(at).map(|e| { let mut c = e.name.chars(); c.next().map(|a| a.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default() + ". " }).unwrap_or_default();
        let says = d.cut(&format!("{name}Windows key and period opens this anywhere you type."), 12.0, Weight::Regular, w - 36.0);
        d.text(&says, 18.0, h - 20.0, 12.0, Weight::Regular, Align::Start, soft);
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_begins_on_its_sunday() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 30).unwrap();
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(month_at(today, 0, false), (d(2026, 11, 29), d(2026, 12, 1)));
        assert_eq!(month_at(today, 1, false), (d(2026, 12, 27), d(2027, 1, 1)));
        assert_eq!(month_at(today, -12, false).1, d(2025, 12, 1));
        assert_eq!(month_at(today, 0, true).0, d(2026, 11, 30));
    }

    #[test]
    fn the_next_alarm_is_the_soonest_one_that_is_on() {
        // a Wednesday
        let now = Local.with_ymd_and_hms(2026, 12, 30, 21, 40, 0).unwrap();
        let clock = json!({"alarms": [
            {"time": "05:30", "days": [1, 2, 3, 4, 5], "enabled": true}, {"time": "22:00", "days": [], "enabled": false}, {"time": "09:00", "days": [6], "enabled": true}]});
        assert_eq!(next_alarm(&clock, now), Local.with_ymd_and_hms(2026, 12, 31, 5, 30, 0).single());
        assert_eq!(next_alarm(&json!({}), now), None);
        assert_eq!(next_alarm(&json!({"alarms": [{"time": "21:00", "days": [3], "enabled": true}]}), now), Local.with_ymd_and_hms(2027, 1, 6, 21, 0, 0).single());
    }

    #[test]
    fn a_password_is_never_kept_and_one_form_is_enough_for_text() {
        let m = |v: &[&str]| wanted(&v.iter().map(|x| x.to_string()).collect::<Vec<_>>());
        assert!(m(&["text/plain", "x-kde-passwordManagerHint"]).is_empty());
        assert_eq!(m(&["text/html", "text/plain", "text/plain;charset=utf-8"]), ["text/plain;charset=utf-8"]);
        assert_eq!(m(&["image/png", "image/bmp"]), ["image/png"]);
        assert_eq!(m(&["text/plain", "text/uri-list", "x-special/gnome-copied-files"]).len(), 3);
        assert!(m(&["application/x-thing"]).is_empty());
    }

    #[test]
    fn what_was_copied_is_said_as_what_it_is() {
        let of = |m: &str, t: &str| pictured(&[(m.to_string(), t.as_bytes().to_vec())]);
        assert!(matches!(of("text/plain", "  hello\n there "), Some(What::Text(t)) if t == "hello there"));
        assert!(matches!(of("text/plain", "https://brackhorn.com/"), Some(What::Link(t)) if t == "brackhorn.com"));
        assert!(matches!(of("text/uri-list", "file:///a/b%20c.jpg\r\nfile:///d\r\n"), Some(What::Files(v)) if v == ["b c.jpg", "d"]));
        assert!(of("text/plain", " \n").is_none());
    }

    #[test]
    fn every_app_that_plays_is_read() {
        let t = r#"[{"index": 7, "mute": false, "volume": {"front-left": {"value_percent": "80%"}, "front-right": {"value_percent": "60%"}}, "properties": {"application.name": "Firefox", "application.process.binary": "firefox"}}, {"index": 9, "mute": true, "volume": {"mono": {"value_percent": "45%"}}, "properties": {"media.name": "game"}}]"#;
        let v = sinks(t);
        assert_eq!((v[0].id, v[0].name.as_str(), v[0].icon.as_str(), v[0].volume), (7, "Firefox", "firefox", 0.8));
        assert_eq!((v[1].name.as_str(), v[1].muted), ("game", true));
        assert!(sinks("nothing").is_empty());
    }

    #[test]
    fn emoji_are_found_by_what_people_call_them() {
        assert!(emoji().len() > 1000);
        for (typed, ch) in [("fire", '🔥'), ("truck semi", '🚛'), ("lol", '😂'), ("yes", '✅'), ("heart", '❤'), ("thumbs up", '👍')] {
            assert!(found(typed, 0, &[]).iter().take(12).any(|e| e.ch == ch), "{typed}");
        }
        for (i, g) in GROUPS.iter().enumerate().skip(1) { assert!(found("", i, &[]).len() > 40, "{}", g.0); }
        assert_eq!(found("", 0, &['🔥', '👍']).len(), 2);
    }
}
