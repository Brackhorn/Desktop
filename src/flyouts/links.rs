//! The panels of the bar's small signs: Wi-Fi, Bluetooth, the battery, and what programs said. What they show is asked for again every two
//! seconds while one is open, and never otherwise; asking and changing happen away from the desktop's own thread.

use std::{collections::HashMap, process::Command as Run, sync::mpsc};

use brackhorn_ui::canvas::{Align, Canvas, Fonts, Symbol, Weight};
use serde_json::json;
use smithay::{
    input::keyboard::Keysym,
    reexports::calloop::{channel, timer::{TimeoutAction, Timer}},
};
use zbus::blocking::{Connection, Proxy};
use zeroize::Zeroizing;

use super::{Fly, News, Pen, Spot, TRACK, keep, kept, state_file};
use crate::{state::{Brackhorn, ostate}, theme::Palette, tray::NetworkLink};

// (the same ones the Network and Bluetooth apps have)
#[allow(dead_code)]
#[path = "../../apps/bluetooth/src/backend.rs"]
pub mod blue;
#[allow(dead_code)]
#[path = "../../apps/network/src/backend.rs"]
pub mod net;

const W: f32 = 460.0;
const ROW: f32 = 54.0;
const MOST: usize = 6;
const SHARED: &str = "Brackhorn hotspot";

#[derive(Debug, Clone, PartialEq)]
pub enum Tap {
    WifiOn(bool), Net(String), Join(String), Leave(String), Share(bool), Airplane(bool), LookAgain, Blue(String, bool), Connect(String), Pair(String), Drop(String), LookFor(String, bool), Yes, No,
    Profile(String), Bright, Night, Note(u32), Do(u32, String), ClearNotes, Quiet, Open(&'static str),
    /// Another of the panels, in place of this one.
    Panel(Box<Fly>),
}

enum Ask { Wifi, Net(net::Command), Share(bool), Airplane(bool), Power, Profile(String) }

pub enum Said { Wifi(Result<WifiNow, String>), Did(Result<(), String>), Blue(blue::Event), Power(PowerNow) }

pub struct WifiNow { snap: net::Snapshot, shared: Option<(String, String)>, airplane: bool }

#[derive(Default, PartialEq)]
pub struct PowerNow { left: Option<String>, profiles: Vec<String>, on: String, top: Option<Vec<(String, u32)>> }

#[derive(Default)]
pub struct Links {
    wifi: Option<Result<WifiNow, String>>,
    blue: Option<blue::Snapshot>,
    power: PowerNow,
    wrong: Option<String>,
    /// What's being done now: the network, the device, or the switch.
    busy: Option<String>,
    typed: Zeroizing<String>,
    prompt: Option<blue::Prompt>,
    work: Option<mpsc::Sender<Ask>>,
    blue_work: Option<mpsc::Sender<blue::Command>>,
    /// Which opening this is: what an earlier one asked for isn't this one's.
    opened: u64,
    stamp: u64,
}

fn ran(program: &str, args: &[&str]) -> Result<String, String> {
    let out = Run::new(program).args(args).env("LC_ALL", "C.UTF-8").output().map_err(|e| format!("{program} didn't run: {e}"))?;
    if out.status.success() { return Ok(String::from_utf8_lossy(&out.stdout).into_owned()); }
    Err(String::from_utf8_lossy(&out.stderr).trim().trim_start_matches("Error: ").to_string())
}

/// What went wrong, for a person.
fn plain(why: &str) -> String {
    let w = why.to_lowercase();
    if w.contains("notauthorized") || w.contains("not authorized") || w.contains("permission") { return "This needs somebody who may change the PC.".into(); }
    if w.contains("page-timeout") || w.contains("host is down") || w.contains("br-connection") || w.contains("connectionattemptfailed") { return "It can't be reached. Is it on, and near?".into(); }
    if w.contains("timeout") || w.contains("timed out") || w.contains("noreply") { return "It didn't answer in time. Is it on, and near?".into(); }
    if w.contains("authenticationfailed") || w.contains("authenticationrejected") || w.contains("authenticationcanceled") { return "The two didn't agree on the code. Try again.".into(); }
    if w.contains("serviceunknown") || w.contains("nameha") || w.contains("namehasnoowner") { return "The part of the system for this isn't running.".into(); }
    // (the system talking to itself: nothing in it for a person)
    if w.contains("org.freedesktop") || w.contains("org.bluez") || w.contains("unknownmethod") || w.contains("dbus") { return "It didn't work. Try again, or open the settings below.".into(); }
    let end = why.rsplit(": ").next().unwrap_or(why).trim();
    if end.is_empty() { "It didn't work. Try again.".into() } else { end.to_string() }
}

/// The sign for what a Bluetooth device is.
fn kind(what: &str) -> Symbol {
    match what {
        "audio-headset" | "audio-headphones" => Symbol::Music,
        w if w.starts_with("audio") || w.starts_with("multimedia") => Symbol::Volume,
        "input-gaming" => Symbol::Gamepad, "input-mouse" | "input-tablet" => Symbol::Mouse, "input-keyboard" => Symbol::Keyboard,
        "phone" => Symbol::Phone, "computer" | "video-display" => Symbol::Monitor,
        w if w.starts_with("camera") => Symbol::Camera,
        _ => Symbol::Bluetooth,
    }
}

/// A PC's sign on a Wi-Fi: how strong, in a word.
fn strength(v: u8) -> &'static str { match v { 70.. => "strong", 40.. => "good", _ => "weak" } }

fn hours(seconds: i64) -> String {
    let minutes = (seconds / 60 + 2) / 5 * 5;
    let (h, m) = (minutes / 60, minutes % 60);
    let n = |v: i64, one: &str| format!("{v} {one}{}", if v == 1 { "" } else { "s" });
    match (h, m) { (0, m) => n(m.max(5), "minute"), (h, 0) => n(h, "hour"), (h, m) => format!("{} {}", n(h, "hour"), n(m, "minute")) }
}

/// A program's name for people, from how it was started.
fn called(command: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(command);
    let mut words = text.split(['\0', ' ']).filter(|w| !w.is_empty());
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_string();
    let mut name = base(words.next()?);
    if name.starts_with("python") || name == "sh" || name == "bash" && text.contains(".sh") { name = words.find(|w| !w.starts_with('-')).map(base).unwrap_or(name); }
    if name == "brackhorn" { return Some("Lumen".into()); }
    let name = name.trim_start_matches("brackhorn-").trim_start_matches("hearth-").trim_end_matches("-app").trim_end_matches(".py").replace(['-', '_'], " ");
    let mut c = name.chars();
    c.next().map(|a| a.to_uppercase().collect::<String>() + c.as_str())
}

/// How long each of this person's programs has worked, by name, and the whole PC.
fn worked() -> (HashMap<String, u64>, u64) {
    use std::os::unix::fs::MetadataExt;
    let mut by: HashMap<String, u64> = HashMap::new();
    let me = std::fs::metadata("/proc/self").map(|m| m.uid()).unwrap_or(0);
    for dir in std::fs::read_dir("/proc").into_iter().flatten().flatten() {
        if !dir.file_name().to_string_lossy().bytes().all(|b| b.is_ascii_digit()) || dir.metadata().is_ok_and(|m| m.uid() != me) { continue }
        let Some(name) = std::fs::read(dir.path().join("cmdline")).ok().and_then(|c| called(&c)) else { continue };
        let Ok(stat) = std::fs::read_to_string(dir.path().join("stat")) else { continue };
        let time: u64 = stat.rsplit_once(')').map_or("", |s| s.1).split_whitespace().skip(11).take(2).filter_map(|v| v.parse::<u64>().ok()).sum();
        *by.entry(name).or_default() += time;
    }
    let all = std::fs::read_to_string("/proc/stat").unwrap_or_default();
    (by, all.lines().next().unwrap_or("").split_whitespace().skip(1).take(8).filter_map(|v| v.parse::<u64>().ok()).sum())
}

fn busiest(now: &(HashMap<String, u64>, u64), was: &(HashMap<String, u64>, u64)) -> Vec<(String, u32)> {
    let all = now.1.saturating_sub(was.1).max(1);
    let mut v: Vec<(String, u32)> = now.0.iter().map(|(n, t)| (n.clone(), (t.saturating_sub(was.0.get(n).copied().unwrap_or(*t)) * 100).div_ceil(all) as u32)).filter(|a| a.1 > 0).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v.truncate(3);
    v
}

fn profiles<'a>(c: &'a Connection) -> Option<Proxy<'a>> {
    [("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles"), ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles")].into_iter()
        .filter_map(|(n, p)| Proxy::new(c, n, p, n).ok()).find(|p| p.get_property::<String>("ActiveProfile").is_ok())
}

fn power(c: &Connection) -> PowerNow {
    let mut now = PowerNow::default();
    if let Ok(p) = Proxy::new(c, "org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice", "org.freedesktop.UPower.Device") {
        let time = |what: &str| p.get_property::<i64>(what).ok().filter(|t| *t > 0);
        now.left = match p.get_property::<u32>("State").unwrap_or(0) {
            1 => Some(time("TimeToFull").map_or("Charging".into(), |t| format!("Charging, full in about {}", hours(t)))),
            2 => time("TimeToEmpty").map(|t| format!("About {} left", hours(t))),
            4 => Some("Full, and plugged in".into()),
            5 | 6 => Some("Plugged in, not charging".into()),
            _ => None,
        };
    }
    if let Some(p) = profiles(c) {
        now.on = p.get_property("ActiveProfile").unwrap_or_default();
        // (a list of lists: which names are in it is all that's asked)
        let has = c.call_method(Some(p.destination().as_str()), p.path().as_str(), Some("org.freedesktop.DBus.Properties"), "Get", &(p.interface().as_str(), "Profiles")).ok()
            .and_then(|m| m.body().deserialize::<zbus::zvariant::OwnedValue>().ok()).map(|v| format!("{v:?}")).unwrap_or_default();
        now.profiles = ["power-saver", "balanced", "performance"].into_iter().filter(|p| has.contains(&format!("\"{p}\""))).map(String::from).collect();
    }
    now
}

/// Every radio off, and what was on back again.
fn airplane(net: &net::Backend, on: bool) -> Result<(), String> {
    let say = |e: zbus::Error| e.to_string();
    let c = Connection::system().map_err(say)?;
    let blues = || blue::snapshot(&c).map(|s| s.adapters).unwrap_or_default();
    let set = |path: &str, on: bool| Proxy::new(&c, "org.bluez", path.to_string(), "org.bluez.Adapter1").and_then(|p| p.set_property("Powered", on).map_err(Into::into));
    if on {
        let wifi = net.snapshot().map(|s| s.enabled).unwrap_or(false);
        let was: Vec<String> = blues().into_iter().filter(|a| a.powered).map(|a| a.path).collect();
        net.action(net::Command::Enable(false)).map_err(say)?;
        for a in &was { set(a, false).map_err(say)?; }
        keep("airplane.json", &json!({ "wifi": wifi, "bluetooth": was }));
    } else {
        let was = kept("airplane.json");
        let _ = std::fs::remove_file(state_file("airplane.json"));
        if was["wifi"] != false { net.action(net::Command::Enable(true)).map_err(say)?; }
        for a in was["bluetooth"].as_array().into_iter().flatten().filter_map(|a| a.as_str()) { set(a, true).map_err(say)?; }
    }
    Ok(())
}

fn wifi(net: &net::Backend) -> Result<WifiNow, String> {
    let snap = net.snapshot().map_err(|e| e.to_string())?;
    let shared = ran("nmcli", &["-t", "-f", "NAME", "connection", "show", "--active"]).is_ok_and(|t| t.lines().any(|l| l == SHARED)).then(|| {
        let get = |what| ran("nmcli", &["-s", "-g", what, "connection", "show", SHARED]).unwrap_or_default().trim().to_string();
        (get("802-11-wireless.ssid"), get("802-11-wireless-security.psk"))
    });
    // (somebody who turned the Wi-Fi on again isn't in airplane mode any more)
    let airplane = !snap.enabled && state_file("airplane.json").exists();
    Ok(WifiNow { snap, shared, airplane })
}

fn worker(todo: mpsc::Receiver<Ask>, tell: channel::Sender<News>) {
    let say = |s: Said| tell.send(News::Link(s)).is_ok();
    let (mut net, mut bus) = (None, None);
    let mut was: Option<(HashMap<String, u64>, u64, std::time::Instant)> = None;
    while let Ok(ask) = todo.recv() {
        if matches!(ask, Ask::Power | Ask::Profile(_)) {
            if bus.is_none() { bus = Connection::system().ok(); }
            let Some(c) = &bus else { if !say(Said::Power(PowerNow::default())) { return } continue };
            if let Ask::Profile(to) = &ask
                && let Some(p) = profiles(c)
                && !say(Said::Did(p.set_property("ActiveProfile", to.as_str()).map_err(|e| e.to_string()))) { return }
            let mut now = power(c);
            let (by, all) = worked();
            // (what was measured long ago says nothing about now)
            now.top = was.as_ref().filter(|w| w.2.elapsed().as_secs() < 10 && all > w.1).map(|w| busiest(&(by.clone(), all), &(w.0.clone(), w.1)));
            was = Some((by, all, std::time::Instant::now()));
            if !say(Said::Power(now)) { return }
            continue;
        }
        if net.is_none() { net = net::Backend::new().ok(); }
        let Some(n) = &net else { if !say(Said::Wifi(Err("serviceunknown".into()))) { return } continue };
        let did = match ask {
            Ask::Net(c) => Some(n.action(c).map_err(|e| e.to_string())),
            Ask::Share(true) => {
                let name = std::fs::read_to_string("/etc/hostname").map(|h| h.trim().to_string()).ok().filter(|h| !h.is_empty()).unwrap_or_else(|| "Brackhorn".into());
                // (one that was shared before keeps its name and password)
                Some(ran("nmcli", &["connection", "up", SHARED]).or_else(|_| ran("nmcli", &["device", "wifi", "hotspot", "con-name", SHARED, "ssid", &name])).map(|_| ()))
            }
            Ask::Share(false) => Some(ran("nmcli", &["connection", "down", SHARED]).map(|_| ())),
            Ask::Airplane(on) => Some(airplane(n, on)),
            _ => None,
        };
        if did.is_some_and(|d| !say(Said::Did(d))) || !say(Said::Wifi(wifi(n))) { return }
    }
}

pub fn install(state: &mut Brackhorn, tell: channel::Sender<News>) {
    let (work, todo) = mpsc::channel();
    let _ = std::thread::Builder::new().name("brackhorn-links".into()).spawn(move || worker(todo, tell));
    state.fly.links.work = Some(work);
}

impl Links {
    /// Whether there's Wi-Fi here that can be switched, whether it's on, and what it's connected to. None until it's known.
    pub fn wifi_now(&self) -> Option<(bool, bool, Option<String>)> {
        let w = self.wifi.as_ref()?.as_ref().ok()?;
        Some((w.snap.devices > 0 && w.snap.hardware, w.snap.enabled, w.snap.networks.iter().find(|n| n.connected).map(|n| n.name.clone())))
    }
    /// The Bluetooth there is, and whether it's on.
    pub fn blue_now(&self) -> Option<(String, bool)> { let all = &self.blue.as_ref()?.adapters; all.iter().find(|a| a.powered).or(all.first()).map(|a| (a.path.clone(), a.powered)) }
    pub fn time_left(&self) -> String { self.power.left.clone().unwrap_or_default() }
}

impl Brackhorn {
    fn link_do(&self, a: Ask) { if let Some(w) = &self.fly.links.work { let _ = w.send(a); } }
    fn blue_do(&self, c: blue::Command) { if let Some(w) = &self.fly.links.blue_work { let _ = w.send(c); } }

    /// One of these opened: what it shows is asked for, now and every two seconds until it's closed.
    pub fn clear_notes(&mut self) {
        let all: Vec<u32> = self.ui.notes.drain(..).map(|n| n.id).collect();
        self.ui.notifications.clear();
        if let Some(s) = &self.notify_server { for id in all { s.closed(id, 2); } }
        self.ui.mark_dirty();
    }

    pub(super) fn links_open(&mut self, what: &Fly) {
        // (the quick panel shows a little of all of them)
        if *what == Fly::Quick { self.blue_open(); self.link_do(Ask::Power); }
        let again: fn() -> Ask = match what { Fly::Wifi { .. } | Fly::Quick => || Ask::Wifi, Fly::Battery => || Ask::Power, Fly::Bluetooth => return self.blue_open(), _ => return };
        self.fly.links.opened += 1;
        let this = self.fly.links.opened;
        self.link_do(again());
        let kind = std::mem::discriminant(what);
        let _ = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_secs(2)), move |_, _, state| {
            if state.fly.links.opened != this || state.fly.open.as_ref().map(std::mem::discriminant) != Some(kind) { return TimeoutAction::Drop }
            if state.fly.links.busy.is_none() { state.link_do(again()); }
            TimeoutAction::ToDuration(std::time::Duration::from_secs(2))
        });
    }

    fn blue_open(&mut self) {
        let Some(tell) = self.fly.news.clone() else { return };
        self.fly.links.blue = None;
        let (work, heard) = blue::start();
        self.fly.links.blue_work = Some(work);
        std::thread::spawn(move || { for e in heard { if tell.send(News::Link(Said::Blue(e))).is_err() { return } } });
    }

    /// (a question nobody answered is a no; looking for new devices ends with it)
    pub(super) fn links_close(&mut self) {
        let l = &mut self.fly.links;
        (l.typed, l.wrong, l.busy, l.prompt, l.blue_work) = (Zeroizing::default(), None, None, None, None);
        l.power.top = None;
    }

    pub(super) fn links_news(&mut self, said: Said) {
        let l = &mut self.fly.links;
        l.stamp += 1;
        match said {
            Said::Wifi(w) => {
                if let Ok(w) = &w && w.snap.networks.iter().any(|n| n.connected && Some(&n.name) == l.busy.as_ref()) { l.busy = None; }
                l.wifi = Some(w);
            }
            Said::Did(r) => { l.busy = None; l.wrong = r.err().map(|e| plain(&e)); }
            Said::Power(p) => { let top = l.power.top.take(); l.power = p; if l.power.top.is_none() { l.power.top = top; } }
            Said::Blue(blue::Event::State(s)) => l.blue = Some(s),
            Said::Blue(blue::Event::Done(r)) => { l.busy = None; l.prompt = None; l.wrong = r.err().map(|e| plain(&e)); if l.wrong.is_some() && l.blue.is_none() { l.blue = Some(blue::Snapshot::default()); } }
            Said::Blue(blue::Event::Prompt(p)) => { l.typed.clear(); l.prompt = Some(p); }
            Said::Blue(blue::Event::ClearPrompt) => l.prompt = None,
        }
    }

    /// Everything these panels are drawn from that isn't in the others' key. (Never what's typed: only how long it is.)
    pub(super) fn links_key(&self) -> String {
        let l = &self.fly.links;
        format!("{} {:?} {:?} {} {:?} {:?} {} {} {:?}", l.stamp, l.busy, l.wrong, l.typed.chars().count(), self.ui.battery_now(), self.brightness_now(), self.config.comfort.night_light, self.config.comfort.quiet, self.ui.notes.iter().map(|n| (n.id, n.at)).collect::<Vec<_>>())
    }

    fn lit(&self) -> Option<(smithay::output::Output, crate::backlight::Backlight)> { self.outputs.iter().find_map(|o| Some((o.clone(), ostate(o).backlight.clone()?))) }

    pub(super) fn brightness_now(&self) -> Option<f32> {
        let (o, b) = self.lit()?;
        self.config.display.get(&o.name()).and_then(|d| d.brightness).or_else(|| b.get())
    }

    pub(super) fn links_slide(&mut self, v: f32) {
        let Some((o, b)) = self.lit() else { return };
        let v = (v.max(crate::backlight::MIN) * 100.0).round() / 100.0;
        b.set(v);
        self.config.display.entry(o.name()).or_default().brightness = Some(v);
    }

    fn network_at(&self, ap: &str) -> Option<net::Network> { self.fly.links.wifi.as_ref()?.as_ref().ok()?.snap.networks.iter().find(|n| n.ap == ap).cloned() }

    fn join(&mut self, ap: &str) {
        let Some(n) = self.network_at(ap) else { return };
        if n.security.password() && n.saved.is_none() && !net::valid_password(n.security, &self.fly.links.typed) {
            self.fly.links.wrong = Some("A Wi-Fi password has 8 letters or more.".into());
            return;
        }
        let word = std::mem::take(&mut self.fly.links.typed);
        (self.fly.links.busy, self.fly.links.wrong) = (Some(n.name.clone()), None);
        if let Some(Fly::Wifi { asks, .. }) = &mut self.fly.open { *asks = None; }
        self.link_do(Ask::Net(net::Command::Connect(n, word, true)));
    }

    fn answer(&mut self, yes: bool) {
        let Some(p) = self.fly.links.prompt.take() else { return };
        let word = std::mem::take(&mut self.fly.links.typed);
        if let Some(reply) = p.reply { let _ = reply.try_send(yes.then(|| word.to_string())); }
    }

    pub(super) fn links_tap(&mut self, tap: Tap) {
        self.fly.links.wrong = None;
        match tap {
            Tap::WifiOn(on) => { self.fly.links.busy = Some("wifi".into()); self.link_do(Ask::Net(net::Command::Enable(on))); }
            Tap::Net(ap) => {
                let Some(n) = self.network_at(&ap) else { return };
                if n.security == net::Security::Unsupported && n.saved.is_none() { self.fly_close(); return self.open_single_instance("brackhorn-network"); }
                if n.security.password() && n.saved.is_none() {
                    self.fly.links.typed.clear();
                    if let Some(Fly::Wifi { asks, .. }) = &mut self.fly.open { *asks = if asks.as_ref() == Some(&ap) { None } else { Some(ap) }; }
                } else { self.join(&ap); }
            }
            Tap::Join(ap) => self.join(&ap),
            Tap::Leave(device) => { self.fly.links.busy = Some("leave".into()); self.link_do(Ask::Net(net::Command::Disconnect(device))); }
            Tap::Share(on) => { self.fly.links.busy = Some("share".into()); self.link_do(Ask::Share(on)); }
            Tap::Airplane(on) => { self.fly.links.busy = Some("airplane".into()); self.link_do(Ask::Airplane(on)); }
            Tap::LookAgain => { self.fly.links.busy = Some("look".into()); self.link_do(Ask::Net(net::Command::Scan)); }
            Tap::Blue(a, on) => { self.fly.links.busy = Some("blue".into()); self.blue_do(blue::Command::Power(a, on)); }
            Tap::Connect(d) => { self.fly.links.busy = Some(d.clone()); self.blue_do(blue::Command::Connect(d)); }
            Tap::Pair(d) => { self.fly.links.busy = Some(d.clone()); self.blue_do(blue::Command::Pair(d)); }
            Tap::Drop(d) => { self.fly.links.busy = Some(d.clone()); self.blue_do(blue::Command::Disconnect(d)); }
            Tap::LookFor(a, on) => self.blue_do(blue::Command::Scan(a, on)),
            Tap::Yes => self.answer(true),
            Tap::No => self.answer(false),
            Tap::Profile(p) => { self.fly.links.power.on = p.clone(); self.link_do(Ask::Profile(p)); }
            Tap::Bright => {}
            Tap::Night => { self.config.comfort.night_light = !self.config.comfort.night_light; self.config.save(); self.tend_night_light(); }
            Tap::Note(id) => { self.fly_close(); self.note_done(id, "default"); }
            Tap::Do(id, what) => { self.fly_close(); self.note_done(id, &what); }
            Tap::ClearNotes => self.clear_notes(),
            Tap::Quiet => { self.config.comfort.quiet = !self.config.comfort.quiet; self.config.save(); }
            Tap::Panel(fly) => self.fly_toggle(*fly),
            Tap::Open(what) => { self.fly_close(); crate::session::spawn(&format!("brackhorn-settings {what}")); }
        }
    }

    fn note_done(&mut self, id: u32, what: &str) {
        self.ui.notes.retain(|n| n.id != id);
        self.ui.notifications.retain(|n| n.id != id);
        if let Some(s) = &self.notify_server { s.invoked(id, what); s.closed(id, 2); }
        self.ui.mark_dirty();
    }

    /// A key for what's being typed: a network's password, or a device's code.
    pub(super) fn links_key_down(&mut self, sym: Keysym) -> bool {
        let asks = match &self.fly.open { Some(Fly::Wifi { asks: Some(ap), .. }) => Some(ap.clone()), _ => None };
        let digits = self.fly.links.prompt.as_ref().map(|p| p.input);
        let typing = asks.is_some() || matches!(digits, Some(blue::Input::Pin | blue::Input::Passkey));
        match sym {
            Keysym::Return | Keysym::KP_Enter => match (asks, digits) { (Some(ap), _) => self.join(&ap), (_, Some(_)) => self.answer(true), _ => return false },
            Keysym::BackSpace if typing => { self.fly.links.typed.pop(); }
            _ if typing => match sym.key_char().filter(|c| !c.is_control() && (digits != Some(blue::Input::Passkey) || c.is_ascii_digit())) {
                Some(c) if self.fly.links.typed.chars().count() < 64 => self.fly.links.typed.push(c),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    pub(super) fn links_scroll(&mut self, steps: i32) {
        let nets = self.fly.links.wifi.as_ref().and_then(|w| w.as_ref().ok()).map_or(0, |w| w.snap.networks.iter().filter(|n| !n.connected).count());
        let notes = self.ui.notes.len();
        let (scroll, most) = match &mut self.fly.open { Some(Fly::Wifi { scroll, .. }) => (scroll, nets.saturating_sub(MOST)), Some(Fly::Bell { scroll }) => (scroll, notes.saturating_sub(MOST)), _ => return };
        *scroll = (*scroll as i32 + steps.signum()).clamp(0, most as i32) as usize;
    }

    pub(super) fn draw_links<'a>(&'a self, open: &Fly, scale: f32, f: &'a Fonts, p: &'a Palette) -> Pen<'a> {
        let body = |d: &mut Pen| match open {
            Fly::Wifi { asks, scroll } => self.draw_wifi(d, asks.as_deref(), *scroll),
            Fly::Bluetooth => self.draw_blue(d),
            Fly::Battery => self.draw_battery(d),
            Fly::Bell { scroll } => self.draw_bell(d, *scroll),
            Fly::Quick => self.draw_quick(d),
            _ => 10.0,
        };
        // (drawn once to see how tall it is)
        let w = if *open == Fly::Quick { super::quick::W } else { W };
        let h = body(&mut Pen::new(w, 8.0, 1.0, f, p, &self.fly.hover));
        let mut d = Pen::new(w, h, scale, f, p, &self.fly.hover);
        body(&mut d);
        d
    }

    /// The pictures the battery's and the bell's panels show, looked for before anything is drawn.
    pub(super) fn links_pictures(&mut self, open: &Fly, scale: f32) {
        let px = (22.0 * scale).round() as u32;
        let wanted: Vec<(String, String)> = match open {
            Fly::Battery => self.fly.links.power.top.iter().flatten().map(|t| (String::new(), t.0.clone())).collect(),
            Fly::Bell { scroll } => self.ui.notes.iter().skip(*scroll).take(MOST).map(|n| (n.icon.clone(), n.app_name.clone())).collect(),
            _ => return,
        };
        for (icon, app) in wanted { for n in self.names_of(&icon, &app) { if self.ui.icons.get(&n, px).is_some() { break } } }
    }

    /// What an app's picture may be called, the likeliest first.
    fn names_of(&self, icon: &str, app: &str) -> Vec<String> {
        let low = app.to_lowercase();
        let of_app = self.ui.app_for_app_id(app).or_else(|| self.ui.app_for_app_id(&low)).and_then(|i| self.ui.apps[i].icon.clone());
        let ours = crate::ui::icons::our_picture(&format!("brackhorn-{}", low.replace(' ', "-"))).map(|n| format!("brackhorn:{n}"));
        [(!icon.is_empty()).then(|| icon.trim_start_matches("file://").to_string()), of_app, ours, (!low.is_empty()).then_some(low)].into_iter().flatten().collect()
    }

    fn app_picture(&self, icon: &str, app: &str, scale: f32) -> Option<resvg::tiny_skia::Pixmap> {
        self.names_of(icon, app).iter().find_map(|n| self.ui.icons.seen(n, (22.0 * scale).round() as u32))
    }

    fn draw_wifi(&self, d: &mut Pen, asks: Option<&str>, scroll: usize) -> f32 {
        let l = &self.fly.links;
        let (text, soft) = (d.p.on_surface, d.p.on_surface_variant);
        let busy = |what: &str| l.busy.as_deref() == Some(what);
        let w = match &l.wifi {
            None => { head(d, "Wi-Fi"); d.text("Looking…", 24.0, 84.0, 13.5, Weight::Regular, Align::Start, soft); return 110.0; }
            Some(Err(why)) => { head(d, "Wi-Fi"); let y = said(d, 66.0, &plain(why)); return foot(d, y, &[("Network settings", Tap::Open("network"))]); }
            Some(Ok(w)) => w,
        };
        head(d, "Wi-Fi");
        let none = w.snap.devices == 0;
        let on = w.snap.enabled && w.snap.hardware && !none;
        flip(d, 34.0, on, !none && w.snap.hardware && !busy("wifi"), Tap::WifiOn(!on));
        let mut y = 62.0;
        if none { y = said(d, y, "This PC has no Wi-Fi that works."); } else if !w.snap.hardware { y = said(d, y, "Wi-Fi is switched off with a key or a switch on the PC."); } else if !on { y = said(d, y, "Wi-Fi is off."); }
        if on {
            let others: Vec<&net::Network> = w.snap.networks.iter().filter(|n| !n.connected && w.shared.as_ref().is_none_or(|s| s.0 != n.name)).collect();
            for n in w.snap.networks.iter().filter(|n| n.connected && w.shared.is_none()) {
                let limited = if w.snap.status.starts_with("Internet") { strength(n.strength).to_string() } else if w.snap.status.starts_with("Sign-in") { "sign in to it in the browser".into() } else { "no internet".into() };
                line(d, y, Symbol::Wifi, &n.name, &format!("Connected, {limited}"), true, 150.0);
                end_button(d, y + ROW / 2.0, "Disconnect", false, !busy("leave"), Tap::Leave(n.device.clone()));
                y += ROW + 4.0;
            }
            d.text(if others.is_empty() { "No other network is near" } else { "Near you" }, 24.0, y + 14.0, 12.5, Weight::Regular, Align::Start, soft);
            y += 28.0;
            for n in others.iter().skip(scroll).take(MOST) {
                let tap = Spot::Link(Tap::Net(n.ap.clone()));
                let (locked, asked) = (n.security != net::Security::Open, asks == Some(n.ap.as_str()));
                if asked { d.c.rounded_rect(14.0, y, W - 28.0, ROW + 50.0, 10.0, d.p.surface_container); } else if d.over(&tap) { d.c.rounded_rect(14.0, y, W - 28.0, ROW, 10.0, text.with_alpha(0.07)); }
                let sub = if busy(&n.name) || n.connecting { "Connecting…" } else if n.saved.is_some() { "Saved" } else if n.security == net::Security::Unsupported { "For a school or a company: opens its own window" } else if locked { "" } else { "Open, no password" };
                line(d, y, Symbol::Wifi, &n.name, sub, false, 60.0);
                if locked { d.c.symbol(Symbol::Lock, W - 36.0, y + ROW / 2.0, 15.0, soft); }
                d.spot((14.0, y, W - 28.0, ROW), tap);
                y += ROW;
                if asked {
                    let bw = Canvas::text_width(d.f, "Connect", 13.0, Weight::Medium) + 34.0;
                    field(d, 26.0, y, W - 26.0 * 2.0 - bw - 10.0, &"•".repeat(l.typed.chars().count()), "Password");
                    end_button(d, y + 18.0, "Connect", true, true, Tap::Join(n.ap.clone()));
                    y += 54.0;
                }
            }
            if others.len() > MOST { d.text(&format!("{} more: scroll", others.len() - MOST), W / 2.0, y + 9.0, 12.0, Weight::Regular, Align::Center, soft); y += 20.0; }
        }
        if let Some(why) = l.wrong.as_ref().or(w.snap.warning.as_ref().filter(|_| on)) { y = said(d, y, why); }
        y = rule(d, y);
        // One card does one thing at a time: what's shared comes over the cable.
        let cable = self.ui.network == NetworkLink::Ethernet;
        let words = match &w.shared { Some((name, word)) => format!("Name: {name}   Password: {word}"), None if none => "This PC has no Wi-Fi to share it with".into(), None if cable => String::new(), None => "With a network cable in this PC".into() };
        line(d, y, Symbol::Ethernet, "Share this PC's internet", &words, false, 84.0);
        flip(d, y + ROW / 2.0, w.shared.is_some(), (cable && on || w.shared.is_some()) && !busy("share"), Tap::Share(w.shared.is_none()));
        y += ROW;
        line(d, y, Symbol::Airplane, "Airplane mode", "", false, 84.0);
        flip(d, y + ROW / 2.0, w.airplane, !busy("airplane"), Tap::Airplane(!w.airplane));
        y += ROW;
        let again = (if busy("look") { "Looking…" } else { "Look again" }, Tap::LookAgain);
        if on { foot(d, y, &[again, ("Network settings", Tap::Open("network"))]) } else { foot(d, y, &[("Network settings", Tap::Open("network"))]) }
    }

    fn draw_blue(&self, d: &mut Pen) -> f32 {
        let l = &self.fly.links;
        let (text, soft) = (d.p.on_surface, d.p.on_surface_variant);
        head(d, "Bluetooth");
        let Some(s) = &l.blue else { d.text("Looking…", 24.0, 84.0, 13.5, Weight::Regular, Align::Start, soft); return 110.0 };
        let settings = ("Bluetooth settings", Tap::Open("bluetooth"));
        let Some(a) = s.adapters.iter().find(|a| a.powered).or(s.adapters.first()) else {
            let y = said(d, 62.0, l.wrong.as_deref().unwrap_or("This PC has no Bluetooth that works."));
            return foot(d, y, &[settings]);
        };
        flip(d, 34.0, a.powered, l.busy.as_deref() != Some("blue"), Tap::Blue(a.path.clone(), !a.powered));
        let mut y = 62.0;
        if !a.powered { y = said(d, y, l.wrong.as_deref().unwrap_or("Bluetooth is off.")); return foot(d, y, &[settings]); }
        if let Some(p) = &l.prompt {
            let wants = matches!(p.input, blue::Input::Pin | blue::Input::Passkey);
            let lines = Canvas::wrap(d.f, &p.message, 14.0, Weight::Medium, W - 68.0, 3);
            let h = 22.0 + lines.len() as f32 * 20.0 + if wants { 46.0 } else { 0.0 } + if p.reply.is_some() { 48.0 } else { 0.0 };
            d.c.rounded_rect(14.0, y, W - 28.0, h, 10.0, d.p.surface_container);
            let mut ty = y + 22.0;
            for t in &lines { d.text(t, 32.0, ty, 14.0, Weight::Medium, Align::Start, text); ty += 20.0; }
            if wants { field(d, 30.0, ty - 6.0, W - 60.0, &l.typed, "The code"); ty += 46.0; }
            if p.reply.is_some() { let n = end_button(d, ty + 10.0, if p.input == blue::Input::Confirm { "Yes" } else { "Pair" }, true, true, Tap::Yes); button_at(d, W - 26.0 - n - 10.0, ty + 10.0, "No", false, true, Tap::No); }
            y += h + 10.0;
        }
        let device = |d: &mut Pen, y: f32, v: &blue::Device| {
            let doing = l.busy.as_deref() == Some(v.path.as_str());
            let (word, tap) = if v.connected { ("Disconnect", Tap::Drop(v.path.clone())) } else if v.paired { ("Connect", Tap::Connect(v.path.clone())) } else { ("Add", Tap::Pair(v.path.clone())) };
            let sub = match (doing, v.connected, v.battery) { (true, true, _) => "Disconnecting…".into(), (true, ..) => "Connecting…".into(), (_, true, Some(b)) => format!("Connected, {b}% battery"), (_, true, None) => "Connected".into(), _ => String::new() };
            line(d, y, kind(&v.kind), &v.name, &sub, v.connected, 150.0);
            end_button(d, y + ROW / 2.0, word, false, l.busy.is_none(), tap);
        };
        let word = |d: &mut Pen, y: f32, t: &str| d.text(t, 24.0, y + 14.0, 12.5, Weight::Regular, Align::Start, soft);
        for v in s.devices.iter().filter(|v| v.connected).take(MOST) { device(d, y, v); y += ROW + 4.0; }
        let yours: Vec<_> = s.devices.iter().filter(|v| v.paired && !v.connected).take(MOST).collect();
        if !yours.is_empty() { word(d, y, "Yours, not connected"); y += 28.0; for v in yours { device(d, y, v); y += ROW; } }
        // (one that only says its address has no name to choose it by)
        let new: Vec<_> = s.devices.iter().filter(|v| !v.paired && !v.connected && v.name.replace('-', ":") != v.address).take(4).collect();
        let looking = s.scan_adapter.is_some();
        if looking || !new.is_empty() { word(d, y, if new.is_empty() { "Looking for new ones. Put yours in pairing mode." } else { "New, near you" }); y += 28.0; for v in new { device(d, y, v); y += ROW; } }
        else if s.devices.is_empty() { y = said(d, y, "Nothing is connected yet."); }
        if let Some(why) = &l.wrong { y = said(d, y, why); }
        foot(d, y, &[(if looking { "Stop looking" } else { "Look for more" }, Tap::LookFor(a.path.clone(), !looking)), settings])
    }

    fn draw_battery(&self, d: &mut Pen) -> f32 {
        let l = &self.fly.links;
        let (text, soft) = (d.p.on_surface, d.p.on_surface_variant);
        head(d, "Battery");
        let (level, plugged) = self.ui.battery_now().unwrap_or((0, true));
        d.text(&format!("{level}%"), W - 22.0, 34.0, 24.0, Weight::Medium, Align::End, text);
        let full = if level <= 15 && !plugged { d.p.error } else { brackhorn_ui::Color::from_u8(0x6f, 0xd4, 0x9a) };
        d.c.rounded_rect(22.0, 64.0, W - 44.0, 10.0, 5.0, text.with_alpha(0.2));
        d.c.rounded_rect(22.0, 64.0, (W - 44.0) * (level as f32 / 100.0).max(0.03), 10.0, 5.0, full);
        d.text(l.power.left.as_deref().unwrap_or(if plugged { "Plugged in" } else { "On its battery" }), 22.0, 92.0, 13.5, Weight::Regular, Align::Start, soft);
        let mut y = rule(d, 106.0);
        if l.power.profiles.len() > 1 {
            d.text("How it runs", 22.0, y + 12.0, 14.0, Weight::Regular, Align::Start, text);
            let n = l.power.profiles.len() as f32;
            let each = (W - 44.0) / n;
            d.c.rounded_rect(22.0, y + 28.0, W - 44.0, 36.0, 10.0, d.p.surface_container_highest);
            for (i, id) in l.power.profiles.iter().enumerate() {
                let (x, tap, on) = (22.0 + each * i as f32, Spot::Link(Tap::Profile(id.clone())), *id == l.power.on);
                let (a, b) = (if i == 0 { 10.0 } else { 0.0 }, if i + 1 == l.power.profiles.len() { 10.0 } else { 0.0 });
                if on { d.c.corners_rect(x, y + 28.0, each, 36.0, [a, b, b, a], d.p.primary_container); } else if d.over(&tap) { d.c.corners_rect(x, y + 28.0, each, 36.0, [a, b, b, a], text.with_alpha(0.08)); }
                d.text(match id.as_str() { "power-saver" => "Save battery", "performance" => "Fast", _ => "Balanced" }, x + each / 2.0, y + 46.0, 13.5, Weight::Medium, Align::Center, if on { d.p.on_primary_container } else { text });
                d.spot((x, y + 28.0, each, 36.0), tap);
            }
            y += 72.0;
        }
        if let Some(v) = self.brightness_now() {
            d.c.symbol(Symbol::Brightness, 34.0, y + 25.0, 20.0, text);
            d.text("Brightness", 60.0, y + 25.0, 14.0, Weight::Regular, Align::Start, text);
            d.slider(TRACK.0, y + 25.0, TRACK.1, v, true);
            d.text(&format!("{}", (v * 100.0).round()), W - 24.0, y + 25.0, 13.0, Weight::Regular, Align::End, soft);
            d.spot((TRACK.0 - 12.0, y + 7.0, TRACK.1 + 24.0, 36.0), Spot::Link(Tap::Bright));
            y += 50.0;
        }
        line(d, y, Symbol::Moon, "Night light", "", false, 84.0);
        flip(d, y + ROW / 2.0, self.config.comfort.night_light, true, Tap::Night);
        y = rule(d, y + ROW);
        d.text("Using the most", 24.0, y + 8.0, 12.5, Weight::Regular, Align::Start, soft);
        y += 20.0;
        match &l.power.top {
            None => { d.text("Looking…", 24.0, y + 18.0, 13.5, Weight::Regular, Align::Start, soft); y += 36.0; }
            Some(v) if v.is_empty() => { d.text("Nothing much is running", 24.0, y + 18.0, 13.5, Weight::Regular, Align::Start, soft); y += 36.0; }
            Some(v) => for (name, n) in v {
                match self.app_picture("", name, d.c.scale) { Some(i) => d.c.image(&i, 24.0, y + 7.0, 22.0, 22.0, 1.0), None => d.c.symbol(if name == "Lumen" { Symbol::Monitor } else { Symbol::Apps }, 35.0, y + 18.0, 18.0, text) }
                let t = d.cut(name, 14.0, Weight::Regular, W - 166.0);
                d.text(&t, 60.0, y + 18.0, 14.0, Weight::Regular, Align::Start, text);
                d.text(&format!("{n}%"), W - 24.0, y + 18.0, 13.5, Weight::Regular, Align::End, soft);
                y += 36.0;
            },
        }
        if let Some(why) = &l.wrong { y = said(d, y, why); }
        foot(d, y, &[("Power settings", Tap::Open("system"))])
    }

    fn draw_bell(&self, d: &mut Pen, scroll: usize) -> f32 {
        let (text, soft) = (d.p.on_surface, d.p.on_surface_variant);
        head(d, "Notifications");
        let notes = &self.ui.notes;
        let mut y = 62.0;
        if notes.is_empty() { y = said(d, y, "Nothing new."); } else {
            let clear = Spot::Link(Tap::ClearNotes);
            d.text("Clear all", W - 22.0, 34.0, 13.5, Weight::Regular, Align::End, if d.over(&clear) { text } else { soft });
            d.spot((W - 100.0, 16.0, 90.0, 36.0), clear);
        }
        let today = chrono::Local::now().date_naive();
        for n in notes.iter().skip(scroll).take(MOST) {
            let lines = if n.body.trim().is_empty() { Vec::new() } else { Canvas::wrap(d.f, n.body.trim(), 13.0, Weight::Regular, W - 88.0, 3) };
            let buttons: Vec<_> = n.actions.iter().filter(|a| a.0 != "default" && !a.1.trim().is_empty()).take(3).collect();
            let h = 42.0 + lines.len() as f32 * 18.0 + if buttons.is_empty() { 0.0 } else { 42.0 };
            let tap = Spot::Link(Tap::Note(n.id));
            d.c.rounded_rect(14.0, y, W - 28.0, h, 12.0, if d.over(&tap) { d.p.surface_container_high } else { d.p.surface_container });
            d.spot((14.0, y, W - 28.0, h), tap);
            match self.app_picture(&n.icon, &n.app_name, d.c.scale) { Some(i) => d.c.image(&i, 25.0, y + 10.0, 22.0, 22.0, 1.0), None => d.c.symbol(Symbol::Bell, 36.0, y + 21.0, 18.0, d.p.primary) }
            let when = n.at.format(&crate::config::hours(if n.at.date_naive() == today { "%-I:%M %p" } else { "%a %-I:%M %p" })).to_string();
            let taken = d.c_text(&when, W - 28.0, y + 21.0, soft);
            let title = d.cut(if n.summary.is_empty() { &n.app_name } else { &n.summary }, 14.0, Weight::Medium, W - 100.0 - taken);
            d.text(&title, 58.0, y + 21.0, 14.0, Weight::Medium, Align::Start, text);
            let mut ty = y + 42.0;
            for t in &lines { d.text(t, 58.0, ty, 13.0, Weight::Regular, Align::Start, soft); ty += 18.0; }
            let mut x = 58.0;
            for (i, (id, words)) in buttons.iter().enumerate() {
                let t = d.cut(words, 13.0, Weight::Medium, 120.0);
                x += button_at_left(d, x, ty + 12.0, &t, i == 0, Tap::Do(n.id, id.clone())) + 8.0;
            }
            y += h + 8.0;
        }
        if notes.len() > MOST { d.text(&format!("{} more: scroll", notes.len() - MOST), W / 2.0, y + 9.0, 12.0, Weight::Regular, Align::Center, soft); y += 20.0; }
        y = rule(d, y);
        line(d, y, Symbol::Moon, "Quiet", "Nothing pops up. It still lands here.", false, 84.0);
        flip(d, y + ROW / 2.0, self.config.comfort.quiet, true, Tap::Quiet);
        foot(d, y + ROW, &[("Notification settings", Tap::Open("notices"))])
    }
}

fn head(d: &mut Pen, t: &str) { d.text(t, 22.0, 34.0, 18.0, Weight::Medium, Align::Start, d.p.on_surface); }

fn rule(d: &mut Pen, y: f32) -> f32 { d.c.rounded_rect(16.0, y + 7.0, W - 32.0, 1.0, 0.0, d.p.outline_variant); y + 15.0 }

/// Words on their own, over as many lines as they need.
fn said(d: &mut Pen, y: f32, t: &str) -> f32 {
    let lines = Canvas::wrap(d.f, t, 13.5, Weight::Regular, W - 48.0, 4);
    for (i, l) in lines.iter().enumerate() { d.text(l, 24.0, y + 14.0 + i as f32 * 19.0, 13.5, Weight::Regular, Align::Start, d.p.on_surface_variant); }
    y + 14.0 + lines.len() as f32 * 19.0
}

fn line(d: &mut Pen, y: f32, symbol: Symbol, title: &str, sub: &str, on: bool, kept: f32) {
    let (text, soft) = (d.p.on_surface, d.p.on_surface_variant);
    if on { d.c.rounded_rect(14.0, y, W - 28.0, ROW, 10.0, text.with_alpha(0.08)); }
    d.c.symbol(symbol, 36.0, y + ROW / 2.0, 20.0, if on { d.p.primary } else { text });
    let t = d.cut(title, 14.5, Weight::Regular, W - 62.0 - kept);
    d.text(&t, 60.0, y + if sub.is_empty() { ROW / 2.0 } else { 19.0 }, 14.5, Weight::Regular, Align::Start, text);
    if !sub.is_empty() { let s = d.cut(sub, 12.5, Weight::Regular, W - 62.0 - kept); d.text(&s, 60.0, y + 37.0, 12.5, Weight::Regular, Align::Start, soft); }
}

/// A switch at the right, its middle at `y`. One that can't be used now looks so and takes no press.
fn flip(d: &mut Pen, y: f32, on: bool, can: bool, tap: Tap) {
    let spot = Spot::Link(tap);
    let over = d.over(&spot);
    d.c.toggle(W - 74.0, y - 16.0, on, can, over, d.p.controls());
    if can { d.spot((W - 82.0, y - 22.0, 68.0, 44.0), spot); }
}

fn end_button(d: &mut Pen, y: f32, t: &str, main: bool, can: bool, tap: Tap) -> f32 { button_at(d, W - 26.0, y, t, main, can, tap) }

/// A button that ends at `right`, its middle at `y`; how wide it is.
fn button_at(d: &mut Pen, right: f32, y: f32, t: &str, main: bool, can: bool, tap: Tap) -> f32 {
    let (w, spot) = ((Canvas::text_width(d.f, t, 13.0, Weight::Medium) + 34.0).ceil(), Spot::Link(tap));
    let (over, text) = (d.over(&spot), d.p.on_surface);
    let fill = if main { if over { d.p.primary_container.layer(text, 0.12) } else { d.p.primary_container } } else { d.p.surface.layer(text, if over && can { 0.24 } else { 0.16 }) };
    d.c.rounded_rect(right - w, y - 17.0, w, 34.0, 17.0, fill);
    d.text(t, right - w / 2.0, y, 13.0, Weight::Medium, Align::Center, if main { d.p.on_primary_container } else { text.with_alpha(if can { 1.0 } else { 0.45 }) });
    if can { d.spot((right - w, y - 17.0, w, 34.0), spot); }
    w
}

fn button_at_left(d: &mut Pen, x: f32, y: f32, t: &str, main: bool, tap: Tap) -> f32 {
    let w = (Canvas::text_width(d.f, t, 13.0, Weight::Medium) + 34.0).ceil();
    button_at(d, x + w, y, t, main, true, tap)
}

fn field(d: &mut Pen, x: f32, y: f32, w: f32, typed: &str, hint: &str) {
    d.c.rounded_rect(x, y, w, 36.0, 10.0, d.p.surface_container_lowest);
    d.c.rounded_rect_outline(x, y, w, 36.0, 10.0, 2.0, d.p.primary);
    // The end that's typed at stays in sight.
    let mut from = 0;
    while Canvas::text_width(d.f, &typed[from..], 14.0, Weight::Regular) > w - 28.0 { from += typed[from..].chars().next().map_or(1, char::len_utf8); }
    let shown = &typed[from..];
    d.text(if typed.is_empty() { hint } else { shown }, x + 13.0, y + 18.0, 14.0, Weight::Regular, Align::Start, if typed.is_empty() { d.p.on_surface_variant } else { d.p.on_surface });
    let at = if typed.is_empty() { 0.0 } else { Canvas::text_width(d.f, shown, 14.0, Weight::Regular) };
    d.c.rounded_rect(x + 12.0 + at, y + 9.0, 1.5, 18.0, 0.0, d.p.primary);
}

fn foot(d: &mut Pen, y: f32, buttons: &[(&str, Tap)]) -> f32 {
    let y = rule(d, y);
    let mut x = 16.0;
    for (t, tap) in buttons { x += button_at_left(d, x, y + 21.0, t, false, tap.clone()) + 10.0; }
    y + 54.0
}

impl Pen<'_> {
    /// Small words that end at `right`; how wide they are.
    fn c_text(&mut self, t: &str, right: f32, y: f32, color: brackhorn_ui::Color) -> f32 {
        self.text(t, right, y, 12.0, Weight::Regular, Align::End, color);
        Canvas::text_width(self.f, t, 12.0, Weight::Regular)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_left_in_words() {
        assert_eq!(hours(19_200), "5 hours 20 minutes");
        assert_eq!(hours(3_600), "1 hour");
        assert_eq!(hours(3_960), "1 hour 5 minutes");
        assert_eq!(hours(40), "5 minutes");
    }

    #[test]
    fn nothing_of_the_systems_own_talk_is_shown() {
        for why in ["AddAndActivateConnection2 is not a valid method of interface org.freedesktop.NetworkManager", "org.bluez.Error.Failed"] {
            assert!(plain(why).starts_with("It didn't work."), "{}", plain(why));
        }
        assert_eq!(plain("Error: nm: The password is wrong"), "The password is wrong");
    }

    #[test]
    fn each_kind_of_device_has_its_sign() {
        assert!(matches!(kind("input-gaming"), Symbol::Gamepad) && matches!(kind("audio-headset"), Symbol::Music) && matches!(kind("audio-card"), Symbol::Volume) && matches!(kind(""), Symbol::Bluetooth));
    }

    #[test]
    fn programs_by_the_names_people_know() {
        assert_eq!(called(b"/usr/lib/brackhorn/brackhorn\0--tty\0").as_deref(), Some("Lumen"));
        assert_eq!(called(b"/usr/lib/brackhorn/brackhorn-files\0--desktop\0").as_deref(), Some("Files"));
        assert_eq!(called(b"/usr/bin/python3\0-B\0/usr/share/x/hearth-search\0watch\0").as_deref(), Some("Search"));
        assert_eq!(called(b"/opt/Discord/Discord --type=renderer\0").as_deref(), Some("Discord"));
        assert_eq!(called(b""), None);
    }

    #[test]
    fn the_busiest_are_those_that_work_now() {
        let at = |v: &[(&str, u64)], all| (v.iter().map(|(n, t)| (n.to_string(), *t)).collect::<HashMap<_, _>>(), all);
        // One that began in between has no "before", so it isn't counted yet.
        let got = busiest(&at(&[("Steam", 1_050), ("Web", 9_000), ("New", 500)], 2_400), &at(&[("Steam", 1_000), ("Web", 9_000)], 2_000));
        assert_eq!(got, [("Steam".to_string(), 13)]);
    }

    #[test]
    fn what_went_wrong_has_no_code_in_it() {
        assert!(plain("org.bluez.Error.ConnectionAttemptFailed: Page Timeout").contains("reached"));
        assert!(plain("org.bluez.Error.AuthenticationFailed: Authentication Failed").contains("code"));
        assert!(plain("org.freedesktop.NetworkManager.PermissionDenied: Not authorized to control networking").contains("may change"));
        assert_eq!(plain("x.y.Z: No such thing here"), "No such thing here");
        assert!(!plain("").is_empty());
    }
}
