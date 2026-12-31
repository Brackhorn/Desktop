//! Recording a screen, a window or a part of one, and always keeping the last while when somebody wants that. Pictures go to FFmpeg
//! at a fixed rate through a short queue, so encoding and writing never hold up the desktop; times keep the speed right under load.
//! A pause ends a piece and going on begins another: the pieces are put together, without encoding again, when it's done.
use crate::state::Brackhorn;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{Bind, ExportMem, Offscreen, TextureMapping, damage::OutputDamageTracker, gles::GlesTexture},
    },
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Physical, Rectangle, Size, Transform},
};
use std::{
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex, OnceLock, atomic::{AtomicU64, Ordering}, mpsc},
    thread::JoinHandle,
    time::{Duration, Instant},
};

pub fn request_path(socket: &std::ffi::OsStr) -> PathBuf {
    let path = crate::screenshot::request_path(socket);
    path.with_file_name(path.file_name().unwrap().to_string_lossy().replace("screenshot-request-", "recorder-request-"))
}

fn status_path(path: &Path) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(".status.json");
    name.into()
}

fn status(path: &Path, value: serde_json::Value) {
    let dst = status_path(path);
    let temp = dst.with_extension("json.tmp");
    if std::fs::write(&temp, value.to_string()).is_ok() { let _ = std::fs::rename(temp, dst); }
}

#[derive(Default)]
pub struct RecordingState {
    active: Option<Capture>,
    replay: Option<Capture>,
    /// It didn't work: tried again after this.
    replay_after: Option<Instant>,
    /// A replay is being put together.
    saving: Option<mpsc::Receiver<Result<PathBuf, String>>>,
    indicator: Option<(u32, smithay::backend::renderer::element::memory::MemoryRenderBuffer)>,
}

impl RecordingState {
    /// Somebody is recording now. (keeping the last while doesn't keep the screens on)
    pub fn running(&self) -> bool { self.active.is_some() }
    pub fn replays(&self) -> bool { self.replay.is_some() }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Good { Small, Good, Best }

#[derive(Debug, Clone, Copy, PartialEq)]
struct Sound { pc: bool, microphone: bool }

/// What's recorded of the screen.
#[derive(Debug, Clone, Copy, PartialEq)]
enum What { Screen, Part(Rectangle<i32, Logical>), Window(usize) }

/// How a piece is encoded.
#[derive(Debug, Clone)]
struct How { size: Size<i32, Physical>, fps: u32, good: Good, sound: Sound, to: To, log: PathBuf }

#[derive(Debug, Clone)]
enum To { Piece(PathBuf), /// Short pieces, the oldest written over.
    Round { folder: PathBuf, pieces: u32 } }

struct Capture {
    output: Output,
    what: What,
    /// The whole screen's, or the window's as it was at the start.
    canvas: Size<i32, Physical>,
    /// The part of that which is kept, in pixels.
    crop: Option<Rectangle<i32, Physical>>,
    scale: f64,
    texture: GlesTexture,
    tracker: OutputDamageTracker,
    how: How,
    frames: mpsc::SyncSender<Frame>,
    pieces: Vec<(PathBuf, JoinHandle<Result<u64, String>>)>,
    dropped: Arc<AtomicU64>,
    pending: Arc<AtomicU64>,
    stopped_at: Arc<Mutex<Option<Instant>>>,
    folder: PathBuf,
    path: PathBuf,
    title: String,
    token: String,
    owner: u32,
    /// When the piece that's being recorded began, and how long the ones before it are.
    since: Instant,
    before: Duration,
    paused: Option<Instant>,
    next: Instant,
    last_status: Instant,
    stopping: Option<mpsc::Receiver<Result<u64, String>>>,
}

impl Capture {
    fn seconds(&self) -> f64 { (self.before + if self.paused.is_some() || self.stopping.is_some() { Duration::ZERO } else { self.since.elapsed() }).as_secs_f64() }

    /// Ends the piece that's being recorded. The encoder finishes it: it's never killed.
    fn end_piece(&mut self) {
        *self.stopped_at.lock().unwrap() = Some(Instant::now());
        let (nobody, _) = mpsc::sync_channel(1);
        self.frames = nobody;
    }

    fn begin_piece(&mut self) -> Result<(), String> {
        let (frames, rx) = mpsc::sync_channel(2);
        self.pending = Arc::new(AtomicU64::new(0));
        self.stopped_at = Arc::new(Mutex::new(None));
        let mut how = self.how.clone();
        let piece = match &how.to { To::Round { folder, .. } => folder.clone(), To::Piece(_) => { let p = self.folder.join(format!("{:03}.mkv", self.pieces.len())); how.to = To::Piece(p.clone()); p } };
        let (stop, pending) = (self.stopped_at.clone(), self.pending.clone());
        let work = std::thread::Builder::new().name("brackhorn-encoder".into()).spawn(move || encode(rx, &how, stop, pending)).map_err(|e| e.to_string())?;
        self.pieces.push((piece, work));
        self.frames = frames;
        self.since = Instant::now();
        self.next = self.since;
        Ok(())
    }

    fn weight(&self) -> u64 { self.pieces.iter().filter_map(|(p, _)| std::fs::metadata(p).ok()).filter(|m| m.is_file()).map(|m| m.len()).sum() }
}

impl Drop for Capture {
    fn drop(&mut self) { self.stopped_at.lock().unwrap().get_or_insert_with(Instant::now); }
}

struct Frame { pixels: Vec<u8>, at: Instant }

/// What an app asked for, checked.
struct Asked { path: PathBuf, fps: u32, good: Good, sound: Sound, token: String, owner: u32, what: What, title: String }

fn checked(r: &serde_json::Value) -> Result<Asked, String> {
    let path = PathBuf::from(r["path"].as_str().unwrap_or_default());
    if !path.is_absolute() || !path.extension().is_some_and(|e| e == "mp4" || e == "mkv") { return Err("It needs a whole path that ends in .mp4 or .mkv".into()); }
    if path.exists() { return Err("There's a file with that name already".into()); }
    let fps = r["fps"].as_u64().filter(|f| [30, 60, 120].contains(f)).ok_or("30, 60 or 120 pictures a second")? as u32;
    let good = match r["quality"].as_str() { Some("small") => Good::Small, Some("good") => Good::Good, Some("best") => Good::Best, _ => return Err("That isn't a quality".into()) };
    let sound = match r["audio"].as_str() { Some("none") => Sound { pc: false, microphone: false }, Some("pc") => Sound { pc: true, microphone: false }, Some("microphone") => Sound { pc: false, microphone: true }, Some("both") => Sound { pc: true, microphone: true }, _ => return Err("That isn't a sound to record".into()) };
    let token = r["token"].as_str().unwrap_or_default().to_string();
    if token.is_empty() || token.len() > 128 || !token.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { return Err("That isn't a recording's mark".into()); }
    let owner = r["pid"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 1).ok_or("It needs to say who's recording")?;
    let what = match r["what"].as_str() {
        Some("screen") | None => What::Screen,
        Some("window") => What::Window(r["window"].as_u64().and_then(|n| usize::try_from(n).ok()).ok_or("It needs a window")?),
        Some("part") => {
            let n = |i: usize| r["part"][i].as_i64().and_then(|v| i32::try_from(v).ok()).ok_or("It needs the part's place");
            let part = Rectangle::new((n(0)?, n(1)?).into(), (n(2)?, n(3)?).into());
            if part.size.w < 8 || part.size.h < 8 { return Err("That part is too small".into()); }
            What::Part(part)
        }
        _ => return Err("That can't be recorded".into()),
    };
    Ok(Asked { path, fps, good, sound, token, owner, what, title: r["title"].as_str().unwrap_or_default().to_string() })
}

/// Where the last while is kept: in memory when there's room for it there.
fn round_folder(socket: &std::ffi::OsStr) -> PathBuf {
    let name = format!("brackhorn-replay-{}-{}", crate::config::home().to_string_lossy().bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32)), socket.to_string_lossy().replace('/', "-"));
    let memory = Path::new("/dev/shm");
    if memory.is_dir() { memory.join(name) } else { std::env::temp_dir().join(name) }
}

fn private_folder(at: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    let _ = std::fs::remove_dir_all(at);
    std::fs::DirBuilder::new().recursive(true).mode(0o700).create(at).map_err(|e| e.to_string())
}

fn recordings() -> PathBuf {
    let home = crate::config::home();
    let dirs = std::fs::read_to_string(home.join(".config/user-dirs.dirs")).unwrap_or_default();
    let videos = dirs.lines().find_map(|l| l.strip_prefix("XDG_VIDEOS_DIR=")).map(|v| PathBuf::from(v.trim_matches('"').replace("$HOME", &home.to_string_lossy()))).filter(|p| p.is_absolute());
    videos.unwrap_or_else(|| home.join("Videos")).join("Recordings")
}

fn free_name(folder: &Path, name: &str, ending: &str) -> PathBuf {
    (1..).map(|n| folder.join(if n == 1 { format!("{name}.{ending}") } else { format!("{name} {n}.{ending}") })).find(|p| !p.exists()).unwrap()
}

impl Brackhorn {
    pub fn stop_recording(&mut self) {
        let Some(c) = self.recording.active.as_mut() else { return };
        if c.stopping.is_some() { return; }
        c.before = Duration::from_secs_f64(c.seconds());
        if c.paused.is_none() { c.end_piece(); }
        c.paused = None;
        let (tx, rx) = mpsc::channel();
        c.stopping = Some(rx);
        let (pieces, path, folder) = (std::mem::take(&mut c.pieces), c.path.clone(), c.folder.clone());
        std::thread::spawn(move || {
            let mut frames = 0;
            let mut good = Vec::new();
            let mut why = None;
            for (piece, work) in pieces {
                match work.join().unwrap_or_else(|_| Err("The encoder stopped by itself".into())) { Ok(n) => { frames += n; good.push(piece); } Err(e) => why = Some(e) }
            }
            // (what came out right is kept, whatever happened to the rest)
            let done = if good.is_empty() { Err(why.unwrap_or_else(|| "Nothing was recorded".into())) } else { together(&good, &folder, &path).map(|_| frames) };
            if done.is_ok() { let _ = std::fs::remove_dir_all(&folder); }
            let _ = tx.send(done);
        });
        status(&c.path, serde_json::json!({ "state": "saving" }));
        self.queue_redraw_all();
    }

    fn pause_recording(&mut self, on: bool) {
        let Some(c) = self.recording.active.as_mut().filter(|c| c.stopping.is_none()) else { return };
        if on == c.paused.is_some() { return; }
        if on {
            c.before = Duration::from_secs_f64(c.seconds());
            c.paused = Some(Instant::now());
            c.end_piece();
        } else {
            c.paused = None;
            if let Err(e) = c.begin_piece() { tracing::warn!("couldn't go on recording: {e}"); return self.stop_recording(); }
        }
        c.last_status = Instant::now() - Duration::from_secs(2);
        self.queue_redraw_all();
    }

    fn new_capture(&mut self, a: Asked, round: Option<u32>) -> Result<Capture, String> {
        if self.locked || self.greeter.is_some() || self.auth.is_some() { return Err("Unlock the screen first".into()); }
        let window = match a.what { What::Window(id) => Some(self.window_list().into_iter().find(|w| w.id() == id).ok_or("That window isn't open any more")?), _ => None };
        let output = match (&window, a.what) {
            (Some(w), _) => self.output_for_window(w),
            (_, What::Part(p)) => self.output_under((p.loc.x as f64 + p.size.w as f64 / 2.0, p.loc.y as f64 + p.size.h as f64 / 2.0).into()),
            _ => self.output_under(self.pointer.current_location()),
        }.ok_or("There's no screen to record")?;
        let whole = output.current_transform().transform_size(output.current_mode().ok_or("The screen is off")?.size);
        let scale = output.current_scale().fractional_scale();
        let (canvas, crop) = match (&window, a.what) {
            (Some(w), _) => (self.frame_rect(w).ok_or("That window isn't there any more")?.size.to_f64().to_physical(scale).to_i32_round(), None),
            (_, What::Part(p)) => {
                let geo = self.output_geometry(&output).ok_or("There's no screen to record")?;
                let (x, y, w, h) = crate::backend::screenshot_pixel_rect(p, geo, scale, (whole.w as u32, whole.h as u32)).ok_or("That part isn't on the screen")?;
                (whole, Some(Rectangle::new((x as i32, y as i32).into(), (w as i32, h as i32).into())))
            }
            _ => (whole, None),
        };
        let size = crop.map_or(canvas, |c| c.size);
        if size.w < 2 || size.h < 2 { return Err("That's too small to record".into()); }
        let texture = self.backend.renderer().create_buffer(Fourcc::Abgr8888, canvas.to_logical(1).to_buffer(1, Transform::Normal)).map_err(|e| e.to_string())?;
        let folder = match round { Some(_) => round_folder(&self.socket_name), None => {
            let to = a.path.parent().ok_or("That folder can't be used")?;
            std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
            to.join(format!(".recording-{}", a.token))
        } };
        private_folder(&folder)?;
        let to = match round { Some(seconds) => To::Round { folder: folder.clone(), pieces: seconds / PIECE + 3 }, None => To::Piece(PathBuf::new()) };
        let now = Instant::now();
        let (nobody, _) = mpsc::sync_channel(1);
        let mut c = Capture {
            tracker: OutputDamageTracker::new(canvas, scale, Transform::Normal), output, what: a.what, canvas, crop, scale, texture,
            how: How { size, fps: a.fps, good: a.good, sound: a.sound, to, log: crate::config::state_dir().join(if round.is_some() { "replay.log".to_string() } else { "recorder.log".to_string() }) },
            frames: nobody, pieces: Vec::new(), dropped: Default::default(), pending: Default::default(), stopped_at: Default::default(), folder, path: a.path, title: a.title, token: a.token, owner: a.owner,
            since: now, before: Duration::ZERO, paused: None, next: now, last_status: now - Duration::from_secs(2), stopping: None,
        };
        c.begin_piece()?;
        Ok(c)
    }

    fn start_recording(&mut self, request: &serde_json::Value) -> Result<(), String> {
        if self.recording.active.is_some() { return Err("Something is being recorded already".into()); }
        let asked = checked(request)?;
        self.recording.active = Some(self.new_capture(asked, None)?);
        self.queue_redraw_all();
        Ok(())
    }

    // Always keeping the last while.

    /// It runs when it's on and somebody is there, and not otherwise.
    pub fn tend_replay(&mut self) {
        let on = self.config.recorder.replay && !self.locked && self.greeter.is_none();
        if !on { return self.end_replay(); }
        if self.recording.replay.is_some() || self.recording.replay_after.is_some_and(|t| Instant::now() < t) { return; }
        let seconds = self.config.recorder.replay_seconds;
        let asked = Asked { path: PathBuf::from("/"), fps: 30, good: Good::Good, sound: Sound { pc: true, microphone: false }, token: "replay".into(), owner: std::process::id(), what: What::Screen, title: String::new() };
        match self.new_capture(asked, Some(seconds)) {
            Ok(c) => { self.recording.replay = Some(c); self.recording.replay_after = None; }
            Err(e) => { tracing::warn!("the last while can't be kept: {e}"); self.recording.replay_after = Some(Instant::now() + Duration::from_secs(20)); }
        }
    }

    fn end_replay(&mut self) {
        let Some(mut c) = self.recording.replay.take() else { return };
        c.end_piece();
        let (pieces, folder) = (std::mem::take(&mut c.pieces), c.folder.clone());
        // (a new one may use the same folder: it empties it itself)
        std::thread::spawn(move || { for (_, work) in pieces { let _ = work.join(); } let _ = std::fs::remove_dir_all(folder); });
    }

    pub fn replay_again(&mut self) {
        if let Some(mut c) = self.recording.replay.take() { c.end_piece(); for (_, work) in std::mem::take(&mut c.pieces) { let _ = work.join(); } let _ = std::fs::remove_dir_all(&c.folder); }
        self.recording.replay_after = None;
        self.tend_replay();
    }

    pub fn save_replay(&mut self) {
        use brackhorn_ui::canvas::Symbol;
        let Some(c) = &self.recording.replay else {
            self.ui.show_osd(Symbol::Apps, if self.config.recorder.replay { "Not yet" } else { "Turn on Instant replay in Recorder first" }, None);
            return self.queue_redraw_all();
        };
        if self.recording.saving.is_some() { return; }
        let (folder, seconds) = (c.folder.clone(), self.config.recorder.replay_seconds);
        let (tx, rx) = mpsc::channel();
        self.recording.saving = Some(rx);
        std::thread::spawn(move || { let _ = tx.send(save_round(&folder, seconds)); });
        self.ui.show_osd(Symbol::Apps, "Saving what just happened", None);
        self.queue_redraw_all();
    }

    fn replay_tick(&mut self) {
        use brackhorn_ui::canvas::Symbol;
        if let Some(done) = self.recording.saving.as_ref().and_then(|r| r.try_recv().ok()) {
            self.recording.saving = None;
            match done {
                Ok(path) => self.ui.show_osd(Symbol::Apps, format!("Saved: {}", path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()), None),
                Err(e) => { tracing::warn!("what just happened wasn't saved: {e}"); self.ui.show_osd(Symbol::Apps, "It couldn't be saved", None) }
            }
            self.queue_redraw_all();
        }
        // An encoder that ended by itself is begun again after a while.
        if self.recording.replay.as_ref().is_some_and(|c| c.pieces.iter().any(|(_, w)| w.is_finished()) || self.changed_since(c)) {
            if let Some(mut c) = self.recording.replay.take() {
                c.end_piece();
                for (_, w) in std::mem::take(&mut c.pieces) { if w.is_finished() && let Ok(Err(e)) = w.join() { tracing::warn!("keeping the last while stopped: {e}"); } }
                self.recording.replay_after = Some(Instant::now() + Duration::from_secs(5));
            }
        }
        self.tend_replay();
        if let Some(mut c) = self.recording.replay.take() {
            if self.picture(&mut c).is_ok() { self.recording.replay = Some(c); } else { c.end_piece(); self.recording.replay_after = Some(Instant::now() + Duration::from_secs(20)); }
        }
    }

    /// The screen it's of isn't as it was.
    fn changed_since(&self, c: &Capture) -> bool {
        let whole = c.output.current_mode().map(|m| c.output.current_transform().transform_size(m.size));
        let window = matches!(c.what, What::Window(_));
        (!window && whole != Some(c.canvas)) || (c.output.current_scale().fractional_scale() - c.scale).abs() > 0.001 || !self.space().outputs().any(|o| o == &c.output)
    }

    /// Takes the next picture, when it's time for it and the encoder keeps up.
    fn picture(&mut self, c: &mut Capture) -> Result<(), String> {
        let now = Instant::now();
        if now < c.next { return Ok(()); }
        let period = Duration::from_secs_f64(1.0 / c.how.fps as f64);
        let missed = (now.saturating_duration_since(c.next).as_secs_f64() / period.as_secs_f64()).floor() as u32;
        c.dropped.fetch_add(missed as u64, Ordering::Relaxed);
        c.next += period * (missed + 1);
        // Nothing is read back from the graphics card at all while the encoder is behind.
        if c.pending.load(Ordering::Relaxed) >= 2 { c.dropped.fetch_add(1, Ordering::Relaxed); return Ok(()); }
        crate::ui::begin_frame(now);
        let elements = match c.what {
            What::Window(id) => match self.window_list().into_iter().find(|w| w.id() == id) { Some(w) => crate::backend::window_scene(self, &w)?.0, None => return Err("The window was closed".into()) },
            _ => crate::render::output_elements(self, &c.output).elements,
        };
        let pixels = capture_pixels(self.backend.renderer(), c, &elements)?;
        c.pending.fetch_add(1, Ordering::Relaxed);
        if let Err(e) = c.frames.try_send(Frame { pixels, at: now }) {
            c.pending.fetch_sub(1, Ordering::Relaxed);
            if matches!(e, mpsc::TrySendError::Full(_)) { c.dropped.fetch_add(1, Ordering::Relaxed); }
        }
        Ok(())
    }

    pub fn recording_overlay(&mut self, output: &Output) -> Vec<crate::render::BrackhornElement> {
        use brackhorn_ui::{
            Color,
            canvas::{Align, Canvas, Weight},
        };
        use smithay::backend::renderer::element::{
            Kind,
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
        };
        let Some(capture) = self.recording.active.as_ref() else {
            return Vec::new();
        };
        if capture.stopping.is_some()
            || capture.paused.is_some()
            || &capture.output != output
            || self.locked
            || self.auth.is_some()
            || self.greeter.is_some()
        {
            return Vec::new();
        }
        let scale = output.current_scale().fractional_scale();
        let key = (scale * 1000.0).round() as u32;
        let size = (286, 32);
        let pixels = (
            (size.0 as f64 * scale).round() as i32,
            (size.1 as f64 * scale).round() as i32,
        );
        if self
            .recording
            .indicator
            .as_ref()
            .is_none_or(|(old, _)| *old != key)
        {
            let mut canvas = Canvas::new(size.0 as f32, size.1 as f32, scale as f32);
            canvas.rounded_rect(
                0.0,
                0.0,
                size.0 as f32,
                size.1 as f32,
                8.0,
                Color::from_u8(0xc4, 0x2b, 0x1c),
            );
            canvas.circle(14.0, 16.0, 4.0, Color::from_u8(255, 255, 255));
            canvas.text(
                &self.ui.fonts,
                "Recording · Ctrl+Shift+R to stop",
                28.0,
                16.0,
                13.0,
                Weight::Medium,
                Align::Start,
                Color::from_u8(255, 255, 255),
            );
            let buffer = MemoryRenderBuffer::from_slice(
                canvas.pixmap.data(),
                Fourcc::Abgr8888,
                pixels,
                1,
                Transform::Normal,
                None,
            );
            self.recording.indicator = Some((key, buffer));
        }
        let Some(geo) = self.output_geometry(output) else {
            return Vec::new();
        };
        let loc: smithay::utils::Point<f64, smithay::utils::Logical> =
            ((geo.size.w - size.0 - 12).max(0) as f64, 12.0).into();
        let source = Rectangle::from_size((pixels.0 as f64, pixels.1 as f64).into());
        let buffer = &self.recording.indicator.as_ref().unwrap().1;
        MemoryRenderBufferRenderElement::from_buffer(
            self.backend.renderer(),
            loc.to_physical(scale),
            buffer,
            None,
            Some(source),
            Some(size.into()),
            Kind::Unspecified,
        )
        .map(|element| vec![crate::render::BrackhornElement::Memory(element)])
        .unwrap_or_default()
    }

    fn recording_tick(&mut self) {
        let Some(mut c) = self.recording.active.take() else { return };
        if let Some(done) = &c.stopping {
            match done.try_recv() {
                Ok(done) => {
                    match done {
                        Ok(frames) => status(&c.path, serde_json::json!({ "state": "saved", "frames": frames, "seconds": c.before.as_secs_f64(), "dropped": c.dropped.load(Ordering::Relaxed) })),
                        Err(message) => status(&c.path, serde_json::json!({ "state": "error", "message": message })),
                    }
                    self.ui.show_osd(brackhorn_ui::canvas::Symbol::Apps, "The recording is saved", None);
                    self.queue_redraw_all();
                }
                Err(mpsc::TryRecvError::Disconnected) => status(&c.path, serde_json::json!({ "state": "error", "message": "It couldn't be put together" })),
                Err(mpsc::TryRecvError::Empty) => self.recording.active = Some(c),
            }
            return;
        }
        let over = self.locked || self.greeter.is_some() || self.auth.is_some() || !Path::new(&format!("/proc/{}", c.owner)).exists() || self.changed_since(&c)
            || (c.paused.is_none() && c.pieces.last().is_some_and(|(_, w)| w.is_finished()));
        if over { self.recording.active = Some(c); return self.stop_recording(); }
        if c.paused.is_none() && self.picture(&mut c).is_err() { self.recording.active = Some(c); return self.stop_recording(); }
        if c.last_status.elapsed() >= Duration::from_millis(500) {
            c.last_status = Instant::now();
            status(&c.path, serde_json::json!({ "state": if c.paused.is_some() { "paused" } else { "recording" }, "seconds": c.seconds(), "fps": c.how.fps, "width": c.how.size.w, "height": c.how.size.h,
                "bytes": c.weight(), "title": c.title, "dropped": c.dropped.load(Ordering::Relaxed) }));
        }
        self.recording.active = Some(c);
    }

    fn next_picture(&self) -> Option<Instant> {
        [self.recording.active.as_ref().filter(|c| c.stopping.is_none() && c.paused.is_none()), self.recording.replay.as_ref()].into_iter().flatten().map(|c| c.next).min()
    }
}

fn capture_pixels(renderer: &mut smithay::backend::renderer::gles::GlesRenderer, c: &mut Capture, elements: &[crate::render::BrackhornElement]) -> Result<Vec<u8>, String> {
    let buffer = c.canvas.to_logical(1).to_buffer(1, Transform::Normal);
    let mut fb = renderer.bind(&mut c.texture).map_err(|e| e.to_string())?;
    c.tracker.render_output(renderer, &mut fb, 1, elements, [0.0, 0.0, 0.0, 1.0]).map_err(|e| format!("{e:?}"))?;
    let mapping = renderer.copy_framebuffer(&fb, Rectangle::from_size(buffer), Fourcc::Abgr8888).map_err(|e| e.to_string())?;
    let flipped = mapping.flipped();
    let all = renderer.map_texture(&mapping).map_err(|e| e.to_string())?;
    let part = c.crop.unwrap_or_else(|| Rectangle::from_size(c.canvas));
    Ok(cut(all, c.canvas.w as usize, c.canvas.h as usize, (part.loc.x as usize, part.loc.y as usize, part.size.w as usize, part.size.h as usize), flipped))
}

/// A part of a picture, the right way up.
fn cut(all: &[u8], w: usize, h: usize, (x, y, pw, ph): (usize, usize, usize, usize), upright: bool) -> Vec<u8> {
    let mut out = Vec::with_capacity(pw * ph * 4);
    for row in y..y + ph {
        let from = (if upright { row } else { h - 1 - row }) * w * 4 + x * 4;
        out.extend_from_slice(&all[from..from + pw * 4]);
    }
    out
}

/// How many pictures there are after this long. The encoder repeats the one before for those that didn't come, so nothing gets faster.
fn frame_index(elapsed: Duration, fps: u32) -> u64 { (elapsed.as_secs_f64() * fps as f64).round() as u64 }

/// How long a piece of the last while is, in seconds.
const PIECE: u32 = 2;

fn ffmpeg(args: &[&str]) -> bool { Command::new("ffmpeg").args(["-v", "error", "-nostdin"]).args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()) }

/// The graphics card's encoder when it works here, tried once; x264 otherwise, and VP9 where there isn't that.
fn encoder() -> &'static str {
    static FOUND: OnceLock<&'static str> = OnceLock::new();
    FOUND.get_or_init(|| {
        let test = ["-f", "lavfi", "-i", "color=s=640x360:r=30", "-frames:v", "3"];
        if Path::new(CARD).exists() && ffmpeg(&[&["-vaapi_device", CARD][..], &test, &["-vf", "format=nv12,hwupload", "-c:v", "h264_vaapi", "-f", "null", "-"]].concat()) { "h264_vaapi" }
        else if ffmpeg(&[&test[..], &["-pix_fmt", "yuv420p", "-c:v", "libx264", "-f", "null", "-"]].concat()) { "libx264" }
        else { "libvpx-vp9" }
    })
}

const CARD: &str = "/dev/dri/renderD128";

fn arguments(how: &How, encoder: &str, speakers: Option<&str>) -> Vec<String> {
    let mut a: Vec<String> = Vec::new();
    let mut put = |all: &[&str]| a.extend(all.iter().map(|s| s.to_string()));
    let (w, h) = (how.size.w, how.size.h);
    put(&["-hide_banner", "-loglevel", "warning", "-y"]);
    if encoder == "h264_vaapi" { put(&["-vaapi_device", CARD]); }
    put(&["-thread_queue_size", "8", "-f", "rawvideo", "-pixel_format", "rgba", "-video_size", &format!("{w}x{h}"), "-framerate", &how.fps.to_string(), "-i", "pipe:0"]);
    let sounds: Vec<&str> = [speakers, how.sound.microphone.then_some("default")].into_iter().flatten().collect();
    for s in &sounds { put(&["-thread_queue_size", "512", "-f", "pulse", "-i", s]); }
    put(&["-map", "0:v:0"]);
    for (i, _) in sounds.iter().enumerate() { put(&["-map", &format!("{}:a:0", i + 1)]); }
    if sounds.is_empty() { put(&["-an"]); } else {
        put(&["-c:a", "aac", "-b:a", "192k", "-af", "aresample=async=1:first_pts=0", "-shortest"]);
        for (i, name) in [(speakers.is_some(), "PC"), (how.sound.microphone, "Microphone")].iter().filter(|(on, _)| *on).map(|(_, n)| n).enumerate() { put(&[&format!("-metadata:s:a:{i}"), &format!("title={name}")]); }
    }
    let even = "pad=ceil(iw/2)*2:ceil(ih/2)*2,scale=out_color_matrix=bt709:out_range=tv";
    let n = |small: &'static str, good: &'static str, best: &'static str| match how.good { Good::Small => small, Good::Good => good, Good::Best => best };
    match encoder {
        "h264_vaapi" => put(&["-vf", &format!("{even},format=nv12,hwupload"), "-c:v", "h264_vaapi", "-rc_mode", "CQP", "-qp", n("30", "24", "18")]),
        "libx264" => put(&["-vf", &format!("{even},format=yuv420p"), "-c:v", "libx264", "-preset", if how.good == Good::Best { "veryfast" } else { "superfast" }, "-tune", "zerolatency", "-crf", n("30", "24", "17")]),
        other => put(&["-vf", &format!("{even},format=yuv420p"), "-c:v", other, "-deadline", "realtime", "-cpu-used", "7", "-row-mt", "1", "-b:v", "0", "-crf", n("38", "30", "20")]),
    }
    put(&["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-g", &(how.fps * PIECE).to_string(), "-flush_packets", "1"]);
    match &how.to {
        To::Piece(p) => put(&["-f", "matroska", "-cluster_time_limit", "1000", &p.to_string_lossy()]),
        To::Round { folder, pieces } => put(&["-f", "segment", "-segment_time", &PIECE.to_string(), "-segment_wrap", &pieces.to_string(), "-reset_timestamps", "1", "-segment_format", "matroska", &folder.join("%04d.mkv").to_string_lossy()]),
    }
    a
}

/// What comes out of the speakers can be listened to as well.
fn speakers() -> Option<String> {
    let out = Command::new("pactl").arg("get-default-sink").output().ok()?;
    let name = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !name.is_empty()).then(|| format!("{name}.monitor"))
}

fn encode(rx: mpsc::Receiver<Frame>, how: &How, stopped_at: Arc<Mutex<Option<Instant>>>, pending: Arc<AtomicU64>) -> Result<u64, String> {
    let first = rx.recv().map_err(|_| "It ended before the first picture")?;
    pending.fetch_sub(1, Ordering::Relaxed);
    // (Recorder says so beforehand when nothing here plays sound)
    let speakers = how.sound.pc.then(speakers).flatten();
    let log = std::fs::File::create(&how.log).map_err(|e| e.to_string())?;
    let mut child = Command::new("ffmpeg").args(arguments(how, encoder(), speakers.as_deref())).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(log).spawn().map_err(|e| format!("FFmpeg didn't start: {e}"))?;
    let mut input = child.stdin.take().ok_or("FFmpeg doesn't listen")?;
    let (origin, mut last, mut written) = (first.at, first.pixels, 0u64);
    let result = (|| -> std::io::Result<()> {
        input.write_all(&last)?;
        written += 1;
        while let Ok(frame) = rx.recv() {
            pending.fetch_sub(1, Ordering::Relaxed);
            let target = frame_index(frame.at.duration_since(origin), how.fps);
            while written < target { input.write_all(&last)?; written += 1; }
            if target >= written { input.write_all(&frame.pixels)?; written += 1; }
            last = frame.pixels;
        }
        let end = stopped_at.lock().unwrap().unwrap_or_else(Instant::now);
        let end = frame_index(end.saturating_duration_since(origin), how.fps).max(1);
        while written < end { input.write_all(&last)?; written += 1; }
        Ok(())
    })();
    drop(input);
    let exit = child.wait().map_err(|e| e.to_string())?;
    if !exit.success() || result.is_err() {
        let log = std::fs::read_to_string(&how.log).unwrap_or_default();
        return Err(format!("It couldn't be recorded: {}", log.lines().rev().take(3).collect::<Vec<_>>().join(" ")));
    }
    Ok(written)
}

/// Puts pieces together as they are, into what the name says.
fn together(pieces: &[PathBuf], folder: &Path, to: &Path) -> Result<(), String> {
    let list = folder.join("list.txt");
    let text: String = pieces.iter().map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''"))).collect();
    std::fs::write(&list, text).map_err(|e| e.to_string())?;
    let part = to.with_file_name(format!(".{}.part", to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let mut c = Command::new("ffmpeg");
    c.args(["-v", "error", "-nostdin", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&list).args(["-map", "0", "-c", "copy"]);
    if to.extension().is_some_and(|e| e == "mp4") { c.args(["-movflags", "+faststart", "-f", "mp4"]); } else { c.args(["-f", "matroska"]); }
    let out = c.arg(&part).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if !out.status.success() { let _ = std::fs::remove_file(&part); return Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("It couldn't be put together").to_string()); }
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}

/// The last while, from the pieces there are, the newest too as far as it goes.
fn save_round(folder: &Path, seconds: u32) -> Result<PathBuf, String> {
    let mut all: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(folder).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mkv"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok().filter(|m| m.len() > 0)?.modified().ok()?, p))).collect();
    all.sort();
    let from = all.len().saturating_sub((seconds / PIECE + 1) as usize);
    let own = folder.join("saving");
    private_folder(&own)?;
    let mut mine = Vec::new();
    for (i, (_, p)) in all[from..].iter().enumerate() {
        let to = own.join(format!("{i:04}.mkv"));
        if std::fs::copy(p, &to).is_ok() { mine.push(to); }
    }
    // (the newest may have nothing in it yet that can be read)
    if let Some(last) = mine.last() && !ffmpeg(&["-i", &last.to_string_lossy(), "-frames:v", "1", "-f", "null", "-"]) { mine.pop(); }
    if mine.is_empty() { return Err("There's nothing yet".into()); }
    let to = recordings();
    std::fs::create_dir_all(&to).map_err(|e| e.to_string())?;
    let long = match seconds { 60 => "Last minute".to_string(), s if s < 60 => format!("Last {s} seconds"), s => format!("Last {} minutes", s / 60) };
    let path = free_name(&to, &format!("{long}, {}", chrono::Local::now().format("%b %-d %-I.%M %p")), "mp4");
    let done = together(&mine, &own, &path);
    let _ = std::fs::remove_dir_all(&own);
    done.map(|_| path)
}

pub fn install(state: &mut Brackhorn) {
    let request = request_path(&state.socket_name);
    let mut next_request = Instant::now();
    let _ = state.loop_handle.insert_source(Timer::immediate(), move |_, _, state| {
        if Instant::now() >= next_request {
            next_request = Instant::now() + Duration::from_millis(50);
            if let Ok(text) = std::fs::read_to_string(&request) {
                let _ = std::fs::remove_file(&request);
                if let Ok(value) = serde_json::from_str::<serde_json::Value>(&text) {
                    let mine = |state: &Brackhorn| state.recording.active.as_ref().is_some_and(|c| value["token"].as_str() == Some(c.token.as_str()));
                    match value["command"].as_str() {
                        Some("start") => if let Err(message) = state.start_recording(&value) {
                            if let Some(path) = value["path"].as_str().filter(|p| Path::new(p).is_absolute()) {
                                // (what's said about the one that's running stays)
                                if !state.recording.active.as_ref().is_some_and(|c| c.path == Path::new(path)) { status(Path::new(path), serde_json::json!({ "state": "error", "message": message })); }
                            }
                        },
                        Some("stop") => if mine(state) { state.stop_recording(); },
                        Some("pause") => if mine(state) { state.pause_recording(true); },
                        Some("go-on") => if mine(state) { state.pause_recording(false); },
                        _ => {},
                    }
                }
            }
        }
        state.recording_tick();
        state.replay_tick();
        let delay = state.next_picture().map_or(Duration::from_millis(50), |n| n.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(50)));
        TimeoutAction::ToDuration(delay)
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_gets_faster_when_pictures_are_missed() {
        assert_eq!(frame_index(Duration::from_millis(500), 60), 30);
        assert_eq!(frame_index(Duration::from_secs(5), 120), 600);
        assert_eq!(frame_index(Duration::ZERO, 30), 0);
    }

    #[test]
    fn only_what_makes_sense_is_recorded() {
        let ask = |path: &str, more: serde_json::Value| { let mut r = serde_json::json!({ "path": path, "fps": 60, "quality": "good", "audio": "both", "token": "a-1", "pid": 7 }); for (k, v) in more.as_object().unwrap() { r[k] = v.clone(); } checked(&r) };
        let none = serde_json::json!({});
        assert!(ask("/tmp/new-recording.mp4", none.clone()).is_ok_and(|a| a.sound == Sound { pc: true, microphone: true } && a.what == What::Screen));
        assert!(ask("/tmp/new-recording.mkv", serde_json::json!({ "what": "part", "part": [10, 20, 300, 200] })).is_ok_and(|a| a.what == What::Part(Rectangle::new((10, 20).into(), (300, 200).into()))));
        for (path, more) in [("new.mp4", none.clone()), ("/etc/passwd", none.clone()), ("/tmp/n.webm", none.clone()), ("/tmp/n.mp4", serde_json::json!({ "fps": 240 })), ("/tmp/n.mp4", serde_json::json!({ "token": "../a" })),
            ("/tmp/n.mp4", serde_json::json!({ "what": "part", "part": [1, 2, 3] })), ("/tmp/n.mp4", serde_json::json!({ "what": "window" })), ("/tmp/n.mp4", serde_json::json!({ "audio": "all" }))] {
            assert!(ask(path, more.clone()).is_err(), "{path} {more}");
        }
    }

    #[test]
    fn a_part_the_right_way_up() {
        // 3 by 3, each pixel its number
        let all: Vec<u8> = (0..9u8).flat_map(|n| [n; 4]).collect();
        let first = |v: Vec<u8>| v.chunks(4).map(|p| p[0]).collect::<Vec<_>>();
        assert_eq!(first(cut(&all, 3, 3, (1, 0, 2, 2), true)), [1, 2, 4, 5]);
        assert_eq!(first(cut(&all, 3, 3, (1, 0, 2, 2), false)), [7, 8, 4, 5]);
    }

    /// Two pieces with a pause between them, encoded and put together, each kind; and the last while. Needs ffmpeg.
    #[test]
    fn pieces_become_one_video() {
        if !ffmpeg(&["-f", "lavfi", "-i", "color=s=64x64:r=30", "-frames:v", "1", "-f", "null", "-"]) { return; }
        let dir = std::env::temp_dir().join(format!("brackhorn-recorder-test-{}", std::process::id()));
        private_folder(&dir).unwrap();
        let base = Instant::now();
        let run = |to: To, seconds: f64| {
            let how = How { size: (321, 180).into(), fps: 30, good: Good::Good, sound: Sound { pc: false, microphone: false }, to, log: dir.join("log") };
            let (tx, rx) = mpsc::sync_channel(2);
            let (stop, pending) = (Arc::new(Mutex::new(Some(base + Duration::from_secs_f64(seconds)))), Arc::new(AtomicU64::new(0)));
            let count = pending.clone();
            let work = std::thread::spawn(move || encode(rx, &how, stop, count));
            for i in (0..(seconds * 30.0) as u64).filter(|i| i % 5 != 3) {
                pending.fetch_add(1, Ordering::Relaxed);
                tx.send(Frame { pixels: vec![(i * 3 % 250) as u8; 321 * 180 * 4], at: base + Duration::from_secs_f64(i as f64 / 30.0) }).unwrap();
            }
            drop(tx);
            work.join().unwrap().unwrap()
        };
        let pieces = [dir.join("0.mkv"), dir.join("1.mkv")];
        assert_eq!((run(To::Piece(pieces[0].clone()), 1.0), run(To::Piece(pieces[1].clone()), 0.5)), (30, 15));
        let long = |p: &Path| -> f64 { let o = Command::new("ffprobe").args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(p).output().unwrap(); String::from_utf8_lossy(&o.stdout).trim().parse().unwrap() };
        for ending in ["mp4", "mkv"] {
            let to = dir.join(format!("Red Road's.{ending}"));
            together(&pieces, &dir, &to).unwrap();
            assert!((long(&to) - 1.5).abs() < 0.12, "{ending} is {} s", long(&to));
        }
        let round = dir.join("round");
        private_folder(&round).unwrap();
        run(To::Round { folder: round.clone(), pieces: 4 }, 11.0);
        assert!(std::fs::read_dir(&round).unwrap().count() <= 4, "the oldest are written over");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
