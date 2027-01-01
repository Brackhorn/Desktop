//! Easy on the eyes and on the screen: warmer colors from sunset to sunrise, and the screens off after a while without
//! anybody. Both are the person's choice in Settings › Display, and cost nothing in between.

use std::time::{Duration, Instant};

use chrono::{Datelike, Local, Timelike, Utc};
use smithay::{
    reexports::{calloop::timer::{TimeoutAction, Timer}, wayland_server::Resource},
};
use tracing::info;

use crate::{config::ServerScreen, state::{Brackhorn, ostate}};

/// What the log says: always, and for a day when somebody is looking for a problem. Neither says what's typed.
pub const LOG_LITTLE: &str = "info,smithay=warn";
pub const LOG_MUCH: &str = "info,brackhorn=debug,smithay=info";
const LOG_MORE_FOR: u64 = 24 * 3600;
pub static LOG: std::sync::OnceLock<tracing_subscriber::reload::Handle<tracing_subscriber::EnvFilter, tracing_subscriber::Registry>> = std::sync::OnceLock::new();

/// How many seconds the log still says more. A moment too far off (a clock that was wrong) counts as over.
fn log_left(until: u64, now: u64) -> Option<u64> { until.checked_sub(now).filter(|l| *l > 0 && *l <= LOG_MORE_FOR) }

/// White at 3400 K, as parts of red, green and blue: what the colors turn to at their warmest.
const WARM: [f32; 3] = [1.0, 0.76, 0.52];
/// It comes and goes over this long, so nobody sees it happen.
const EASE: f64 = 40.0;

pub struct Comfort {
    pub used: Instant,
    /// When it last came back from sleep that nobody asked for.
    pub woke: Instant,
    pub off: bool,
    /// The home server's screen was put up since somebody was here: once is enough.
    pub served: bool,
}

impl Default for Comfort {
    fn default() -> Self { Comfort { used: Instant::now(), woke: Instant::now(), off: false, served: false } }
}

pub fn install(state: &mut Brackhorn) {
    state.tend_log();
    let _ = state.loop_handle.insert_source(Timer::immediate(), |_, _, state| {
        state.tend_night_light();
        state.tend_look();
        state.tend_flash();
        TimeoutAction::ToDuration(Duration::from_secs(60))
    });
    let _ = state.loop_handle.insert_source(Timer::immediate(), |_, _, state| TimeoutAction::ToDuration(state.tend_screens_off()));
    let _ = state.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(8)), |_, _, state| {
        if state.config.comfort.server_screen == ServerScreen::Always && crate::session::is_session() && !crate::session::is_greeter() { crate::session::spawn("brackhorn-server-screen --by-itself"); }
        TimeoutAction::Drop
    });
}

/// The home server's own screen.
const SERVER_SCREEN: &str = "brackhorn-server-screen";

/// How long nobody has to be here before it comes up: 5 minutes, and always before the screens go off (0 is never).
fn served_after(screen_off: u32) -> Duration {
    Duration::from_secs(if screen_off == 0 { 300 } else { (screen_off as u64 * 30).min(300) })
}

/// Where this PC's time zone is (latitude, longitude), from the time zone list every system has.
fn place(zone: &str, table: &str) -> Option<(f64, f64)> {
    let line = table.lines().filter(|l| !l.starts_with('#')).find(|l| l.split('\t').nth(2) == Some(zone))?;
    let at = line.split('\t').nth(1)?;
    let cut = at[1..].find(['+', '-'])? + 1;
    let degrees = |s: &str, whole: usize| {
        let (sign, digits) = s.split_at(1);
        let n = |a: usize, b: usize| digits.get(a..b).and_then(|x| x.parse::<f64>().ok());
        let d = n(0, whole)? + n(whole, whole + 2)? / 60.0 + n(whole + 2, whole + 4).unwrap_or(0.0) / 3600.0;
        Some(if sign == "-" { -d } else { d })
    };
    Some((degrees(&at[..cut], 2)?, degrees(&at[cut..], 3)?))
}

fn here() -> Option<(f64, f64)> {
    let zone = std::env::var("TZ").ok().map(|z| z.trim_start_matches(':').to_string()).filter(|z| z.contains('/')).or_else(|| {
        let link = std::fs::canonicalize("/etc/localtime").ok()?.to_string_lossy().into_owned();
        link.split_once("zoneinfo/").map(|(_, z)| z.to_string())
    })?;
    ["zone1970.tab", "zone.tab"].iter().find_map(|t| place(&zone, &std::fs::read_to_string(format!("/usr/share/zoneinfo/{t}")).ok()?))
}

/// How dark it is outside, 0 (day) to 1 (night), at `minute` of the day in UTC.
fn darkness((lat, lon): (f64, f64), day: u32, minute: f64) -> f64 {
    use std::f64::consts::TAU;
    let g = TAU / 365.0 * (day as f64 - 1.0 + (minute / 60.0 - 12.0) / 24.0);
    let eq = 229.18 * (0.000075 + 0.001868 * g.cos() - 0.032077 * g.sin() - 0.014615 * (2.0 * g).cos() - 0.040849 * (2.0 * g).sin());
    let tilt = 0.006918 - 0.399912 * g.cos() + 0.070257 * g.sin() - 0.006758 * (2.0 * g).cos() + 0.000907 * (2.0 * g).sin();
    let lat = lat.to_radians();
    let x = (90.833f64.to_radians().cos() - lat.sin() * tilt.sin()) / (lat.cos() * tilt.cos());
    if x <= -1.0 { return 0.0; } // (the sun doesn't set)
    if x >= 1.0 { return 1.0; } // (or doesn't rise)
    let half = x.acos().to_degrees() * 4.0; // minutes from noon to sunset
    let noon = 720.0 - 4.0 * lon - eq;
    let away = (minute - noon + 720.0).rem_euclid(1440.0) - 720.0; // minutes from the nearest noon
    ((away.abs() - half) / EASE).clamp(0.0, 1.0)
}

/// Without a place: seven in the evening to seven in the morning.
fn by_the_clock(minute: f64) -> f64 {
    let away = (minute - 780.0 + 720.0).rem_euclid(1440.0) - 720.0;
    ((away.abs() - 360.0) / EASE).clamp(0.0, 1.0)
}

fn dark_now() -> f32 {
    let (utc, local) = (Utc::now(), Local::now());
    let minute = |h: u32, m: u32| h as f64 * 60.0 + m as f64;
    match here() {
        Some(p) => darkness(p, utc.ordinal(), minute(utc.hour(), utc.minute())) as f32,
        None => by_the_clock(minute(local.hour(), local.minute())) as f32,
    }
}

/// The three curves for a card that takes `size` steps, `warm` from 0 to 1.
pub fn curves(size: usize, warm: f32) -> [Vec<u16>; 3] {
    WARM.map(|w| {
        let part = 1.0 + (w - 1.0) * warm;
        (0..size).map(|i| (i as f32 / (size.max(2) - 1) as f32 * part * 65535.0).round() as u16).collect()
    })
}

impl Brackhorn {
    pub fn tend_night_light(&mut self) {
        let dark = if self.config.comfort.night_light { dark_now() } else { 0.0 };
        for output in self.outputs.clone() {
            let st = ostate(&output);
            // (HDR's curve isn't the one these numbers are for)
            let want = if st.hdr_enabled.get() { 0.0 } else { dark };
            if (st.warmth.get() - want).abs() < 0.01 { continue; }
            if self.backend.set_warmth(&output, want) { st.warmth.set(want); }
        }
    }

    /// Dark or light by the sun, when that's chosen.
    pub fn tend_look(&mut self) {
        if !self.config.appearance.by_the_sun { return; }
        let dark = dark_now() >= 0.5;
        if self.config.appearance.dark != dark {
            info!("{}: the {} look", if dark { "the sun is down" } else { "the sun is up" }, if dark { "dark" } else { "light" });
            self.config.appearance.dark = dark;
            self.config.save();
            self.retheme(false);
        }
    }

    /// The log says more for a day, or as little as it always does.
    pub(crate) fn log_more(&mut self, on: bool) {
        self.config.comfort.log_more_until = if on { Utc::now().timestamp().max(0) as u64 + LOG_MORE_FOR } else { 0 };
        self.config.save();
        self.tend_log();
    }

    /// Says as much as it should now, and looks again when the day is over.
    pub(crate) fn tend_log(&mut self) {
        let left = log_left(self.config.comfort.log_more_until, Utc::now().timestamp().max(0) as u64);
        if left.is_none() && self.config.comfort.log_more_until != 0 { self.config.comfort.log_more_until = 0; self.config.save(); }
        if let Some(log) = LOG.get() { let _ = log.reload(tracing_subscriber::EnvFilter::new(if left.is_some() { LOG_MUCH } else { LOG_LITTLE })); }
        // (one timer: an older one that's still waiting only looks once more than it has to)
        if let Some(left) = left {
            let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(left + 1)), |_, _, state| { state.tend_log(); TimeoutAction::Drop });
        }
    }

    /// Why the screens stay on although nobody touches anything.
    fn kept_on(&mut self) -> bool {
        self.idle_inhibitors.retain(|s| s.is_alive());
        !self.idle_inhibitors.is_empty() || self.recording.running() || self.capture.watched() || self.outputs.clone().iter().any(|o| self.fullscreen_window(o)
            // (the home server's screen is there because nobody's here: the screens, the lock and sleep keep to their own times)
            .is_some_and(|w| crate::handlers::xdg::window_app_id(&w) != SERVER_SCREEN))
    }

    /// Puts the home server's screen up when nobody's here, if that's chosen. It looks itself whether the home server is on.
    fn tend_server_screen(&mut self) {
        let choice = self.config.comfort.server_screen;
        if choice == ServerScreen::Ask || self.comfort.served || self.comfort.off || self.locked || !crate::session::is_session() || crate::session::is_greeter() { return; }
        if self.comfort.used.elapsed() < served_after(self.config.comfort.screen_off_minutes) || self.kept_on() { return; }
        self.comfort.served = true;
        let there = self.space().elements().any(|w| crate::handlers::xdg::window_app_id(w) == SERVER_SCREEN);
        if there { return; }
        info!("nobody here: the home server's screen");
        crate::session::spawn(if choice == ServerScreen::Away { "brackhorn-server-screen --away" } else { "brackhorn-server-screen --by-itself" });
    }

    /// Turns the screens off when it's time. How long until it's worth looking again.
    fn tend_screens_off(&mut self) -> Duration {
        self.tend_server_screen();
        let next = self.screens_off_when_due();
        if self.config.comfort.server_screen == ServerScreen::Ask { next } else { next.min(Duration::from_secs(15)) }
    }

    fn screens_off_when_due(&mut self) -> Duration {
        let after = Duration::from_secs(self.config.comfort.screen_off_minutes as u64 * 60);
        let sleepy = self.tend_sleep();
        if after.is_zero() || self.comfort.off { return sleepy; }
        let left = after.saturating_sub(self.comfort.used.elapsed());
        if !left.is_zero() { return left.clamp(Duration::from_secs(1), sleepy); }
        if self.kept_on() { return Duration::from_secs(30).min(sleepy); }
        if self.backend.screens_off() {
            info!("nobody here for {} minutes: the screens are off", self.config.comfort.screen_off_minutes);
            self.comfort.off = true;
            if self.config.comfort.lock_when_away && crate::session::is_session() { self.lock_screen(); }
        }
        sleepy
    }

    /// Sends the PC to sleep when it's time. How long until it's worth looking again.
    fn tend_sleep(&mut self) -> Duration {
        let minute = Duration::from_secs(60);
        let after = minute * self.config.comfort.sleep_minutes;
        if after.is_zero() || !crate::session::is_session() || crate::session::is_greeter() { return minute; }
        let left = after.saturating_sub(self.comfort.used.elapsed().min(self.comfort.woke.elapsed()));
        if !left.is_zero() { return left.clamp(Duration::from_secs(1), minute); }
        if self.kept_on() || kept_awake() { return minute; }
        info!("nobody here for {} minutes: the PC goes to sleep", self.config.comfort.sleep_minutes);
        // (counted from now again, so it isn't sent back to sleep the moment it wakes)
        self.comfort.woke = Instant::now();
        self.go_to_sleep();
        minute
    }

    /// Somebody touched something.
    pub fn somebody_here(&mut self) {
        self.comfort.used = Instant::now();
        self.comfort.served = false;
        if std::mem::take(&mut self.comfort.off) {
            info!("the screens are on again");
            self.backend.screens_on();
            for output in &self.outputs { ostate(output).warmth.set(-1.0); }
            self.tend_night_light();
            self.queue_redraw_all();
        }
    }
}

/// Whether a program asked for the PC to stay awake (a download, a backup, a film).
fn kept_awake() -> bool {
    let ask = || -> zbus::Result<String> {
        let c = zbus::blocking::connection::Builder::system()?.method_timeout(Duration::from_secs(2)).build()?;
        zbus::blocking::Proxy::new(&c, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?.get_property("BlockInhibited")
    };
    match ask() {
        Ok(what) => keeps_awake(&what),
        // (who can't be asked might be busy: awake is the safe side)
        Err(err) => { tracing::warn!("logind didn't say whether something keeps the PC awake: {err}"); true }
    }
}

fn keeps_awake(what: &str) -> bool { what.split(':').any(|w| w == "sleep" || w == "idle") }

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &str = "# a comment\nUS\t+415100-0873900\tAmerica/Chicago\tCentral (most areas)\nNO,SJ\t+5955+01045\tEurope/Oslo\nXX\t+7000+02500\tFar/North\n";

    #[test]
    fn the_home_servers_screen_comes_before_the_screens_go_off() {
        assert_eq!(served_after(0), Duration::from_secs(300));
        assert_eq!(served_after(15), Duration::from_secs(300));
        for minutes in 1..30 { assert!(served_after(minutes) < Duration::from_secs(minutes as u64 * 60)); }
    }

    #[test]
    fn the_log_says_more_for_a_day_and_not_longer() {
        assert_eq!(log_left(1000 + LOG_MORE_FOR, 1000), Some(LOG_MORE_FOR));
        assert_eq!(log_left(1000, 1000), None);
        assert_eq!(log_left(0, 1000), None);
        assert_eq!(log_left(1000 + 9 * LOG_MORE_FOR, 1000), None, "the clock was wrong");
    }

    #[test]
    fn the_time_zone_says_where() {
        let (lat, lon) = place("America/Chicago", TABLE).unwrap();
        assert!((lat - 41.85).abs() < 0.01 && (lon + 87.65).abs() < 0.01, "{lat} {lon}");
        assert!((place("Europe/Oslo", TABLE).unwrap().1 - 10.75).abs() < 0.01);
        assert!(place("Nowhere/Else", TABLE).is_none());
    }

    #[test]
    fn it_gets_dark_when_the_sun_goes_down() {
        // Chicago, December 30: up at 7:18, down at 4:29 in the afternoon (13:18 and 22:29 in UTC).
        let at = |h: f64, m: f64| darkness((41.85, -87.65), 364, h * 60.0 + m);
        assert_eq!(at(18.0, 0.0), 0.0, "noon");
        assert_eq!(at(22.0, 20.0), 0.0, "just before");
        assert!((0.3..0.95).contains(&at(22.0, 55.0)), "coming on: {}", at(22.0, 55.0));
        assert_eq!(at(4.0, 0.0), 1.0, "ten in the evening");
        assert_eq!(at(12.0, 30.0), 1.0, "before the morning");
        assert_eq!(at(13.0, 30.0), 0.0, "sun's up");
        // Where the sun doesn't rise or set at all.
        assert_eq!(darkness((70.0, 25.0), 355, 600.0), 1.0);
        assert_eq!(darkness((70.0, 25.0), 172, 0.0), 0.0);
        assert_eq!((by_the_clock(780.0), by_the_clock(60.0), by_the_clock(1190.0)), (0.0, 1.0, 1.0));
    }

    #[test]
    fn holding_the_power_button_is_not_keeping_it_awake() {
        assert!(!keeps_awake("handle-power-key:handle-suspend-key"));
        assert!(!keeps_awake(""));
        assert!(keeps_awake("handle-power-key:idle") && keeps_awake("sleep"));
    }

    #[test]
    fn the_curves_only_warm_and_never_brighten() {
        let [r, g, b] = curves(256, 1.0);
        assert_eq!((r[0], r[255]), (0, 65535));
        assert!(g[255] < r[255] && b[255] < g[255]);
        let day = curves(256, 0.0);
        assert!(day.iter().all(|c| c[255] == 65535 && c[128] == day[0][128]), "off is exactly off");
    }
}
