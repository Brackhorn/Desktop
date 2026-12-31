//! Type by talking: Super and H, talk, and what was said is written where text goes. The microphone is only on while the notice says so.
//! What's heard stays in memory and in the session's own folder in memory, is gone once it's written, and never leaves this PC: whisper.cpp
//! (its command, whisper-cli) turns it into words here.

use std::{io::Read, path::PathBuf, process::{Child, Command, Stdio}, sync::{Arc, Mutex, atomic::{AtomicU32, Ordering}}, time::{Duration, Instant}};

use brackhorn_ui::canvas::{Align, Canvas, Weight};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::{Kind, memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement}}},
    output::Output,
    reexports::calloop::{channel, timer::{TimeoutAction, Timer}},
    utils::{Point, Transform},
    wayland::text_input::TextInputSeat,
};

use crate::{render::BrackhornElement, state::Brackhorn};

const RATE: usize = 16_000;
/// Nobody dictates longer in one go, and it all has to be held.
const MOST: usize = RATE * 180;
/// After a pause this long it's written; and without a word it gives up.
const PAUSE: Duration = Duration::from_millis(2200);
const NOTHING: Duration = Duration::from_secs(9);
const SAID: Duration = Duration::from_millis(4500);
const TICK: Duration = Duration::from_millis(60);
const W: f32 = 420.0;
const H: f32 = 56.0;

/// The voice files that will do, best first for a sentence that should be there at once.
const VOICES: [&str; 6] = ["base", "small", "base.en", "large-v3-turbo-q5_0", "large-v3-turbo", "tiny"];

struct Hearing { child: Child, heard: Arc<Mutex<Vec<i16>>>, level: Arc<AtomicU32>, since: Instant, spoke: Option<Instant>, voice: PathBuf, cli: PathBuf }

#[derive(Default)]
enum Is { #[default] Off, Hears(Hearing), Writes, Says(String, Instant) }

#[derive(Default)]
pub struct Talk { is: Is, turn: u64, shown: Option<(String, MemoryRenderBuffer)>, bars: Vec<f32> }

fn data() -> PathBuf { std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| crate::config::home().join(".local/share")).join("hearth/listen") }

fn cli() -> Option<PathBuf> {
    let own = data().join("bin/whisper-cli");
    if own.is_file() { return Some(own) }
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|p| p.join("whisper-cli")).find(|p| p.is_file())
}

fn voice() -> Option<PathBuf> { VOICES.iter().map(|v| data().join(format!("models/ggml-{v}.bin"))).find(|p| p.is_file()) }

/// How loud, 0 to 1.
fn loud(part: &[i16]) -> f32 {
    if part.is_empty() { return 0.0 }
    let sum: f64 = part.iter().map(|s| (*s as f64 / 32768.0).powi(2)).sum();
    let db = 20.0 * ((sum / part.len() as f64).sqrt() as f32).max(1e-6).log10();
    ((db + 60.0) / 50.0).clamp(0.0, 1.0)
}
/// Louder than a quiet room.
const TALKS: f32 = 0.34;

fn wav(s: &[i16]) -> Vec<u8> {
    let n = (s.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + n as usize);
    out.extend_from_slice(b"RIFF"); out.extend_from_slice(&(36 + n).to_le_bytes()); out.extend_from_slice(b"WAVEfmt ");
    for v in [16u32, 0x0001_0001, RATE as u32, RATE as u32 * 2, 0x0010_0002] { out.extend_from_slice(&v.to_le_bytes()); }
    out.extend_from_slice(b"data"); out.extend_from_slice(&n.to_le_bytes());
    for v in s { out.extend_from_slice(&v.to_le_bytes()); }
    out
}

/// What whisper.cpp said, without its own marks ("[BLANK_AUDIO]", "(wind blowing)", "*music*"), on one line.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut inside: Option<char> = None;
    for c in text.chars() {
        match (inside, c) {
            (Some(end), c) if c == end => inside = None,
            (Some(_), _) => {}
            (None, '[') => inside = Some(']'),
            (None, '(') => inside = Some(')'),
            (None, '*') => inside = Some('*'),
            (None, '♪') => {}
            (None, c) => out.push(c),
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn write_down(cli: PathBuf, voice: PathBuf, heard: Vec<i16>) -> Result<String, String> {
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let folder = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).ok_or("There's no place in memory for it.")?;
    let file = folder.join(format!("brackhorn-talk-{}.wav", std::process::id()));
    let _ = std::fs::remove_file(&file);
    let done = (|| {
        std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&file).and_then(|mut f| f.write_all(&wav(&heard))).map_err(|e| format!("It couldn't be held: {e}."))?;
        let english = voice.to_string_lossy().contains(".en.");
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().clamp(1, 8)).to_string();
        let out = Command::new(&cli).arg("-m").arg(&voice).arg("-f").arg(&file).args(["-l", if english { "en" } else { "auto" }, "-nt", "-np", "-t", &threads])
            .stdin(Stdio::null()).stderr(Stdio::null()).output().map_err(|e| format!("The part that writes didn't start: {e}."))?;
        if !out.status.success() { return Err("The part that writes stopped. Getting its voice again in Settings may help.".to_string()) }
        Ok(plain(&String::from_utf8_lossy(&out.stdout)))
    })();
    let _ = std::fs::remove_file(&file);
    done
}

impl Brackhorn {
    /// Super and H: begin, or write what was said so far.
    pub fn talk_toggle(&mut self) {
        match &self.talk.is {
            Is::Hears(_) => self.talk_done(),
            Is::Writes => {}
            _ => self.talk_begin(),
        }
    }

    pub fn talk_on(&self) -> bool { matches!(self.talk.is, Is::Hears(_)) }

    fn talk_begin(&mut self) {
        if self.locked || self.greeter.is_some() { return }
        let (Some(cli), Some(voice)) = (cli(), voice()) else { return self.talk_says("Its voice isn't here yet. Get it in Settings, Time and language.") };
        // (the system's own is made for processors from about 2013 on)
        if !cli.starts_with(data()) && !(std::arch::is_x86_feature_detected!("avx2") && std::arch::is_x86_feature_detected!("fma")) { return self.talk_says("This PC's processor is too old for it.") }
        // (PulseAudio's own recorder gives what it has right away)
        let plain = ["--raw", "--format=s16le", "--rate=16000", "--channels=1", "--latency-msec=40", "--client-name=Type by talking"];
        let child = Command::new("parec").args(plain).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()
            .or_else(|_| Command::new("pw-record").args(["--raw", "--format", "s16", "--rate", "16000", "--channels", "1", "-"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn());
        let Ok(mut child) = child else { return self.talk_says("The microphone couldn't be opened.") };
        let Some(mut out) = child.stdout.take() else { return self.talk_says("The microphone couldn't be opened.") };
        let (heard, level) = (Arc::new(Mutex::new(Vec::new())), Arc::new(AtomicU32::new(0)));
        let (h, l) = (heard.clone(), level.clone());
        let _ = std::thread::Builder::new().name("brackhorn-talk".into()).spawn(move || {
            let mut b = [0u8; 1600];
            while out.read_exact(&mut b).is_ok() {
                let part: Vec<i16> = b.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
                l.store(loud(&part).to_bits(), Ordering::Relaxed);
                let mut all = h.lock().unwrap();
                if all.len() < MOST { all.extend(part); }
            }
        });
        self.talk.bars.clear();
        self.talk.turn += 1;
        let turn = self.talk.turn;
        self.talk.is = Is::Hears(Hearing { child, heard, level, since: Instant::now(), spoke: None, voice, cli });
        let _ = self.loop_handle.insert_source(Timer::from_duration(TICK), move |_, _, state| if state.talk.turn == turn && state.talk_tends() { TimeoutAction::ToDuration(TICK) } else { TimeoutAction::Drop });
        self.queue_redraw_all();
    }

    fn talk_tends(&mut self) -> bool {
        let locked = self.locked;
        let Is::Hears(h) = &mut self.talk.is else { return false };
        if locked { self.talk_stops(); return false }
        let level = f32::from_bits(h.level.load(Ordering::Relaxed));
        if level > TALKS { h.spoke = Some(Instant::now()); }
        self.talk.bars.push(level);
        let extra = self.talk.bars.len().saturating_sub(14);
        self.talk.bars.drain(..extra);
        let gone = matches!(h.child.try_wait(), Ok(Some(_)));
        let done = h.spoke.is_some_and(|t| t.elapsed() > PAUSE) || h.heard.lock().unwrap().len() >= MOST;
        let nothing = h.spoke.is_none() && h.since.elapsed() > NOTHING;
        let empty = h.heard.lock().unwrap().is_empty();
        self.queue_redraw_all();
        if gone && empty { self.talk_stops(); self.talk_says("The microphone couldn't be opened."); return false }
        if nothing { self.talk_stops(); self.talk_says("Nothing was heard. Is the microphone on?"); return false }
        if done || gone { self.talk_done(); return false }
        true
    }

    /// The microphone off, and what was heard forgotten.
    pub fn talk_stops(&mut self) {
        if let Is::Hears(mut h) = std::mem::take(&mut self.talk.is) { let _ = h.child.kill(); let _ = h.child.wait(); }
        self.talk.turn += 1;
        self.queue_redraw_all();
    }

    fn talk_done(&mut self) {
        let Is::Hears(mut h) = std::mem::take(&mut self.talk.is) else { return };
        let _ = h.child.kill();
        let _ = h.child.wait();
        self.talk.turn += 1;
        let turn = self.talk.turn;
        if h.spoke.is_none() { return self.talk_says("Nothing was heard. Is the microphone on?") }
        self.talk.is = Is::Writes;
        let heard = std::mem::take(&mut *h.heard.lock().unwrap());
        let (tx, rx) = channel::channel();
        let _ = self.loop_handle.insert_source(rx, move |event, _, state| if let channel::Event::Msg(said) = event && state.talk.turn == turn { state.talk_written(said); });
        std::thread::spawn(move || { let _ = tx.send(write_down(h.cli, h.voice, heard)); });
        self.queue_redraw_all();
    }

    fn talk_written(&mut self, said: Result<String, String>) {
        self.talk.is = Is::Off;
        self.queue_redraw_all();
        match said {
            Err(why) => self.talk_says(&why),
            Ok(t) if t.is_empty() => self.talk_says("No words were heard in that."),
            Ok(_) if self.locked || self.greeter.is_some() || self.auth.is_some() => {}
            Ok(t) => {
                let t = format!("{t} ");
                let mut went = false;
                if self.easier.writing {
                    let input = self.seat.text_input();
                    input.with_active_text_input(|i, _| { i.commit_string(Some(t.clone())); went = true; });
                    if went { input.done(false); }
                }
                if !went { self.osk_text(&t); }
            }
        }
    }

    fn talk_says(&mut self, what: &str) {
        self.talk.turn += 1;
        let turn = self.talk.turn;
        self.talk.is = Is::Says(what.into(), Instant::now());
        let _ = self.loop_handle.insert_source(Timer::from_duration(SAID), move |_, _, state| {
            if state.talk.turn == turn { state.talk.is = Is::Off; state.queue_redraw_all(); }
            TimeoutAction::Drop
        });
        self.queue_redraw_all();
    }

    /// The notice at the lower end of the screen: whether it hears, and how loud.
    pub fn talk_elements(&mut self, output: &Output) -> Vec<BrackhornElement> {
        let (text, sub, live) = match &self.talk.is {
            Is::Off => return Vec::new(),
            Is::Hears(_) => ("Listening".to_string(), "Super and H when you're done", true),
            Is::Writes => ("Writing it down".to_string(), "", false),
            Is::Says(t, _) => (t.clone(), "", false),
        };
        if self.output_under(self.pointer.current_location()).as_ref() != Some(output) { return Vec::new() }
        let Some(geo) = self.output_geometry(output) else { return Vec::new() };
        let area = self.work_area(output);
        let scale = output.current_scale().fractional_scale();
        let p = self.ui.palette.clone();
        let bars: Vec<u8> = if live { self.talk.bars.iter().map(|b| (b * 20.0) as u8).collect() } else { Vec::new() };
        let w = if live { W } else { (Canvas::text_width(&self.ui.fonts, &text, 14.5, Weight::Medium) + 48.0).min(geo.size.w as f32 - 24.0) };
        let key = format!("{scale} {w} {text} {bars:?} {}", p.primary.hex());
        if self.talk.shown.as_ref().is_none_or(|s| s.0 != key) {
            let mut c = Canvas::new(w, H, scale as f32);
            c.rounded_rect(0.0, 0.0, w, H, H / 2.0, p.surface);
            c.rounded_rect_outline(0.5, 0.5, w - 1.0, H - 1.0, H / 2.0, 1.0, p.outline_variant);
            if live {
                c.circle(30.0, H / 2.0, 7.0, p.error);
                c.text(&self.ui.fonts, &text, 50.0, H / 2.0 - 9.0, 14.5, Weight::Medium, Align::Start, p.on_surface);
                c.text(&self.ui.fonts, sub, 50.0, H / 2.0 + 10.0, 12.5, Weight::Regular, Align::Start, p.on_surface_variant);
                for i in 0..14 {
                    let v = bars.len().checked_sub(14 - i).and_then(|k| bars.get(k)).copied().unwrap_or(0) as f32 / 20.0;
                    let tall = 4.0 + v * 26.0;
                    c.rounded_rect(w - 32.0 - (13 - i) as f32 * 7.0, (H - tall) / 2.0, 4.0, tall, 2.0, p.primary);
                }
            } else {
                c.text(&self.ui.fonts, &Canvas::ellipsize(&self.ui.fonts, &text, 14.5, Weight::Medium, w - 40.0), w / 2.0, H / 2.0, 14.5, Weight::Medium, Align::Center, p.on_surface);
            }
            self.talk.shown = Some((key, MemoryRenderBuffer::from_slice(c.pixmap.data(), Fourcc::Abgr8888, c.physical_size(), 1, Transform::Normal, None)));
        }
        let Some((_, b)) = &self.talk.shown else { return Vec::new() };
        let at = Point::<f64, smithay::utils::Logical>::from(((area.loc.x - geo.loc.x) as f64 + (area.size.w as f64 - w as f64) / 2.0, (area.loc.y - geo.loc.y + area.size.h) as f64 - H as f64 - 18.0));
        MemoryRenderBufferRenderElement::from_buffer(self.backend.renderer(), at.to_physical(scale), b, None, None, Some((w.round() as i32, H as i32).into()), Kind::Unspecified)
            .map(|e| vec![BrackhornElement::Memory(e)]).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_are_written() {
        assert_eq!(plain("\n [BLANK_AUDIO]\n"), "");
        assert_eq!(plain(" Leave at 6 AM. (engine noise)\n Bring the grill. *music* ♪"), "Leave at 6 AM. Bring the grill.");
    }

    #[test]
    fn a_quiet_room_is_not_talking() {
        assert!(loud(&[0; 800]) < TALKS && loud(&[30, -30].repeat(400)) < TALKS);
        assert!(loud(&[3000, -3000].repeat(400)) > TALKS);
    }

    #[test]
    fn the_sound_is_a_real_wav() {
        let w = wav(&[1, -2, 3]);
        assert_eq!((w.len(), &w[0..4], &w[8..16]), (50, &b"RIFF"[..], &b"WAVEfmt "[..]));
        assert_eq!((u16::from_le_bytes([w[20], w[21]]), u16::from_le_bytes([w[22], w[23]]), u32::from_le_bytes([w[24], w[25], w[26], w[27]]), u16::from_le_bytes([w[32], w[33]]), u16::from_le_bytes([w[34], w[35]])), (1, 1, 16000, 2, 16));
        assert_eq!(&w[36..40], b"data");
    }
}
