//! Performance's pages of their own for each device: how it is, and how it's set. What's read and changed goes through the system's own helpers,
//! which keep it: opening a page only reads, and only what's pressed changes something.

use serde_json::{Value, json};
use std::{process::{Command, Stdio}, time::Duration};

use brackhorn_app::{Color, Ctx};

use crate::{Do, Tasks, sample::{Battery, Disk, Gpu, Net, Sample}, ui::{Block, Card, Cell, Ctl, Line, Paint}, words::*};

const SHELL: &str = "/usr/share/nimbus/desktop/shell";
pub const HARDWARE: &str = "/usr/libexec/nimbus/hearth-hwset";
pub const MEMORY: &str = "/usr/libexec/nimbus/hearth-memory";
const DRIVES: &str = "/usr/libexec/nimbus/hearth-storage-helper";
static NOTHING: Value = Value::Null;

pub enum Part {
    Stats(Vec<Stat>),
    Cores,
    Graph { name: String, right: String, values: Vec<f32>, dashed: Vec<f32>, most: f32, color: Color, h: f32 },
    /// A small graph for each core.
    Small,
    Cards(Vec<Card>),
    /// What memory is used for.
    Makeup,
    Words(String, bool),
}

/// What it's called, how much, what goes with it, and a color.
pub type Stat = (String, String, String, Option<Color>);

/// What a program said.
#[derive(Clone, Debug, Default)]
pub struct Said { pub ok: bool, pub out: String, pub err: String }

impl Said {
    pub fn json(&self) -> Option<Value> { serde_json::from_str(self.out.trim()).ok().or_else(|| self.out.trim().lines().last().and_then(|l| serde_json::from_str(l).ok())) }
    /// Why it didn't work, if it says.
    pub fn why(&self) -> String {
        let last = |s: &str| s.trim().lines().last().unwrap_or("").trim().trim_start_matches("error: ").to_string();
        let w = if self.out.contains("error: ") || self.err.trim().is_empty() { last(&self.out) } else { last(&self.err) };
        if w.starts_with('{') { String::new() } else { w }
    }
}

pub fn run(cmd: &[String], seconds: u32) -> Said {
    let out = Command::new("timeout").arg(seconds.to_string()).args(cmd).stdin(Stdio::null()).output();
    match out { Ok(o) => Said { ok: o.status.success(), out: String::from_utf8_lossy(&o.stdout).into_owned(), err: String::from_utf8_lossy(&o.stderr).into_owned() }, Err(e) => Said { ok: false, out: String::new(), err: e.to_string() } }
}

pub fn words(all: &[&str]) -> Vec<String> { all.iter().map(|s| s.to_string()).collect() }
pub fn py(helper: &str, args: &[&str]) -> Vec<String> { let mut v = vec!["python3".to_string(), format!("{SHELL}/{helper}")]; v.extend(words(args)); v }
fn hardware(args: &[&str], root: bool) -> Vec<String> { let mut v = words(&[if root { "pkexec" } else { "python3" }, HARDWARE]); v.extend(words(args)); v }

pub fn at<'v>(v: &'v Value, path: &str) -> &'v Value {
    path.split('.').fold(v, |cur, k| match cur { Value::Object(m) => m.get(k).unwrap_or(&NOTHING), Value::Array(a) => k.parse::<usize>().ok().and_then(|i| a.get(i)).unwrap_or(&NOTHING), _ => &NOTHING })
}
pub fn s_of(v: &Value) -> String { match v { Value::String(s) => s.clone(), Value::Number(n) => n.to_string(), Value::Bool(b) => b.to_string(), _ => String::new() } }
fn yes(v: &Value) -> bool { *v == Value::Bool(true) }
pub fn kind_of(key: &str) -> &str { key.split(':').next().unwrap_or(key) }
fn all(list: &[(&str, &str)]) -> Vec<(String, String)> { list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect() }

// ------------------------------------------------------------------ reading

impl Tasks {
    pub fn said(&self, k: &str) -> &Value { self.dev.get(k).unwrap_or(&NOTHING) }

    /// Reads something, away from the window's thread. (its test has the answers in a folder)
    pub fn read(&mut self, key: &str, cmd: Vec<String>, seconds: u32, ctx: &mut Ctx<Self>) {
        if !self.busy.insert(key.to_string()) { return; }
        let (key, sender, test) = (key.to_string(), ctx.sender(), self.test.clone());
        std::thread::spawn(move || {
            let said = match test { Some(d) => match std::fs::read_to_string(d.join(format!("{key}.json"))) { Ok(out) => Said { ok: true, out, err: String::new() }, Err(_) => Said { err: "not in this test".into(), ..Said::default() } }, None => run(&cmd, seconds) };
            let _ = sender.send(Box::new(move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| { a.busy.remove(&key); a.heard(&key, said); ctx.redraw(); }));
        });
    }

    fn heard(&mut self, key: &str, said: Said) {
        if key == "others" { self.others = others(&said.out); return; }
        match said.json() {
            Some(v) => { if key == "gpu" && self.pull.is_none() { self.fan = None; } self.dev.insert(key.into(), v); }
            None => {
                let why = said.why();
                match key {
                    "speed" => { self.dev.insert(key.into(), json!({ "error": why })); }
                    "fixed" => { self.dev.insert(key.into(), json!({ "found": [why] })); }
                    // (asked once: it can't be read here)
                    "board" | "space" | "mem" | "hw" | "netapps" => { self.dev.entry(key.into()).or_insert(Value::Null); }
                    _ => {}
                }
            }
        }
    }

    /// What the page that's shown needs: `slow` for what's asked only now and then.
    pub fn fetch(&mut self, slow: bool, ctx: &mut Ctx<Self>) {
        if self.page == crate::Page::Processes { return self.read("netapps", py("hearth-netinfo", &["apps"]), 20, ctx); }
        if self.page != crate::Page::Performance { return; }
        let kind = kind_of(&self.device).to_string();
        if self.settings && kind != "memory" {
            self.read("hw", hardware(&["status"], false), 20, ctx);
            match kind.as_str() {
                "cpu" => self.read("power", py("hearth-power", &["status"]), 20, ctx),
                "net" => {
                    self.read("net", words(&["sh", "-c", CONNECTION]), 15, ctx);
                    self.read("netapps", py("hearth-netinfo", &["apps"]), 20, ctx);
                    if slow { self.read("netinfo", py("hearth-netinfo", &["info"]), 30, ctx); }
                }
                "disk" => {
                    self.read("drives", hardware(&["drives"], false), 20, ctx);
                    self.read("busy", py("hearth-tasks", &["disk-busy"]), 20, ctx);
                    if slow {
                        self.read("rp", words(&["python3", DRIVES, "restore-points", "list"]), 20, ctx);
                        self.read("health", hardware(&["disk-health"], true), 90, ctx);
                        if !self.dev.contains_key("space") { self.read("space", hardware(&["space"], true), 600, ctx); }
                    }
                }
                "battery" => self.read("batt", py("hearth-tasks", &["battery-use"]), 20, ctx),
                _ => {}
            }
        }
        if kind == "gpu" { self.read("gpu", py("hearth-gputune", &["status"]), 20, ctx); }
        if kind == "memory" {
            if (self.settings && !self.mem_busy) || slow || !self.dev.contains_key("mem") { self.read("mem", words(&["python3", MEMORY, "status"]), 20, ctx); }
            if !self.dev.contains_key("board") { self.read("board", hardware(&["memory-info"], true), 60, ctx); }
        }
        if (slow || self.others.is_none()) && self.sample.as_ref().is_some_and(|s| s.nets.iter().any(|n| own_net(&n.kind))) { self.read("others", words(&["sh", "-c", OTHERS]), 10, ctx); }
    }

    /// Changes something (the system asks for the password when it needs one), then reads the page again.
    pub fn change(&mut self, cmd: Vec<String>, ok: &str, ctx: &mut Ctx<Self>) {
        if !self.busy.insert("change".into()) { return; }
        let (ok, sender, test) = (ok.to_string(), ctx.sender(), self.test.is_some());
        std::thread::spawn(move || {
            let said = if test { Said { ok: true, ..Said::default() } } else { run(&cmd, 300) };
            let _ = sender.send(Box::new(move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| {
                a.busy.remove("change");
                let bad = !said.ok || said.out.trim().lines().last().is_some_and(|l| l.starts_with("error: "));
                a.note = if bad { (format!("That didn't work{}", if said.why().is_empty() { ".".into() } else { format!(": {}", said.why()) }), true) } else { (ok, false) };
                a.slides.clear();
                if kind_of(&a.device) == "disk" { a.dev.remove("space"); }
                a.fetch(true, ctx);
                ctx.redraw();
            }));
        });
    }

    fn set_hw(&mut self, k: &str, v: &str, ctx: &mut Ctx<Self>) { self.change(words(&["pkexec", HARDWARE, "set", k, v]), "Saved", ctx) }
    fn tune(&mut self, args: &[&str], ok: &str, ctx: &mut Ctx<Self>) { self.change(py("hearth-gputune", args), ok, ctx) }

    /// A switch, a choice or a slider on one of these pages.
    pub fn pick(&mut self, key: &str, v: &str, ctx: &mut Ctx<Self>) {
        if key.starts_with("mem.") { return self.pick_memory(key, v, ctx); }
        for (what, kind) in [("app.cpu:", "cpu"), ("app.net:", "net")] { if let Some(name) = key.strip_prefix(what) { return self.change(words(&["pkexec", HARDWARE, "app-rule", kind, name, v]), "Saved", ctx); } }
        let kept = |a: &Self, k: &str| a.saved(k);
        match key {
            "add.cpu" => if !v.is_empty() { self.change(words(&["pkexec", HARDWARE, "app-rule", "cpu", v, "50"]), "It gets half the processor at most now", ctx) },
            "power.mode" => {
                // (on the battery it's also what it goes back to when it's unplugged)
                let plugged = kept(self, "power.plugged");
                if self.said("hw").get("onAC") == Some(&Value::Bool(false)) && !plugged.is_empty() && plugged != "off" { crate::start(&["pkexec", HARDWARE, "set", "power.unplugged", v]); }
                self.change(py("hearth-power", &["mode", v]), "Saved", ctx)
            }
            "power.plugged" => {
                let now = s_of(at(self.said("power"), "mode.active"));
                if v != "off" && kept(self, "power.unplugged").is_empty() && !now.is_empty() { crate::start(&["pkexec", HARDWARE, "set", "power.unplugged", &now]); }
                self.set_hw(key, v, ctx)
            }
            "optimize" => self.change(words(&["pkexec", HARDWARE, "optimize"]), "The drives are tidied up", ctx),
            "restore-points" => crate::start_own("brackhorn-settings", &["updates"]),
            "cleanup" => self.change(words(&["pkexec", HARDWARE, "cleanup"]), "Cleaned up", ctx),
            "metered" => { let name = s_of(at(self.said("net"), "name")); if !name.is_empty() { self.change(words(&["nmcli", "connection", "modify", &name, "connection.metered", v]), "Saved", ctx); } }
            "dns" => if v != "custom" { self.change(py("hearth-netinfo", &["dns", v]), "Saved", ctx) },
            "powersave" => self.change(py("hearth-netinfo", &["powersave", v]), "Saved", ctx),
            "hotspot" => if v == "off" { self.change(words(&["nmcli", "connection", "down", "Hotspot"]), "It isn't shared any more", ctx) } else { let h = host(); self.change(words(&["nmcli", "device", "wifi", "hotspot", "ssid", &h]), "It's shared now", ctx) },
            "speed" => self.read("speed", py("hearth-netinfo", &["speedtest"]), 120, ctx),
            "fixed" => self.read("fixed", py("hearth-netinfo", &["fix"]), 60, ctx),
            "gpu.fan" => match v { "curve" => { let c = curve_text(&self.curve()); self.tune(&["fan", "curve", &c], "Your curve is in use", ctx) } _ => self.tune(&["fan", v], "Saved", ctx) },
            "gpu.curve" => self.tune(&["fan", "curve", v], "Your curve is in use", ctx),
            "gpu.power" => self.tune(&["power", v], "Saved", ctx),
            "gpu.cooler" => self.tune(&["undervolt", v], "Saved", ctx),
            "gpu.profile" => self.tune(&["profile", v], "Saved", ctx),
            "gpu.reset" => self.tune(&["reset"], "It's as it came", ctx),
            _ => self.set_hw(key, v, ctx),
        }
        ctx.redraw();
    }

    pub fn saved(&self, k: &str) -> String { self.said("hw").get("saved").and_then(|x| x.get(k)).map(s_of).unwrap_or_default() }
    fn saved_or(&self, k: &str, d: &str) -> String { let v = self.saved(k); if v.is_empty() { d.into() } else { v } }
    fn slid(&self, k: &str, v: f32) -> f32 { self.slides.get(k).copied().unwrap_or(v) }
    fn can(&self) -> bool { !self.busy.contains("change") }

    pub fn curve(&self) -> Vec<(f32, f32)> { self.fan.clone().unwrap_or_else(|| parse_curve(&s_of(at(self.said("gpu"), "curve")))) }
}

const CONNECTION: &str = "c=$(nmcli -t -f NAME,TYPE connection show --active 2>/dev/null | grep -v ':loopback' | head -n1 | cut -d: -f1); m=$(nmcli -g connection.metered connection show \"$c\" 2>/dev/null); h=$(nmcli -t -f NAME connection show --active 2>/dev/null | grep -c '^Hotspot'); printf '{\"name\":\"%s\",\"metered\":\"%s\",\"hotspot\":%s}\\n' \"$c\" \"$m\" \"$h\"";
const OTHERS: &str = "o=$(timeout 6 hearth-link call net.status 2>/dev/null); case \"$o\" in *'\"running\": true'*|*'\"running\":true'*) printf %s \"$o\";; *) tailscale status --json 2>/dev/null || true;; esac";

pub fn own_net(kind: &str) -> bool { kind == "Tailscale" || kind == "Brackhorn network" }

/// How many other devices of this person's there are.
fn others(out: &str) -> Option<usize> {
    let v: Value = serde_json::from_str(out.trim()).ok()?;
    v.get("peers").and_then(Value::as_array).map(Vec::len).or_else(|| v.get("Peer").and_then(Value::as_object).map(|m| m.len()))
}

fn host() -> String { std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).ok().filter(|h| !h.is_empty()).unwrap_or_else(|| "Brackhorn".into()) }

const CURVE: &str = "30:20,50:30,65:45,75:65,90:100";
pub fn parse_curve(s: &str) -> Vec<(f32, f32)> {
    let v: Vec<(f32, f32)> = s.split(',').filter_map(|p| { let (a, b) = p.split_once(':')?; Some((a.trim().parse().ok()?, b.trim().parse().ok()?)) }).collect();
    if v.len() < 2 { parse_curve(CURVE) } else { v }
}
pub fn curve_text(p: &[(f32, f32)]) -> String { p.iter().map(|(t, s)| format!("{}:{}", t.round(), s.round())).collect::<Vec<_>>().join(",") }

// ------------------------------------------------------------------ the pages

pub fn line(title: impl Into<String>, sub: impl Into<String>, ctl: Ctl) -> Block { Block::Line(Line { title: title.into(), sub: sub.into(), ctl }) }
fn seg(key: &str, list: &[(&str, &str)], cur: impl Into<String>) -> Ctl { Ctl::Seg(key.into(), all(list), cur.into()) }
fn drop(key: &str, list: &[(&str, &str)], cur: impl Into<String>) -> Ctl { Ctl::Drop(key.into(), all(list), cur.into()) }
fn value(v: impl Into<String>, c: Option<Color>) -> Ctl { Ctl::Value(v.into(), c) }
fn card(title: &str, sub: impl Into<String>, blocks: Vec<Block>) -> Card { Card { title: title.into(), sub: sub.into(), blocks } }
fn stat(n: &str, v: String, more: String, c: Option<Color>) -> Stat { (n.into(), v, more, c) }
fn dash() -> String { "–".into() }

pub fn disk_of(a: &Tasks, s: &Sample) -> Disk { let n = a.device.strip_prefix("disk:").unwrap_or(""); s.disks.iter().find(|d| d.name == n).or(s.disks.first()).cloned().unwrap_or_default() }
pub fn net_of(a: &Tasks, s: &Sample) -> Net { let n = a.device.strip_prefix("net:").unwrap_or(""); s.nets.iter().find(|d| d.name == n).cloned().unwrap_or_default() }
pub fn gpu_of(a: &Tasks, s: &Sample) -> Gpu { let i = a.device.strip_prefix("gpu:").unwrap_or("0"); s.gpus.iter().find(|g| g.index.to_string() == i).or(s.gpus.first()).cloned().unwrap_or_default() }

/// What a page says at its top right.
pub fn headline(a: &Tasks, s: &Sample) -> String {
    let hw = a.said("hw");
    let join = |v: Vec<String>| v.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(", ");
    match kind_of(&a.device) {
        "cpu" => { let m = s_of(at(hw, "cpuModel")); join(vec![if m.is_empty() { short_cpu(&s.cpu.name) } else { m }, plural(s.cpu.cores_physical, "core")]) }
        "memory" => {
            let b = a.said("board");
            let slots = match (at(b, "slots").as_f64(), at(b, "used").as_f64()) { (Some(n), Some(u)) if n > 0.0 => format!("{u} of {n} slots"), _ => String::new() };
            join(vec![format!("{} GB", (s.mem.total as f64 / GIB).round()), at(b, "speed").as_f64().map(|m| format!("{} {m} MT/s", s_of(at(b, "type"))).trim().to_string()).unwrap_or_default(), slots])
        }
        "disk" => { let d = disk_of(a, s); let m = if d.model.is_empty() { s_of(at(smart(a, &d), "model")) } else { d.model.clone() }; join(vec![m, format!("{} {}", size(d.size as f64), disk_kind(&d))]) }
        "net" => {
            let w = at(a.said("netinfo"), "wifi");
            let n = net_of(a, s);
            let ssid = s_of(at(w, "ssid"));
            if ssid.is_empty() || n.kind != "Wi-Fi" { return join(vec![n.name, if n.speed > 0 { format!("{} Mbps", n.speed) } else { String::new() }]); }
            let bars = at(w, "bars").as_f64().unwrap_or(0.0) as usize;
            join(vec![ssid, s_of(at(w, "standard")), at(w, "mbps").as_f64().map(|m| format!("{m} Mbps")).unwrap_or_default(), if bars > 0 { format!("signal {bars} of 4") } else { String::new() }])
        }
        "gpu" => { let g = gpu_of(a, s); join(vec![g.name, if g.vram_total > 0 { format!("{} GB", (g.vram_total as f64 / GIB).round()) } else { String::new() }]) }
        _ => { let b = at(hw, "batteries.0"); let m = s_of(at(b, "model")); join(vec![if m.is_empty() { s_of(at(b, "name")) } else { m }, at(b, "designWh").as_f64().map(|x| format!("{x} Wh")).unwrap_or_default()]) }
    }
}

/// The name of a device's page of settings.
pub fn settings_name(kind: &str) -> &'static str { match kind { "memory" => "Swap and settings", "cpu" => "Power and settings", "disk" => "Health and settings", "net" => "Apps and settings", "gpu" => "Tuning", _ => "Health and settings" } }

/// A drive's health, by its name or the drive it's a part of.
fn smart<'v>(a: &'v Tasks, d: &Disk) -> &'v Value {
    let drives = at(a.said("health"), "drives");
    let short = d.name.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end_matches('p');
    [d.name.as_str(), short].iter().map(|k| drives.get(*k).unwrap_or(&NOTHING)).find(|v| !v.is_null()).unwrap_or(&NOTHING)
}

pub fn overview(a: &Tasks, s: &Sample, k: &Paint, accent: Color) -> Vec<Part> {
    let hist = |v: Option<&std::collections::VecDeque<f32>>| v.map(|x| x.iter().copied().collect::<Vec<f32>>()).unwrap_or_default();
    let graph = |name: &str, right: String, values: Vec<f32>, dashed: Vec<f32>, most: f32, color: Color| Part::Graph { name: name.into(), right, values, dashed, most, color, h: 178.0 };
    match kind_of(&a.device) {
        "cpu" => vec![
            Part::Cores,
            graph("In use, 60 seconds", "100%".into(), hist(Some(&a.hist.cpu)), vec![], 100.0, accent),
            Part::Small,
            Part::Stats(vec![stat("In use", pct(s.cpu.total), String::new(), None), stat("Speed", s.cpu.mhz.map(ghz).unwrap_or_else(dash), s.cpu.max_mhz.map(|m| format!("of {}", ghz(m))).unwrap_or_default(), None), stat("Temperature", s.cpu.temp.map(warm).unwrap_or_else(dash), String::new(), None),
                stat("Processes", thousands(s.cpu.processes as f64), format!("{} threads", thousands(s.cpu.threads as f64)), None), stat("On for", uptime(s.uptime), String::new(), None)]),
            Part::Cards(vec![card("The processor", "", vec![line("Name", "", value(short_cpu(&s.cpu.name), None)), line("Cores", "", value(format!("{}, {} threads", s.cpu.cores_physical, s.cpu.logical), None)), line("Top speed", "", value(s.cpu.max_mhz.map(ghz).unwrap_or_else(dash), None)), line("Cache", "", value(if s.cpu.cache.is_empty() { dash() } else { s.cpu.cache.clone() }, None))])]),
        ],
        "memory" => memory_overview(a, s, k),
        "disk" => {
            let d = disk_of(a, s);
            let h = a.hist.disk.get(&d.name);
            vec![graph("Busy, 60 seconds", "100%".into(), hist(h), vec![], 100.0, k.disk),
                Part::Stats(vec![stat("Busy", pct(d.active), String::new(), None), stat("Reading", rate(d.read as f64), String::new(), None), stat("Writing", rate(d.write as f64), String::new(), None), stat("Answers in", format!("{:.1} ms", d.response), String::new(), None)]),
                Part::Cards(vec![card("The drive", "", vec![line("Name", "", value(if d.model.is_empty() { d.name.clone() } else { d.model.clone() }, None)), line("Holds", "", value(size(d.size as f64), None)), line("Kind", "", value(disk_kind(&d), None))])])]
        }
        "net" => {
            let n = net_of(a, s);
            let (down, up) = a.hist.net.get(&n.name).map(|x| (hist(Some(&x.0)), hist(Some(&x.1)))).unwrap_or_default();
            let most = down.iter().chain(&up).copied().fold(1.0f32, f32::max) * 1.2;
            vec![graph("Down, and up as dashes, 60 seconds", format!("{most:.1} Mbps"), down, up, most, k.net),
                Part::Stats(vec![stat("Down", rate(n.recv as f64), String::new(), None), stat("Up", rate(n.send as f64), String::new(), None), stat("The link can do", if n.speed > 0 { format!("{} Mbps", n.speed) } else { dash() }, String::new(), None), stat("Its name here", n.name.clone(), String::new(), None)])]
        }
        "gpu" => {
            let g = gpu_of(a, s);
            let t = a.said("gpu");
            vec![graph("Busy, 60 seconds", "100%".into(), hist(a.hist.gpu.get(&g.index)), vec![], 100.0, k.gpu), Part::Stats(gpu_stats(&g, t)), Part::Cards(vec![on_the_card(s)])]
        }
        _ => {
            let b = s.battery.clone().unwrap_or_default();
            vec![graph("Charge, while this has been open", "100%".into(), hist(Some(&a.hist.battery)), vec![], 100.0, k.battery), Part::Stats(battery_stats(&b, a.said("hw"), k))]
        }
    }
}

pub fn settings(a: &Tasks, s: &Sample, k: &Paint) -> Vec<Part> {
    let mut v = match kind_of(&a.device) { "cpu" => cpu(a, s, k), "memory" => memory_settings(a, s, k), "disk" => disk(a, s, k), "net" => net(a, k), "gpu" => gpu(a, s), _ => battery(a, s, k) };
    if !a.note.0.is_empty() { v.push(Part::Words(a.note.0.clone(), a.note.1)); }
    v
}

fn cpu(a: &Tasks, s: &Sample, k: &Paint) -> Vec<Part> {
    let hw = a.said("hw");
    let mut how = vec![line("Mode", "", seg("power.mode", &[("power-saver", "Battery saver"), ("balanced", "Balanced"), ("performance", "Performance")], s_of(at(a.said("power"), "mode.active"))))];
    if hw.get("onAC").is_some_and(Value::is_boolean) { how.push(line("When it's plugged in", "Changes by itself when you plug it in or out", drop("power.plugged", &[("off", "Don't change it"), ("performance", "Performance"), ("balanced", "Balanced"), ("power-saver", "Battery saver")], a.saved_or("power.plugged", "off")))); }
    if yes(at(hw, "turbo.can")) { how.push(line("Turbo", "Short bursts of speed, and more heat", Ctl::Switch("cpu.turbo".into(), yes(at(hw, "turbo.on")), a.can()))); }
    let mut limits = Vec::new();
    if yes(at(hw, "maxPct.can")) { let v = a.slid("cpu.maxPct", at(hw, "maxPct.value").as_f64().unwrap_or(100.0) as f32); limits.push(line("Fastest it may go", "100% is no limit", Ctl::Slide("cpu.maxPct".into(), 30.0, 100.0, 5.0, v, pct(v)))); }
    limits.push(line("Temperature now, and the most", "", value(format!("{}, {}", s.cpu.temp.map(warm).unwrap_or_else(dash), at(hw, "tempLimit").as_f64().map(|l| warm(l as f32)).unwrap_or_else(dash)), None)));
    let slowed = at(hw, "throttledToday").as_f64().or_else(|| at(hw, "throttled").as_f64());
    limits.push(line("Slowed down by heat", "", value(match slowed { None => dash(), Some(0.0) => "Not today".into(), Some(1.0) => "Once today".into(), Some(n) => format!("{n} times today") }, (slowed == Some(0.0)).then_some(k.good))));
    let mut games = Vec::new();
    let gc = at(hw, "gameCores");
    if yes(at(gc, "can")) {
        let val = s_of(at(gc, "value"));
        let on = !val.is_empty() && val != "off";
        games.push(line("Keep cores for games", "Only while one runs; everything shares every core again after", Ctl::Switch("game.cores".into(), on, a.can())));
        if on {
            let n = at(gc, "threads").as_f64().unwrap_or(8.0) as usize;
            let o = |from: usize| (format!("{from}-{}", n - 1), format!("{} of {n}, {from} to {}", n - from, n - 1));
            games.push(line("The game's cores", "", Ctl::Drop("game.cores".into(), vec![o(n / 4), o(n / 2), o(3 * n / 4)], val.clone())));
            let first: usize = val.split(|c: char| !c.is_ascii_digit()).next().and_then(|x| x.parse().ok()).unwrap_or(0);
            games.push(line("Everything else", "AI, updates and the like, at low importance", value(if first > 0 { format!("Cores 0 to {}", first - 1) } else { dash() }, None)));
        }
    }
    let rules = hw.get("saved").and_then(|x| x.get("apps.cpu")).and_then(Value::as_object).cloned().unwrap_or_default();
    let most = [("low", "Low importance"), ("25", "25% at most"), ("50", "50% at most"), ("75", "75% at most"), ("remove", "No limit")];
    let mut names: Vec<&String> = rules.keys().collect();
    names.sort();
    let mut limited: Vec<Block> = names.iter().map(|n| {
        let g = s.groups.iter().find(|g| &g.name == *n || crate::apps::basename(&g.exe) == **n);
        line(n.as_str(), g.map(|g| format!("PID {}, and what it started", g.pid)).unwrap_or_else(|| "Whenever it runs".into()), drop(&format!("app.cpu:{n}"), &most, s_of(&rules[n.as_str()])))
    }).collect();
    limited.push(line("Updates and downloads", "", drop("updates.priority", &[("low", "Low importance"), ("normal", "Normal")], a.saved_or("updates.priority", "normal"))));
    let add: Vec<(String, String)> = s.groups.iter().filter(|g| g.kind == "app" || g.kind == "game").map(|g| (if g.exe.is_empty() { g.name.clone() } else { crate::apps::basename(&g.exe) }, g.name.clone())).filter(|(n, _)| !rules.contains_key(n)).collect();
    limited.push(line("Another program", "", Ctl::Buttons(String::new(), vec![("Add one".into(), Do::Open("add.cpu".into(), add.clone(), String::new()), !add.is_empty())])));
    let limited = card("Limits for programs", "So one program can't take the whole processor.", limited);
    let mut v = vec![Part::Cores, Part::Cards(vec![card("Power mode", "How hard the processor works. The fans and the battery go with it.", how), card("Limits and heat", "Keep it cool and quiet, or let it do all it can.", limits)])];
    v.push(Part::Cards(if games.is_empty() { vec![limited] } else { vec![card("Cores for games", "The game you play gets cores of its own, so nothing else makes it stutter.", games), limited] }));
    v
}

fn disk(a: &Tasks, s: &Sample, k: &Paint) -> Vec<Part> {
    let (hw, d) = (a.said("hw"), disk_of(a, s));
    let h = smart(a, &d);
    let (ok, life, written) = (at(h, "ok"), at(h, "lifeLeft").as_f64(), at(h, "written").as_f64());
    let c = at(hw, "c");
    let stats = vec![
        stat("Health", if *ok == Value::Bool(false) { "Failing".into() } else if yes(ok) { "Good".into() } else { dash() }, life.map(|l| format!("{l}% of its life left")).unwrap_or_default(), if *ok == Value::Bool(false) { Some(k.bad) } else if yes(ok) { Some(k.good) } else { None }),
        stat("Written so far", written.map(size).unwrap_or_else(dash), match (written, life) { (Some(w), Some(l)) if l < 100.0 => format!("of about {}", size(w * 100.0 / (100.0 - l).max(1.0))), _ => String::new() }, None),
        stat("Temperature", at(h, "temp").as_f64().map(|t| warm(t as f32)).unwrap_or_else(dash), String::new(), None),
        stat("Free", at(c, "free").as_f64().map(size).unwrap_or_else(dash), at(c, "size").as_f64().map(|z| format!("of {}", size(z))).unwrap_or_default(), None),
        stat("Hours it ran", at(h, "hours").as_f64().filter(|v| *v > 0.0).map(thousands).unwrap_or_else(dash), String::new(), None),
    ];
    let btrfs = s_of(at(hw, "home.type")) == "btrfs";
    let drives = a.said("drives");
    let mine = at(drives, "drives").as_array().and_then(|l| l.iter().find(|x| { let n = s_of(at(x, "name")); !n.is_empty() && d.name.starts_with(&n) }));
    let last = s_of(at(drives, "timer.last"));
    let when = match mine { Some(x) if *at(x, "trim") == Value::Bool(false) => s_of(at(x, "what")), _ => last.split_whitespace().find(|w| w.len() == 10 && w.contains('-')).map(|w| format!("Every week, last on {}", day_words(w))).unwrap_or_else(|| "Every week, not yet so far".into()) };
    let mut care = vec![line("Tidy it up", when, Ctl::Buttons(String::new(), vec![(self_name(a, "change", "Do it now"), pick("optimize"), a.can())]))];
    if btrfs {
        let scrub = at(a.said("health"), "scrub");
        let sl = s_of(at(scrub, "last"));
        care.push(line("Check every file", format!("Reads everything to see that nothing is damaged{}", if sl.is_empty() { String::new() } else { format!(". Last on {sl}{}", if *at(scrub, "ok") == Value::Bool(false) { ", and it found problems" } else { "" }) }), drop("disk.scrub", &[("off", "Never"), ("weekly", "Every week"), ("monthly", "Every month")], a.saved_or("disk.scrub", "off"))));
    }
    care.push(line("Say so when it's over", "", drop("disk.warnPct", &[("80", "80% full"), ("85", "85% full"), ("90", "90% full"), ("95", "95% full"), ("off", "Only nearly full")], a.saved_or("disk.warnPct", "90"))));
    let mut space = Vec::new();
    match at(a.said("space"), "rows").as_array().cloned() {
        None => space.push(Block::Text(if a.dev.contains_key("space") { "It can't be measured here." } else { "Measuring it…" }.into(), None)),
        Some(mut rows) => {
            // What going back holds is told by who keeps it, and never guessed.
            let rp = a.said("rp");
            let there = yes(at(rp, "available"));
            let total = (there && s_of(at(rp, "sizeState")) == "ready").then(|| at(rp, "total").as_f64()).flatten();
            for r in rows.iter_mut().filter(|r| s_of(at(r, "id")) == "restore") { if let (Some(t), Some(o)) = (total, r.as_object_mut()) { o.insert("bytes".into(), Value::from(t)); } }
            rows.sort_by(|x, y| at(y, "bytes").as_f64().unwrap_or(0.0).total_cmp(&at(x, "bytes").as_f64().unwrap_or(0.0)));
            for r in &rows {
                let restore = s_of(at(r, "id")) == "restore";
                let holds = if restore && there && total.is_none() { "Working it out…".to_string() } else { size(at(r, "bytes").as_f64().unwrap_or(0.0)) };
                let mut buttons = Vec::new();
                if yes(at(r, "clean")) { buttons.push((self_name(a, "change", "Clean up"), pick("cleanup"), a.can())); }
                if restore { buttons.push(("See them".into(), pick("restore-points"), true)); }
                let sub = if restore && there { let n = at(rp, "count").as_f64().unwrap_or(0.0) as usize; format!("{} of your files. {}", plural(n, "picture"), s_of(at(rp, "retention"))) } else { String::new() };
                space.push(line(s_of(at(r, "label")), sub, Ctl::Buttons(holds, buttons)));
            }
            if there && yes(at(rp, "warn")) { space.push(Block::Note(format!("Deleting files frees nothing while the pictures to go back to still hold them{}.", at(rp, "held").as_f64().map(|h| format!(": {}", size(h))).unwrap_or_default()), vec![], true)); }
        }
    }
    let mut writes = Vec::new();
    if btrfs {
        let or = |x: String, y: &Value, d: &str| if !x.is_empty() { x } else { let y = s_of(y); if y.is_empty() { d.to_string() } else { y } };
        writes.push(line("Put changes on the drive every", "Shorter loses less when the power goes", seg("disk.commit", &[("5", "5 s"), ("10", "10 s"), ("30", "30 s")], or(a.saved("disk.commit"), at(hw, "home.commit"), "30"))));
        writes.push(line("Pack files", "Saves room, for a little of the processor", Ctl::Switch("disk.compress".into(), or(a.saved("disk.compress"), at(hw, "home.compress"), "on") == "on", a.can())));
        writes.push(line("Pictures of your files", "To go back to how one was, in Files", drop("disk.snapshots", &[("off", "None"), ("hourly", "Every hour"), ("daily", "Every day")], a.saved_or("disk.snapshots", "off"))));
    } else { writes.push(Block::Text(if hw.is_null() { if a.dev.contains_key("hw") { "It can't be read here." } else { "Reading it…" } } else { "Your files are on a drive of another kind, so there's nothing to set here." }.into(), None)); }
    let rows = at(a.said("busy"), "rows").as_array().cloned().unwrap_or_default().iter().map(|r| { let n = |k: &str| at(r, k).as_f64().unwrap_or(0.0); vec![Cell::T(s_of(at(r, "name"))), Cell::M(if n("pid") > 0.0 { format!("{}", n("pid")) } else { dash() }), Cell::T(rate(n("read"))), Cell::T(rate(n("write")))] }).collect();
    vec![Part::Stats(stats), Part::Cards(vec![card("Look after it", "", care), card("What takes the room", "The biggest first.", space)]),
        Part::Cards(vec![card("Writing and safety", "", writes), card("Busiest programs", "", vec![Block::Table(vec![("Program", 0.0, false), ("PID", 78.0, true), ("Reads", 88.0, true), ("Writes", 88.0, true)], rows)])])]
}

fn net(a: &Tasks, _: &Paint) -> Vec<Part> {
    let (n, c) = (a.said("netinfo"), a.said("net"));
    let dns = at(n, "dns");
    let choice = { let x = s_of(at(dns, "choice")); if x.is_empty() { "auto".to_string() } else { x } };
    let ts = s_of(at(n, "tailscale"));
    let stats = vec![
        stat("An answer takes", at(n, "ping").as_f64().map(|v| format!("{v} ms")).unwrap_or_else(dash), at(n, "jitter").as_f64().map(|j| format!("give or take {j}")).unwrap_or_default(), None),
        stat("Used today", at(n, "today").as_f64().map(size).unwrap_or_else(dash), String::new(), None),
        stat("Address", { let i = s_of(at(n, "ips.0")); if i.is_empty() { dash() } else { i } }, if ts.is_empty() { String::new() } else { format!("Tailscale {ts}") }, None),
        stat("Names from", if dns.is_null() { dash() } else if choice == "auto" { "The router".into() } else { at(dns, "servers").as_array().map(|v| v.iter().map(s_of).collect::<Vec<_>>().join(", ")).unwrap_or_default() }, String::new(), None),
    ];
    let rows: Vec<Vec<Cell>> = at(a.said("netapps"), "apps").as_array().cloned().unwrap_or_default().iter().take(12).map(|x| {
        let f = |k: &str| at(x, k).as_f64().unwrap_or(0.0);
        let hosts: Vec<String> = at(x, "hosts").as_array().map(|h| h.iter().map(s_of).collect()).unwrap_or_default();
        let with = if hosts.is_empty() { dash() } else { format!("{}{}", hosts.iter().take(2).cloned().collect::<Vec<_>>().join(", "), if hosts.len() > 2 { format!(" and {} more", hosts.len() - 2) } else { String::new() }) };
        let name = s_of(at(x, "name"));
        let may = { let v = s_of(at(x, "allow")); if v.is_empty() { "allow".to_string() } else { v } };
        let mut choices = all(&[("allow", "Yes"), ("limit:1", "1 MB/s at most"), ("limit:5", "5 MB/s at most"), ("limit:20", "20 MB/s at most"), ("block", "No")]);
        if !choices.iter().any(|c| c.0 == may) { choices.push((may.clone(), format!("{} MB/s at most", may.trim_start_matches("limit:")))); }
        vec![Cell::T(name.clone()), Cell::M(if f("pid") > 0.0 { format!("{}", f("pid")) } else { dash() }), Cell::T(rate(f("down"))), Cell::T(rate(f("up"))), Cell::T(if f("today") > 0.0 { size(f("today")) } else { "0".into() }), Cell::M(with), Cell::Drop(format!("app.net:{name}"), choices, may)]
    }).collect();
    let mut which = Vec::new();
    if rows.is_empty() { which.push(Block::Text(if !a.dev.contains_key("netapps") { "Looking…" } else if a.said("netapps").is_null() { "It can't be read here." } else { "Nothing uses it right now." }.into(), None)); }
    else { which.push(Block::Table(vec![("Program", -1.6, false), ("PID", 74.0, true), ("Down", 82.0, true), ("Up", 78.0, true), ("Today", 74.0, true), ("    With", -2.0, false), ("May use it", 164.0, false)], rows)); }
    which.push(Block::Text("What a program may do stays so whenever it runs, until you change it here.".into(), None));
    let name = s_of(at(c, "name"));
    let metered = s_of(at(c, "metered")).starts_with("yes");
    let mut dns_all = vec![("auto", "The router"), ("cloudflare", "Cloudflare"), ("google", "Google"), ("quad9", "Quad9")];
    if choice == "custom" { dns_all.push(("custom", "Your own")); }
    let mut con = vec![line("It costs by how much is used", "Updates and big downloads wait, as on a phone's hotspot", Ctl::Switch("metered".into(), metered, a.can() && !name.is_empty())), line("Who knows the internet's names", "", drop("dns", &dns_all, choice))];
    if let Some(p) = at(n, "powersave").as_bool() { con.push(line("Wi-Fi saves power", "Off answers quicker in games", Ctl::Switch("powersave".into(), p, a.can()))); }
    let speed = a.said("speed");
    let speed = if a.busy.contains("speed") { "Measuring it, for about 30 seconds…".to_string() } else if speed.is_null() { "How fast the internet is here".into() } else if !at(speed, "error").is_null() { s_of(at(speed, "error")) } else { format!("{} Mbps down, {} Mbps up, {} ms", s_of(at(speed, "down")), s_of(at(speed, "up")), s_of(at(speed, "latency"))) };
    let fixed = if a.busy.contains("fixed") { "Looking…".to_string() } else { at(a.said("fixed"), "found").as_array().map(|f| f.iter().map(s_of).collect::<Vec<_>>().join(". ")).unwrap_or_else(|| "Starts Wi-Fi and names again, and says what it found".into()) };
    let shares = at(c, "hotspot").as_f64().unwrap_or(0.0) > 0.0;
    vec![Part::Stats(stats), Part::Cards(vec![card("Which programs use the network", "", which)]), Part::Cards(vec![
        card("Connection", if name.is_empty() { "Not connected".to_string() } else { name }, con),
        card("Tools", "", vec![line("Speed test", speed, Ctl::Buttons(String::new(), vec![(self_name(a, "speed", "Measure"), pick("speed"), !a.busy.contains("speed"))])), line("Mend my connection", fixed, Ctl::Buttons(String::new(), vec![(self_name(a, "fixed", "Mend it"), pick("fixed"), !a.busy.contains("fixed"))])),
            line("Share this connection", format!("Others see it as {}. The password is in Settings, Wi-Fi", host()), Ctl::Switch("hotspot".into(), shares, a.can()))])])]
}

fn gpu_stats(g: &Gpu, t: &Value) -> Vec<Stat> {
    let cap = at(t, "powerMax").as_f64().or(g.most_watts.map(f64::from));
    let watts = at(t, "power").as_f64().filter(|w| *w > 0.0).or(g.watts.map(f64::from));
    let fan = at(t, "fanPct").as_f64().or(g.fan.map(f64::from));
    let mut v = vec![
        stat("Busy", g.busy.map(pct).unwrap_or_else(dash), String::new(), None),
        stat("Video memory", if g.vram_total > 0 { format!("{:.1} GB", g.vram_used as f64 / GIB) } else { dash() }, if g.vram_total > 0 { format!("of {}", (g.vram_total as f64 / GIB).round()) } else { String::new() }, None),
        stat("Temperature", g.temp.map(warm).unwrap_or_else(dash), String::new(), None),
        stat("Power", watts.map(|w| format!("{} W", w.round())).unwrap_or_else(dash), cap.map(|c| format!("of {}", c.round())).unwrap_or_default(), None),
        stat("Fan", fan.map(|v| pct(v as f32)).unwrap_or_else(dash), at(t, "fanRpm").as_f64().filter(|v| *v > 0.0).map(|r| format!("{} rpm", thousands(r))).unwrap_or_default(), None),
    ];
    v.push(stat("Game", at(t, "fps").as_f64().filter(|v| *v > 0.0).map(|f| format!("{} FPS", f.round())).unwrap_or_else(dash), String::new(), None));
    v
}

fn on_the_card(s: &Sample) -> Card {
    let mut gs: Vec<_> = s.groups.iter().filter(|g| g.gpu > 0.0 || g.vram > 0).collect();
    gs.sort_by(|x, y| y.gpu.total_cmp(&x.gpu).then(y.vram.cmp(&x.vram)));
    let what = |u: &[String]| if u.is_empty() { dash() } else { u.iter().map(|x| match x.as_str() { "Video decode" => "Video", "Video encode" => "Recording", x => x }).collect::<Vec<_>>().join(", ") };
    let rows: Vec<Vec<Cell>> = gs.iter().take(10).map(|g| vec![Cell::Tag(g.name.clone(), if g.tag == "Game · Proton" { g.tag.clone() } else { String::new() }), Cell::M(g.pid.to_string()), Cell::T(small_pct(g.gpu)), Cell::T(if g.vram > 0 { size1024(g.vram as f64) } else { dash() }), Cell::T(what(&g.uses))]).collect();
    card("Programs on the graphics card", "", vec![if rows.is_empty() { Block::Text(if s.has_procs { "Nothing uses it right now." } else { "Looking…" }.into(), None) } else { Block::Table(vec![("Program", 0.0, false), ("PID", 100.0, true), ("GPU", 150.0, true), ("Video memory", 190.0, true), ("What for", 170.0, true)], rows) }])
}

fn gpu(a: &Tasks, s: &Sample) -> Vec<Part> {
    let t = a.said("gpu");
    let there = yes(at(t, "installed"));
    let mode = { let m = s_of(at(t, "fanMode")); if m.is_empty() { "auto".into() } else { m } };
    let can = there && (*at(t, "lact") != Value::Bool(true) || *at(t, "canFan") != Value::Bool(false));
    let fan = card("Fan curve", if t.is_null() { "Reading it…" } else if !there { "What sets the fans (LACT) isn't on this PC, so they turn as the card wants." } else if !can { "This card doesn't let its fans be set." } else { "How fast the fans turn at each temperature. Drag the points." },
        vec![Block::Fan(a.curve(), can), if can { line("How", "", seg("gpu.fan", &[("auto", "By itself"), ("curve", "My curve"), ("quiet", "Quiet")], mode)) } else { line("How", "", value("By itself", None)) }]);
    let mut set = Vec::new();
    let (most, cap) = (at(t, "powerMax").as_f64(), at(t, "powerCap").as_f64());
    if there && (most.is_some() || cap.is_some()) {
        let (from, to) = (at(t, "powerMin").as_f64().unwrap_or(10.0) as f32, most.unwrap_or(300.0) as f32);
        let v = a.slid("gpu.power", cap.or(most).unwrap_or(0.0) as f32);
        set.push(line("Power limit", "", Ctl::Slide("gpu.power".into(), from, to.max(from + 5.0), 5.0, v, format!("{} W", v.round()))));
    }
    if yes(at(t, "canUndervolt")) { let v = a.slid("gpu.cooler", at(t, "undervolt").as_f64().unwrap_or(0.0) as f32); set.push(line("Run it cooler", "Less voltage at the same speed", Ctl::Slide("gpu.cooler".into(), -100.0, 0.0, 5.0, v, if v < 0.0 { format!("−{} mV", -v.round()) } else { "0 mV".into() }))); }
    if there {
        set.push(line("Profile", "", drop("gpu.profile", &[("quiet", "Quiet"), ("balanced", "Balanced"), ("max", "All it can")], { let x = s_of(at(t, "profile")); if x.is_empty() { "balanced".into() } else { x } })));
        set.push(line("As it came", "", Ctl::Buttons(String::new(), vec![("Back to default".into(), pick("gpu.reset"), a.can())])));
    } else { set.push(Block::Text(if t.is_null() { "Reading it…" } else { "It needs LACT, which isn't on this PC." }.into(), None)); }
    vec![Part::Stats(gpu_stats(&gpu_of(a, s), t)), Part::Cards(vec![fan, card("Power and speed", "Kept after a restart. Goes back by itself if the card can't do it.", set)]), Part::Cards(vec![on_the_card(s)])]
}

fn battery_stats(b: &Battery, hw: &Value, k: &Paint) -> Vec<Stat> {
    let hb = at(hw, "batteries.0");
    let (full, design) = (at(hb, "fullWh").as_f64().or(Some(b.full_wh as f64).filter(|w| *w > 0.0)), at(hb, "designWh").as_f64().or(Some(b.design_wh as f64).filter(|w| *w > 0.0)));
    let health = at(hb, "health").as_f64().or_else(|| Some((100.0 * full? / design?).round()));
    vec![
        stat("Charge", format!("{}%", b.percent), if b.status == "Discharging" { "on the battery".into() } else if b.status.is_empty() { String::new() } else { b.status.to_lowercase() }, None),
        stat(if b.status == "Charging" { "Full in" } else { "Lasts" }, if b.hours > 0.0 { hours(b.hours) } else { dash() }, String::new(), None),
        stat("Uses now", if b.watts > 0.0 { format!("{:.1} W", b.watts) } else { dash() }, String::new(), None),
        stat("Health", health.map(|h| format!("{h}%")).unwrap_or_else(dash), match (full, design) { (Some(f), Some(d)) => format!("{} of {} Wh", f.round(), d.round()), _ => String::new() }, health.filter(|h| *h >= 80.0).map(|_| k.good)),
        stat("Times it was charged", at(hb, "cycles").as_f64().or(Some(b.cycles as f64)).filter(|v| *v > 0.0).map(|c| format!("{c}")).unwrap_or_else(dash), String::new(), None),
    ]
}

fn battery(a: &Tasks, s: &Sample, k: &Paint) -> Vec<Part> {
    let hw = a.said("hw");
    let warn = a.saved_or("battery.warn", "10,5");
    let last = if warn == "off" { "5" } else { warn.split(',').next_back().unwrap_or("5") };
    let sleeps = s_of(at(hw, "hibernate"));
    let works = sleeps == "works";
    let mut then = vec![("shutdown", "Shut down"), ("sleep", "Sleep")];
    if works { then.insert(0, ("hibernate", "Hibernate")); }
    let now = { let v = a.saved_or("battery.at5", "hibernate"); if v == "hibernate" && !works { "shutdown".into() } else { v } };
    let mut low = vec![line("Say so at", "", drop("battery.warn", &[("10,5", "10% and 5%"), ("15,5", "15% and 5%"), ("20,10", "20% and 10%"), ("off", "Never")], warn.clone())), line(format!("At {last}%"), "", seg("battery.at5", &then, now))];
    low.push(line("Hibernating", "It's offered once it's known to work on this PC", value(if hw.is_null() { "–" } else if works { "Tried, and it works" } else if sleeps == "untested" { "Not tried yet" } else { "Not on this PC" }, works.then_some(k.good))));
    let bat = at(hw, "batteries.0");
    let mut care = Vec::new();
    if yes(at(bat, "canLimit")) { let l = at(bat, "limit").as_f64().unwrap_or(100.0); care.push(line("Stop charging at", "It lives longer when it's plugged in a lot", seg("battery.limit", &[("60", "60%"), ("80", "80%"), ("100", "100%")], if l >= 95.0 { "100".into() } else { format!("{l}") }))); }
    care.push(line("Battery saver from", "", drop("battery.saver", &[("off", "Never"), ("10", "10%"), ("20", "20%"), ("30", "30%"), ("50", "50%")], a.saved_or("battery.saver", "off"))));
    care.push(line("A darker screen on the battery", "", Ctl::Switch("battery.dim".into(), a.saved("battery.dim") == "on", a.can())));
    let used = at(a.said("batt"), "rows").as_array().cloned();
    let rows: Vec<Vec<Cell>> = used.clone().unwrap_or_default().iter().map(|r| {
        let name = s_of(at(r, "name"));
        let g = if yes(at(r, "screen")) { None } else { s.groups.iter().find(|g| g.name == name) };
        vec![Cell::T(name), Cell::M(g.map(|g| g.pid.to_string()).unwrap_or_else(dash)), Cell::T(format!("{}%", s_of(at(r, "share")))), Cell::T(at(r, "watts").as_f64().map(|x| format!("{x} W")).unwrap_or_else(dash)), Cell::M(format!("    {}", s_of(at(r, "tip"))))]
    }).collect();
    let used = if rows.is_empty() { Block::Text(if used.is_some() { "Nothing yet today: it counts while the PC runs on the battery." } else { "Looking…" }.into(), None) } else { Block::Table(vec![("Program", -1.0, false), ("PID", 80.0, true), ("Share", 80.0, true), ("Uses now", 100.0, true), ("    What helps", -1.2, false)], rows) };
    vec![Part::Stats(battery_stats(&s.battery.clone().unwrap_or_default(), hw, k)), Part::Cards(vec![card("When it runs low", "So it never ends with your work open.", low), card("Look after it", "", care)]), Part::Cards(vec![card("What used it today", "", vec![used])])]
}

fn pick(k: &str) -> Do { Do::Pick(k.into(), String::new()) }
fn self_name(a: &Tasks, busy: &str, name: &str) -> String { if a.busy.contains(busy) { "…".into() } else { name.into() } }

// ------------------------------------------------------------------ memory

fn waits(v: f32) -> &'static str { if v < 1.0 { "None" } else if v < 10.0 { "A little" } else if v < 30.0 { "Some" } else { "A lot" } }

fn memory_overview(a: &Tasks, s: &Sample, k: &Paint) -> Vec<Part> {
    let m = &s.mem;
    let zm = m.zram_used as f64;
    let packs = m.zram_swap_total > 0;
    let mut stats = vec![stat("In use", size1024(m.used as f64), String::new(), None), stat("Available", size1024(m.available as f64), String::new(), None), stat("Kept ready", size1024(m.cached as f64), String::new(), None)];
    if packs { stats.push(stat("Packed", size1024(m.zram_data as f64), if zm > 0.0 && m.zram_data > 0 { format!("in {}, {} to 1", bare(zm), (m.zram_data as f64 / zm).round().max(1.0)) } else { String::new() }, None)); }
    stats.push(stat("Promised", bare(m.committed as f64), format!("of {}", size1024(m.commit_limit as f64)), None));
    let st = a.said("mem");
    let set = at(st, "settings");
    let mut swap = vec![Block::Meter("Packed, in memory".into(), if packs { of1024(m.zram_swap_used as f64, m.zram_swap_total as f64) } else { "Off".into() }, m.zram_swap_used as f32 / m.zram_swap_total.max(1) as f32, k.packed)];
    swap.push(Block::Meter("On the drive, slow".into(), if m.drive_swap_total > 0 { of1024(m.drive_swap_used as f64, m.drive_swap_total as f64) } else { "None".into() }, m.drive_swap_used as f32 / m.drive_swap_total.max(1) as f32, k.warn));
    let color = if m.pressure < 1.0 { k.good } else if m.pressure < 30.0 { k.warn } else { k.bad };
    let waiting = vec![Block::Line(Line { title: "Now".into(), sub: String::new(), ctl: value(waits(m.pressure), Some(color)) }), line("Last 10 s, last minute", "", value(format!("{}, {}", small_pct(m.pressure), small_pct(m.pressure60)), None)), Block::Bars(a.hist.waits.iter().copied().collect())];
    let keep = match s_of(at(set, "keep.mode")).as_str() { "" => "–", "auto" => "By itself", "off" => "Nothing", "2gb" => "2 GB", "50%" => "Half", "25%" => "A quarter", _ => "Your own" };
    // Which of it is packed and which is on the drive isn't known for each program: each has the PC's share.
    let drive = if m.drive_swap_used > 0 { m.drive_swap_used as f64 / (m.drive_swap_used + m.zram_swap_used).max(1) as f64 } else { 0.0 };
    let mut top: Vec<_> = s.groups.iter().collect();
    top.sort_by(|x, y| y.mem.cmp(&x.mem));
    let zero = |b: f64| if b < 1.0 { "0".to_string() } else { size1024(b) };
    let rows: Vec<Vec<Cell>> = top.iter().take(6).map(|g| vec![Cell::T(if g.children.len() > 1 { format!("{} ({})", g.name, g.children.len()) } else { g.name.clone() }), Cell::T(size1024(g.mem as f64)), Cell::T(zero(g.shared as f64)), Cell::T(zero(g.swap as f64 * (1.0 - drive))), Cell::T(zero(g.swap as f64 * drive))]).collect();
    let users = if rows.is_empty() { Block::Text("Looking at what runs…".into(), None) } else { Block::Table(vec![("Program", 0.0, false), ("In use", 130.0, true), ("Shared", 150.0, true), ("Packed", 150.0, true), ("On the drive", 150.0, true)], rows) };
    vec![
        Part::Graph { name: "Used by programs, 60 seconds".into(), right: size1024(m.total as f64), values: a.hist.programs.iter().copied().collect(), dashed: if packs { a.hist.packed.iter().copied().collect() } else { vec![] }, most: 100.0, color: k.memory, h: 178.0 },
        Part::Makeup, Part::Stats(stats),
        Part::Cards(vec![card("Swap", "", swap), card("Waiting for memory", "", waiting), card("How memory is set", "", vec![line("Kept free", "", value(keep, None)), line("Change it", "", Ctl::Buttons(String::new(), vec![("Swap and settings".into(), Do::Tab(true), true)]))])]),
        Part::Cards(vec![card("Biggest users", "", vec![users])]),
    ]
}

impl Tasks {
    /// What was changed and isn't saved yet, or what is saved, or `d`.
    fn mem(&self, group: &str, key: &str, d: Value) -> Value {
        if let Some(v) = self.draft.get(group).and_then(|g| g.get(key)) { return v.clone(); }
        let c = at(at(self.said("mem"), "settings"), &format!("{group}.{key}"));
        if c.is_null() { d } else { c.clone() }
    }
    fn mem_put(&mut self, group: &str, key: &str, v: Value) {
        let e = self.draft.entry(group.to_string()).or_insert_with(|| json!({}));
        if let Some(o) = e.as_object_mut() { o.insert(key.into(), v); }
    }
    fn keeps(&self) -> String { let d = self.draft.get("keep").map(|k| s_of(at(k, "mode"))).unwrap_or_default(); if !d.is_empty() { return d; } let m = s_of(at(self.said("mem"), "settings.keep.mode")); if m.is_empty() { "auto".into() } else { m } }
    fn keeps_factor(&self) -> f64 {
        let (st, set) = (self.said("mem"), at(self.said("mem"), "settings"));
        let total = at(st, "memory.total").as_f64().unwrap_or(0.0);
        self.draft.get("keep").and_then(|k| at(k, "factor").as_f64()).or_else(|| at(set, "keep.factor").as_f64()).or_else(|| at(set, "keep.mb").as_f64().filter(|_| total > 0.0).map(|mb| (mb * 1048576.0 / (2.0 * total) * 10000.0).round())).unwrap_or(1000.0)
    }
    fn swap_gb(&self) -> f64 { self.draft.get("swapGb").and_then(Value::as_f64).or_else(|| at(self.said("mem"), "swapfile.gb").as_f64()).unwrap_or(0.0) }
    fn eager(&self) -> f64 { self.draft.get("swappiness").and_then(Value::as_f64).or_else(|| at(self.said("mem"), "settings.swappiness").as_f64()).unwrap_or(200.0) }

    /// A slider there moved: it's kept as a change at once.
    pub fn slide_memory(&mut self, key: &str, v: f32) {
        let v = v.round() as f64;
        match key {
            "mem.zram.gb" => self.mem_put("zram", "gb", json!(v)),
            "mem.keep.factor" => { self.draft.insert("keep".into(), json!({ "mode": "custom", "factor": (v * 50.0).clamp(10.0, 3000.0) })); }
            "mem.swappiness" => { self.draft.insert("swappiness".into(), json!(v)); }
            "mem.swapGb.custom" => { self.draft.insert("swapGb".into(), json!(v)); }
            _ => {}
        }
    }

    fn without(&mut self, field: &str, name: &str) { let l: Vec<Value> = self.mem("guard", field, json!([])).as_array().cloned().unwrap_or_default().into_iter().filter(|x| s_of(x) != name).collect(); self.mem_put("guard", field, Value::Array(l)); }

    pub fn never_close(&mut self, name: &str) {
        let n = name.trim();
        if n.is_empty() || n.len() > 64 || !n.chars().all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c)) { self.note = ("A program's name has only letters, digits and . _ + - in it.".into(), true); return; }
        let mut l = self.mem("guard", "extra", json!([])).as_array().cloned().unwrap_or_default();
        if !l.iter().any(|x| s_of(x) == n) { l.push(json!(n)); self.mem_put("guard", "extra", Value::Array(l)); }
    }

    fn pick_memory(&mut self, key: &str, v: &str, ctx: &mut Ctx<Self>) {
        self.note = (String::new(), false);
        ctx.redraw();
        if let Some(id) = key.strip_prefix("mem.never:") {
            let l = self.mem("guard", "never", json!([])).as_array().cloned().unwrap_or_default();
            if l.iter().any(|x| s_of(x) == id) { return self.without("never", id); }
            let mut l = l;
            l.push(json!(id));
            return self.mem_put("guard", "never", Value::Array(l));
        }
        for (start, field) in [("mem.extra:", "extra"), ("mem.checkpoint:", "checkpoint")] { if let Some(n) = key.strip_prefix(start) { return self.without(field, n); } }
        match key {
            "mem.zram.on" => self.mem_put("zram", "on", json!(v == "on")),
            "mem.zram.algo" => self.mem_put("zram", "algo", json!(v)),
            "mem.swapfile.everyday" => self.mem_put("swapfile", "everyday", json!(v == "on")),
            "mem.guard.level" => self.mem_put("guard", "level", json!(v)),
            "mem.keep" => { let k = if v == "custom" { json!({ "mode": v, "factor": self.keeps_factor() }) } else { json!({ "mode": v }) }; self.draft.insert("keep".into(), k); }
            "mem.swapGb" => { self.swap_own = v == "custom"; let g = if self.swap_own { self.swap_gb() } else { v.parse().unwrap_or(0.0) }; self.draft.insert("swapGb".into(), json!(g)); }
            "mem.save" => self.save_memory(false, ctx),
            "mem.try" => self.save_memory(true, ctx),
            "mem.recommended" => { self.draft.clear(); self.swap_own = false; self.memory_does(vec![words(&["recommended"])], ctx); }
            "mem.adopt" => self.memory_does(vec![words(&["adopt"])], ctx),
            "mem.handover" => self.memory_does(vec![words(&["handover"])], ctx),
            _ => {}
        }
    }

    fn save_memory(&mut self, only_try: bool, ctx: &mut Ctx<Self>) {
        let have = at(self.said("mem"), "swapfile.gb").as_f64().unwrap_or(0.0);
        let file = self.draft.get("swapGb").and_then(Value::as_f64).filter(|g| *g != have && !only_try);
        let mut set = self.draft.clone();
        set.remove("swapGb");
        self.draft.clear();
        self.swap_own = false;
        let mut todo = Vec::new();
        if let Some(g) = file { todo.push(words(&["swapfile", &format!("{}", g.round())])); }
        if !set.is_empty() { let mut c = words(&["set"]); if only_try { c.push("--try".into()); } c.push(Value::Object(set).to_string()); todo.push(c); }
        if todo.is_empty() { self.note = ("Saved".into(), false); return; }
        self.memory_does(todo, ctx);
    }

    /// One after another: when one doesn't work, the rest aren't done.
    fn memory_does(&mut self, todo: Vec<Vec<String>>, ctx: &mut Ctx<Self>) {
        if self.test.is_some() { self.note = ("Saved".into(), false); return; }
        self.mem_busy = true;
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let mut note = ("Saved".to_string(), false);
            for args in todo {
                let mut cmd = words(&["pkexec", MEMORY]);
                cmd.extend(args);
                let said = run(&cmd, 300);
                let last = said.out.trim().lines().last().unwrap_or("").to_string();
                if last.starts_with("error: ") || (!said.ok && last.is_empty()) { note = (format!("That didn't work: {}", said.why()), true); break; }
                let r: Value = serde_json::from_str(&last).unwrap_or(Value::Null);
                let notes: Vec<String> = at(&r, "notes").as_array().map(|l| l.iter().map(s_of).collect()).unwrap_or_default();
                let waits = notes.iter().any(|n| n.contains("yours wins") || n.contains("next restart"));
                let head = if let Some(h) = at(&r, "handedOver").as_array() { if h.is_empty() { "Nothing was in the way".into() } else { format!("In use now. What was there is kept as {}", h.iter().map(|x| s_of(at(x, "bak"))).collect::<Vec<_>>().join(", ")) } } else if yes(at(&r, "tried")) { "In use until the next restart".into() } else if waits { "Saved, and not all of it is in use yet".into() } else { "Saved".to_string() };
                note = (std::iter::once(head).chain(notes).collect::<Vec<_>>().join(". "), waits);
            }
            let _ = sender.send(Box::new(move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| { a.mem_busy = false; a.note = note; a.fetch(true, ctx); ctx.redraw(); }));
        });
    }
}

fn memory_settings(a: &Tasks, s: &Sample, k: &Paint) -> Vec<Part> {
    let st = a.said("mem");
    if st.is_null() { return vec![Part::Words(if a.dev.contains_key("mem") { "How memory is set can't be read here." } else { "Reading it…" }.into(), false)]; }
    let mut out = Vec::new();
    if let Some(t) = at(st, "testFiles").as_object().filter(|o| !o.is_empty()) { out.push(Part::Cards(vec![Card { blocks: vec![Block::Note(format!("Settings of your own are in use ({}). They're shown here and stay as they are, until you hand them over: the same values, with the files kept beside them as .bak.", t.values().map(s_of).collect::<Vec<_>>().join(", ")), vec![("Hand them over".into(), pick("mem.adopt"))], false)], ..Card::default() }])); }
    let total = at(st, "memory.total").as_f64().unwrap_or(s.mem.total as f64);
    let on = a.mem("zram", "on", json!(true)) == json!(true);
    let gb = a.mem("zram", "gb", json!(8)).as_f64().unwrap_or(8.0);
    let ratio = at(st, "zram.ratio").as_f64();
    let algos: Vec<(String, String)> = at(st, "algos").as_array().map(|l| l.iter().take(4).map(|x| (s_of(x), s_of(x))).collect()).unwrap_or_default();
    let best = at(st, "recommended.zram.gb").as_f64();
    let packed = card("Packing memory", "What isn't used is packed inside memory instead of going to the drive. It's quick, and takes nothing until it's needed.", vec![
        line("On", "", Ctl::Switch("mem.zram.on".into(), on, true)),
        line("How much it holds", best.map(|b| format!("{b} GB is best for this PC")).unwrap_or_default(), Ctl::Slide("mem.zram.gb".into(), 1.0, at(st, "limits.zramMaxGb").as_f64().unwrap_or(16.0).max(2.0) as f32, 1.0, gb as f32, format!("{gb} GB"))),
        line("How it packs", "zstd packs most, lz4 is quickest", Ctl::Seg("mem.zram.algo".into(), algos, s_of(&a.mem("zram", "algo", json!("zstd"))))),
        Block::Text(format!("When it's full, {gb} GB take about {} GB of memory{}.", (gb / ratio.unwrap_or(3.0)).round().max(1.0), ratio.map(|r| format!(", as well as it packs here now ({r} to 1)")).unwrap_or_default()), None),
    ]);
    let km = a.keeps();
    let mut free = vec![line("Keep free", "", Ctl::Drop("mem.keep".into(), all(&[("auto", "By itself"), ("off", "Nothing"), ("2gb", "2 GB"), ("25%", "A quarter"), ("50%", "Half"), ("custom", "Your own")]), km.clone()))];
    if km == "custom" { let p = (a.keeps_factor() / 50.0).round(); free.push(line("This much", "A share of your memory", Ctl::Slide("mem.keep.factor".into(), 1.0, 60.0, 1.0, p as f32, format!("{p}%")))); }
    if let Some(l) = at(st, "watermarks.low").as_f64().filter(|l| *l > 0.0) { free.push(line("It begins below", "And goes on until that much is free", value(format!("{}% free", (100.0 * l / total.max(1.0)).round().max(1.0)), None))); }
    let e = a.eager();
    free.push(line("How soon it packs", "More packs what's idle sooner, and keeps files ready longer", Ctl::Slide("mem.swappiness".into(), 0.0, 200.0, 1.0, e as f32, format!("{e}"))));
    if let Some(o) = at(st, "overridden").as_object().filter(|o| !o.is_empty()) {
        let mut by: Vec<String> = o.values().map(s_of).collect();
        by.sort();
        by.dedup();
        free.push(Block::Note(format!("Not all of it is in use: {} says otherwise ({}).", by.join(", "), o.keys().map(|k| format!("{k} is {}", s_of(at(at(st, "vm"), k)))).collect::<Vec<_>>().join(", ")), vec![("Use these".into(), pick("mem.handover"))], true));
    }
    if km != "auto" && !a.draft.contains_key("keep") { free.push(Block::Note("By itself is best for most: a small share stays free, so the PC isn't busy making room all the time. Yours stays until you change it.".into(), vec![("By itself".into(), Do::Pick("mem.keep".into(), "auto".into()))], false)); }
    if km == "50%" || km == "25%" { free.push(Block::Text("This makes memory work harder. When a game stutters, try By itself.".into(), Some(k.warn))); }
    let (most, have) = (at(st, "limits.swapfileMaxGb").as_f64().unwrap_or(0.0), at(st, "swapfile.gb").as_f64().unwrap_or(0.0));
    let mut sizes: Vec<f64> = vec![0.0, 4.0, 8.0, 16.0, 32.0, (total / GIB).round(), 64.0, have].into_iter().filter(|v| *v <= most.max(have)).collect();
    sizes.sort_by(f64::total_cmp);
    sizes.dedup();
    let mut choices: Vec<(String, String)> = sizes.iter().map(|v| (format!("{v}"), if *v == 0.0 { "None".into() } else { format!("{v} GB") })).collect();
    choices.push(("custom".into(), "Your own".into()));
    let no_sleep = s_of(at(st, "noHibernate"));
    let every = a.mem("swapfile", "everyday", json!(true)) == json!(true);
    let g = a.swap_gb();
    let mut file = vec![line("Use it every day", if no_sleep.is_empty() { "Off keeps it for hibernating" } else { "Off means it isn't used" }, Ctl::Switch("mem.swapfile.everyday".into(), every, true)),
        line("How big", format!("Up to {most} GB here. 20 GB of the drive always stay free{}", if no_sleep.is_empty() { ", and hibernating needs as much as your memory" } else { "" }), Ctl::Drop("mem.swapGb".into(), choices, if a.swap_own { "custom".into() } else { format!("{g}") }))];
    if a.swap_own { let v = g.max(1.0); file.push(line("This big", "", Ctl::Slide("mem.swapGb.custom".into(), 1.0, most.max(have).max(2.0) as f32, 1.0, v as f32, format!("{v} GB")))); }
    let tried = at(st, "hibernateChecked").as_f64().filter(|x| *x > 0.0 && no_sleep.is_empty());
    file.push(line("Hibernating", if !no_sleep.is_empty() { no_sleep.clone() } else if let Some(t) = tried { format!("Tried {}", when(t as i64)) } else if yes(at(st, "swapfile.hibernate")) { "Set up, and not tried on this PC yet".into() } else { "Not set up".into() }, value(if tried.is_some() { "It works" } else { "–" }, tried.map(|_| k.good))));
    let never: Vec<String> = a.mem("guard", "never", json!([])).as_array().map(|l| l.iter().map(s_of).collect()).unwrap_or_default();
    let mut chips: Vec<(String, bool, Do)> = at(st, "neverLabels").as_object().map(|o| o.iter().map(|(id, l)| (s_of(l), never.contains(id), pick(&format!("mem.never:{id}")))).collect()).unwrap_or_default();
    for x in a.mem("guard", "extra", json!([])).as_array().cloned().unwrap_or_default() { let n = s_of(&x); chips.push((n.clone(), true, pick(&format!("mem.extra:{n}")))); }
    chips.push(("Another…".into(), false, Do::NeverAdd));
    let mut runs_out = vec![line("What's done", "", seg("mem.guard.level", &[("off", "Nothing"), ("gentle", "Gently"), ("strong", "Early")], s_of(&a.mem("guard", "level", json!("gentle"))))), line("Never close", "Press one to put it on the list or take it off", Ctl::Chips(chips))];
    let sleep: Vec<String> = a.mem("guard", "checkpoint", json!([])).as_array().map(|l| l.iter().map(s_of).collect()).unwrap_or_default();
    if !sleep.is_empty() { runs_out.push(line("Put to sleep instead", "Nothing of it is lost. It goes on when you resume it under Processes", Ctl::Chips(sleep.iter().map(|n| (n.clone(), true, pick(&format!("mem.checkpoint:{n}")))).collect()))); }
    runs_out.push(line("Close first", "", value("What takes the most", None)));
    if let Some(l) = at(st, "lastClosed").as_array().filter(|l| !l.is_empty()) { runs_out.push(Block::Text(format!("Last: {}.", l.iter().rev().take(3).map(|c| format!("{} ({:.1} GB, {})", s_of(at(c, "name")), at(c, "mb").as_f64().unwrap_or(0.0) / 1024.0, when(at(c, "at").as_f64().unwrap_or(0.0) as i64))).collect::<Vec<_>>().join(", ")), None)); }
    out.push(Part::Cards(vec![packed, card("Memory that stays free", "Ready for the next heavy moment.", free)]));
    out.push(Part::Cards(vec![card("Swap file on the drive", "Slow. It's used once packed memory is full.", file), card("When memory runs out", "The one program that takes it all is closed, instead of the whole PC standing still. It tells you which.", runs_out)]));
    let changed = !a.draft.is_empty();
    let mut buttons = vec![("As recommended".to_string(), pick("mem.recommended"), !a.mem_busy)];
    if changed { buttons.push(("Try it until a restart".into(), pick("mem.try"), !a.mem_busy)); }
    buttons.push(("Save".into(), pick("mem.save"), !a.mem_busy && changed));
    out.push(Part::Cards(vec![Card { blocks: vec![line(if changed { "Not saved yet" } else { "Nothing here changes by itself" }, "", Ctl::Buttons(String::new(), buttons))], ..Card::default() }]));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_helpers_say() {
        assert_eq!(others(r#"{"running": true, "peers": [{"name": "a"}, {"name": "b"}]}"#), Some(2));
        assert_eq!(others(r#"{"Peer": {"a": {}, "b": {}, "c": {}}}"#), Some(3));
        assert_eq!(others(""), None);
        let bad = Said { ok: false, out: "error: it's a part of the desktop\n".into(), err: String::new() };
        assert_eq!(bad.why(), "it's a part of the desktop");
        assert_eq!(Said { ok: true, out: "note\n{\"a\": 1}\n".into(), err: String::new() }.json(), Some(json!({ "a": 1 })));
        assert_eq!(s_of(at(&json!({ "a": [{ "b": 7 }] }), "a.0.b")), "7");
    }

    #[test]
    fn a_curve_as_words_and_back() {
        assert_eq!(curve_text(&parse_curve("40:20, 60:30,75:50")), "40:20,60:30,75:50");
        assert_eq!(curve_text(&parse_curve("nonsense")), CURVE);
    }
}
