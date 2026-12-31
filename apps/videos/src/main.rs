//! Brackhorn Videos: decodes with ffmpeg (video as raw RGBA frames, audio as PCM played through PipeWire) and presents
//! frames paced by a shared clock. The picture is a layer of its own under the window's page, which is see-through over it.

mod bus;
mod decoder;
mod pipeline;
mod queue;
mod store;
mod subs;

use std::{os::unix::ffi::{OsStrExt, OsStringExt}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Arc, atomic::{AtomicU32, Ordering}}, time::{Duration, Instant}};

use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, Canvas, Color, Ctx, Fonts, KeyEvent, Keysym, Placement, Pointer, Symbol, Weight};
use bus::{Ask, Bus, Now};
use pipeline::Playback;
use store::Store;
use subs::{Source, Track};
use tiny_skia::Pixmap;

const IDLE: Duration = Duration::from_millis(2500);
const PANEL: f32 = 350.0;
const ROW: f32 = 72.0;
const SPEEDS: [f64; 7] = [0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0];

#[derive(Clone, Default)]
struct Info {
    width: u32,
    height: u32,
    /// How it's shown: quarter turns to the right, and how much wider than its pixels.
    turns: u32,
    stretch: f64,
    fps: f64,
    duration: f64,
    has_audio: bool,
}

fn ratio(text: &str, by: char) -> Option<f64> {
    let (a, b) = text.split_once(by)?;
    let v = a.parse::<f64>().ok()? / b.parse::<f64>().ok()?;
    (v.is_finite() && v > 0.0).then_some(v)
}

fn read_info(json: &serde_json::Value) -> Result<Info, String> {
    let streams: Vec<&serde_json::Value> = json["streams"].as_array().into_iter().flatten().collect();
    // (the picture on an album is a video too, to ffmpeg)
    let v = streams.iter().find(|s| s["codec_type"] == "video" && s["disposition"]["attached_pic"] != 1).ok_or("There's no video in this file")?;
    let text = |k: &str| v[k].as_str().unwrap_or("");
    let turned = v["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64()).unwrap_or(0.0);
    let number = |v: &serde_json::Value| v.as_str().and_then(|t| t.parse::<f64>().ok());
    Ok(Info {
        width: v["width"].as_u64().unwrap_or(0) as u32,
        height: v["height"].as_u64().unwrap_or(0) as u32,
        turns: (-turned / 90.0).round().rem_euclid(4.0) as u32,
        stretch: ratio(text("sample_aspect_ratio"), ':').unwrap_or(1.0),
        fps: ratio(text("avg_frame_rate"), '/').or_else(|| ratio(text("r_frame_rate"), '/')).unwrap_or(30.0).min(240.0),
        duration: number(&json["format"]["duration"]).or_else(|| number(&v["duration"])).unwrap_or(0.0),
        has_audio: streams.iter().any(|s| s["codec_type"] == "audio"),
    })
}

fn probe(path: &Path) -> Result<(Info, Vec<Track>), String> {
    let out = Command::new("ffprobe").args(["-v", "error", "-show_streams", "-show_format", "-of", "json"]).arg(path).stdin(Stdio::null()).output().map_err(|_| "Videos needs ffmpeg, which isn't there".to_string())?;
    let json = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let info = read_info(&json).map_err(|e| if path.exists() { e } else { "This video isn't there any more".into() })?;
    if info.width == 0 || info.height == 0 { return Err("This file can't be played".into()); }
    Ok((info, subs::tracks(path, &json)))
}

/// How long a video is and what it looks like, for the list.
fn glimpse(path: &Path) -> (Option<f64>, Option<Pixmap>) {
    let out = Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(path).stdin(Stdio::null()).output().ok();
    let long = out.and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok());
    let at = format!("{:.2}", long.map_or(0.0, |l| (l * 0.15).min(120.0)));
    let (w, h) = (184u32, 104u32);
    let crop = format!("scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h}");
    let frame = Command::new("ffmpeg").args(["-v", "error", "-nostdin", "-threads", "1", "-ss", &at, "-i"]).arg(path).args(["-frames:v", "1", "-vf", &crop, "-f", "rawvideo", "-pix_fmt", "rgba", "-"]).stdin(Stdio::null()).stderr(Stdio::null()).output().ok();
    let picture = frame.filter(|o| o.stdout.len() == (w * h * 4) as usize).and_then(|o| Pixmap::from_vec(o.stdout, tiny_skia::IntSize::from_wh(w, h)?));
    (long, picture)
}

fn fmt_time(t: f64) -> String {
    let t = t.max(0.0) as u64;
    if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, (t / 60) % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) }
}

fn fmt_long(t: f64) -> String { if t >= 3600.0 { format!("{} h {} min", t as u64 / 3600, (t as u64 % 3600) / 60) } else if t >= 60.0 { format!("{} min", (t / 60.0).round()) } else { format!("{} s", t.round()) } }

fn fmt_speed(v: f64) -> String { format!("{v}×") }

/// Runs the system's file window; blocks, so not on the window's own thread.
fn pick(request: serde_json::Value) -> Result<Vec<PathBuf>, String> {
    let output = Command::new("brackhorn-picker").arg("--request").arg(request.to_string()).output().map_err(|e| format!("The window to choose a file didn't open: {e}"))?;
    if !output.status.success() { return Ok(Vec::new()); }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    Ok(value["paths"].as_array().into_iter().flatten().filter_map(|p| p.as_array().map(|b| b.iter().filter_map(|n| n.as_u64().and_then(|n| u8::try_from(n).ok())).collect::<Vec<u8>>())).map(|b| PathBuf::from(std::ffi::OsString::from_vec(b))).collect())
}

struct Item { path: PathBuf, long: Option<f64>, picture: Option<Pixmap> }

impl Item {
    fn name(&self) -> String { self.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
}

#[derive(Clone, Copy, PartialEq)]
enum Pop { None, Subtitles, Speed }

#[derive(Clone, Copy, PartialEq)]
enum Drag { None, Volume, Size }

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit { Play, Previous, Next, Seek, Mute, Volume, Speed, Subtitles, List, Fullscreen, Open, FromStart, NoSubtitles, Track(usize), SubtitleFile, Size, Earlier, Later, SetSpeed(usize), Item(usize), Remove(usize), Add, Keep, Inside }

#[derive(Clone, Copy)]
struct Spot { x: f32, y: f32, w: f32, h: f32, hit: Hit }

struct Player {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    list: Vec<Item>,
    on: usize,
    looking: bool,
    store: Store,
    saved: Instant,
    bus: Option<Bus>,
    info: Option<Info>,
    error: Option<String>,
    /// A short word about something, and until when.
    message: Option<(String, Instant)>,
    /// "Going on from 12:38", and until when.
    went_on: Option<(f64, Instant)>,
    frame_size: Option<(u32, u32)>,
    playback: Option<Playback>,
    decoder: decoder::Cache,
    playing: bool,
    speed: f64,
    /// Media time at `clock_start`.
    position: f64,
    clock_start: Option<Instant>,
    restart_pending: bool,
    restart_revision: u64,
    scrub_loading: bool,
    seeking: Option<f64>,
    generation: u64,
    /// Which opening counts, when one is chosen while another is still being read.
    opened: u64,
    opening: bool,
    tracks: Vec<Track>,
    track: Option<usize>,
    reading: Option<subs::Reading>,
    later: f64,
    said: String,
    /// Shared with the audio thread, as volume × 1000.
    volume: Arc<AtomicU32>,
    muted: bool,
    fullscreen: bool,
    show_list: bool,
    pop: Pop,
    pop_scroll: f32,
    list_scroll: f32,
    drag: Drag,
    hover: Option<Hit>,
    controls_until: Instant,
    ticking: bool,
    hiding: bool,
    picking: bool,
    last_click: Option<Instant>,
    initial: Vec<PathBuf>,
}

impl Player {
    fn path(&self) -> Option<&PathBuf> { self.list.get(self.on).map(|i| &i.path) }

    fn long(&self) -> f64 { self.info.as_ref().map_or(0.0, |i| i.duration) }

    fn now(&self) -> f64 {
        if self.playing { self.position + self.clock_start.map(|t| t.elapsed().as_secs_f64() * self.speed).unwrap_or(0.0) } else { self.position }
    }

    // The list and opening.

    /// Plays these from the first one on.
    fn take(&mut self, paths: Vec<PathBuf>, ctx: &mut Ctx<Self>) {
        if paths.is_empty() { return; }
        self.leave_it();
        self.list = paths.into_iter().map(|path| Item { path, long: None, picture: None }).collect();
        self.list_scroll = 0.0;
        self.open(0, ctx);
        self.look_at_list(ctx);
    }

    /// What was chosen: a kept list, one video with what follows it in its folder, or several.
    fn choose(&mut self, paths: Vec<PathBuf>, ctx: &mut Ctx<Self>) {
        let all = match paths.as_slice() {
            [one] if queue::is_list(one) => match queue::read(one) { Ok(l) => l, Err(e) => { self.error = Some(format!("Couldn't read the list: {e}")); return ctx.redraw(); } },
            [one] => queue::from_folder(one),
            _ => paths,
        };
        self.take(all, ctx);
    }

    /// Finds out how long each is and what it looks like, one after the other.
    fn look_at_list(&mut self, ctx: &mut Ctx<Self>) {
        if self.looking { return; }
        let Some(path) = self.list.iter().find(|i| i.picture.is_none() && i.long.is_none()).map(|i| i.path.clone()) else { return };
        self.looking = true;
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let (long, picture) = glimpse(&path);
            let _ = sender.send(Box::new(move |p: &mut Player, ctx: &mut Ctx<Player>| {
                p.looking = false;
                // (0 for what can't be read, so it isn't tried again)
                for i in p.list.iter_mut().filter(|i| i.path == path) { i.long = Some(long.unwrap_or(0.0)); i.picture = picture.clone(); }
                if p.show_list { ctx.redraw(); }
                p.look_at_list(ctx);
            }));
        });
    }

    /// Writes down where this one is.
    fn leave_it(&mut self) {
        let (at, long) = (self.now(), self.long());
        if self.info.is_none() { return; }
        if let Some(path) = self.path().cloned() { self.store.leave(&path, at, long, self.later); }
        self.store.volume = if self.muted { self.store.volume } else { self.volume.load(Ordering::Relaxed) as f32 / 1000.0 };
        self.store.save();
        self.saved = Instant::now();
    }

    fn open(&mut self, i: usize, ctx: &mut Ctx<Self>) {
        let Some(path) = self.list.get(i).map(|i| i.path.clone()) else { return };
        self.cancel();
        self.on = i;
        self.info = None;
        self.error = None;
        self.went_on = None;
        self.playing = false;
        self.position = 0.0;
        self.seeking = None;
        self.scrub_loading = false;
        self.restart_pending = false;
        self.frame_size = None;
        self.decoder = decoder::Cache::default();
        self.tracks.clear();
        self.track = None;
        self.reading = None;
        self.said.clear();
        self.pop = Pop::None;
        self.opening = true;
        self.opened += 1;
        ctx.place_picture(None);
        ctx.set_title(self.title());
        let (opened, sender) = (self.opened, ctx.sender());
        std::thread::spawn(move || {
            let result = probe(&path);
            let _ = sender.send(Box::new(move |p: &mut Player, ctx: &mut Ctx<Player>| {
                if p.opened != opened { return; }
                p.opening = false;
                match result {
                    Ok((info, tracks)) => {
                        let left = p.store.of(&path).unwrap_or_default();
                        p.later = left.later;
                        if left.at > 0.0 && left.at < info.duration - 1.0 {
                            p.position = left.at;
                            p.went_on = Some((left.at, Instant::now() + Duration::from_secs(8)));
                        }
                        p.info = Some(info);
                        p.tracks = tracks;
                        if p.store.subtitles {
                            let same = p.tracks.iter().position(|t| t.words && !t.language.is_empty() && t.language == p.store.language);
                            if let Some(t) = same.or_else(|| p.tracks.iter().position(|t| t.words)) { p.use_track(Some(t), ctx); }
                        }
                        p.set_playing(true, ctx);
                    }
                    Err(error) => { p.error = Some(error); p.show_controls(ctx); }
                }
                ctx.redraw();
            }));
        });
        ctx.redraw();
    }

    fn step(&mut self, by: isize, ctx: &mut Ctx<Self>) {
        // Back goes to the start first, once it's been playing for a moment.
        if by < 0 && (self.now() > 4.0 || self.on == 0) { return self.seek(0.0, ctx); }
        let to = self.on as isize + by;
        if to < 0 || to as usize >= self.list.len() { return; }
        self.leave_it();
        self.open(to as usize, ctx);
    }

    fn remove(&mut self, i: usize, ctx: &mut Ctx<Self>) {
        if i == self.on || i >= self.list.len() { return; }
        self.list.remove(i);
        if i < self.on { self.on -= 1; }
        self.say(ctx);
        ctx.redraw();
    }

    fn folder(&self) -> PathBuf {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
        self.path().and_then(|p| p.parent()).filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf).unwrap_or_else(|| { let v = home.join("Videos"); if v.is_dir() { v } else { home } })
    }

    /// Chooses files in a window of the system's, and does something with them.
    fn ask_files(&mut self, mut request: serde_json::Value, then: impl FnOnce(&mut Player, Vec<PathBuf>, &mut Ctx<Player>) + Send + 'static, ctx: &mut Ctx<Self>) {
        if self.picking { return; }
        self.picking = true;
        request["folder"] = self.folder().as_os_str().as_bytes().into();
        request["filter"] = 0.into();
        request["directory"] = false.into();
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let result = pick(request);
            let _ = sender.send(Box::new(move |p: &mut Player, ctx: &mut Ctx<Player>| {
                p.picking = false;
                match result { Ok(all) if all.is_empty() => {} Ok(all) => then(p, all, ctx), Err(e) => p.tell(e, ctx) }
                ctx.redraw();
            }));
        });
    }

    fn open_video(&mut self, ctx: &mut Ctx<Self>) {
        let kinds = serde_json::json!([["Videos and lists", [[1, "video/*"], [0, "*.m3u"], [0, "*.m3u8"]]], ["All files", [[0, "*"]]]]);
        self.ask_files(serde_json::json!({ "title": "Open a video", "accept_label": "Open", "multiple": true, "filters": kinds }), |p, all, ctx| p.choose(all, ctx), ctx);
    }

    fn add(&mut self, ctx: &mut Ctx<Self>) {
        self.ask_files(serde_json::json!({ "title": "Add to what plays next", "accept_label": "Add", "multiple": true, "filters": [["Videos", [[1, "video/*"]]]] }), |p, all, ctx| {
            if p.list.is_empty() { return p.take(all, ctx); }
            p.list.extend(all.into_iter().map(|path| Item { path, long: None, picture: None }));
            p.say(ctx);
            p.look_at_list(ctx);
        }, ctx);
    }

    fn keep(&mut self, ctx: &mut Ctx<Self>) {
        let name: Vec<u8> = b"What plays next.m3u8".to_vec();
        self.ask_files(serde_json::json!({ "title": "Keep as a list", "accept_label": "Keep", "multiple": false, "save": true, "name": name, "filters": [["Lists", [[0, "*.m3u8"]]]] }), |p, all, ctx| {
            let Some(to) = all.into_iter().next() else { return };
            let to = if queue::is_list(&to) { to } else { PathBuf::from(format!("{}.m3u8", to.display())) };
            let what: Vec<_> = p.list.iter().map(|i| (i.path.clone(), i.long.unwrap_or(0.0))).collect();
            match queue::write(&to, &what) { Ok(()) => p.tell(format!("Kept as {}", to.file_stem().map(|n| n.to_string_lossy()).unwrap_or_default()), ctx), Err(e) => p.tell(format!("Couldn't keep it: {e}"), ctx) }
        }, ctx);
    }

    fn tell(&mut self, what: impl Into<String>, ctx: &mut Ctx<Self>) {
        self.message = Some((what.into(), Instant::now() + Duration::from_secs(5)));
        self.show_controls(ctx);
        ctx.after(Duration::from_millis(5100), |_: &mut Player, ctx| ctx.redraw());
        ctx.redraw();
    }

    // Playing.

    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.playback = None;
        self.clock_start = None;
    }

    fn start(&mut self, ctx: &mut Ctx<Self>) {
        self.restart_pending = false;
        self.restart_revision = self.restart_revision.wrapping_add(1);
        self.cancel();
        let (Some(path), Some(info)) = (self.path().cloned(), self.info.clone()) else { return };
        let generation = self.generation;
        // Every frame keeps the detail it was filmed with: the graphics card fits it to the window.
        let (w, h) = (info.width, info.height);
        self.error = None;
        let sender = ctx.sender();
        self.playback = Some(pipeline::start(pipeline::Request {
            decoder: self.decoder.clone(), path, start: self.position, size: (w, h), fps: info.fps,
            preview: !self.playing || self.seeking.is_some(), audio: info.has_audio, speed: self.speed, volume: self.volume.clone(),
        }, move || sender.send(Box::new(move |p: &mut Player, ctx: &mut Ctx<Player>| {
            if p.generation != generation { return; }
            let Some(playback) = &p.playback else { return };
            let (frame, clock, ended, error) = pipeline::take(&playback.0);
            p.clock_start = if p.playing && p.seeking.is_none() { clock } else { None };
            let received = frame.is_some();
            if let Some(frame) = frame {
                p.scrub_loading = false;
                p.present(frame, w, h, ctx);
            }
            if received && let Some(target) = p.seeking && (target - p.position).abs() > 0.001 {
                p.scrub(target, ctx);
            }
            if ended { p.ended(error, ctx); }
        })).is_ok()));
        self.tick(ctx);
    }

    fn ended(&mut self, error: Option<String>, ctx: &mut Ctx<Self>) {
        self.position = self.long();
        self.playing = false;
        self.clock_start = None;
        self.leave_it();
        if error.is_none() && self.on + 1 < self.list.len() { return self.open(self.on + 1, ctx); }
        self.error = error;
        ctx.keep_awake(false);
        self.say(ctx);
        ctx.redraw();
    }

    fn set_playing(&mut self, play: bool, ctx: &mut Ctx<Self>) {
        if play && self.info.is_none() { if self.list.is_empty() { self.open_video(ctx); } return; }
        if play == self.playing { return; }
        if play {
            if self.position >= self.long() - 0.05 { self.position = 0.0; }
            self.playing = true;
            self.start(ctx);
        } else {
            self.position = self.now();
            self.playing = false;
            self.restart_pending = false;
            self.restart_revision = self.restart_revision.wrapping_add(1);
            self.cancel();
            self.leave_it();
        }
        // The screen stays on while something plays.
        ctx.keep_awake(play);
        self.say(ctx);
        self.show_controls(ctx);
        ctx.redraw();
    }

    fn set_speed(&mut self, speed: f64, ctx: &mut Ctx<Self>) {
        let speed = speed.clamp(0.5, 2.0);
        if speed == self.speed { return; }
        self.position = self.now();
        self.speed = speed;
        if self.playing { self.start(ctx); }
        self.say(ctx);
        self.show_controls(ctx);
        ctx.redraw();
    }

    /// Keep one preview decode in flight. Motion updates the latest target; accepting a frame starts the next preview if the pointer has moved.
    fn scrub(&mut self, t: f64, ctx: &mut Ctx<Self>) {
        let target = t.clamp(0.0, (self.long() - 0.1).max(0.0));
        self.seeking = Some(target);
        if !self.scrub_loading {
            self.scrub_loading = true;
            self.position = target;
            self.start(ctx);
        }
        ctx.redraw();
    }

    fn seek(&mut self, t: f64, ctx: &mut Ctx<Self>) {
        self.scrub_loading = false;
        self.went_on = None;
        self.position = t.clamp(0.0, (self.long() - 0.1).max(0.0));
        self.cancel();
        // Several in one turn are one, without waiting for more.
        if !self.restart_pending {
            self.restart_pending = true;
            let revision = self.restart_revision;
            ctx.after(Duration::ZERO, move |p: &mut Player, ctx| {
                if !p.restart_pending || p.restart_revision != revision { return; }
                p.restart_pending = false;
                p.start(ctx);
                ctx.redraw();
            });
        }
        self.say(ctx);
        self.show_controls(ctx);
        ctx.redraw();
    }

    fn present(&mut self, rgba: Vec<u8>, w: u32, h: u32, ctx: &mut Ctx<Self>) {
        ctx.set_picture(rgba, w, h);
        if self.frame_size != Some((w, h)) {
            self.frame_size = Some((w, h));
            self.sync_picture(ctx);
            ctx.redraw();
        }
        self.follow(ctx);
    }

    /// What's said now: drawn again only when it changes.
    fn follow(&mut self, ctx: &mut Ctx<Self>) {
        let said = match &self.reading { Some(r) => subs::at(&r.cues.lock().unwrap(), self.seeking.unwrap_or_else(|| self.now()) - self.later), None => String::new() };
        if said != self.said { self.said = said; ctx.redraw(); }
    }

    /// Four times a second while it plays: the time that shows, and now and then where it is for next time.
    fn tick(&mut self, ctx: &mut Ctx<Self>) {
        if self.ticking { return; }
        self.ticking = true;
        ctx.after(Duration::from_millis(250), |p: &mut Player, ctx| {
            p.ticking = false;
            if !p.playing { return; }
            if p.saved.elapsed() > Duration::from_secs(10) { p.leave_it(); }
            if p.went_on.is_some_and(|(_, until)| Instant::now() > until) { p.went_on = None; ctx.redraw(); }
            if p.controls() || p.show_list { ctx.redraw(); }
            p.say(ctx);
            p.tick(ctx);
        });
    }

    /// Tells the desktop what's playing.
    fn say(&self, _: &mut Ctx<Self>) {
        let Some(bus) = &self.bus else { return };
        bus.say(Now {
            title: self.list.get(self.on).map(Item::name).unwrap_or_default(), playing: self.playing, ready: self.info.is_some(), at: self.now(), long: self.long(), speed: self.speed,
            volume: self.volume.load(Ordering::Relaxed) as f64 / 1000.0, next: self.on + 1 < self.list.len(), previous: self.on > 0,
        });
    }

    fn asked(&mut self, what: Ask, ctx: &mut Ctx<Self>) {
        match what {
            Ask::Toggle => self.set_playing(!self.playing, ctx),
            Ask::Play => self.set_playing(true, ctx),
            Ask::Pause => self.set_playing(false, ctx),
            Ask::Next => self.step(1, ctx),
            Ask::Previous => self.step(-1, ctx),
            Ask::By(s) => { let t = self.now() + s; self.seek(t, ctx) }
            Ask::To(s) => self.seek(s, ctx),
            Ask::Volume(v) => { self.set_volume(v as f32); ctx.redraw(); }
            Ask::Speed(v) => self.set_speed(v, ctx),
        }
    }

    // Subtitles.

    fn use_track(&mut self, track: Option<usize>, ctx: &mut Ctx<Self>) {
        self.track = track;
        self.reading = None;
        self.said.clear();
        let (Some(t), Some(path)) = (track.and_then(|t| self.tracks.get(t)).cloned(), self.path().cloned()) else { return ctx.redraw() };
        let (opened, sender) = (self.opened, ctx.sender());
        self.reading = Some(subs::start(&path, &t.source, move |why| { let _ = sender.send(Box::new(move |p: &mut Player, ctx: &mut Ctx<Player>| if p.opened == opened { p.tell(why, ctx) })); }));
        ctx.redraw();
    }

    fn choose_track(&mut self, track: Option<usize>, ctx: &mut Ctx<Self>) {
        self.use_track(track, ctx);
        self.store.subtitles = track.is_some();
        if let Some(l) = track.and_then(|t| self.tracks.get(t)).map(|t| t.language.clone()).filter(|l| !l.is_empty()) { self.store.language = l; }
        self.store.save();
    }

    fn subtitle_file(&mut self, ctx: &mut Ctx<Self>) {
        let kinds = serde_json::json!([["Subtitles", [[0, "*.srt"], [0, "*.vtt"], [0, "*.ass"], [0, "*.ssa"]]], ["All files", [[0, "*"]]]]);
        self.ask_files(serde_json::json!({ "title": "Subtitles from a file", "accept_label": "Use", "multiple": false, "filters": kinds }), |p, all, ctx| {
            let Some(f) = all.into_iter().next() else { return };
            let at = p.tracks.iter().position(|t| t.source == Source::File(f.clone())).unwrap_or_else(|| {
                p.tracks.push(Track { name: f.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), language: String::new(), source: Source::File(f), words: true });
                p.tracks.len() - 1
            });
            p.choose_track(Some(at), ctx);
        }, ctx);
    }

    // Layout.

    /// The list is beside the video when there's room, and over it otherwise.
    fn beside(&self, ctx: &Ctx<Self>) -> f32 { if self.show_list && ctx.width >= 860.0 { PANEL } else { 0.0 } }

    fn view_w(&self, ctx: &Ctx<Self>) -> f32 { ctx.width - self.beside(ctx) }

    /// Where the picture goes, in logical pixels.
    fn video_rect(&self, ctx: &Ctx<Self>) -> Option<(i32, i32, i32, i32)> {
        let (fw, fh) = self.frame_size?;
        let info = self.info.as_ref()?;
        let (fw, fh) = (fw as f64 * info.stretch, fh as f64);
        let (fw, fh) = if info.turns % 2 == 1 { (fh, fw) } else { (fw, fh) };
        let (w, h) = (self.view_w(ctx) as f64, ctx.height as f64);
        let s = (w / fw).min(h / fh);
        let (dw, dh) = ((fw * s).round() as i32, (fh * s).round() as i32);
        Some(((w as i32 - dw) / 2, (h as i32 - dh) / 2, dw.max(1), dh.max(1)))
    }

    fn sync_picture(&self, ctx: &mut Ctx<Self>) {
        let turns = self.info.as_ref().map_or(0, |i| i.turns);
        let placement = self.frame_size.zip(self.video_rect(ctx)).map(|((fw, fh), dst)| {
            let (w, h) = if turns % 2 == 1 { (fh, fw) } else { (fw, fh) };
            Placement { src: (0.0, 0.0, w as f64, h as f64), dst, rotation: turns, below: true }
        });
        ctx.place_picture(placement);
    }

    fn controls(&self) -> bool {
        !self.playing || Instant::now() < self.controls_until || self.seeking.is_some() || self.drag != Drag::None || self.pop != Pop::None
    }

    fn show_controls(&mut self, ctx: &mut Ctx<Self>) {
        if !self.controls() { ctx.redraw(); }
        self.controls_until = Instant::now() + IDLE;
        self.hide_later(ctx);
    }

    /// One wait at a time, begun again until they're due to go.
    fn hide_later(&mut self, ctx: &mut Ctx<Self>) {
        if self.hiding { return; }
        self.hiding = true;
        ctx.after(self.controls_until.saturating_duration_since(Instant::now()) + Duration::from_millis(10), |p: &mut Player, ctx| {
            p.hiding = false;
            if Instant::now() < p.controls_until { p.hide_later(ctx); } else { ctx.redraw(); }
        });
    }

    fn pill(&self, label: &str) -> f32 { Canvas::text_width(&self.fonts, label, 13.5, Weight::Medium) + 26.0 }

    /// The menu over its button: where, and how tall all of it is.
    fn pop_rect(&self, ctx: &Ctx<Self>) -> Option<(f32, f32, f32, f32)> {
        let (vw, h) = (self.view_w(ctx), ctx.height);
        let (w, tall, right) = match self.pop {
            Pop::None => return None,
            Pop::Subtitles => (320.0, 46.0 + (self.tracks.len() + 2) as f32 * 36.0 + 104.0, 120.0),
            Pop::Speed => (150.0, 12.0 + SPEEDS.len() as f32 * 34.0, 250.0),
        };
        let bottom = h - 104.0;
        let tall = tall.min(bottom - 12.0);
        Some(((vw - right - w).max(10.0), bottom - tall, w, tall))
    }

    fn list_bottom(&self, ctx: &Ctx<Self>) -> f32 { (54.0 + self.list.len() as f32 * ROW).min(ctx.height - 70.0) }

    /// Everything that can be pressed, what's on top first.
    fn spots(&self, ctx: &Ctx<Self>) -> Vec<Spot> {
        let (vw, h) = (self.view_w(ctx), ctx.height);
        let mut all = Vec::new();
        let mut put = |x: f32, y: f32, w: f32, h: f32, hit: Hit| all.push(Spot { x, y, w, h, hit });
        if self.show_list {
            let x = ctx.width - PANEL;
            let bottom = self.list_bottom(ctx);
            let add = self.pill("Add") + 10.0;
            put(x + 18.0, bottom + 12.0, add, 37.0, Hit::Add);
            put(x + 26.0 + add, bottom + 12.0, self.pill("Keep as a list") + 10.0, 37.0, Hit::Keep);
            for i in 0..self.list.len() {
                let y = 50.0 + i as f32 * ROW - self.list_scroll;
                let (top, end) = (y.max(50.0), (y + 68.0).min(bottom));
                if end <= top { continue; }
                if i != self.on && y >= 50.0 { put(x + PANEL - 48.0, y + 20.0, 28.0, 28.0, Hit::Remove(i)); }
                put(x + 18.0, top, PANEL - 36.0, end - top, Hit::Item(i));
            }
            put(x, 0.0, PANEL, h, Hit::Inside);
        }
        if let Some((x, y, w, tall)) = self.pop_rect(ctx) {
            if self.pop == Pop::Speed {
                for i in 0..SPEEDS.len() { put(x + 6.0, y + 6.0 + i as f32 * 34.0, w - 12.0, 34.0, Hit::SetSpeed(i)); }
            } else {
                let foot = y + tall - 104.0;
                let rows = std::iter::once(Hit::NoSubtitles).chain((0..self.tracks.len()).map(Hit::Track)).chain([Hit::SubtitleFile]);
                for (i, hit) in rows.enumerate() {
                    let ry = y + 40.0 + i as f32 * 36.0 - self.pop_scroll;
                    let (top, end) = (ry.max(y + 40.0), (ry + 36.0).min(foot));
                    let words = match hit { Hit::Track(t) => self.tracks[t].words, _ => true };
                    if end > top && words { put(x + 6.0, top, w - 12.0, end - top, hit); }
                }
                put(x + 64.0, foot + 14.0, w - 74.0, 30.0, Hit::Size);
                put(x + 138.0, foot + 52.0, 50.0, 37.0, Hit::Earlier);
                put(x + w - 68.0, foot + 52.0, 50.0, 37.0, Hit::Later);
            }
            put(x, y, w, tall, Hit::Inside);
        }
        if self.went_on.is_some() { let w = self.pill("From the start") + 16.0; put(28.0 + 16.0 + self.went_text_w() + 14.0, 36.0, w, 37.0, Hit::FromStart); }
        if self.list.is_empty() { let w = self.pill("Open a video") + 16.0; put((vw - w) / 2.0, h / 2.0 + 6.0, w, 40.0, Hit::Open); }
        if !self.controls() || self.list.is_empty() { return all; }
        let row = h - 48.0;
        put(24.0, h - 112.0, vw - 48.0, 28.0, Hit::Seek);
        put(22.0, row - 18.0, 36.0, 36.0, Hit::Previous);
        put(73.0, row - 26.0, 52.0, 52.0, Hit::Play);
        put(141.0, row - 18.0, 36.0, 36.0, Hit::Next);
        put(188.0, row - 18.0, 34.0, 36.0, Hit::Mute);
        if vw >= 740.0 { put(224.0, row - 16.0, 118.0, 32.0, Hit::Volume); }
        let mut x = vw - 30.0 - 36.0;
        put(x, row - 18.0, 36.0, 36.0, Hit::Fullscreen);
        for (label, hit) in [("Playing next".to_string(), Hit::List), ("Subtitles".to_string(), Hit::Subtitles), (fmt_speed(self.speed), Hit::Speed)] {
            let w = self.pill(&label);
            x -= w + 10.0;
            put(x, row - 17.0, w, 34.0, hit);
        }
        put(0.0, h - 120.0, vw, 120.0, Hit::Inside);
        all
    }

    fn hit(&self, x: f32, y: f32, ctx: &Ctx<Self>) -> Option<Hit> { self.spots(ctx).into_iter().find(|s| x >= s.x && x < s.x + s.w && y >= s.y && y < s.y + s.h).map(|s| s.hit) }

    fn went_text_w(&self) -> f32 { self.went_on.map_or(0.0, |(t, _)| Canvas::text_width(&self.fonts, &format!("Going on from {}", fmt_time(t)), 14.0, Weight::Medium)) }

    fn seek_track(&self, ctx: &Ctx<Self>) -> (f32, f32) {
        let wide = |t: f64| Canvas::text_width(&self.fonts, &fmt_time(t), 13.5, Weight::Medium);
        let (a, b) = (30.0 + wide(self.long()) + 16.0, self.view_w(ctx) - 30.0 - wide(self.long()) - 16.0);
        (a, (b - a).max(20.0))
    }

    fn set_volume(&mut self, v: f32) {
        self.muted = false;
        self.volume.store((v.clamp(0.0, 1.0) * 1000.0) as u32, Ordering::Relaxed);
    }

    fn mute(&mut self) {
        let v = self.volume.load(Ordering::Relaxed) as f32 / 1000.0;
        if self.muted || v == 0.0 { let back = if self.store.volume > 0.0 { self.store.volume } else { 1.0 }; self.set_volume(back); } else { self.store.volume = v; self.muted = true; self.volume.store(0, Ordering::Relaxed); }
    }

    fn set_fullscreen(&mut self, on: bool, ctx: &mut Ctx<Self>) {
        self.fullscreen = on;
        ctx.set_fullscreen(on);
    }

    fn pull(&mut self, x: f32, ctx: &mut Ctx<Self>) {
        match self.drag {
            Drag::Volume => self.set_volume((x - 228.0) / 110.0),
            Drag::Size => if let Some((px, _, w, _)) = self.pop_rect(ctx) { self.store.size = ((x - px - 72.0) / (w - 90.0)).clamp(0.0, 1.0); },
            Drag::None => {}
        }
        ctx.redraw();
    }

    fn act(&mut self, hit: Hit, x: f32, ctx: &mut Ctx<Self>) {
        match hit {
            Hit::Play => self.set_playing(!self.playing, ctx),
            Hit::Previous => self.step(-1, ctx),
            Hit::Next => self.step(1, ctx),
            Hit::Seek => if self.info.is_some() { let (a, w) = self.seek_track(ctx); let t = ((x - a) / w).clamp(0.0, 1.0) as f64 * self.long(); self.went_on = None; self.scrub(t, ctx); },
            Hit::Mute => self.mute(),
            Hit::Volume => { self.drag = Drag::Volume; self.pull(x, ctx); }
            Hit::Speed => self.pop = if self.pop == Pop::Speed { Pop::None } else { Pop::Speed },
            Hit::Subtitles => { self.pop = if self.pop == Pop::Subtitles { Pop::None } else { Pop::Subtitles }; self.pop_scroll = 0.0; }
            Hit::List => { self.show_list = !self.show_list; self.sync_picture(ctx); }
            Hit::Fullscreen => self.set_fullscreen(!self.fullscreen, ctx),
            Hit::Open => self.open_video(ctx),
            Hit::FromStart => { self.went_on = None; self.seek(0.0, ctx); }
            Hit::NoSubtitles => self.choose_track(None, ctx),
            Hit::Track(t) => self.choose_track(Some(t), ctx),
            Hit::SubtitleFile => self.subtitle_file(ctx),
            Hit::Size => { self.drag = Drag::Size; self.pull(x, ctx); }
            Hit::Earlier | Hit::Later => { self.later = ((self.later + if hit == Hit::Later { 0.1 } else { -0.1 }) * 10.0).round() / 10.0; self.follow(ctx); }
            Hit::SetSpeed(i) => { self.pop = Pop::None; self.set_speed(SPEEDS[i], ctx); }
            Hit::Item(i) => if i == self.on { self.set_playing(!self.playing, ctx) } else { self.leave_it(); self.open(i, ctx) },
            Hit::Remove(i) => self.remove(i, ctx),
            Hit::Add => self.add(ctx),
            Hit::Keep => self.keep(ctx),
            Hit::Inside => {}
        }
        self.show_controls(ctx);
        ctx.redraw();
    }

    // Drawing.

    fn draw_said(&self, c: &mut Canvas, ctx: &Ctx<Self>) {
        if self.said.is_empty() { return; }
        let (vw, h) = (self.view_w(ctx), ctx.height);
        let size = (h * (0.015 + 0.04 * self.store.size)).max(13.0);
        let lines: Vec<String> = self.said.lines().flat_map(|l| Canvas::wrap(&self.fonts, l, size, Weight::Medium, vw * 0.88, 4)).collect();
        let line = size * 1.3;
        let bottom = if self.controls() { h - 176.0 } else { h - (h * 0.06).max(24.0) };
        for (i, l) in lines.iter().enumerate() {
            let y = bottom - (lines.len() - 1 - i) as f32 * line - line / 2.0;
            let edge = (size / 15.0).max(1.0);
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7), (0.5, 1.8)] {
                c.text(&self.fonts, l, vw / 2.0 + dx * edge, y + dy * edge, size, Weight::Medium, Align::Center, Color::rgba(0.0, 0.0, 0.0, 0.75));
            }
            c.text(&self.fonts, l, vw / 2.0, y, size, Weight::Medium, Align::Center, Color::rgba(1.0, 1.0, 1.0, 1.0));
        }
    }

    fn draw_card(&self, c: &mut Canvas, (x, y, w, h): (f32, f32, f32, f32)) {
        let p = &self.palette;
        c.shadow(x, y, w, h, 13.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        c.rounded_rect(x, y, w, h, 13.0, p.surface_container.with_alpha(0.96));
        c.rounded_rect_outline(x, y, w, h, 13.0, 1.0, p.outline_variant);
    }

    fn draw_button(&self, c: &mut Canvas, s: &Spot, label: &str) {
        let p = &self.palette;
        let bg = if self.hover == Some(s.hit) { p.surface_container_highest.layer(p.on_surface, 0.1) } else { p.surface_container_highest };
        c.rounded_rect(s.x, s.y, s.w, s.h, s.h / 2.0, bg);
        c.text(&self.fonts, label, s.x + s.w / 2.0, s.y + s.h / 2.0, 14.0, Weight::Medium, Align::Center, p.on_surface);
    }

    fn draw_controls(&self, c: &mut Canvas, ctx: &Ctx<Self>, spots: &[Spot]) {
        let (f, p) = (&*self.fonts, &self.palette);
        let (vw, h) = (self.view_w(ctx), ctx.height);
        let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
        for i in 0..38 { c.rounded_rect(0.0, h - 190.0 + i as f32 * 5.0, vw, 5.0, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.78 * (i as f32 / 37.0).powf(1.4))); }
        let long = self.long();
        let now = self.seeking.unwrap_or_else(|| self.now()).clamp(0.0, long.max(0.0));
        let (sx, sw) = self.seek_track(ctx);
        let sy = h - 98.0;
        c.text(f, &fmt_time(now), 30.0, sy, 13.5, Weight::Medium, Align::Start, white(1.0));
        c.text(f, &fmt_time(long), vw - 30.0, sy, 13.5, Weight::Medium, Align::End, white(1.0));
        c.slider(sx, sy, sw, if long > 0.0 { (now / long) as f32 } else { 0.0 }, p.primary_container, white(0.28), p.primary_container);
        for s in spots {
            let (cx, cy) = (s.x + s.w / 2.0, s.y + s.h / 2.0);
            let over = self.hover == Some(s.hit);
            if over && matches!(s.hit, Hit::Previous | Hit::Next | Hit::Mute | Hit::Fullscreen) { c.circle(cx, cy, 18.0, white(0.16)); }
            match s.hit {
                Hit::Play => {
                    let (bg, fg) = p.accent_fill();
                    c.circle(cx, cy, 26.0, if over { bg.layer(fg, 0.12) } else { bg });
                    if self.playing { c.rounded_rect(cx - 6.5, cy - 8.0, 4.5, 16.0, 1.0, fg); c.rounded_rect(cx + 2.0, cy - 8.0, 4.5, 16.0, 1.0, fg); } else { c.symbol(Symbol::Play, cx + 1.5, cy, 22.0, fg); }
                }
                Hit::Previous | Hit::Next => {
                    let d = if s.hit == Hit::Next { 1.0 } else { -1.0 };
                    let fg = white(if s.hit == Hit::Previous || self.on + 1 < self.list.len() { 1.0 } else { 0.35 });
                    for o in [-7.0, 0.0] { c.polygon(&[(cx + d * o, cy - 5.0), (cx + d * (o + 7.0), cy), (cx + d * o, cy + 5.0)], fg, 0.0, fg); }
                    c.rounded_rect(if d > 0.0 { cx + 7.0 } else { cx - 9.0 }, cy - 5.0, 2.0, 10.0, 0.0, fg);
                }
                Hit::Mute => c.symbol(if self.muted || self.volume.load(Ordering::Relaxed) == 0 { Symbol::VolumeMute } else { Symbol::VolumeLevel(2) }, cx, cy, 18.0, white(1.0)),
                Hit::Volume => c.slider(228.0, cy, 110.0, self.volume.load(Ordering::Relaxed) as f32 / 1000.0, p.primary_container, white(0.28), p.primary_container),
                Hit::Fullscreen => c.symbol(if self.fullscreen { Symbol::Restore } else { Symbol::Maximize }, cx, cy, 17.0, white(1.0)),
                Hit::Speed | Hit::Subtitles | Hit::List => {
                    let (label, on) = match s.hit { Hit::Speed => (fmt_speed(self.speed), self.pop == Pop::Speed), Hit::Subtitles => ("Subtitles".into(), self.pop == Pop::Subtitles || self.track.is_some()), _ => ("Playing next".into(), self.show_list) };
                    if on { c.rounded_rect(s.x, s.y, s.w, s.h, s.h / 2.0, p.secondary_container); } else if over { c.rounded_rect(s.x, s.y, s.w, s.h, s.h / 2.0, white(0.16)); }
                    c.text(f, &label, cx, cy, 13.5, Weight::Medium, Align::Center, if on { p.on_secondary_container } else { white(1.0) });
                }
                _ => {}
            }
        }
    }

    fn draw_pop(&self, c: &mut Canvas, ctx: &Ctx<Self>, spots: &[Spot]) {
        let Some((x, y, w, tall)) = self.pop_rect(ctx) else { return };
        let (f, p) = (&*self.fonts, &self.palette);
        self.draw_card(c, (x, y, w, tall));
        let tick = |c: &mut Canvas, cy: f32| { c.line(x + w - 30.0, cy, x + w - 26.0, cy + 4.0, 1.8, p.primary_container); c.line(x + w - 26.0, cy + 4.0, x + w - 18.0, cy - 5.0, 1.8, p.primary_container); };
        if self.pop == Pop::Speed {
            for s in spots { if let Hit::SetSpeed(i) = s.hit {
                if self.hover == Some(s.hit) { c.rounded_rect(s.x, s.y, s.w, s.h, 7.0, p.surface_container_highest); }
                c.text(f, &if SPEEDS[i] == 1.0 { "Normal".to_string() } else { fmt_speed(SPEEDS[i]) }, s.x + 12.0, s.y + 17.0, 14.0, Weight::Regular, Align::Start, p.on_surface);
                if SPEEDS[i] == self.speed { tick(c, s.y + 17.0); }
            } }
            return;
        }
        let foot = y + tall - 104.0;
        let names = std::iter::once((Hit::NoSubtitles, "Off".to_string(), true)).chain(self.tracks.iter().enumerate().map(|(i, t)| (Hit::Track(i), if t.words { t.name.clone() } else { format!("{} (pictures)", t.name) }, t.words))).chain([(Hit::SubtitleFile, "From a file…".to_string(), true)]);
        for (i, (hit, name, can)) in names.enumerate() {
            let ry = y + 40.0 + i as f32 * 36.0 - self.pop_scroll;
            if ry < y + 22.0 || ry + 36.0 > foot + 14.0 { continue; }
            if self.hover == Some(hit) { c.rounded_rect(x + 6.0, ry, w - 12.0, 36.0, 7.0, p.surface_container_highest); }
            c.text(f, &Canvas::ellipsize(f, &name, 14.0, Weight::Regular, w - 66.0), x + 18.0, ry + 18.0, 14.0, Weight::Regular, Align::Start, p.on_surface.with_alpha(if can { 1.0 } else { 0.4 }));
            if (hit == Hit::NoSubtitles && self.track.is_none()) || matches!(hit, Hit::Track(t) if self.track == Some(t)) { tick(c, ry + 18.0); }
        }
        c.rounded_rect(x + 1.0, y + 8.0, w - 2.0, 32.0, 0.0, p.surface_container);
        c.text(f, "Subtitles", x + 18.0, y + 24.0, 14.5, Weight::Medium, Align::Start, p.on_surface);
        c.rounded_rect(x + 1.0, foot, w - 2.0, 90.0, 0.0, p.surface_container);
        c.rounded_rect(x + 18.0, foot + 4.0, w - 36.0, 1.0, 0.0, p.outline_variant);
        c.text(f, "Size", x + 18.0, foot + 29.0, 14.0, Weight::Regular, Align::Start, p.on_surface);
        c.slider(x + 72.0, foot + 29.0, w - 90.0, self.store.size, p.primary_container, p.surface_container_highest, p.primary_container);
        c.text(f, "Earlier or later", x + 18.0, foot + 70.0, 14.0, Weight::Regular, Align::Start, p.on_surface);
        for s in spots { match s.hit { Hit::Earlier => self.draw_button(c, s, "−"), Hit::Later => self.draw_button(c, s, "+"), _ => {} } }
        let later = format!("{}{:.1} s", if self.later > 0.0 { "+" } else if self.later < 0.0 { "−" } else { "" }, self.later.abs());
        c.text(f, &later, (x + 188.0 + x + w - 68.0) / 2.0, foot + 70.0, 13.5, Weight::Regular, Align::Center, p.on_surface);
    }

    fn draw_list(&self, c: &mut Canvas, ctx: &Ctx<Self>, spots: &[Spot]) {
        if !self.show_list { return; }
        let (f, p) = (&*self.fonts, &self.palette);
        let (x, h, bottom) = (ctx.width - PANEL, ctx.height, self.list_bottom(ctx));
        c.rounded_rect(x, 0.0, PANEL, h, 0.0, p.surface_container);
        for (i, item) in self.list.iter().enumerate() {
            let y = 50.0 + i as f32 * ROW - self.list_scroll;
            if y + 68.0 < 50.0 || y > bottom { continue; }
            let on = i == self.on;
            if on { c.rounded_rect(x + 18.0, y, PANEL - 36.0, 68.0, 10.0, p.secondary_container); } else if matches!(self.hover, Some(Hit::Item(n) | Hit::Remove(n)) if n == i) { c.rounded_rect(x + 18.0, y, PANEL - 36.0, 68.0, 10.0, p.surface_container_highest); }
            let (px, py) = (x + 26.0, y + 8.0);
            match &item.picture { Some(pic) => c.image_cover(pic, px, py, 92.0, 52.0, 6.0), None => { c.rounded_rect(px, py, 92.0, 52.0, 6.0, p.surface); c.symbol(Symbol::Play, px + 46.0, py + 26.0, 18.0, p.on_surface_variant.with_alpha(0.6)); } }
            let left = self.store.of(&item.path).unwrap_or_default();
            let (at, long) = if on { (self.now(), self.long()) } else { (left.at, item.long.filter(|l| *l > 0.0).unwrap_or(left.long)) };
            if at > 0.0 && long > 0.0 { c.corners_rect(px, py + 48.0, 92.0 * (at / long).clamp(0.02, 1.0) as f32, 4.0, [0.0, 0.0, 2.0, 6.0], p.primary_container); }
            let says = if on { if self.error.is_some() { "Can't be played" } else if self.playing { "Playing" } else if self.opening { "Opening" } else { "Paused" }.to_string() } else if left.at > 0.0 { format!("Watched to {}", fmt_time(left.at)) } else if long > 0.0 { fmt_long(long) } else { String::new() };
            let fg = if on { p.on_secondary_container } else { p.on_surface };
            let room = PANEL - 130.0 - if on { 30.0 } else { 54.0 };
            c.text(f, &Canvas::ellipsize(f, &item.name(), 14.0, Weight::Medium, room), x + 130.0, y + if says.is_empty() { 34.0 } else { 25.0 }, 14.0, Weight::Medium, Align::Start, fg);
            c.text(f, &says, x + 130.0, y + 44.0, 12.5, Weight::Regular, Align::Start, if on { fg.with_alpha(0.75) } else { p.on_surface_variant });
            if matches!(self.hover, Some(Hit::Item(n) | Hit::Remove(n)) if n == i && !on) {
                if self.hover == Some(Hit::Remove(i)) { c.circle(x + PANEL - 34.0, y + 34.0, 13.0, p.on_surface.with_alpha(0.14)); }
                c.symbol(Symbol::Close, x + PANEL - 34.0, y + 34.0, 12.0, p.on_surface_variant);
            }
        }
        // (over rows that are partly scrolled away)
        c.rounded_rect(x, 0.0, PANEL, 46.0, 0.0, p.surface_container);
        c.rounded_rect(x, bottom + 1.0, PANEL, h - bottom, 0.0, p.surface_container);
        c.rounded_rect(x, 0.0, 1.0, h, 0.0, p.outline_variant);
        c.text(f, "Playing next", x + 18.0, 28.0, 16.0, Weight::Medium, Align::Start, p.on_surface);
        c.text(f, &self.list.len().to_string(), ctx.width - 18.0, 28.0, 15.0, Weight::Regular, Align::End, p.on_surface_variant);
        for s in spots { match s.hit { Hit::Add => self.draw_button(c, s, "Add"), Hit::Keep => self.draw_button(c, s, "Keep as a list"), _ => {} } }
    }
}

impl App for Player {
    fn palette_changed(&mut self, palette: AppPalette) { self.palette = palette; }
    fn app_id(&self) -> &'static str { "brackhorn-videos" }
    fn title(&self) -> String { self.path().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Videos".into()) }
    fn initial_size(&self) -> (u32, u32) { (1120, 664) }
    fn initial_size_within(&self, room: Option<(u32, u32)>, _: f32) -> (u32, u32) { let r = room.unwrap_or((1120, 664)); (r.0.min(1120), r.1.min(664)) }
    fn min_size(&self) -> (u32, u32) { (600, 380) }
    fn resized(&mut self, ctx: &mut Ctx<Self>) { self.sync_picture(ctx); }

    fn started(&mut self, ctx: &mut Ctx<Self>) {
        let sender = std::sync::Mutex::new(ctx.sender());
        self.bus = Some(Bus::start(move |what| { let _ = sender.lock().unwrap().send(Box::new(move |p: &mut Player, ctx: &mut Ctx<Player>| p.asked(what, ctx))); }));
        let initial = std::mem::take(&mut self.initial);
        if !initial.is_empty() { self.choose(initial, ctx); }
    }

    fn close_requested(&mut self, _: &mut Ctx<Self>) -> bool { self.leave_it(); true }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (vw, h) = (self.view_w(ctx), ctx.height);
        let (f, p) = (self.fonts.clone(), self.palette.clone());
        c.rounded_rect(0.0, 0.0, ctx.width, h, 0.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        if let Some((x, y, w, h)) = self.video_rect(ctx) { c.replace_rect(x as f32, y as f32, w as f32, h as f32, Color::rgba(0.0, 0.0, 0.0, 0.0)); }
        let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
        if let Some(error) = &self.error {
            c.text(&f, "This one can't be played", vw / 2.0, h / 2.0 - 30.0, 16.0, Weight::Medium, Align::Center, white(1.0));
            for (i, l) in Canvas::wrap(&f, error, 13.5, Weight::Regular, vw - 60.0, 3).iter().enumerate() { c.text(&f, l, vw / 2.0, h / 2.0 - 4.0 + i as f32 * 20.0, 13.5, Weight::Regular, Align::Center, white(0.7)); }
        } else if self.list.is_empty() {
            c.text(&f, "Nothing is playing", vw / 2.0, h / 2.0 - 24.0, 16.0, Weight::Medium, Align::Center, white(0.85));
        } else if self.opening {
            c.text(&f, "Opening…", vw / 2.0, h / 2.0, 14.0, Weight::Regular, Align::Center, white(0.7));
        }
        self.draw_said(c, ctx);
        let spots = self.spots(ctx);
        if self.controls() && !self.list.is_empty() { self.draw_controls(c, ctx, &spots); }
        for s in &spots { if s.hit == Hit::Open { let (bg, fg) = p.accent_fill(); c.rounded_rect(s.x, s.y, s.w, s.h, 20.0, if self.hover == Some(Hit::Open) { bg.layer(fg, 0.1) } else { bg }); c.text(&f, "Open a video", s.x + s.w / 2.0, s.y + 20.0, 14.0, Weight::Medium, Align::Center, fg); } }
        if let Some((message, _)) = self.message.as_ref().filter(|(_, until)| Instant::now() < *until) {
            let room = vw - 90.0;
            let shown = Canvas::ellipsize(&f, message, 14.0, Weight::Medium, room);
            self.draw_card(c, (28.0, 24.0, Canvas::text_width(&f, &shown, 14.0, Weight::Medium) + 34.0, 44.0));
            c.text(&f, &shown, 45.0, 46.0, 14.0, Weight::Medium, Align::Start, p.on_surface);
        } else if let (Some((t, _)), Some(s)) = (self.went_on, spots.iter().find(|s| s.hit == Hit::FromStart)) {
            self.draw_card(c, (28.0, 24.0, s.x + s.w + 16.0 - 28.0, 61.0));
            c.text(&f, &format!("Going on from {}", fmt_time(t)), 44.0, 54.5, 14.0, Weight::Medium, Align::Start, p.on_surface);
            self.draw_button(c, s, "From the start");
        }
        self.draw_pop(c, ctx, &spots);
        self.draw_list(c, ctx, &spots);
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let volume = self.volume.load(Ordering::Relaxed) as f32 / 1000.0;
        let ctrl = ctx.modifiers.ctrl;
        let speed = |by: isize, now: f64| SPEEDS[(SPEEDS.iter().position(|s| *s >= now).unwrap_or(2) as isize + by).clamp(0, SPEEDS.len() as isize - 1) as usize];
        match e.keysym {
            Keysym::o | Keysym::O if ctrl => return self.open_video(ctx),
            Keysym::space | Keysym::k => self.set_playing(!self.playing, ctx),
            Keysym::Right | Keysym::l => { let t = self.now() + if ctrl { 60.0 } else { 5.0 }; self.seek(t, ctx); }
            Keysym::Left | Keysym::j => { let t = self.now() - if ctrl { 60.0 } else { 5.0 }; self.seek(t, ctx); }
            Keysym::Home => self.seek(0.0, ctx),
            Keysym::Page_Down | Keysym::n | Keysym::N => self.step(1, ctx),
            Keysym::Page_Up | Keysym::p | Keysym::P => self.step(-1, ctx),
            Keysym::Up => self.set_volume(volume + 0.05),
            Keysym::Down => self.set_volume(volume - 0.05),
            Keysym::m => self.mute(),
            Keysym::greater | Keysym::bracketright => { let s = speed(1, self.speed); self.set_speed(s, ctx); }
            Keysym::less | Keysym::bracketleft => { let s = speed(-1, self.speed); self.set_speed(s, ctx); }
            Keysym::c => { let to = if self.track.is_some() { None } else { self.tracks.iter().position(|t| t.words && t.language == self.store.language).or_else(|| self.tracks.iter().position(|t| t.words)) }; if to.is_none() && self.track.is_none() { self.tell("There are no subtitles with this one", ctx); } else { self.choose_track(to, ctx); } }
            Keysym::s => self.act(Hit::Subtitles, 0.0, ctx),
            Keysym::q | Keysym::Q => self.act(Hit::List, 0.0, ctx),
            Keysym::f | Keysym::F11 => self.set_fullscreen(!self.fullscreen, ctx),
            Keysym::Escape => {
                if self.pop != Pop::None { self.pop = Pop::None; } else if self.fullscreen { self.set_fullscreen(false, ctx); } else { self.leave_it(); return ctx.close(); }
            }
            _ => return,
        }
        self.show_controls(ctx);
        ctx.redraw();
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        match ev {
            Pointer::Motion { x, y } => {
                self.show_controls(ctx);
                if self.seeking.is_some() {
                    let (a, w) = self.seek_track(ctx);
                    let t = ((x - a) / w).clamp(0.0, 1.0) as f64 * self.long();
                    return self.scrub(t, ctx);
                }
                if self.drag != Drag::None { return self.pull(x, ctx); }
                let hover = self.hit(x, y, ctx);
                if hover != self.hover { self.hover = hover; ctx.redraw(); }
            }
            Pointer::Press { x, y, button: BTN_LEFT } => {
                if let Some(hit) = self.hit(x, y, ctx) {
                    if self.pop != Pop::None && matches!(hit, Hit::Seek | Hit::Play | Hit::Item(_)) { self.pop = Pop::None; }
                    return self.act(hit, x, ctx);
                }
                if self.pop != Pop::None { self.pop = Pop::None; return ctx.redraw(); }
                let now = Instant::now();
                if self.last_click.is_some_and(|t| now.duration_since(t).as_millis() < 400) {
                    // Two make it the whole screen; what the first one did is undone.
                    self.last_click = None;
                    self.set_fullscreen(!self.fullscreen, ctx);
                } else { self.last_click = Some(now); }
                if !self.list.is_empty() { self.set_playing(!self.playing, ctx); }
            }
            Pointer::Release { .. } => {
                if let Some(t) = self.seeking.take() { self.seek(t, ctx); }
                match std::mem::replace(&mut self.drag, Drag::None) { Drag::Size => self.store.save(), Drag::Volume => self.say(ctx), Drag::None => {} }
            }
            Pointer::Scroll { x, y, dy, discrete, .. } => {
                let by = if discrete != 0 { discrete as f32 * 40.0 } else { dy };
                if self.show_list && x >= ctx.width - PANEL {
                    let most = (self.list.len() as f32 * ROW + 4.0 - (self.list_bottom(ctx) - 50.0)).max(0.0);
                    self.list_scroll = (self.list_scroll + by).clamp(0.0, most);
                } else if let Some((_, _, _, tall)) = self.pop_rect(ctx).filter(|(px, py, w, t)| self.pop == Pop::Subtitles && x >= *px && x < px + w && y >= *py && y < py + t) {
                    let most = ((self.tracks.len() + 2) as f32 * 36.0 - (tall - 144.0)).max(0.0);
                    self.pop_scroll = (self.pop_scroll + by).clamp(0.0, most);
                } else {
                    let v = self.volume.load(Ordering::Relaxed) as f32 / 1000.0;
                    self.set_volume(v - by / 40.0 * 0.05);
                    self.show_controls(ctx);
                }
                ctx.redraw();
            }
            Pointer::Leave => { if self.hover.take().is_some() { ctx.redraw(); } }
            _ => {}
        }
    }
}

fn main() {
    let store = Store::load(store::file());
    let volume = std::env::var("BRACKHORN_VIDEOS_VOLUME").ok().and_then(|v| v.parse::<f32>().ok()).unwrap_or(store.volume).clamp(0.0, 1.0);
    let file = |a: std::ffi::OsString| { let t = a.to_string_lossy().into_owned(); t.strip_prefix("file://").map_or_else(|| PathBuf::from(&a), |p| PathBuf::from(decoded(p))) };
    brackhorn_app::run(Player {
        palette: AppPalette::load(), fonts: brackhorn_app::fonts(), list: Vec::new(), on: 0, looking: false, store, saved: Instant::now(), bus: None, info: None, error: None, message: None, went_on: None,
        frame_size: None, playback: None, decoder: decoder::Cache::default(), playing: false, speed: 1.0, position: 0.0, clock_start: None, restart_pending: false, restart_revision: 0, scrub_loading: false,
        seeking: None, generation: 0, opened: 0, opening: false, tracks: Vec::new(), track: None, reading: None, later: 0.0, said: String::new(), volume: Arc::new(AtomicU32::new((volume * 1000.0) as u32)),
        muted: false, fullscreen: false, show_list: false, pop: Pop::None, pop_scroll: 0.0, list_scroll: 0.0, drag: Drag::None, hover: None, controls_until: Instant::now(), ticking: false, hiding: false, picking: false, last_click: None,
        initial: std::env::args_os().skip(1).map(file).collect(),
    });
    pipeline::drain();
}

/// "Up%20north" as a file's name.
fn decoded(text: &str) -> std::ffi::OsString {
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let code = (b[i] == b'%').then(|| b.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok())).flatten();
        out.push(code.unwrap_or(b[i]));
        i += if code.is_some() { 3 } else { 1 };
    }
    std::ffi::OsString::from_vec(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_file_says_about_itself() {
        let j = serde_json::json!({ "streams": [
            { "codec_type": "video", "width": 300, "height": 300, "avg_frame_rate": "0/0", "disposition": { "attached_pic": 1 } },
            { "codec_type": "video", "width": 1920, "height": 1080, "avg_frame_rate": "30000/1001", "sample_aspect_ratio": "4:3", "side_data_list": [{ "rotation": -90 }] },
            { "codec_type": "audio" }], "format": { "duration": "1628.5" } });
        let i = read_info(&j).unwrap();
        assert_eq!((i.width, i.height, i.turns, i.has_audio, i.duration), (1920, 1080, 1, true, 1628.5));
        assert!((i.fps - 29.97).abs() < 0.01 && (i.stretch - 1.3333).abs() < 0.001);
        assert!(read_info(&serde_json::json!({ "streams": [{ "codec_type": "audio" }] })).is_err());
    }

    #[test]
    fn how_times_read() {
        assert_eq!((fmt_time(761.0), fmt_time(3725.0), fmt_long(1860.0), fmt_long(42.0), fmt_long(5400.0), fmt_speed(1.25)), ("12:41".into(), "1:02:05".into(), "31 min".into(), "42 s".into(), "1 h 30 min".into(), "1.25×".into()));
        assert_eq!(decoded("/v/Up%20north%"), "/v/Up north%");
    }
}
