//! What the Settings app talks to: a socket beside the desktop's own (`$XDG_RUNTIME_DIR/brackhorn-<display>.settings`,
//! only this person's). One JSON line each way. The app asks (`{"set": …}`) and is told how things really are after
//! that, and again whenever something changes, so what it shows is never a guess.
//!
//! A new resolution is only kept once somebody says so (`mode-keep`): a screen that can't show it goes back by itself.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::{fs::PermissionsExt, net::{UnixListener, UnixStream}},
    path::PathBuf,
    time::{Duration, Instant},
};

use serde_json::{Value, json};
use smithay::{
    output::{Output, Scale},
    reexports::calloop::{channel::{self, Event}, timer::{TimeoutAction, Timer}},
};
use tracing::{info, warn};

use crate::{config::VrrMode, state::{Brackhorn, ostate}};

/// How long a new resolution stays before it goes back.
const TRIAL: Duration = Duration::from_secs(15);

struct Trial {
    screen: String,
    before: Option<String>,
    until: Instant,
    number: u64,
}

#[derive(Default)]
pub struct DeskLink {
    apps: Vec<UnixStream>,
    last: String,
    looked: Option<Instant>,
    trial: Option<Trial>,
    trials: u64,
    /// Which shortcut's new keys Settings waits for, and until when; and what was said about the last ones.
    keys_for: Option<(String, Instant)>,
    keys_said: Option<String>,
}

impl DeskLink {
    /// Settings waits for a shortcut's new keys (nothing: not any more). It never waits for ever: the next key press is somebody's.
    pub fn listen_for(&mut self, id: &str) {
        self.keys_said = None;
        self.keys_for = crate::shortcuts::SHORTCUTS.iter().any(|s| s.id == id).then(|| (id.to_string(), Instant::now() + Duration::from_secs(10)));
    }
    pub fn wants_keys(&self) -> bool { self.keys_for.as_ref().is_some_and(|(_, until)| Instant::now() < *until) }
    pub fn heard_keys(&mut self) -> Option<String> { self.keys_for.take().map(|k| k.0) }
    pub fn shortcut_said(&mut self, why: String) { self.keys_said = Some(why); }
}

pub fn path(display: &std::ffi::OsStr) -> Option<PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    Some(PathBuf::from(dir).join(format!("brackhorn-{}.settings", display.to_string_lossy())))
}

/// Starts listening. A desktop that can't still runs; Settings then says it can't reach it.
pub fn install(state: &mut Brackhorn) {
    if crate::session::is_greeter() { return; }
    let Some(path) = path(&state.socket_name) else { return };
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(l) => l,
        Err(err) => return warn!(?path, "Settings can't be answered: {err}"),
    };
    let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    let (tx, rx) = channel::channel::<(String, UnixStream)>();
    let _ = std::thread::Builder::new().name("brackhorn-settings-link".into()).spawn(move || {
        for app in listener.incoming().flatten() {
            let tx = tx.clone();
            let _ = std::thread::Builder::new().name("brackhorn-settings-app".into()).spawn(move || {
                let Ok(reader) = app.try_clone() else { return };
                for line in BufReader::new(reader).lines() {
                    let (Ok(line), Ok(back)) = (line, app.try_clone()) else { break };
                    if line.len() > 65536 || tx.send((line, back)).is_err() { break; }
                }
            });
        }
    });
    let _ = state.loop_handle.insert_source(rx, |event, _, state| {
        if let Event::Msg((line, app)) = event { state.settings_asked(&line, app); }
    });
}

pub(crate) fn say(app: &mut UnixStream, value: &str) -> bool {
    // (an app that doesn't read what it's told is let go, never waited for)
    let _ = app.set_write_timeout(Some(Duration::from_millis(100)));
    app.write_all(value.as_bytes()).and_then(|()| app.write_all(b"\n")).is_ok()
}

fn mode_words(m: &smithay::output::Mode) -> String {
    format!("{}x{}@{:.3}", m.size.w, m.size.h, m.refresh as f64 / 1000.0)
}

impl Brackhorn {
    fn desk_view(&self) -> Value {
        let screens: Vec<Value> = self.outputs.iter().filter_map(|o| {
            let st = ostate(o);
            let (mode, geo, props) = (o.current_mode()?, self.output_geometry(o)?, o.physical_properties());
            Some(json!({
                "name": o.name(), "make": props.make, "model": props.model, "mm": [props.size.w, props.size.h],
                "mode": mode_words(&mode), "modes": st.modes.borrow().iter().map(mode_words).collect::<Vec<_>>(),
                "scale": o.current_scale().fractional_scale(), "rect": [geo.loc.x, geo.loc.y, geo.size.w, geo.size.h],
                "warm_capable": st.warm_capable.get(), "hdr_capable": st.hdr_capable.get(), "hdr": st.hdr_enabled.get(), "sdr_white": st.sdr_white_nits.get().round(),
                "vrr_capable": st.vrr_capable.get(), "vrr": match st.vrr_mode.get() { VrrMode::Auto => "auto", VrrMode::On => "on", VrrMode::Off => "off" },
            }))
        }).collect();
        let mut view = self.personal_view();
        let desk = json!({
            "screens": screens, "night_light": self.config.comfort.night_light, "quiet": self.config.comfort.quiet, "screen_off": self.config.comfort.screen_off_minutes,
            "sleep_after": self.config.comfort.sleep_minutes, "power_button": self.config.comfort.power_button, "lock_after_sleep": self.config.comfort.lock_after_sleep, "lock_when_away": self.config.comfort.lock_when_away, "log_more_until": self.config.comfort.log_more_until, "server_screen": self.config.comfort.server_screen,
            "keys_for": self.desk_link.keys_for.as_ref().filter(|_| self.desk_link.wants_keys()).map(|k| &k.0), "keys_said": self.desk_link.keys_said,
            "trial": self.desk_link.trial.as_ref().map(|t| json!({ "screen": t.screen, "number": t.number, "seconds": t.until.saturating_duration_since(Instant::now()).as_secs_f64().ceil() })),
        });
        if let (Some(view), Value::Object(desk)) = (view.as_object_mut(), desk) { view.extend(desk); }
        view
    }

    /// Tells Settings when something it shows has changed. Costs nothing while no Settings is open.
    pub fn tell_settings(&mut self, now: bool) {
        if self.desk_link.apps.is_empty() || (!now && self.desk_link.looked.is_some_and(|t| t.elapsed() < Duration::from_millis(250))) { return; }
        self.desk_link.looked = Some(Instant::now());
        let mut view = self.desk_view();
        // (the seconds left aren't news: the app counts them itself)
        let news = { let mut v = view.clone(); if let Some(t) = v.get_mut("trial").and_then(Value::as_object_mut) { t.remove("seconds"); } v.to_string() };
        if news == self.desk_link.last { return; }
        self.desk_link.last = news;
        view["is"] = json!("desk");
        let text = view.to_string();
        self.desk_link.apps.retain_mut(|app| say(app, &text));
    }

    fn settings_asked(&mut self, line: &str, mut app: UnixStream) {
        let asked: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => { say(&mut app, r#"{"is":"error","error":"that wasn't understood"}"#); return; }
        };
        // A finger, for trying touch where there's no touchscreen; never on a real one.
        if !crate::session::is_session() && let Some(is) = asked["touch"].as_str() {
            use smithay::backend::input::{InputTime, TouchSlot};
            if self.seat.get_touch().is_none() { self.seat.add_touch(); }
            let slot = TouchSlot::from(asked["finger"].as_u64().map(|n| n as u32));
            let pos = (asked["x"].as_f64().unwrap_or(0.0), asked["y"].as_f64().unwrap_or(0.0)).into();
            match is { "down" => self.finger_down(slot, pos, InputTime::now()), "move" => self.finger_moved(slot, pos, InputTime::now()), _ => self.finger_up(slot, InputTime::now()) }
            return;
        }
        // How things are for a controller, for trying it (and the pointer put somewhere first).
        if !crate::session::is_session() && !asked["pad"].is_null() {
            if let (Some(x), Some(y)) = (asked["pad"][0].as_f64(), asked["pad"][1].as_f64()) { self.pointer_to((x, y).into(), smithay::backend::input::InputTime::now()); }
            let view = self.pad_view().to_string();
            say(&mut app, &view);
            return;
        }
        if !crate::session::is_session() && asked["bell"].as_bool() == Some(true) { return self.flash_now(); }
        // One of our programs says how far it is with something (nothing: it's done).
        if let Some(program) = asked["badge"].as_str() {
            self.ui.badges.at(program, asked["progress"].as_f64().map(|p| p as f32));
            self.ui.mark_dirty();
            return self.queue_redraw_all();
        }
        if self.ai_asked(&asked, &app).is_some() { return; }
        if asked["watch"].as_bool() == Some(true) {
            self.desk_link.apps.push(app);
            self.desk_link.last.clear();
            return self.tell_settings(true);
        }
        let what = asked["set"].as_str().unwrap_or_default().to_string();
        if let Err(why) = self.set_from_settings(&what, asked["screen"].as_str().unwrap_or_default(), &asked["value"]) {
            warn!(what, "Settings asked for something that can't be done: {why}");
            say(&mut app, &json!({ "is": "error", "set": what, "error": why }).to_string());
        }
        self.desk_link.last.clear();
        self.tell_settings(true);
    }

    fn set_from_settings(&mut self, what: &str, screen: &str, value: &Value) -> Result<(), String> {
        if let Some(done) = self.set_personal(what, value) {
            self.ui.mark_dirty();
            self.queue_redraw_all();
            return done;
        }
        let output = self.outputs.iter().find(|o| o.name() == screen).cloned();
        let output = || output.clone().ok_or_else(|| "That screen isn't connected any more.".to_string());
        let number = || value.as_f64().ok_or_else(|| "That isn't a number.".to_string());
        let on = || value.as_bool().ok_or_else(|| "That isn't on or off.".to_string());
        match what {
            "scale" => self.set_output_scale(&output()?, number()?.clamp(0.5, 4.0)),
            "hdr" => {
                let output = output()?;
                if !ostate(&output).hdr_capable.get() { return Err("This screen can't show HDR.".into()); }
                self.set_output_hdr(&output, on()?);
            }
            "sdr-white" => {
                let output = output()?;
                let (lo, hi) = crate::ui::settings::SDR_RANGE;
                self.set_slider(&output, crate::ui::settings::SliderId::SdrWhite, ((number()? as f32 - lo) / (hi - lo)).clamp(0.0, 1.0));
                self.config.save();
            }
            "vrr" => {
                let mode = match value.as_str() { Some("auto") => VrrMode::Auto, Some("on") => VrrMode::On, Some("off") => VrrMode::Off, _ => return Err("There's no such choice.".into()) };
                self.set_output_vrr(&output()?, mode);
            }
            "mode" => self.try_mode(&output()?, value.as_str().unwrap_or_default())?,
            "mode-keep" => {
                let Some(trial) = self.desk_link.trial.take() else { return Ok(()) };
                if on()? { info!(screen = trial.screen, "the new resolution is kept"); self.config.save(); } else { self.mode_back(trial); }
            }
            "night-light" => { self.config.comfort.night_light = on()?; self.config.save(); self.tend_night_light(); }
            "quiet" => { self.config.comfort.quiet = on()?; self.config.save(); }
            "log-more" => { let on = on()?; self.log_more(on); }
            "server-screen" => { self.config.comfort.server_screen = serde_json::from_value(value.clone()).map_err(|_| "There's no such choice.")?; self.config.save(); }
            "screen-off" => { self.config.comfort.screen_off_minutes = number()?.clamp(0.0, 600.0) as u32; self.config.save(); }
            "sleep-after" => { self.config.comfort.sleep_minutes = number()?.clamp(0.0, 1440.0) as u32; self.config.save(); }
            "lock-after-sleep" => { self.config.comfort.lock_after_sleep = on()?; self.config.save(); }
            "lock-when-away" => { self.config.comfort.lock_when_away = on()?; self.config.save(); }
            "power-button" => { self.config.comfort.power_button = serde_json::from_value(value.clone()).map_err(|_| "There's no such choice.")?; self.config.save(); }
            "positions" => {
                let places: Vec<(String, i32, i32)> = value.as_array().ok_or("Those aren't places.")?.iter()
                    .filter_map(|p| Some((p[0].as_str()?.to_string(), p[1].as_f64()?.round() as i32, p[2].as_f64()?.round() as i32))).collect();
                self.place_outputs(&places)?;
            }
            _ => return Err("This desktop doesn't know that setting.".into()),
        }
        self.ui.mark_dirty();
        self.queue_redraw_all();
        Ok(())
    }

    pub fn set_output_scale(&mut self, output: &Output, scale: f64) {
        self.finish_layout_grab();
        output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        self.config.display.entry(output.name()).or_default().scale = scale;
        self.config.save();
        self.relayout_output(output);
        // The wallpaper request key includes physical size; retain the displayed buffer until the resized replacement
        // is ready. X11 apps pick up the new DPI when they next start.
        self.apply_xwayland_scale();
    }

    pub fn set_output_hdr(&mut self, output: &Output, on: bool) {
        self.backend.set_hdr(output, on);
        self.config.display.entry(output.name()).or_default().hdr = on;
        self.config.save();
    }

    pub fn set_output_vrr(&mut self, output: &Output, mode: VrrMode) {
        ostate(output).vrr_mode.set(mode);
        self.config.display.entry(output.name()).or_default().vrr = mode;
        self.config.save();
    }

    fn try_mode(&mut self, output: &Output, wanted: &str) -> Result<(), String> {
        if !ostate(output).modes.borrow().iter().any(|m| mode_words(m) == wanted) { return Err("This screen doesn't have that resolution.".into()); }
        if output.current_mode().is_some_and(|m| mode_words(&m) == wanted) { return Ok(()); }
        let name = output.name();
        // A second choice while the first is still being tried: what goes back is what was there before both.
        let before = match self.desk_link.trial.take() {
            Some(t) if t.screen == name => t.before,
            Some(t) => { self.mode_back(t); self.config.display(&name).mode }
            None => self.config.display(&name).mode,
        };
        // (Not saved yet: a desktop that's started again before it's kept starts as it was.)
        self.config.display.entry(name.clone()).or_default().mode = Some(wanted.to_string());
        self.backend.rebuild_output(output);
        self.desk_link.trials += 1;
        let number = self.desk_link.trials;
        self.desk_link.trial = Some(Trial { screen: name, before, until: Instant::now() + TRIAL, number });
        let _ = self.loop_handle.insert_source(Timer::from_duration(TRIAL), move |_, _, state| {
            if state.desk_link.trial.as_ref().is_some_and(|t| t.number == number)
                && let Some(trial) = state.desk_link.trial.take()
            {
                info!(screen = trial.screen, "nobody kept the new resolution; the old one again");
                state.mode_back(trial);
                state.queue_redraw_all();
                state.tell_settings(true);
            }
            TimeoutAction::Drop
        });
        Ok(())
    }

    fn mode_back(&mut self, trial: Trial) {
        self.config.display.entry(trial.screen.clone()).or_default().mode = trial.before;
        if let Some(output) = self.outputs.iter().find(|o| o.name() == trial.screen).cloned() { self.backend.rebuild_output(&output); }
    }

    fn place_outputs(&mut self, places: &[(String, i32, i32)]) -> Result<(), String> {
        let mut rects = Vec::new();
        for o in &self.outputs {
            let size = self.output_geometry(o).ok_or("A screen is off.")?.size;
            let (_, x, y) = places.iter().find(|(n, ..)| *n == o.name()).ok_or("A screen was plugged in or out. Try again.")?;
            rects.push((o.clone(), smithay::utils::Rectangle::<i32, smithay::utils::Logical>::new((*x, *y).into(), size)));
        }
        if !arranged(&rects.iter().map(|(_, r)| (r.loc.x, r.loc.y, r.size.w, r.size.h)).collect::<Vec<_>>()) {
            return Err("Screens have to touch, and not lie on top of each other.".into());
        }
        // The first place is always 0, 0: apps from X11 can't be left of or above it.
        let (dx, dy) = (rects.iter().map(|(_, r)| r.loc.x).min().unwrap_or(0), rects.iter().map(|(_, r)| r.loc.y).min().unwrap_or(0));
        self.finish_layout_grab();
        for (output, r) in rects {
            let at = (r.loc.x - dx, r.loc.y - dy);
            output.change_current_state(None, None, None, Some(at.into()));
            for space in &mut self.workspaces { space.map_output(&output, at); }
            self.config.display.entry(output.name()).or_default().position = Some(at);
            self.relayout_output(&output);
        }
        self.config.save();
        Ok(())
    }
}

/// Every screen touches the others somewhere along an edge (so the mouse gets to all of them) and none lies on another.
fn arranged(rects: &[(i32, i32, i32, i32)]) -> bool {
    let over = |a0: i32, a1: i32, b0: i32, b1: i32| a0.max(b0) < a1.min(b1);
    let touch = |a: &(i32, i32, i32, i32), b: &(i32, i32, i32, i32)| {
        let side = (a.0 + a.2 == b.0 || b.0 + b.2 == a.0) && over(a.1, a.1 + a.3, b.1, b.1 + b.3);
        let above = (a.1 + a.3 == b.1 || b.1 + b.3 == a.1) && over(a.0, a.0 + a.2, b.0, b.0 + b.2);
        side || above
    };
    for (i, a) in rects.iter().enumerate() {
        for b in &rects[i + 1..] {
            if over(a.0, a.0 + a.2, b.0, b.0 + b.2) && over(a.1, a.1 + a.3, b.1, b.1 + b.3) { return false; }
        }
    }
    let mut reached = vec![false; rects.len()];
    let mut next = vec![0];
    while let Some(i) = next.pop() {
        if i >= rects.len() || std::mem::replace(&mut reached[i], true) { continue; }
        next.extend((0..rects.len()).filter(|&j| !reached[j] && touch(&rects[i], &rects[j])));
    }
    reached.iter().all(|r| *r)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screens_have_to_touch_and_not_overlap() {
        let (a, right) = ((0, 0, 1920, 1080), (1920, 200, 1280, 1024));
        assert!(arranged(&[a]));
        assert!(arranged(&[a, right]));
        assert!(arranged(&[a, right, (-800, 100, 800, 600)]), "a third one on the other side");
        assert!(!arranged(&[a, (1930, 0, 1280, 1024)]), "a gap the mouse can't cross");
        assert!(!arranged(&[a, (1900, 0, 1280, 1024)]), "on top of each other");
        assert!(!arranged(&[a, (1920, 1080, 1280, 1024)]), "only a corner touches");
    }

    #[test]
    fn a_mode_is_the_same_words_the_settings_file_has() {
        let m = smithay::output::Mode { size: (2560, 1440).into(), refresh: 179_999 };
        let d = crate::config::Display { mode: Some(mode_words(&m)), ..Default::default() };
        assert_eq!(d.parsed_mode(), Some((2560, 1440, Some(179.999))));
    }
}
