//! Brackhorn Task Manager: what runs and what it uses, how each part of the PC does and is set, and what starts by itself.
//! The numbers are read only while it's open. What changes something goes through the system's own helpers, and only when it's pressed.

mod apps;
mod dev;
mod pages;
mod sample;
mod ui;
mod words;

use std::{collections::{HashMap, HashSet, VecDeque}, path::PathBuf, process::{Command, Stdio}, sync::Arc, time::Duration};

use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, BTN_RIGHT, Canvas, Color, Ctx, Editor, Fonts, KeyEvent, Keysym, Pointer, Symbol, Weight, kept};
use serde_json::{Map, Value, json};

use dev::{at, py, s_of, words as argv};
use sample::{Asked, Group, Sample, W_DETAILS, W_PROCS, W_SENSORS};
use ui::{Look, Rect, Ui};

/// How many readings a graph shows.
pub const MINUTE: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page { Processes, Performance, History, Startup, Users, Details, Services, Tasks, Settings }

impl Page {
    /// In the order of their signs at the left.
    const ALL: [Page; 9] = [Page::Processes, Page::Performance, Page::History, Page::Startup, Page::Users, Page::Details, Page::Services, Page::Tasks, Page::Settings];
    fn id(self) -> &'static str { match self { Page::Processes => "processes", Page::Performance => "performance", Page::History => "history", Page::Startup => "startup", Page::Users => "users", Page::Details => "details", Page::Services => "services", Page::Tasks => "tasks", Page::Settings => "settings" } }
    fn name(self) -> &'static str { match self { Page::Processes => "Processes", Page::Performance => "Performance", Page::History => "App history", Page::Startup => "Startup apps", Page::Users => "Users", Page::Details => "Details", Page::Services => "Services", Page::Tasks => "Scheduled tasks", Page::Settings => "Settings" } }
    fn from(s: &str) -> Option<Page> { Page::ALL.into_iter().find(|p| p.id() == s) }
    fn lists(self) -> &'static [&'static str] { match self { Page::History => &["history"], Page::Startup => &["startup", "services", "timers"], Page::Users => &["users"], Page::Services => &["services"], Page::Tasks => &["timers"], _ => &[] } }
}

/// What's done when something is pressed.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Page(Page), Tab(bool), Device(String), Row(String), Fold(String), Sort(&'static str, &'static str, bool), Set(&'static str, Value),
    Pick(String, String), Open(String, Vec<(String, String)>, String), Slide { key: String, x: f32, w: f32, from: f32, to: f32, step: f32 }, FanPoint(usize, Rect),
    End, Eco, Where, Run, Columns, NewTask, ClearHistory, NeverAdd, List(&'static str, String, String),
    Item(usize), Field(usize), Core(usize), Yes, No, Force, Wait,
}

#[derive(Clone, Debug, PartialEq)]
enum Act { Expand(String), End, Tree, Eco(bool), Important, Level(&'static str), Cores, Limit, Resume, Suspend(bool), Keep(bool), Never, Details, Where, Web, Properties, Dump, Column(&'static str), Choose(String, String), List(&'static str, String, String) }

#[derive(Clone, Debug)]
struct Item { name: String, act: Option<Act>, can: bool, on: bool, end: String }
fn item(name: &str, act: Act, can: bool) -> Item { Item { name: name.into(), act: Some(act), can, on: false, end: String::new() } }
impl Item { fn on(mut self, on: bool) -> Item { self.on = on; self } fn end(mut self, s: impl Into<String>) -> Item { self.end = s.into(); self } }
fn space() -> Item { Item { name: String::new(), act: None, can: false, on: false, end: String::new() } }

/// What a menu or a question is about.
#[derive(Clone, Debug, Default)]
pub struct Target { pub group: String, pub pid: i32, pub name: String, pub path: String, /// One process, and not all of an app.
    pub one: bool, /// It keeps the desktop going.
    pub kept: bool, program: String }

struct Menu { title: String, items: Vec<Item>, x: f32, y: f32, at: usize, scroll: f32, target: Target }

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ask { Notice, Ending, Stuck, Run, Cores, Limit, NewTask, Never, Properties }

struct Sheet { ask: Ask, title: String, text: String, fields: Vec<(&'static str, Editor, &'static str)>, at: usize, target: Target, cores: Vec<bool>, cpu: f32, mem: f32, when: String, facts: Vec<(String, String)>, pids: Vec<i32> }

impl Sheet { fn new(ask: Ask, title: impl Into<String>, text: impl Into<String>) -> Sheet { Sheet { ask, title: title.into(), text: text.into(), fields: Vec::new(), at: 0, target: Target::default(), cores: Vec::new(), cpu: 0.0, mem: 0.0, when: "daily".into(), facts: Vec::new(), pids: Vec::new() } } }

/// The last minute of everything.
#[derive(Default)]
pub struct History { pub cpu: VecDeque<f32>, pub cores: Vec<VecDeque<f32>>, pub mem: VecDeque<f32>, pub programs: VecDeque<f32>, pub packed: VecDeque<f32>, pub waits: VecDeque<f32>, pub disk: HashMap<String, VecDeque<f32>>, pub net: HashMap<String, (VecDeque<f32>, VecDeque<f32>)>, pub gpu: HashMap<usize, VecDeque<f32>>, pub battery: VecDeque<f32> }

fn push(h: &mut VecDeque<f32>, v: f32) { if h.len() >= MINUTE { h.pop_front(); } h.push_back(v); }

impl History {
    fn take(&mut self, s: &Sample) {
        push(&mut self.cpu, s.cpu.total);
        if self.cores.len() != s.cpu.cores.len() { self.cores = vec![VecDeque::new(); s.cpu.cores.len()]; }
        for (h, v) in self.cores.iter_mut().zip(&s.cpu.cores) { push(h, *v); }
        let of = |b: u64| 100.0 * b as f32 / s.mem.total.max(1) as f32;
        push(&mut self.mem, of(s.mem.used));
        push(&mut self.programs, of(s.mem.used.saturating_sub(s.mem.zram_used)));
        push(&mut self.packed, of(s.mem.zram_used));
        push(&mut self.waits, s.mem.pressure);
        for d in &s.disks { push(self.disk.entry(d.name.clone()).or_default(), d.active); }
        for n in &s.nets { let e = self.net.entry(n.name.clone()).or_default(); push(&mut e.0, n.recv as f32 * 8.0 / 1e6); push(&mut e.1, n.send as f32 * 8.0 / 1e6); }
        for g in &s.gpus { push(self.gpu.entry(g.index).or_default(), g.busy.unwrap_or(0.0)); }
        if let Some(b) = &s.battery { push(&mut self.battery, b.percent as f32); }
    }
}

#[derive(Clone, Debug)]
enum Pull { Slide { key: String, x: f32, w: f32, from: f32, to: f32, step: f32 }, Fan(usize, Rect) }

pub struct Tasks {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    pub page: Page,
    /// Which device Performance shows, and whether it's its settings.
    pub device: String,
    pub settings: bool,
    pub sample: Option<Arc<Sample>>,
    pub hist: History,
    asked: Arc<Asked>,
    kept: Value,
    pub query: Editor,
    writing: bool,
    pub sel: Option<String>,
    pub open: HashSet<String>,
    pub lists: HashMap<&'static str, Value>,
    hits: Vec<(Rect, Do)>,
    rows: Vec<(String, f32, f32)>,
    at: Option<(f32, f32)>,
    pressed: Option<Do>,
    focus: Option<Do>,
    pub scroll: f32,
    pub side: f32,
    tall: f32,
    room: f32,
    menu: Option<Menu>,
    sheet: Option<Sheet>,
    pub dev: HashMap<String, Value>,
    pub busy: HashSet<String>,
    /// How the last change went, and whether it went wrong.
    pub note: (String, bool),
    pub slides: HashMap<String, f32>,
    pub fan: Option<Vec<(f32, f32)>>,
    pull: Option<Pull>,
    pub others: Option<usize>,
    /// What's changed about memory and not saved yet.
    pub draft: Map<String, Value>,
    pub swap_own: bool,
    pub mem_busy: bool,
    /// Where its test keeps the helpers' answers. (never set on a PC)
    pub test: Option<PathBuf>,
}

/// Runs something that goes on without this.
pub fn start(cmd: &[&str]) {
    let Some((first, rest)) = cmd.split_first() else { return };
    if let Ok(mut c) = Command::new(first).args(rest).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() { std::thread::spawn(move || { let _ = c.wait(); }); }
}

/// One of the desktop's own apps.
pub fn start_own(name: &str, args: &[&str]) {
    let own = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name))).filter(|p| p.is_file()).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| name.into());
    let mut cmd = vec![own.as_str()];
    cmd.extend(args);
    start(&cmd);
}

/// Whether a service can be started and stopped from here, and if not, why.
pub fn may(s: &Value) -> (bool, &'static str) {
    let unit = s_of(at(s, "unit"));
    if at(s, "canChange").as_bool() == Some(true) { return (true, ""); }
    let keeps = at(s, "hearth").as_bool() == Some(true) || ["systemd-", "dbus", "polkit", "greetd", "seatd", "user@", "user-runtime", "getty", "display-manager", "brackhorn", "nimbus", "hearth", "pipewire", "wireplumber", "NetworkManager", "xdg-"].iter().any(|k| unit.starts_with(k));
    if keeps { (false, "It keeps the PC going, so it stays on") } else if s_of(at(s, "group")) == "System" { (true, "It's the system's, so it asks for the password") } else { (false, "It keeps the desktop going, so it stays on") }
}

/// Asks a process to end (or ends it). Only the person's own, and never what keeps the desktop going.
fn signal(pid: i32, force: bool) -> Result<(), String> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    if pid <= 1 || pid == std::process::id() as i32 { return Err("That keeps the PC going, so it can't be ended here.".into()); }
    // Its number is held on to first, so it can't be somebody else's by the time it's used.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if raw < 0 { return Err("It has ended already.".into()); }
    let fd = unsafe { OwnedFd::from_raw_fd(raw as i32) };
    let all = sample::scan(false);
    let p = all.get(&pid).ok_or("It has ended already.")?;
    if p.uid != unsafe { libc::getuid() } { return Err("That's somebody else's, or the system's.".into()); }
    if let Some(why) = apps::protected_reason(p, &HashSet::new()) { return Err(format!("{why} keeps the desktop going, so it can't be ended here.")); }
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    if unsafe { libc::syscall(libc::SYS_pidfd_send_signal, fd.as_raw_fd(), sig, std::ptr::null::<libc::siginfo_t>(), 0) } == 0 { Ok(()) } else { Err(std::io::Error::last_os_error().to_string()) }
}

fn alive(pid: i32) -> bool { std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|t| sample::parse_stat(&t)).is_some_and(|s| s.2 != 'Z') }

/// "every day at 3:00 AM" as the helper wants it.
fn at_time(t: &str) -> Option<String> {
    let t = t.trim().to_lowercase();
    let pm = t.contains('p');
    let twelve = pm || t.contains('a');
    let digits: String = t.chars().filter(|c| c.is_ascii_digit() || *c == ':').collect();
    let (h, m) = digits.split_once(':').unwrap_or((&digits, "00"));
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    if m > 59 || h > 23 || (twelve && !(1..=12).contains(&h)) { return None; }
    let h = if twelve { h % 12 + if pm { 12 } else { 0 } } else { h };
    Some(format!("daily@{h:02}:{m:02}"))
}

impl Tasks {
    fn new(palette: AppPalette, fonts: Arc<Fonts>) -> Tasks {
        let kept = kept::load("task-manager");
        let word = |k: &str| kept[k].as_str().unwrap_or("").to_string();
        let first = word("first");
        let mut page = Page::from(&if first == "last" { word("page") } else { first }).unwrap_or(Page::Processes);
        let mut device = word("device");
        let mut settings = false;
        // brackhorn-monitor --page performance:memory --settings
        let args: Vec<String> = std::env::args().skip(1).collect();
        for (i, a) in args.iter().enumerate() {
            match a.as_str() {
                "--performance" => page = Page::Performance, "--details" => page = Page::Details, "--services" => page = Page::Services, "--settings" => settings = true,
                "--page" => if let Some(p) = args.get(i + 1) { let (n, d) = p.split_once(':').unwrap_or((p, "")); if let Some(n) = Page::from(n) { page = n; } if !d.is_empty() { device = d.into(); } },
                _ => {}
            }
        }
        if device.is_empty() { device = "cpu".into(); }
        Tasks {
            palette, fonts, page, device, settings, sample: None, hist: History::default(), asked: Asked::new(1000, W_PROCS | W_SENSORS), kept, query: Editor::new(String::new()), writing: false, sel: None, open: HashSet::new(), lists: HashMap::new(), hits: Vec::new(), rows: Vec::new(), at: None,
            pressed: None, focus: None, scroll: 0.0, side: 0.0, tall: 0.0, room: 0.0, menu: None, sheet: None, dev: HashMap::new(), busy: HashSet::new(), note: (String::new(), false), slides: HashMap::new(), fan: None, pull: None, others: None, draft: Map::new(), swap_own: false, mem_busy: false,
            test: std::env::var_os("BRACKHORN_TASKS_TEST").map(PathBuf::from),
        }
    }

    pub fn pref(&self, k: &str) -> String { s_of(&self.kept[k]) }
    fn keep(&mut self, k: &str, v: Value) { self.kept[k] = v.clone(); kept::save("task-manager", json!({ k: v })); }
    pub fn sorted(&self, table: &str) -> (String, bool) { pages::sorted(&self.kept, table) }
    pub fn hidden(&self) -> Vec<String> { self.kept["hidden"].as_array().map(|l| l.iter().map(s_of).collect()).unwrap_or_default() }
    pub fn group(&self, id: &str) -> Option<&Group> { self.sample.as_ref()?.groups.iter().find(|g| g.id == id) }

    fn every(&self) -> u64 { match self.pref("speed").as_str() { "high" => 500, "low" => 4000, "paused" => 0, _ => 1000 } }
    fn want(&self) -> u8 { match self.page { Page::Processes => W_PROCS, Page::Details => W_DETAILS, Page::Performance => W_SENSORS | W_PROCS, _ => 0 } }

    fn go(&mut self, page: Page, ctx: &mut Ctx<Self>) {
        if self.page != page { (self.sel, self.focus) = (None, None); }
        self.page = page;
        (self.scroll, self.menu, self.note) = (0.0, None, (String::new(), false));
        self.keep("page", json!(page.id()));
        self.asked.set(self.every(), self.want());
        self.load(ctx);
        self.fetch(true, ctx);
        ctx.redraw();
    }

    /// Reads the lists of the page that's shown.
    fn load(&mut self, ctx: &mut Ctx<Self>) {
        for l in self.page.lists() {
            if !self.busy.insert(format!("list {l}")) { continue; }
            let (sender, test) = (ctx.sender(), self.test.clone());
            std::thread::spawn(move || {
                let said = match test { Some(d) => dev::Said { ok: true, out: std::fs::read_to_string(d.join(format!("{l}.json"))).unwrap_or_default(), err: String::new() }, None => dev::run(&py("hearth-tasks", &[l]), 40) };
                let mut v = said.json().unwrap_or(Value::Null);
                if *l == "timers" { calendars(&mut v); }
                let _ = sender.send(Box::new(move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| {
                    a.busy.remove(&format!("list {l}"));
                    // (what was read before stays when it can't be read again)
                    if !v.is_null() || !a.lists.contains_key(l) { a.lists.insert(l, v); }
                    ctx.redraw();
                }));
            });
        }
    }

    /// The row that's chosen in a list, whose keys begin so.
    pub fn chosen(&self, list: &str, start: &str) -> Option<Value> {
        let id = self.sel.as_ref()?.strip_prefix(start)?;
        self.lists.get(list)?.get(list)?.as_array()?.iter().find(|r| s_of(at(r, "id")) == id).cloned()
    }

    /// The program or process that's chosen.
    pub fn target(&self) -> Option<Target> { self.target_of(self.sel.as_ref()?) }

    fn target_of(&self, key: &str) -> Option<Target> {
        let s = self.sample.as_ref()?;
        if self.page == Page::Details {
            let pid: i32 = key.parse().ok()?;
            let r = s.details.iter().find(|r| r.pid == pid)?;
            return Some(Target { pid, name: apps::plain(&r.name), path: r.path.clone(), one: true, kept: !r.mine || apps::protected_name(&r.name).is_some(), program: apps::basename(&r.path), ..Target::default() });
        }
        if self.page != Page::Processes { return None; }
        let (group, pid) = match key.split_once('/') { Some(("a", p)) => { let pid = p.parse().ok()?; (s.groups.iter().find(|g| g.pids.contains(&pid))?, Some(pid)) } Some((g, p)) => (s.groups.iter().find(|x| x.id == g)?, p.parse().ok()), None => (s.groups.iter().find(|g| g.id == key)?, None) };
        let name = pid.and_then(|p| group.children.iter().find(|c| c.pid == p)).map(|c| c.name.clone());
        let program = name.clone().unwrap_or_else(|| if group.exe.is_empty() { group.name.clone() } else { apps::basename(&group.exe) });
        Some(Target { group: group.id.clone(), pid: pid.unwrap_or(group.pid), name: apps::plain(&name.unwrap_or_else(|| group.name.clone())), path: group.exe.clone(), one: pid.is_some(), kept: group.protected, program })
    }

    // The menus.

    fn row_menu(&mut self, key: &str, x: f32, y: f32) {
        self.sel = Some(key.into());
        let target = self.target_of(key).unwrap_or_default();
        let ok = !target.kept;
        let there = !target.path.is_empty();
        let items = match self.page {
            Page::Processes => {
                let Some(g) = self.group(&target.group).cloned() else { return };
                let mut v = Vec::new();
                if !target.one && !g.children.is_empty() { v.push(item(if self.open.contains(&g.id) { "Collapse" } else { "Expand" }, Act::Expand(g.id.clone()), true)); }
                v.extend([item("End task", Act::End, ok).end("Del"), item("End everything it started", Act::Tree, ok), item("Efficiency mode", Act::Eco(!g.eco), ok).on(g.eco), item("How important it is", Act::Important, ok).end("▸"), item("Run on these cores…", Act::Cores, ok), item("Limit CPU or memory…", Act::Limit, ok && !target.one), space()]);
                if g.suspended && !target.one { v.push(item("Resume", Act::Resume, ok)); }
                v.extend([item("Keep this running", Act::Keep(!g.keep_running), ok).on(g.keep_running), item("Never close when memory runs out", Act::Never, ok), space(), item("Go to details", Act::Details, true).end(format!("PID {}", target.pid)), item("Show where it is", Act::Where, there), item("Look it up online", Act::Web, true), item("Properties", Act::Properties, true)]);
                v
            }
            Page::Details => {
                let paused = self.sample.as_ref().and_then(|s| s.details.iter().find(|r| r.pid == target.pid)).is_some_and(|r| r.status == "Suspended");
                vec![item("End task", Act::End, ok).end("Del"), item("End everything it started", Act::Tree, ok), item("How important it is", Act::Important, ok).end("▸"), item("Run on these cores…", Act::Cores, ok), item(if paused { "Resume" } else { "Pause" }, Act::Suspend(!paused), ok), space(), item("Write down what's in its memory", Act::Dump, ok), item("Show where it is", Act::Where, there), item("Look it up online", Act::Web, true), item("Properties", Act::Properties, true)]
            }
            _ => return self.list_menu(key, x, y),
        };
        self.menu = Some(Menu { title: String::new(), items, x, y, at: usize::MAX, scroll: 0.0, target });
    }

    fn list_menu(&mut self, key: &str, x: f32, y: f32) {
        let yes = |v: &Value, k: &str| at(v, k).as_bool() == Some(true);
        let do_ = |l: &'static str, v: &Value, w: &str| Act::List(l, s_of(at(v, "id")), w.into());
        let (name, items) = if let Some(s) = self.chosen("services", "s/") {
            let (can, _) = may(&s);
            let runs = s_of(at(&s, "status")) == "Running";
            (pages::service_words(&s_of(at(&s, "unit")), "").0, vec![item("Start", do_("services", &s, "start"), can && !runs), item("Stop", do_("services", &s, "stop"), can && runs), item("Start again", do_("services", &s, "restart"), can && runs), space(), item("Look it up online", Act::Web, true)])
        } else if let Some(t) = self.chosen("timers", "t/") {
            let (can, on) = (yes(&t, "canChange"), at(&t, "next").as_f64().unwrap_or(0.0) > 0.0);
            (s_of(at(&t, "unit")), vec![item("Run it now", do_("timers", &t, "run"), can), item(if on { "Turn it off" } else { "Turn it on" }, do_("timers", &t, if on { "off" } else { "on" }), can), item("Look it up online", Act::Web, true)])
        } else if let Some(s) = self.lists.get("startup").and_then(|v| v.get("items")).and_then(Value::as_array).and_then(|l| l.iter().find(|r| s_of(at(r, "id")) == key)).cloned() {
            let on = yes(&s, "on");
            (s_of(at(&s, "name")), vec![item(if on { "Don't start it by itself" } else { "Start it by itself" }, do_("startup", &s, if on { "off" } else { "on" }), yes(&s, "canChange")), item("Look it up online", Act::Web, true)])
        } else { return };
        self.menu = Some(Menu { title: String::new(), items, x, y, at: usize::MAX, scroll: 0.0, target: Target { name, ..Target::default() } });
    }

    fn act(&mut self, act: Act, t: Target, ctx: &mut Ctx<Self>) {
        let pid = t.pid.to_string();
        self.menu = None;
        ctx.redraw();
        match act {
            Act::Expand(id) => if !self.open.remove(&id) { self.open.insert(id); },
            Act::End => self.end(t, ctx),
            Act::Tree => self.does("end-tree", &["end-tree", &pid], ctx),
            Act::Eco(on) => self.does("eco", &["eco", &pid, if on { "on" } else { "off" }], ctx),
            Act::Important => {
                let now = self.sample.as_ref().and_then(|s| if t.one { s.details.iter().find(|r| r.pid == t.pid).map(|r| r.nice).or_else(|| s.groups.iter().flat_map(|g| &g.children).find(|c| c.pid == t.pid).map(|c| c.nice)) } else { s.groups.iter().find(|g| g.id == t.group).map(|g| g.nice) }).unwrap_or(0);
                let is = |l: &str| l == match now { i32::MIN..=-11 => "high", -10..=-1 => "above", 0 => "normal", 1..=9 => "below", _ => "low" };
                let (x, y) = self.at.unwrap_or((300.0, 200.0));
                // (more than others get needs more than a person's own rights)
                let items = [("High", "high", false), ("Above normal", "above", false), ("Normal", "normal", true), ("Below normal", "below", true), ("Low", "low", true)].into_iter().map(|(n, l, can)| item(n, Act::Level(l), can).on(is(l))).collect();
                self.menu = Some(Menu { title: format!("How important {} is", t.name), items, x, y, at: usize::MAX, scroll: 0.0, target: t });
            }
            Act::Level(l) => self.does("priority", &["priority", &pid, l], ctx),
            Act::Cores => {
                let n = self.sample.as_ref().map_or(1, |s| s.cpu.logical);
                self.sheet = Some(Sheet { cores: vec![true; n], target: t.clone(), ..Sheet::new(Ask::Cores, format!("Which cores {} may use", t.name), "Until it closes.") });
            }
            Act::Limit => self.sheet = Some(Sheet { target: t.clone(), ..Sheet::new(Ask::Limit, format!("Limit {}", t.name), "It's slowed down and never closed for it. The limits go when it closes.") }),
            Act::Resume => self.does("resume", &["resume-group", &pid], ctx),
            Act::Suspend(on) => self.does("suspend", &[if on { "suspend" } else { "resume" }, &pid], ctx),
            Act::Keep(on) => { start(&["pkexec", dev::MEMORY, "checkpoint", &t.program, if on { "on" } else { "off" }]); self.say(&t.name, if on { format!("When memory runs out, {} is put to sleep instead of closed: nothing of it is lost. Resume it here to go on.", t.name) } else { format!("{} may be closed again when memory runs out.", t.name) }); }
            Act::Never => { start(&["pkexec", dev::MEMORY, "never", &t.program, "on"]); self.say(&t.name, format!("{} is on the list of what's never closed when memory runs out. The list is in Performance, Memory, Swap and settings.", t.name)); }
            Act::Details => { self.query = Editor::at_end(pid); self.go(Page::Details, ctx); }
            Act::Where => { if let Some(d) = std::path::Path::new(&t.path).parent() { start_own("brackhorn-files", &[&d.to_string_lossy()]); } }
            Act::Web => { let q: String = t.name.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect(); start(&["xdg-open", &format!("https://duckduckgo.com/?q={q}")]); }
            Act::Properties => self.properties(t),
            Act::Dump => {
                let to = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join(&t.name);
                self.say(&t.name, format!("It's written to your home folder, as {}.{}.", t.name, t.pid));
                self.does_cmd("dump", argv(&["gcore", "-o", &to.to_string_lossy(), &pid]), ctx);
            }
            Act::Column(k) => { let mut h = self.hidden(); if let Some(i) = h.iter().position(|x| x == k) { h.remove(i); } else { h.push(k.into()); } self.keep("hidden", json!(h)); }
            Act::Choose(k, v) => self.choose(&k, &v, ctx),
            Act::List(l, id, w) => self.list_does(l, &id, &w, ctx),
        }
    }

    fn choose(&mut self, k: &str, v: &str, ctx: &mut Ctx<Self>) {
        match k {
            "sheet.when" => if let Some(s) = &mut self.sheet { s.when = v.into(); },
            "service.starts" => if let Some(id) = self.sel.as_ref().and_then(|s| s.strip_prefix("s/")).map(str::to_string) { self.list_does("services", &id, v, ctx); },
            _ if k.starts_with("pref.") => {
                let name = &k[5..];
                self.keep(name, json!(match v { "on" => "true", "off" if name == "names" => "false", v => v }));
                if name == "speed" { self.asked.set(self.every(), self.want()); }
            }
            _ => { self.note = (String::new(), false); self.pick(k, v, ctx); }
        }
        ctx.redraw();
    }

    fn say(&mut self, title: &str, text: String) { self.sheet = Some(Sheet::new(Ask::Notice, title, text)); }

    /// One of the things the system's helper for tasks does.
    fn does(&mut self, what: &'static str, args: &[&str], ctx: &mut Ctx<Self>) { self.does_cmd(what, py("hearth-tasks", args), ctx) }

    fn does_cmd(&mut self, what: &'static str, cmd: Vec<String>, ctx: &mut Ctx<Self>) {
        if !self.busy.insert(what.into()) { return; }
        let (sender, test) = (ctx.sender(), self.test.is_some());
        std::thread::spawn(move || {
            let said = if test { dev::Said { ok: true, ..Default::default() } } else { dev::run(&cmd, 120) };
            let _ = sender.send(Box::new(move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| {
                a.busy.remove(what);
                if !said.ok { let why = said.why(); a.say("That didn't work", if why.is_empty() { "The system didn't say why.".into() } else { why }); }
                a.asked.now();
                a.load(ctx);
                ctx.redraw();
            }));
        });
    }

    fn list_does(&mut self, list: &'static str, id: &str, what: &str, ctx: &mut Ctx<Self>) {
        let key = if list == "startup" { "items" } else { list };
        let Some(r) = self.lists.get(list).and_then(|v| v.get(key)).and_then(Value::as_array).and_then(|l| l.iter().find(|r| s_of(at(r, "id")) == id)).cloned() else { return };
        let unit = s_of(at(&r, "unit"));
        match (list, what) {
            ("startup", w) => self.does("startup-set", &["startup-set", id, w], ctx),
            ("services", w) if s_of(at(&r, "group")) == "System" => { if may(&r).0 { self.does_cmd("service", argv(&["systemctl", w, &unit]), ctx); } }
            ("services", w) => self.does("service", &["service", &unit, w], ctx),
            (_, "run") => { let runs = s_of(at(&r, "runs")); self.does("service", &["service", &runs, "start"], ctx) }
            (_, "delete") => { let slug = unit.trim_start_matches("hearth-task-").trim_end_matches(".timer").to_string(); self.does("timer", &["task-delete", &slug], ctx) }
            (_, w) => self.does("timer", &["timer", &unit, w], ctx),
        }
        ctx.redraw();
    }

    // Ending.

    fn end(&mut self, t: Target, ctx: &mut Ctx<Self>) {
        if t.kept { return self.say(&t.name, format!("{} keeps the desktop going, or isn't yours, so it can't be ended here.", t.name)); }
        let pids = if t.one { vec![t.pid] } else { self.group(&t.group).map(|g| g.pids.clone()).unwrap_or_else(|| vec![t.pid]) };
        // An app is asked first, by its own first process: it closes what it started.
        if let Err(e) = signal(t.pid, false) { return self.say(&t.name, e); }
        self.sheet = Some(Sheet { pids, target: t.clone(), ..Sheet::new(Ask::Ending, format!("Ending {}", t.name), "It was asked to close.") });
        self.watch(12, ctx);
        ctx.redraw();
    }

    /// Looks every quarter of a second whether it has closed.
    fn watch(&mut self, left: u32, ctx: &mut Ctx<Self>) {
        ctx.after(Duration::from_millis(250), move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| {
            let Some(s) = a.sheet.as_mut().filter(|s| s.ask == Ask::Ending) else { return };
            if !alive(s.target.pid) {
                // What it left behind is asked too.
                let rest: Vec<i32> = s.pids.iter().copied().filter(|p| *p != s.target.pid && alive(*p)).collect();
                a.sheet = None;
                for p in rest { let _ = signal(p, false); }
                a.sel = None;
                a.asked.now();
                return ctx.redraw();
            }
            if left > 0 { return a.watch(left - 1, ctx); }
            s.ask = Ask::Stuck;
            s.title = format!("{} hasn't closed", s.target.name);
            s.text = "You can wait a bit longer, or end it anyway. What isn't saved in it is lost then.".into();
            ctx.redraw();
        });
    }

    fn properties(&mut self, t: Target) {
        let mut facts = vec![("Name".to_string(), t.name.clone()), ("PID".into(), t.pid.to_string())];
        if !t.path.is_empty() {
            facts.push(("Program".into(), t.path.clone()));
            if let Ok(m) = std::fs::metadata(&t.path) { facts.push(("Size".into(), words::size(m.len() as f64))); if let Ok(d) = m.modified().map(|d| d.duration_since(std::time::UNIX_EPOCH).unwrap_or_default()) { facts.push(("Changed".into(), words::when(d.as_secs() as i64))); } }
        }
        if let Some(g) = self.group(&t.group) { if !g.why.is_empty() { facts.push(("Part of".into(), "Brackhorn".into())); } facts.push(("Processes".into(), g.pids.len().to_string())); }
        let all = sample::scan(false);
        if let Some(p) = all.get(&t.pid) {
            facts.push(("Started by".into(), all.get(&p.ppid).map(|q| format!("{} ({})", apps::plain(&apps::name_of(q)), q.pid)).unwrap_or_else(|| p.ppid.to_string())));
            facts.push(("Started as".into(), p.cmd.join(" ")));
        }
        self.sheet = Some(Sheet { facts, target: t, ..Sheet::new(Ask::Properties, "Properties", "") });
    }

    // What's pressed.

    fn press(&mut self, d: Do, x: f32, y: f32, ctx: &mut Ctx<Self>) {
        ctx.redraw();
        match d {
            Do::Page(p) => self.go(p, ctx),
            Do::Tab(s) => { (self.settings, self.scroll) = (s, 0.0); self.note = (String::new(), false); self.fetch(true, ctx); }
            Do::Device(d) => { if self.device != d { (self.scroll, self.fan, self.note) = (0.0, None, (String::new(), false)); self.slides.clear(); if dev::own_net(self.device_kind(&d)) { self.settings = false; } } self.device = d.clone(); self.keep("device", json!(d)); self.fetch(true, ctx); }
            Do::Row(k) => { self.sel = Some(k); self.writing = false; }
            Do::Fold(k) => { self.sel = Some(k.clone()); if !self.open.remove(&k) { self.open.insert(k); } }
            Do::Sort(t, k, desc) => { let mut s = self.kept["sort"].clone(); if !s.is_object() { s = json!({}); } s[t] = json!({ "by": k, "desc": desc }); self.keep("sort", s); self.scroll = 0.0; }
            Do::Set(k, v) => { self.keep(k, v); (self.sel, self.scroll) = (None, 0.0); }
            Do::Pick(k, v) => self.choose(&k, &v, ctx),
            Do::Open(k, all, cur) => { let items = all.into_iter().map(|(v, n)| item(&n, Act::Choose(k.clone(), v.clone()), true).on(v == cur)).collect(); self.menu = Some(Menu { title: String::new(), items, x, y: y + 14.0, at: usize::MAX, scroll: 0.0, target: Target::default() }); }
            Do::Slide { .. } | Do::FanPoint(..) => {}
            Do::End => if let Some(t) = self.target() { self.end(t, ctx) },
            Do::Eco => if let Some(t) = self.target() { let on = !self.group(&t.group).is_some_and(|g| g.eco); self.act(Act::Eco(on), t, ctx) },
            Do::Where => if let Some(t) = self.target() { self.act(Act::Where, t, ctx) },
            Do::Run => self.sheet = Some(Sheet { fields: vec![("", Editor::new(String::new()), "Its name, as you'd type it")], ..Sheet::new(Ask::Run, "Run a program", "") }),
            Do::Columns => { let h = self.hidden(); let items = pages::DETAILS.iter().skip(1).map(|c| item(c.title, Act::Column(c.key), true).on(!h.iter().any(|x| x == c.key))).collect(); self.menu = Some(Menu { title: "Columns".into(), items, x, y: y + 14.0, at: usize::MAX, scroll: 0.0, target: Target::default() }); }
            Do::NewTask => self.sheet = Some(Sheet { fields: vec![("What it's called", Editor::new(String::new()), "Back up game saves"), ("What it runs", Editor::new(String::new()), "A program or a script"), ("At", Editor::new("3:00 AM".into()), "3:00 AM")], ..Sheet::new(Ask::NewTask, "New task", "Something the PC does by itself.") }),
            Do::ClearHistory => self.does("history", &["history-clear"], ctx),
            Do::NeverAdd => self.sheet = Some(Sheet { fields: vec![("", Editor::new(String::new()), "The program's name, like obs")], ..Sheet::new(Ask::Never, "Never close this one", "When memory runs out, something else is closed.") }),
            Do::List(l, id, w) => self.list_does(l, &id, &w, ctx),
            Do::Item(i) => if let Some(m) = self.menu.take() && let Some(it) = m.items.get(i) && it.can && let Some(a) = it.act.clone() {
                let columns = matches!(a, Act::Column(_));
                self.act(a, m.target.clone(), ctx);
                // Choosing columns goes on until it's left.
                if columns { let h = self.hidden(); self.menu = Some(Menu { items: m.items.iter().map(|x| Item { on: matches!(&x.act, Some(Act::Column(k)) if !h.iter().any(|y| y == k)), ..x.clone() }).collect(), ..m }); }
            },
            Do::Field(i) => if let Some(s) = &mut self.sheet { s.at = i; },
            Do::Core(i) => if let Some(s) = &mut self.sheet && let Some(c) = s.cores.get_mut(i) { *c = !*c; if !s.cores.contains(&true) { s.cores[i] = true; } },
            Do::No => self.sheet = None,
            Do::Wait => { if let Some(s) = &mut self.sheet { s.ask = Ask::Ending; s.title = format!("Ending {}", s.target.name); s.text = "It was asked to close.".into(); } self.watch(20, ctx); }
            Do::Force => if let Some(s) = self.sheet.take() { for p in s.pids { let _ = signal(p, true); } self.sel = None; self.asked.now(); },
            Do::Yes => self.yes(ctx),
        }
    }

    fn device_kind<'a>(&'a self, d: &'a str) -> &'a str { d.strip_prefix("net:").and_then(|n| self.sample.as_ref()?.nets.iter().find(|x| x.name == n)).map_or("", |n| n.kind.as_str()) }

    /// The question's answer.
    fn yes(&mut self, ctx: &mut Ctx<Self>) {
        let Some(s) = self.sheet.take() else { return };
        let pid = s.target.pid.to_string();
        let field = |i: usize| s.fields.get(i).map(|f| f.1.text.trim().to_string()).unwrap_or_default();
        match s.ask {
            Ask::Run => { let line = field(0); if !line.is_empty() { start(&["sh", "-c", &format!("exec {line}")]); } }
            Ask::Cores => { let l: Vec<String> = s.cores.iter().enumerate().filter(|c| *c.1).map(|c| c.0.to_string()).collect(); self.does("affinity", &["affinity", &pid, &l.join(",")], ctx); }
            Ask::Limit => { let n = self.sample.as_ref().map_or(1, |s| s.cpu.logical) as f32; self.does("limit", &["limit", &pid, &format!("{}", (s.cpu * n).round()), &format!("{}", (s.mem * 1024.0).round())], ctx); }
            Ask::Never => { self.never_close(&field(0)); }
            Ask::NewTask => {
                let when = if s.when == "daily" { at_time(&field(2)) } else { Some(s.when.clone()) };
                match when { Some(w) if !field(0).is_empty() && !field(1).is_empty() => self.does("timer", &["task-new", &field(0), &w, &field(1)], ctx), _ => self.sheet = Some(s) }
            }
            _ => {}
        }
        ctx.redraw();
    }

    fn can_yes(s: &Sheet) -> bool { let f = |i: usize| s.fields.get(i).is_some_and(|f| !f.1.text.trim().is_empty()); match s.ask { Ask::Run | Ask::Never => f(0), Ask::NewTask => f(0) && f(1) && (s.when != "daily" || at_time(&s.fields[2].1.text).is_some()), _ => true } }

    fn pulled(&mut self, x: f32, y: f32) {
        match self.pull.clone() {
            Some(Pull::Slide { key, x: left, w, from, to, step }) => {
                let v = from + (to - from) * ((x - left) / w).clamp(0.0, 1.0);
                let v = (((v - from) / step).round() * step + from).clamp(from, to);
                if key.starts_with("mem.") { self.slide_memory(&key, v); } else if let Some(s) = self.sheet.as_mut().filter(|_| key.starts_with("sheet.")) { if key == "sheet.cpu" { s.cpu = v; } else { s.mem = v; } } else { self.slides.insert(key, v); }
            }
            Some(Pull::Fan(i, r)) => { let mut p = self.curve(); if i > 0 && i + 1 < p.len() { p[i].1 = ui::fan_speed(r, y).clamp(p[i - 1].1, p[i + 1].1); self.fan = Some(p); } }
            None => {}
        }
    }

    fn let_go(&mut self, ctx: &mut Ctx<Self>) {
        match self.pull.take() {
            Some(Pull::Slide { key, .. }) if !key.starts_with("mem.") && !key.starts_with("sheet.") => if let Some(v) = self.slides.get(&key).copied() { self.note = (String::new(), false); self.pick(&key, &format!("{}", v.round() as i64), ctx); },
            Some(Pull::Fan(..)) => { let c = dev::curve_text(&self.curve()); self.pick("gpu.curve", &c, ctx); }
            _ => {}
        }
        ctx.redraw();
    }

    fn hold(&mut self) { self.scroll = self.scroll.clamp(0.0, (self.tall - self.room).max(0.0)); }
    fn top_hit(&self, x: f32, y: f32) -> Option<Do> { self.hits.iter().rev().find(|(r, _)| r.has(x, y)).map(|(_, d)| d.clone()) }

    fn beat(&mut self, n: u32, ctx: &mut Ctx<Self>) {
        if self.every() > 0 && n > 0 { self.fetch(n % 7 == 0, ctx); if n % 2 == 0 && self.menu.is_none() { self.load(ctx); } }
        ctx.after(Duration::from_secs(3), move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| a.beat(n.wrapping_add(1), ctx));
    }

    // Drawing what's over the page.

    fn draw_menu(&self, u: &mut Ui, w: f32, h: f32) {
        let Some(m) = &self.menu else { return };
        let p = u.p;
        let checks = m.items.iter().any(|i| i.on);
        let left = if checks { 36.0 } else { 18.0 };
        let wide = m.items.iter().map(|i| left + u.width(&i.name, 14.5, Weight::Regular) + if i.end.is_empty() { 18.0 } else { u.width(&i.end, 13.0, Weight::Regular) + 46.0 }).fold(u.width(&m.title, 13.0, Weight::Regular) + 36.0, f32::max).clamp(200.0, (w - 24.0).max(200.0));
        let each = |i: &Item| if i.act.is_none() { 11.0 } else { 33.0 };
        let all = m.items.iter().map(each).sum::<f32>() + 14.0 + if m.title.is_empty() { 0.0 } else { 28.0 };
        let tall = all.min(h - 24.0);
        let (x, y) = (m.x.min(w - wide - 12.0).max(12.0), m.y.min(h - tall - 12.0).max(12.0));
        u.clip = (0.0, h);
        u.hit(Rect::new(0.0, 0.0, w, h), Do::Item(usize::MAX));
        u.c.shadow(x, y, wide, tall, 12.0, 12.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        u.c.rounded_rect(x, y, wide, tall, 12.0, p.surface_container_high);
        u.c.rounded_rect_outline(x, y, wide, tall, 12.0, 1.0, p.outline_variant);
        u.hit(Rect::new(x, y, wide, tall), Do::Item(usize::MAX - 1));
        let mut iy = y + 7.0 - m.scroll;
        let shows = |iy: f32, h: f32| iy >= y + 2.0 && iy + h <= y + tall - 2.0;
        if !m.title.is_empty() { if shows(iy, 28.0) { u.plain(&m.title, x + 18.0, iy + 13.0, 13.0, p.on_surface_variant); } iy += 28.0; }
        for (n, i) in m.items.iter().enumerate() {
            let ih = each(i);
            if !shows(iy, ih) { iy += ih; continue; }
            if i.act.is_none() { u.rule(x + 7.0, iy + 5.0, wide - 14.0); iy += ih; continue; }
            let r = Rect::new(x + 7.0, iy, wide - 14.0, ih);
            if i.can && (u.hot(r) || m.at == n) { u.c.rounded_rect(r.x, r.y, r.w, r.h, 7.0, p.surface_container_highest.layer(p.on_surface, 0.05)); }
            let color = p.on_surface.with_alpha(if i.can { 1.0 } else { 0.4 });
            if i.on { u.text("✓", x + 21.0, r.middle(), 13.0, Weight::Medium, Align::Center, p.primary); }
            let t = u.fit(&i.name, 14.5, Weight::Regular, wide - left - 18.0);
            u.plain(&t, x + left, r.middle(), 14.5, color);
            u.text(&i.end, x + wide - 18.0, r.middle(), 13.0, Weight::Regular, Align::End, p.on_surface_variant);
            if i.can { u.hit(r, Do::Item(n)); }
            iy += ih;
        }
    }

    fn draw_sheet(&self, u: &mut Ui, w: f32, h: f32) {
        let Some(s) = &self.sheet else { return };
        let p = u.p;
        u.clip = (0.0, h);
        u.hits.clear();
        u.c.rounded_rect(0.0, 0.0, w, h, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.5));
        let sw = 540.0_f32.min(w - 32.0);
        let iw = sw - 52.0;
        let lines = if s.text.is_empty() { Vec::new() } else { Canvas::wrap(u.f, &s.text, 14.0, Weight::Regular, iw, 6) };
        let shown: Vec<usize> = (0..s.fields.len()).filter(|i| !(s.ask == Ask::NewTask && *i == 2 && s.when != "daily")).collect();
        let per = ((iw + 6.0) / 52.0).floor().max(1.0) as usize;
        let facts: Vec<(String, Vec<String>)> = s.facts.iter().map(|(k, v)| (k.clone(), Canvas::wrap(u.f, v, 14.0, Weight::Medium, iw - 112.0, 4))).collect();
        let mut tall = 62.0 + lines.len() as f32 * 19.0 + if lines.is_empty() { 0.0 } else { 12.0 } + shown.iter().map(|i| if s.fields[*i].0.is_empty() { 48.0 } else { 70.0 }).sum::<f32>() + 62.0;
        tall += s.cores.len().div_ceil(per) as f32 * 42.0 + if s.ask == Ask::Limit { 2.0 * ui::LINE + 8.0 } else { 0.0 } + if s.ask == Ask::NewTask { 58.0 } else { 0.0 } + facts.iter().map(|f| 12.0 + f.1.len().max(1) as f32 * 19.0).sum::<f32>();
        let (x, y) = ((w - sw) / 2.0, ((h - tall) / 2.0).max(8.0));
        u.c.shadow(x, y, sw, tall, 16.0, 14.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        u.c.rounded_rect(x, y, sw, tall, 16.0, p.surface_container_low);
        u.c.rounded_rect_outline(x, y, sw, tall, 16.0, 1.0, p.outline_variant);
        let ix = x + 26.0;
        let t = u.fit(&s.title, 19.0, Weight::Medium, iw);
        u.bold(&t, ix, y + 34.0, 19.0, p.on_surface);
        let mut iy = y + 62.0;
        for l in &lines { u.plain(l, ix, iy + 6.0, 14.0, p.on_surface_variant); iy += 19.0; }
        if !lines.is_empty() { iy += 12.0; }
        for i in shown {
            let (name, e, hint) = &s.fields[i];
            if !name.is_empty() { u.plain(name, ix, iy + 7.0, 13.5, p.on_surface_variant); iy += 22.0; }
            let r = Rect::new(ix, iy, iw, 36.0);
            if s.at == i { e.draw_at(u.c, u.f, p, ix, iy, iw); } else { u.c.rounded_rect(ix, iy, iw, 36.0, 18.0, p.surface_container_highest); u.plain(&e.text, ix + 16.0, iy + 18.0, 13.0, p.on_surface); }
            if e.text.is_empty() { u.plain(hint, ix + 19.0, iy + 18.0, 13.0, p.on_surface_variant); }
            u.hit(r, Do::Field(i));
            iy += 48.0;
        }
        for (i, on) in s.cores.iter().enumerate() {
            let r = Rect::new(ix + (i % per) as f32 * 52.0, iy + (i / per) as f32 * 42.0, 46.0, 36.0);
            let (bg, fg) = if *on { p.accent_fill() } else { (p.surface_container_highest, p.on_surface) };
            u.c.rounded_rect(r.x, r.y, r.w, r.h, 9.0, if u.hot(r) { bg.layer(fg, 0.1) } else { bg });
            u.text(&i.to_string(), r.x + 23.0, r.middle(), 14.5, Weight::Medium, Align::Center, fg);
            u.hit(r, Do::Core(i));
        }
        iy += s.cores.len().div_ceil(per) as f32 * 42.0;
        if s.ask == Ask::Limit {
            let most = self.sample.as_ref().map_or(16.0, |s| (s.mem.total as f64 / words::GIB) as f32).round().max(2.0);
            for (name, key, to, step, v, said) in [("Processor", "sheet.cpu", 100.0, 5.0, s.cpu, if s.cpu > 0.0 { format!("{}%", s.cpu.round()) } else { "No limit".into() }), ("Memory", "sheet.mem", most, 0.5, s.mem, if s.mem > 0.0 { format!("{} GB", s.mem) } else { "No limit".into() })] {
                let c = ui::Card { blocks: vec![dev::line(name, "", ui::Ctl::Slide(key.into(), 0.0, to, step, v, said))], ..Default::default() };
                // (without the card round it)
                u.bare(&c.blocks[0], ix, iy, iw);
                iy += ui::LINE;
            }
        }
        if s.ask == Ask::NewTask {
            u.plain("When", ix, iy + 22.0, 14.5, p.on_surface);
            let all: Vec<(String, String)> = [("daily", "Every day"), ("hourly", "Every hour"), ("every6h", "Every 6 hours"), ("signin", "When you sign in"), ("idle", "When nobody uses the PC"), ("battery", "When it goes on the battery")].iter().map(|(a, b)| (a.to_string(), b.to_string())).collect();
            u.drop(ix + iw, iy + 4.0, "sheet.when", &all, &s.when, true);
        }
        for (k, v) in &facts {
            u.rule(ix, iy, iw);
            u.plain(k, ix, iy + 16.0, 14.0, p.on_surface_variant);
            for (i, l) in v.iter().enumerate() { u.bold(l, ix + 112.0, iy + 16.0 + i as f32 * 19.0, 14.0, p.on_surface); }
            iy += 12.0 + v.len().max(1) as f32 * 19.0;
        }
        let by = y + tall - 54.0;
        let mut end = x + sw - 20.0;
        let buttons: Vec<(&str, Look, bool, Do)> = match s.ask {
            Ask::Notice | Ask::Properties => vec![("Good", Look::First, true, Do::No)],
            Ask::Ending => vec![("Hide this", Look::Plain, true, Do::No)],
            Ask::Stuck => vec![("End it anyway", Look::Bad, true, Do::Force), ("Wait", Look::Plain, true, Do::Wait), ("Leave it", Look::Plain, true, Do::No)],
            a => vec![(match a { Ask::Run => "Run it", Ask::NewTask => "Make it", Ask::Never => "Add it", _ => "Use this" }, Look::First, Self::can_yes(s), Do::Yes), ("Not now", Look::Plain, true, Do::No)],
        };
        for (n, look, can, d) in buttons { end -= u.button(end, by, true, n, look, can, d) + 8.0; }
    }

    fn rail(&self, u: &mut Ui, h: f32, w: f32) {
        let p = u.p;
        u.c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        u.c.rounded_rect(w - 1.0, 0.0, 1.0, h, 0.0, p.outline_variant.with_alpha(0.6));
        let each = ((h - 24.0) / 9.0).min(50.0);
        for (i, page) in Page::ALL.into_iter().enumerate() {
            let y = if page == Page::Settings { h - each - 8.0 } else { 12.0 + i as f32 * each };
            let r = Rect::new(10.0, y, w - 20.0, each - 8.0);
            let on = self.page == page;
            if on { u.c.rounded_rect(r.x, r.y, r.w, r.h, 10.0, p.primary_container); u.c.rounded_rect(r.x + 3.0, r.y, r.w - 3.0, r.h, 9.0, p.secondary_container); } else if u.hot(r) { u.c.rounded_rect(r.x, r.y, r.w, r.h, 10.0, p.on_surface.with_alpha(0.07)); }
            let k = if on { p.on_secondary_container } else { p.on_surface_variant };
            sign(u.c, page, r.x + 22.0, r.middle(), k);
            if w > 100.0 { u.text(page.name(), r.x + 46.0, r.middle(), 14.5, Weight::Medium, Align::Start, k); }
            u.hit(r, Do::Page(page));
        }
        // What a sign is for, beside it.
        if w < 100.0 && let Some(Do::Page(pg)) = self.at.and_then(|(x, y)| u.hits.iter().rev().find(|(r, _)| r.has(x, y)).map(|h| h.1.clone())) && self.menu.is_none() && self.sheet.is_none() {
            let y = u.hits.iter().find(|(_, d)| *d == Do::Page(pg)).map_or(0.0, |(r, _)| r.middle());
            if self.at.is_some_and(|a| a.0 < w) { let tw = u.width(pg.name(), 13.0, Weight::Regular) + 22.0; u.c.rounded_rect(w + 6.0, y - 14.0, tw, 28.0, 7.0, p.surface_container_highest); u.plain(pg.name(), w + 17.0, y, 13.0, p.on_surface); }
        }
    }
}

/// When each timer goes off, as it was set.
fn calendars(v: &mut Value) {
    let Some(rows) = v.get_mut("timers").and_then(Value::as_array_mut) else { return };
    for scope in ["user", "system"] {
        let units: Vec<String> = rows.iter().filter(|r| s_of(at(r, "scope")) == scope && r.get("calendar").is_none()).map(|r| s_of(at(r, "unit"))).filter(|u| !u.is_empty()).collect();
        if units.is_empty() { continue; }
        let mut cmd = argv(&["systemctl"]);
        if scope == "user" { cmd.push("--user".into()); }
        cmd.extend(argv(&["show", "-p", "Id", "-p", "TimersCalendar"]));
        cmd.extend(units);
        let found = set_for(&dev::run(&cmd, 10).out);
        for r in rows.iter_mut().filter(|r| s_of(at(r, "scope")) == scope) { if let Some(c) = found.get(&s_of(at(r, "unit"))) { r["calendar"] = json!(c); } }
    }
}

/// `TimersCalendar={ OnCalendar=*-*-* 03:00:00 ; next_elapse=… }` for each Id.
fn set_for(text: &str) -> HashMap<String, String> {
    text.split("\n\n").filter_map(|b| {
        let get = |k: &str| b.lines().find_map(|l| l.strip_prefix(k));
        Some((get("Id=")?.to_string(), get("TimersCalendar=")?.split_once("OnCalendar=")?.1.split(" ;").next()?.trim().to_string()))
    }).collect()
}

fn sign(c: &mut Canvas, page: Page, x: f32, y: f32, k: Color) {
    let mut lines = |all: &[[f32; 4]]| for l in all { c.line(x + l[0], y + l[1], x + l[2], y + l[3], 1.7, k); };
    match page {
        Page::Processes => lines(&[[-8.0, -5.5, 8.0, -5.5], [-8.0, 0.0, 8.0, 0.0], [-8.0, 5.5, 8.0, 5.5]]),
        Page::Performance => lines(&[[-9.0, 1.0, -5.0, 1.0], [-5.0, 1.0, -2.0, -8.0], [-2.0, -8.0, 2.0, 8.0], [2.0, 8.0, 5.0, 1.0], [5.0, 1.0, 9.0, 1.0]]),
        Page::History => { lines(&[[0.0, -5.0, 0.0, 0.5], [0.0, 0.5, 4.0, 2.5]]); c.rounded_rect_outline(x - 9.0, y - 9.0, 18.0, 18.0, 9.0, 1.7, k); }
        Page::Startup => lines(&[[1.5, -9.0, -7.0, 2.0], [-7.0, 2.0, -0.5, 2.0], [-0.5, 2.0, -1.5, 9.0], [-1.5, 9.0, 7.0, -2.0], [7.0, -2.0, 0.5, -2.0], [0.5, -2.0, 1.5, -9.0]]),
        Page::Users => {
            c.rounded_rect_outline(x - 4.0, y - 8.5, 8.0, 8.0, 4.0, 1.7, k);
            let mut p = tiny_skia::PathBuilder::new();
            p.move_to(x - 7.0, y + 8.5); p.cubic_to(x - 7.0, y + 1.0, x + 7.0, y + 1.0, x + 7.0, y + 8.5);
            if let Some(p) = p.finish() { c.stroke_path(&p, 1.7, k); }
        }
        Page::Details => { lines(&[[-4.0, -5.5, 8.5, -5.5], [-4.0, 0.0, 8.5, 0.0], [-4.0, 5.5, 8.5, 5.5]]); for dy in [-5.5, 0.0, 5.5] { c.circle(x - 8.0, y + dy, 1.2, k); } }
        Page::Services => { for i in 0..8 { let a = i as f32 * std::f32::consts::FRAC_PI_4; c.line(x + a.cos() * 6.0, y + a.sin() * 6.0, x + a.cos() * 9.0, y + a.sin() * 9.0, 1.7, k); } c.rounded_rect_outline(x - 3.2, y - 3.2, 6.4, 6.4, 3.2, 1.7, k); }
        Page::Tasks => { lines(&[[-8.0, -2.5, 8.0, -2.5], [-4.0, -9.0, -4.0, -5.5], [4.0, -9.0, 4.0, -5.5]]); c.rounded_rect_outline(x - 8.5, y - 7.0, 17.0, 15.5, 3.0, 1.7, k); }
        Page::Settings => c.symbol(Symbol::Settings, x, y, 19.0, k),
    }
}

impl App for Tasks {
    fn app_id(&self) -> &'static str { "brackhorn-monitor" }
    fn title(&self) -> String { "Task Manager".into() }
    fn initial_size(&self) -> (u32, u32) { (1580, 912) }
    fn initial_size_within(&self, bounds: Option<(u32, u32)>, _: f32) -> (u32, u32) { let (w, h) = self.initial_size(); bounds.map_or((1180, 760), |b| (w.min((b.0 as f32 * 0.86) as u32).max(720), h.min((b.1 as f32 * 0.88) as u32).max(460))) }
    fn min_size(&self) -> (u32, u32) { (720, 440) }
    fn palette_changed(&mut self, p: AppPalette) { self.palette = p; }

    fn title_field(&self) -> Option<(&Editor, &str, bool)> { Some((&self.query, match self.page { Page::Processes | Page::Details => "Type a name, who made it or a PID", Page::Startup | Page::Services | Page::Tasks => "Search what starts and runs", Page::History => "Search the apps", Page::Users => "Search the people", _ => "Search what runs" }, self.writing && self.sheet.is_none())) }
    fn title_field_pressed(&mut self, clear: bool, _: &mut Ctx<Self>) { if clear { self.query = Editor::new(String::new()); self.scroll = 0.0; } self.writing = true; self.menu = None; }

    fn started(&mut self, ctx: &mut Ctx<Self>) {
        self.asked.set(self.every(), self.want());
        let sender = ctx.sender();
        sample::run(self.asked.clone(), move |s| sender.send(Box::new(move |a: &mut Tasks, ctx: &mut Ctx<Tasks>| {
            a.hist.take(&s);
            a.sample = Some(s);
            // (nothing is drawn while nobody can see it)
            if !ctx.hidden { ctx.redraw(); }
        })).is_ok());
        self.load(ctx);
        self.fetch(true, ctx);
        self.beat(0, ctx);
    }

    fn resized(&mut self, _: &mut Ctx<Self>) { self.menu = None; }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (p, f, w, h) = (self.palette.clone(), self.fonts.clone(), ctx.width, ctx.height);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        let over = self.menu.is_some() || self.sheet.is_some();
        let mut u = Ui { c, f: &f, p: &p, at: if over { None } else { self.at }, hits: Vec::new(), focus: self.focus.clone(), clip: (0.0, h) };
        let rail = if self.pref("names") == "true" && w > 1000.0 { 204.0 } else { 64.0 };
        // (what's scrolled past the end is held back before it's drawn)
        self.hold();
        let out = pages::page(&mut u, self, Rect::new(rail, 0.0, w - rail, h));
        if out.tall > out.room + 1.0 {
            let (top, bar) = (h - out.room, (out.room * out.room / out.tall).max(36.0));
            u.c.rounded_rect(w - 8.0, top + 2.0 + (out.room - bar - 4.0) * (self.scroll / (out.tall - out.room)).clamp(0.0, 1.0), 4.0, bar, 2.0, p.outline.with_alpha(0.6));
        }
        u.clip = (0.0, h);
        self.rail(&mut u, h, rail);
        if over { u.at = self.at; u.focus = self.focus.clone(); }
        if self.sheet.is_some() { u.at = if self.menu.is_some() { None } else { self.at }; self.draw_sheet(&mut u, w, h); u.at = self.at; }
        self.draw_menu(&mut u, w, h);
        let hits = std::mem::take(&mut u.hits);
        (self.hits, self.rows, self.tall, self.room) = (hits, out.rows, out.tall, out.room);
        let before = self.scroll;
        self.hold();
        // (a page that got shorter is drawn again where it ends)
        if (before - self.scroll).abs() > 0.5 { self.scroll = self.scroll.max(0.0); }
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        match ev {
            Pointer::Motion { x, y } => { self.at = Some((x, y)); if self.pull.is_some() { self.pulled(x, y); } }
            Pointer::Leave => self.at = None,
            Pointer::Press { x, y, button: BTN_LEFT } => {
                (self.at, self.focus) = (Some((x, y)), None);
                let d = self.top_hit(x, y);
                if self.menu.is_some() { match d { Some(Do::Item(i)) if i < usize::MAX - 1 => self.pressed = d, Some(Do::Item(i)) if i == usize::MAX - 1 => {} _ => self.menu = None } return ctx.redraw(); }
                self.writing = false;
                match d {
                    Some(Do::Slide { key, x: sx, w, from, to, step }) => { self.pull = Some(Pull::Slide { key, x: sx, w, from, to, step }); self.pulled(x, y); }
                    Some(Do::FanPoint(i, r)) => { self.fan = Some(self.curve()); self.pull = Some(Pull::Fan(i, r)); }
                    d => self.pressed = d,
                }
            }
            Pointer::Release { x, y, button: BTN_LEFT } => {
                self.at = Some((x, y));
                if self.pull.is_some() { return self.let_go(ctx); }
                let up = self.top_hit(x, y);
                if let Some(d) = self.pressed.take().filter(|d| Some(d) == up.as_ref()) { self.press(d, x, y, ctx); }
            }
            Pointer::Press { x, y, button: BTN_RIGHT } if self.sheet.is_none() => { self.menu = None; self.at = Some((x, y)); let row = self.hits.iter().rev().find_map(|(r, d)| match d { Do::Row(k) if r.has(x, y) => Some(k.clone()), _ => None }); if let Some(k) = row { self.row_menu(&k, x, y); } }
            Pointer::Scroll { x, dy, .. } => {
                if let Some(m) = &mut self.menu { let tall: f32 = m.items.iter().map(|i| if i.act.is_none() { 11.0 } else { 33.0 }).sum::<f32>() + 42.0; m.scroll = (m.scroll + dy).clamp(0.0, (tall - ctx.height + 24.0).max(0.0)); }
                else if self.sheet.is_some() {}
                else if self.page == Page::Performance && x < 64.0 + 290.0 && ctx.width > 960.0 { self.side = (self.side + dy).max(0.0).min((self.sample.as_ref().map_or(0, |s| 3 + s.disks.len() + s.nets.len() + s.gpus.len()) as f32 * 68.0 + 24.0 - ctx.height).max(0.0)); }
                else { self.scroll += dy; self.hold(); }
            }
            _ => return,
        }
        ctx.redraw();
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let (ctrl, shift) = (ctx.modifiers.ctrl, ctx.modifiers.shift);
        ctx.redraw();
        let text = e.utf8.as_deref().filter(|t| !ctrl && !ctx.modifiers.alt && !t.is_empty() && !t.chars().any(char::is_control));
        if let Some(m) = &mut self.menu {
            let n = m.items.len();
            let step = |from: usize, by: usize, items: &[Item]| (1..=n).map(|i| (from + i * by) % n).find(|i| items[*i].can);
            match e.keysym {
                Keysym::Escape | Keysym::Left => self.menu = None,
                Keysym::Down => m.at = step(if m.at == usize::MAX { n - 1 } else { m.at }, 1, &m.items).unwrap_or(0),
                Keysym::Up => m.at = step(if m.at == usize::MAX { 0 } else { m.at }, n - 1, &m.items).unwrap_or(0),
                Keysym::Return | Keysym::KP_Enter | Keysym::space | Keysym::Right if m.at < n => { let i = m.at; self.press(Do::Item(i), m_x(self.menu.as_ref()), m_y(self.menu.as_ref()), ctx); }
                _ => {}
            }
            return;
        }
        if let Some(s) = &mut self.sheet {
            match e.keysym {
                Keysym::Escape => self.sheet = None,
                Keysym::Tab | Keysym::ISO_Left_Tab if s.fields.len() > 1 => { let n = if s.ask == Ask::NewTask && s.when != "daily" { 2 } else { s.fields.len() }; s.at = (s.at + if shift || e.keysym == Keysym::ISO_Left_Tab { n - 1 } else { 1 }) % n; }
                Keysym::Return | Keysym::KP_Enter => match s.ask { Ask::Notice | Ask::Properties | Ask::Ending => self.sheet = None, Ask::Stuck => self.press(Do::Wait, 0.0, 0.0, ctx), _ => if Self::can_yes(s) { self.yes(ctx) } },
                Keysym::v if ctrl => ctx.request_paste(),
                k => { let at = s.at; if let Some(f) = s.fields.get_mut(at) { if let Some(t) = text { f.1.insert(t); } else { f.1.key(k, ctrl, shift); } } }
            }
            return;
        }
        let i = Page::ALL.iter().position(|p| *p == self.page).unwrap_or(0);
        match e.keysym {
            Keysym::f | Keysym::F if ctrl => return self.writing = true,
            Keysym::v if ctrl => { self.writing = true; return ctx.request_paste(); }
            Keysym::Down | Keysym::Page_Down if ctrl => return self.go(Page::ALL[(i + 1).min(8)], ctx),
            Keysym::Up | Keysym::Page_Up if ctrl => return self.go(Page::ALL[i.saturating_sub(1)], ctx),
            Keysym::F5 => { self.asked.now(); self.load(ctx); return self.fetch(true, ctx); }
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                self.writing = false;
                let all: Vec<&Do> = self.hits.iter().map(|h| &h.1).filter(|d| !matches!(d, Do::Row(_) | Do::Fold(_) | Do::Slide { .. } | Do::FanPoint(..))).collect();
                if all.is_empty() { return; }
                let at = self.focus.as_ref().and_then(|f| all.iter().position(|d| *d == f));
                let back = shift || e.keysym == Keysym::ISO_Left_Tab;
                self.focus = Some(all[match at { Some(i) if back => (i + all.len() - 1) % all.len(), Some(i) => (i + 1) % all.len(), None => 0 }].clone());
                return;
            }
            Keysym::Return | Keysym::KP_Enter if self.focus.is_some() => { let d = self.focus.clone().unwrap(); let (x, y) = self.hits.iter().find(|h| h.1 == d).map_or((0.0, 0.0), |h| (h.0.x, h.0.middle())); return self.press(d, x, y, ctx); }
            Keysym::Escape => {
                if self.focus.take().is_some() { return; }
                if self.writing || !self.query.text.is_empty() { self.writing = false; self.query = Editor::new(String::new()); return; }
                if self.sel.take().is_none() { ctx.close(); }
                return;
            }
            Keysym::Down | Keysym::Up | Keysym::Page_Down | Keysym::Page_Up => {
                self.writing = false;
                if self.rows.is_empty() { self.scroll += match e.keysym { Keysym::Down => 80.0, Keysym::Up => -80.0, Keysym::Page_Down => self.room * 0.9, _ => -self.room * 0.9 }; return self.hold(); }
                let n = self.rows.len() as i64;
                let at = self.sel.as_ref().and_then(|k| self.rows.iter().position(|r| r.0 == *k)).map(|i| i as i64);
                let by = match e.keysym { Keysym::Down => 1, Keysym::Up => -1, Keysym::Page_Down => 12, _ => -12 };
                let (k, y, h) = self.rows[at.map_or(0, |i| (i + by).clamp(0, n - 1)) as usize].clone();
                self.sel = Some(k);
                if y < self.scroll { self.scroll = y; } else if y + h > self.scroll + self.room { self.scroll = y + h - self.room; }
                return;
            }
            Keysym::Right | Keysym::Left if self.page == Page::Processes && !self.writing => { if let Some(k) = self.sel.clone().filter(|k| !k.contains('/')) { if e.keysym == Keysym::Right { self.open.insert(k); } else { self.open.remove(&k); } } return; }
            Keysym::Delete if !self.writing && matches!(self.page, Page::Processes | Page::Details) => return self.press(Do::End, 0.0, 0.0, ctx),
            Keysym::Menu => { if let Some(k) = self.sel.clone() { let y = self.rows.iter().find(|r| r.0 == k).map_or(200.0, |r| ctx.height - self.room + r.1 - self.scroll); self.row_menu(&k, 200.0, y + 20.0); } return; }
            Keysym::space if !self.writing => { if let Some(d) = self.focus.clone() { return self.press(d, 0.0, 0.0, ctx); } return; }
            _ => {}
        }
        // Writing anywhere searches.
        if let Some(t) = text { self.writing = true; self.query.insert(t); self.scroll = 0.0; if matches!(self.page, Page::Performance | Page::Settings) { self.go(Page::Processes, ctx); } }
        else if self.writing { self.query.key(e.keysym, ctrl, shift); self.scroll = 0.0; }
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) {
        if let Some(s) = &mut self.sheet { let at = s.at; if let Some(f) = s.fields.get_mut(at) { f.1.insert(text.trim()); } } else if self.writing { self.query.insert(text.trim()); if matches!(self.page, Page::Performance | Page::Settings) { self.go(Page::Processes, ctx); } }
        ctx.redraw();
    }
}

fn m_x(m: Option<&Menu>) -> f32 { m.map_or(0.0, |m| m.x) }
fn m_y(m: Option<&Menu>) -> f32 { m.map_or(0.0, |m| m.y) }

fn main() { brackhorn_app::run(Tasks::new(AppPalette::load(), brackhorn_app::fonts())); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_as_people_write_them() {
        for (t, is) in [("3:00 AM", Some("daily@03:00")), ("3 pm", Some("daily@15:00")), ("12:30 am", Some("daily@00:30")), ("12 PM", Some("daily@12:00")), ("21:05", Some("daily@21:05")), ("25:00", None), ("13 pm", None), ("", None), ("soon", None)] { assert_eq!(at_time(t).as_deref(), is, "{t}"); }
    }

    #[test]
    fn when_timers_are_set_for() {
        let t = "Id=backup.timer\nTimersCalendar={ OnCalendar=*-*-* 03:00:00 ; next_elapse=Thu 2026-12-31 03:00:00 CST }\n\nId=other.timer\nTimersCalendar=\n";
        let f = set_for(t);
        assert_eq!((f.get("backup.timer").map(String::as_str), f.len()), (Some("*-*-* 03:00:00"), 1));
    }

    #[test]
    fn only_what_may_end_ends() {
        assert!(signal(1, false).is_err() && signal(std::process::id() as i32, false).is_err());
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as i32;
        assert!(alive(pid));
        signal(pid, false).unwrap();
        let _ = child.wait();
        assert!(!alive(pid) && signal(pid, false).is_err());
    }

    #[test]
    fn what_keeps_the_pc_going_stays_on() {
        let s = |unit: &str, can: bool, group: &str| json!({ "unit": unit, "canChange": can, "group": group });
        assert!(may(&s("bluetooth.service", false, "System")).0 && may(&s("mine.service", true, "Yours")).0);
        for u in ["dbus-broker.service", "greetd.service", "systemd-logind.service", "NetworkManager.service"] { assert!(!may(&s(u, false, "System")).0, "{u}"); }
        assert!(!may(&s("odd.service", false, "Yours")).0);
    }
}
