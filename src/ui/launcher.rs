//! The start menu: your folders, everything there is by name, tiles in groups, and what was opened lately. Typing finds apps, settings, files
//! and the answer to a sum.

use std::{collections::HashMap, path::PathBuf, sync::{Arc, mpsc}, time::{Duration, Instant}};

use resvg::tiny_skia::Pixmap;
use smithay::{
    backend::renderer::gles::GlesRenderer,
    input::keyboard::{Keysym, ModifiersState},
    utils::{Logical, Point, Rectangle, Size},
};

use crate::{config::{self, Edge}, render::BrackhornElement, theme::Color, start::{self, Big, Change, Group, Late, LateOf, Look, News, Start, Tile, known_by}};
use super::{
    Hit, Layer, bar::beside, Ui, apps,
    canvas::{Align, Canvas, Symbol, Weight},
    hash_of, rk,
};

const ROW: f32 = 40.0;
const LETTER: f32 = 31.0;
const HEAD: f32 = 28.0;
const TILE_H: f32 = 104.0;
const GAP: f32 = 9.0;
const LATE_H: f32 = 54.0;
/// The field everything typed goes in, with the line under it.
const TOP: f32 = 71.0;
const PLACE: f32 = 42.0;
/// A short rise out of the bar with a fade.
const ANIM: Duration = Duration::from_millis(250);
const ANIM_OUT: Duration = Duration::from_millis(150);

type R = (f32, f32, f32, f32);
fn within(r: R, x: f32, y: f32) -> bool { x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3 }

/// Something in the start menu that can be pressed.
#[derive(Debug, Clone, PartialEq)]
pub enum Spot {
    /// The nth of `places`.
    Place(usize),
    Power,
    /// Turns the PC off at once, as it says.
    ShutDown,
    /// Who's signed in.
    Person,
    /// Everything there is in place of what's pinned, and back.
    Everything,
    Search,
    /// An app in the list, by its place in `Ui::apps`; the same app among what's new, and in an open folder, are spots of their own.
    App(usize),
    New(usize),
    Inside(usize),
    /// The nth tile of the nth group.
    Tile(usize, usize),
    /// Takes that tile off.
    Off(usize, usize),
    /// A group's name.
    Name(usize),
    AddGroup,
    Edit,
    /// Back out of an open folder.
    Back,
    Sort,
    More,
    Late(usize),
    Found(usize),
    /// The arrow beside an app that can do more than open.
    Jump(Box<Spot>),
    /// What plays: pause it, or the next one.
    Song(&'static str),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Found { Sum(String), App(usize), Page(usize), File(PathBuf) }

/// What plays, for the music tile.
#[derive(Debug, Clone, Default)]
pub struct Song { pub title: String, pub playing: bool, pub art: Option<Arc<Pixmap>> }

/// One of the person's folders, or This PC or Settings.
#[derive(Debug, Clone, PartialEq)]
pub enum Place { Folder(Option<PathBuf>), Computer, Settings, Page(&'static str), App(String) }

/// A piece of one of the parts that scroll, where it is in that part.
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Head(String),
    /// Words at the right of a heading.
    Side(String, Spot),
    Letter(char),
    App(usize, bool),
    Tile(usize, usize),
    Inside(usize),
    Late(usize),
    Found(usize),
    Says(String),
    Add,
    Name(usize),
    Back(String),
}

impl Piece {
    fn spot(&self) -> Option<Spot> {
        Some(match self {
            Piece::Side(_, s) => s.clone(),
            Piece::App(i, false) => Spot::App(*i),
            Piece::App(i, true) => Spot::New(*i),
            Piece::Tile(g, t) => Spot::Tile(*g, *t),
            Piece::Inside(i) => Spot::Inside(*i),
            Piece::Late(i) => Spot::Late(*i),
            Piece::Found(i) => Spot::Found(*i),
            Piece::Add => Spot::AddGroup,
            Piece::Name(g) => Spot::Name(*g),
            Piece::Back(_) => Spot::Back,
            Piece::Head(_) | Piece::Letter(_) | Piece::Says(_) => return None,
        })
    }
}

/// The parts that scroll, each by itself: the list, the tiles, and what was found in place of both.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Part { List, Tiles, Found }

/// Where the parts are in a menu of this size. `up` is how far the picture stands out above the rest (Glass).
#[derive(Debug, Clone, Copy)]
struct Lay { w: f32, h: f32, look: Look, rail: f32, list: f32, up: f32 }

const FOOT: f32 = 68.0;
/// How far Glass's picture stands out, and how wide its white half is.
const OUT: f32 = 54.0;
const WHITE: f32 = 317.0;

impl Lay {
    fn of(w: f32, h: f32, start: &Start) -> Lay {
        let all = |rail, list, up| Lay { w, h, look: start.look, rail, list, up };
        match start.look {
            // (a small screen gets the small one's shape whatever is chosen)
            Look::Lumen if start.size == Big::Small || w < 900.0 => all(48.0, (w * 0.33).clamp(150.0, 240.0), 0.0),
            Look::Lumen => all(186.0, 280.0, 0.0),
            Look::Eleven => all(0.0, 0.0, 0.0),
            Look::Glass => all(0.0, WHITE.min(w * 0.58), OUT),
        }
    }
    fn search(&self) -> R {
        match self.look {
            Look::Lumen => (self.rail + 20.0, 16.0, (self.w - self.rail - 40.0).min(1000.0), 42.0),
            Look::Eleven => (34.0, 28.0, self.w - 68.0, 42.0),
            Look::Glass => (20.0, self.h - 57.0, self.list - 22.0, 36.0),
        }
    }
    fn part(&self, p: Part) -> R {
        match self.look {
            Look::Lumen => {
                let h = self.h - TOP;
                match p {
                    Part::List => (self.rail, TOP, self.list, h),
                    Part::Tiles => (self.rail + self.list, TOP, self.w - self.rail - self.list, h),
                    Part::Found => (self.rail, TOP, self.w - self.rail, h),
                }
            }
            Look::Eleven => (0.0, 84.0, self.w, self.h - 84.0 - FOOT),
            Look::Glass => (14.0, self.up + 15.0, self.list - 10.0, self.h - self.up - 15.0 - 102.0),
        }
    }
    /// Glass's picture.
    fn portrait(&self) -> R { (self.list + (self.w - self.list) / 2.0 - 56.0, 0.0, 112.0, 112.0) }
}

#[derive(Default)]
pub struct Launcher {
    open: bool,
    anim: super::Tween,
    pub query: String,
    /// Where the keyboard is.
    pub at: Option<Spot>,
    scroll: HashMap<u8, f32>,
    /// Counts up with every change, so it's drawn again.
    turn: u64,
    places: Vec<(Symbol, String, Place)>,
    /// Before which of them a line is drawn (Glass).
    rules: Vec<usize>,
    everything: bool,
    person: String,
    new: Vec<usize>,
    list: Vec<usize>,
    pub late: Vec<Late>,
    all_late: bool,
    pub found: Vec<Found>,
    files: Option<(Instant, Arc<Vec<PathBuf>>)>,
    news: Option<mpsc::Receiver<News>>,
    pub edit: bool,
    /// The group whose name is being typed.
    naming: Option<(usize, String)>,
    folder: Option<String>,
    /// A tile that's held while they're being changed.
    held: Option<String>,
    pub weather: Option<start::Weather>,
}

/// What a key asks for.
pub enum Act { None, Close, Press(Spot), Change(Change) }

impl Launcher {
    pub fn is_open(&self) -> bool { self.open }
    pub fn visible(&self) -> bool { self.open || self.anim.value() > 0.001 }
    pub fn animating(&self) -> bool { self.anim.animating() }
    /// 0 hidden … 1 fully open; reverses smoothly if toggled mid-way.
    pub fn progress(&self) -> f64 { self.anim.value() }

    pub fn close(&mut self) {
        if self.open {
            self.open = false;
            self.held = None;
            self.anim.retarget(0.0, ANIM_OUT, super::Curve::FLUENT_ACCELERATE);
        }
    }

    pub fn touch(&mut self) { self.turn += 1; }
    pub fn place(&self, i: usize) -> Option<Place> { self.places.get(i).map(|p| p.2.clone()) }
    fn scrolled(&self, p: Part) -> f32 { self.scroll.get(&(p as u8)).copied().unwrap_or(0.0) }

    pub fn show_all_late(&mut self) { self.all_late = !self.all_late; self.touch(); }
    pub fn open_folder(&mut self, name: Option<String>) { self.folder = name; self.at = None; self.scroll.remove(&(Part::Tiles as u8)); self.touch(); }
    /// Out of a folder, or back to what's pinned.
    pub fn back(&mut self) { if self.folder.is_some() { self.open_folder(None); } else { self.show_everything(false); } }
    pub fn everything_shown(&self) -> bool { self.everything }
    pub fn show_everything(&mut self, on: bool) { self.everything = on; self.folder = None; self.at = None; self.scroll.clear(); self.touch(); }
    pub fn start_naming(&mut self, g: usize, name: String) { self.naming = Some((g, name)); self.touch(); }
    pub fn take_name(&mut self) -> Option<Change> { self.touch(); self.naming.take().map(|(g, n)| Change::Name(g, n)) }
    pub fn hold(&mut self, what: String) { self.held = Some(what); self.touch(); }
    pub fn let_go(&mut self) -> Option<String> { let held = self.held.take(); if held.is_some() { self.touch(); } held }

    /// What's found for what's typed, the surest first.
    fn search(&mut self, apps: &[apps::App]) {
        self.scroll.remove(&(Part::Found as u8));
        self.found.clear();
        let typed = self.query.trim().to_string();
        if !typed.is_empty() {
            self.found.extend(start::sum(&typed).map(Found::Sum));
            let mut scored: Vec<(u32, usize)> = apps.iter().enumerate().filter_map(|(i, a)| apps::match_score(a, &typed).map(|s| (s, i))).collect();
            scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
            self.found.extend(scored.into_iter().take(8).map(|(_, i)| Found::App(i)));
            self.found.extend(start::find_pages(&typed).into_iter().map(Found::Page));
            if let Some((_, files)) = &self.files { self.found.extend(start::find_files(files, &typed, 8).into_iter().cloned().map(Found::File)); }
        }
        // Typing stands on the best one, so Enter opens it.
        self.at = (!self.found.is_empty()).then_some(Spot::Found(0));
        self.touch();
    }

    /// What the other thread found since. True when there's something else to show.
    pub fn tend(&mut self, apps: &[apps::App]) -> bool {
        let mut some = false;
        while let Some(got) = self.news.as_ref().map(|n| n.try_recv()) {
            match got {
                Ok(News::Lately(l)) => { some |= self.late != l; self.late = l; }
                Ok(News::Files(f)) => {
                    self.files = Some((Instant::now(), Arc::new(f)));
                    if self.open && !self.query.is_empty() { let at = self.at.take(); self.search(apps); self.at = at.or(self.at.take()); some = true; }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => { self.news = None; break; }
            }
        }
        if some { self.touch(); }
        some && self.open
    }
}

/// The start menu's rect relative to the output: in the corner where the bar starts, a little away from it, or the whole screen beside the bar.
/// Eleven's is in the middle; Glass's has one size, with its picture's room above it.
pub fn card_rect(output: Rectangle<i32, Logical>, edge: Edge, start: &Start) -> Rectangle<i32, Logical> {
    let free = beside(output, edge);
    if start.size == Big::Whole && start.look == Look::Lumen { return free; }
    let away = if start.look == Look::Eleven { 14 } else { 8 };
    let (w, h) = match (start.look, start.size) {
        (Look::Lumen, Big::Small) => (720, 640),
        (Look::Lumen, _) => (1120, 690),
        (Look::Eleven, Big::Small) => (600, 560),
        (Look::Eleven, Big::Big) => (720, 690),
        (Look::Eleven, Big::Whole) => (1000, 860),
        (Look::Glass, _) => (556, 669 + OUT as i32),
    };
    let (w, h) = (w.min(free.size.w - away * 2), h.min(free.size.h - away * 2));
    let middle = start.look == Look::Eleven && matches!(edge, Edge::Bottom | Edge::Top);
    let x = if middle { free.loc.x + (free.size.w - w) / 2 } else if edge == Edge::Right { free.loc.x + free.size.w - w - away } else { free.loc.x + away };
    let y = if edge == Edge::Bottom { free.loc.y + free.size.h - h - away } else { free.loc.y + away };
    Rectangle::new((x, y).into(), (w, h).into())
}

/// The nearest of `all` from `from`, that way: what's straight on before what's aside.
fn toward(from: R, all: &[(R, Spot)], way: Keysym) -> Option<usize> {
    let (x, y) = (from.0 + from.2 / 2.0, from.1 + from.3 / 2.0);
    let mut best: Option<(f32, usize)> = None;
    for (i, (r, _)) in all.iter().enumerate() {
        // (how far on from edge to edge, and how far from being in line)
        let gap = |lo: f32, size: f32, at: f32, half: f32| (lo - at - half).max(at - half - lo - size).max(0.0);
        let (on, aside) = match way {
            Keysym::Down => (r.1 - from.1 - from.3, gap(r.0, r.2, x, 1.0)),
            Keysym::Up => (from.1 - r.1 - r.3, gap(r.0, r.2, x, 1.0)),
            Keysym::Right => (r.0 - from.0 - from.2, gap(r.1, r.3, y, 1.0)),
            _ => (from.0 - r.0 - r.2, gap(r.1, r.3, y, 1.0)),
        };
        if on < -3.0 { continue; }
        let far = on + aside * 4.0;
        if best.is_none_or(|b| far < b.0) { best = Some((far, i)); }
    }
    best.map(|b| b.1)
}

impl Ui {
    pub fn open_launcher(&mut self) {
        self.power_menu = None;
        if !self.launcher.open {
            let games: Vec<String> = self.apps.iter().filter(|a| a.game).map(|a| a.id.clone()).collect();
            let new = start::just_added(&self.apps);
            let l = &mut self.launcher;
            l.open = true;
            l.anim.retarget(1.0, ANIM, super::Curve::FLUENT_DECELERATE);
            l.query.clear();
            l.found.clear();
            l.scroll.clear();
            (l.at, l.edit, l.naming, l.folder, l.held, l.all_late, l.everything) = (None, false, None, None, None, false, false);
            l.rules.clear();
            if self.start.look == Look::Glass {
                if l.person.is_empty() { l.person = start::person(); }
                let mut all = vec![(Symbol::Folder, l.person.clone(), Place::Folder(Some(config::home())))];
                for (name, key) in [("Documents", "DOCUMENTS"), ("Pictures", "PICTURES"), ("Music", "MUSIC")] { if let Some(dir) = start::own_folder(key, name) { all.push((Symbol::Folder, name.into(), Place::Folder(Some(dir)))); } }
                l.rules.push(all.len());
                // (the app with all the games, or Steam where there's only that)
                if let Some(a) = self.apps.iter().find(|a| a.name == "Games").or_else(|| self.apps.iter().find(|a| a.name == "Steam")) { all.push((Symbol::Gamepad, a.name.clone(), Place::App(a.id.clone()))); }
                all.extend([(Symbol::Monitor, "Your devices".into(), Place::Page("devices")), (Symbol::Monitor, "This PC".into(), Place::Computer)]);
                l.rules.push(all.len());
                all.extend([(Symbol::Settings, "Settings".into(), Place::Settings), (Symbol::Drive, "Home server".into(), Place::Page("server")), (Symbol::Document, "Help and logs".into(), Place::Page("help"))]);
                l.places = all;
            } else {
                l.places = vec![(Symbol::Folder, "Files".into(), Place::Folder(None))];
                for (symbol, name, key) in [(Symbol::ArrowDown, "Downloads", "DOWNLOAD"), (Symbol::Document, "Documents", "DOCUMENTS"), (Symbol::Image, "Pictures", "PICTURES")] {
                    if let Some(dir) = start::own_folder(key, name) { l.places.push((symbol, name.into(), Place::Folder(Some(dir)))); }
                }
                l.places.extend([(Symbol::Monitor, "This PC".into(), Place::Computer), (Symbol::Settings, "Settings".into(), Place::Settings)]);
            }
            if l.person.is_empty() { l.person = start::person(); }
            l.weather = start::weather();
            // The names of files are looked through again when they were a while ago.
            let old = l.files.as_ref().is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(120));
            l.news = start::look(games, old);
            l.new = new.iter().filter_map(|id| self.apps.iter().position(|a| a.id == *id)).collect();
            self.order_apps();
        }
        self.mark_dirty();
    }

    /// The list of everything, in the order it's set to.
    fn order_apps(&mut self) {
        let mut list: Vec<usize> = (0..self.apps.len()).collect();
        if self.start.by_use {
            let used = start::opened();
            list.sort_by_key(|i| std::cmp::Reverse(used.get(&self.apps[*i].id).copied().unwrap_or(0)));
        }
        self.launcher.list = list;
        self.launcher.touch();
    }

    /// The apps there are have changed: everything here that names one by its place is made again.
    pub fn sync_start(&mut self) {
        if !self.launcher.open { return; }
        self.launcher.new.clear();
        self.launcher.at = None;
        self.order_apps();
        if !self.launcher.query.is_empty() { let apps = std::mem::take(&mut self.apps); self.launcher.search(&apps); self.apps = apps; }
    }

    pub fn set_start(&mut self, is: Start) {
        self.start = is;
        self.order_apps();
        self.mark_dirty();
    }

    /// The groups of tiles as they are, or as they'd be before anybody changes them.
    pub fn groups(&self) -> Vec<Group> { if self.start.groups.is_empty() { start::first_groups(&self.apps, &self.pinned) } else { self.start.groups.clone() } }

    pub fn on_start(&self, id: &str) -> bool { self.groups().iter().flat_map(|g| &g.tiles).any(|t| t.app == id || t.holds.iter().any(|h| h == id)) }

    fn start_card(&self, output: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> { card_rect(output, self.edge, &self.start) }

    /// The app a spot is about.
    pub fn spot_app(&self, s: &Spot) -> Option<usize> {
        match s {
            Spot::App(i) | Spot::New(i) | Spot::Inside(i) => Some(*i).filter(|i| *i < self.apps.len()),
            Spot::Tile(g, t) => self.groups().get(*g)?.tiles.get(*t).and_then(|t| self.app_by_id(&t.app)),
            Spot::Late(i) => match &self.launcher.late.get(*i)?.what { LateOf::App(id) => self.app_by_id(id), _ => None },
            Spot::Found(i) => match self.launcher.found.get(*i)? { Found::App(a) => Some(*a), _ => None },
            _ => None,
        }
    }

    pub fn spot_tile(&self, s: &Spot) -> Option<Tile> { if let Spot::Tile(g, t) = s { self.groups().get(*g)?.tiles.get(*t).cloned() } else { None } }

    /// What's in one of the parts, and how tall it is altogether.
    fn pieces(&self, part: Part, lay: Lay) -> (Vec<(R, Piece)>, f32) {
        let (_, _, w, h) = lay.part(part);
        let l = &self.launcher;
        let mut out: Vec<(R, Piece)> = Vec::new();
        let side = |out: &mut Vec<(R, Piece)>, y: f32, right: f32, words: &str, spot: Spot| {
            let wide = Canvas::text_width(&self.fonts, words, 13.5, Weight::Medium) + 16.0;
            out.push(((right - wide + 8.0, y, wide, HEAD), Piece::Side(words.into(), spot)));
        };
        match part {
            Part::List => {
                let pad = match lay.look { Look::Lumen => 12.0, Look::Eleven => 34.0, Look::Glass => 2.0 };
                let (x, wide, mut y) = (pad, w - pad * 2.0, if lay.look == Look::Lumen { 13.0 } else { 4.0 });
                if lay.look == Look::Eleven { out.push(((x - 8.0, y, 150.0, HEAD), Piece::Back("Everything".into()))); side(&mut out, y, x + wide, if self.start.by_use { "Used last ▾" } else { "A to Z ▾" }, Spot::Sort); y += HEAD + 6.0; }
                if !l.new.is_empty() && lay.look != Look::Glass {
                    out.push(((x, y, wide, HEAD), Piece::Head("Just added".into())));
                    y += HEAD + 2.0;
                    for i in &l.new { out.push(((x, y, wide, ROW), Piece::App(*i, true))); y += ROW; }
                    y += 8.0;
                }
                if lay.look == Look::Lumen {
                    out.push(((x, y, wide, HEAD), Piece::Head("Everything".into())));
                    side(&mut out, y, x + wide, if self.start.by_use { "Used last ▾" } else { "A to Z ▾" }, Spot::Sort);
                    y += HEAD;
                }
                let mut last = None;
                for i in &l.list {
                    let Some(app) = self.apps.get(*i) else { continue };
                    if !self.start.by_use {
                        let first = app.name.chars().next().map_or('#', |c| c.to_ascii_uppercase());
                        let letter = if first.is_alphabetic() { first } else { '#' };
                        if last != Some(letter) { out.push(((x, y, wide, LETTER), Piece::Letter(letter))); y += LETTER; last = Some(letter); }
                    }
                    out.push(((x, y, wide, ROW), Piece::App(*i, false)));
                    y += ROW;
                }
                (out, y + 12.0)
            }
            Part::Tiles if lay.look != Look::Lumen => {
                // What's pinned, all of it together: pictures six beside each other, or one under the other.
                let glass = lay.look == Look::Glass;
                let (x, wide, mut y) = if glass { (2.0, w - 4.0, 0.0) } else { (24.0, w - 48.0, 4.0) };
                let cols = if glass { 1 } else { ((wide / 104.0).floor() as usize).clamp(3, 8) };
                let each = wide / cols as f32;
                let tall = if glass { 49.0 } else { 98.0 };
                let cell = |n: usize, y: f32| (x + (n % cols) as f32 * each, y + (n / cols) as f32 * tall, each - if glass { 0.0 } else { 2.0 }, tall - 2.0);
                let groups = self.groups();
                let open = l.folder.as_ref().and_then(|f| groups.iter().flat_map(|g| &g.tiles).find(|t| t.is_folder() && t.folder == *f));
                if let Some(folder) = open {
                    out.push(((if glass { x } else { 26.0 }, y, wide, HEAD), Piece::Back(folder.folder.clone())));
                    y += HEAD + 4.0;
                    let holds: Vec<usize> = folder.holds.iter().filter_map(|id| self.app_by_id(id)).collect();
                    for (n, i) in holds.iter().enumerate() { out.push((cell(n, y), Piece::Inside(*i))); }
                    return (out, y + holds.len().div_ceil(cols) as f32 * tall + 8.0);
                }
                if !glass {
                    out.push(((34.0, y, wide, HEAD), Piece::Head("Pinned".into())));
                    side(&mut out, y, w - 34.0, "Everything ›", Spot::Everything);
                    y += HEAD + 4.0;
                }
                let mut n = 0;
                for (g, group) in groups.iter().enumerate() {
                    for (t, tile) in group.tiles.iter().enumerate() {
                        if if tile.is_folder() { tile.holds.iter().all(|h| self.app_by_id(h).is_none()) } else { self.app_by_id(&tile.app).is_none() } { continue; }
                        out.push((cell(n, y), Piece::Tile(g, t)));
                        n += 1;
                    }
                }
                y += n.div_ceil(cols) as f32 * tall + if glass { 0.0 } else { 14.0 };
                if !glass && self.start.lately && !l.late.is_empty() {
                    out.push(((34.0, y, wide, HEAD), Piece::Head("Lately".into())));
                    if l.late.len() > 4 { side(&mut out, y, w - 34.0, if l.all_late { "Less" } else { "More ›" }, Spot::More); }
                    y += HEAD + 4.0;
                    let half = (w - 68.0 + 14.0) / 2.0;
                    let shown = if l.all_late { l.late.len() } else { l.late.len().min(4) };
                    for i in 0..shown { out.push(((34.0 + (i % 2) as f32 * half, y + (i / 2) as f32 * LATE_H, half - 14.0, LATE_H - 2.0), Piece::Late(i))); }
                    y += shown.div_ceil(2) as f32 * LATE_H;
                }
                (out, y + 8.0)
            }
            Part::Tiles => {
                let pad = if w < 400.0 { 12.0 } else { 20.0 };
                let (x, wide, mut y) = (pad, w - pad * 2.0, 13.0);
                let cols = ((wide + GAP) / (112.0 + GAP)).floor().max(2.0) as usize;
                let each = (wide + GAP) / cols as f32 - GAP;
                let cell = |n: usize, span: usize, y: f32| (x + (n % cols) as f32 * (each + GAP), y + (n / cols) as f32 * (TILE_H + GAP), each * span as f32 + GAP * (span - 1) as f32, TILE_H);
                let groups = self.groups();
                let open = l.folder.as_ref().and_then(|f| groups.iter().flat_map(|g| &g.tiles).find(|t| t.is_folder() && t.folder == *f));
                if let Some(folder) = open {
                    out.push(((x - 8.0, y, wide, HEAD), Piece::Back(folder.folder.clone())));
                    y += HEAD + GAP;
                    let holds: Vec<usize> = folder.holds.iter().filter_map(|id| self.app_by_id(id)).collect();
                    for (n, i) in holds.iter().enumerate() { out.push((cell(n, 1, y), Piece::Inside(*i))); }
                    return (out, y + holds.len().div_ceil(cols) as f32 * (TILE_H + GAP) + 12.0);
                }
                for (g, group) in groups.iter().enumerate() {
                    if g == 0 { side(&mut out, y, x + wide, if l.edit { "Done" } else { "Edit" }, Spot::Edit); }
                    let name = l.naming.as_ref().filter(|n| n.0 == g).map_or(&group.name, |n| &n.1);
                    let long = (Canvas::text_width(&self.fonts, name, 14.0, Weight::Medium) + 34.0).min(wide - 70.0);
                    out.push(if l.edit { ((x - 8.0, y, long, HEAD), Piece::Name(g)) } else { ((x, y, wide, HEAD), Piece::Head(group.name.clone())) });
                    y += HEAD + 2.0;
                    let mut n = 0;
                    for (t, tile) in group.tiles.iter().enumerate() {
                        // (an app that isn't here now keeps its tile for when it's back)
                        if !tile.is_folder() && self.app_by_id(&tile.app).is_none() { continue; }
                        if tile.is_folder() && tile.holds.iter().all(|h| self.app_by_id(h).is_none()) { continue; }
                        let span = if tile.wide { 2 } else { 1 };
                        if n % cols + span > cols { n += cols - n % cols; }
                        out.push((cell(n, span, y), Piece::Tile(g, t)));
                        n += span;
                    }
                    y += n.div_ceil(cols) as f32 * (TILE_H + GAP) + 9.0;
                }
                if l.edit { out.push(((x - 8.0, y, 130.0, 34.0), Piece::Add)); y += 44.0; }
                if self.start.lately && !l.late.is_empty() && !l.edit {
                    out.push(((x, y, wide, HEAD), Piece::Head("Lately".into())));
                    if l.late.len() > 4 { side(&mut out, y, x + wide, if l.all_late { "Less" } else { "More" }, Spot::More); }
                    y += HEAD + 2.0;
                    let cols = if wide < 420.0 { 1 } else if wide < 900.0 { 2 } else { 3 };
                    let each = (wide + 10.0) / cols as f32 - 10.0;
                    let shown = if l.all_late { l.late.len() } else { l.late.len().min(4) };
                    for i in 0..shown { out.push(((x + (i % cols) as f32 * (each + 10.0), y + (i / cols) as f32 * LATE_H, each, LATE_H - 2.0), Piece::Late(i))); }
                    y += shown.div_ceil(cols) as f32 * LATE_H;
                }
                (out, y + 12.0)
            }
            Part::Found => {
                let pad = match lay.look { Look::Lumen => 20.0, Look::Eleven => 34.0, Look::Glass => 10.0 };
                let (x, wide, mut y) = (pad, (w - pad * 2.0).min(900.0), if lay.look == Look::Lumen { 13.0 } else { 4.0 });
                if l.found.is_empty() {
                    let words = if l.news.is_some() { "Looking…".to_string() } else { format!("Nothing here is called “{}”", l.query.trim()) };
                    out.push(((x, h * 0.3, w - pad * 2.0, 30.0), Piece::Says(words)));
                }
                let mut last = "";
                for (i, f) in l.found.iter().enumerate() {
                    let head = match f { Found::Sum(_) => "Sum", Found::App(_) => "Apps", Found::Page(_) => "Settings", Found::File(_) => "Files" };
                    if head != last { if !last.is_empty() { y += 8.0; } out.push(((x, y, wide, HEAD), Piece::Head(head.into()))); y += HEAD; last = head; }
                    let tall = if matches!(f, Found::File(_) | Found::Sum(_)) { LATE_H } else { ROW + 4.0 };
                    out.push(((x - 8.0, y, wide + 16.0, tall), Piece::Found(i)));
                    y += tall;
                }
                (out, y + 12.0)
            }
        }
    }

    fn parts(&self) -> &'static [Part] { if !self.launcher.query.trim().is_empty() { &[Part::Found] } else if self.start.look == Look::Lumen { &[Part::List, Part::Tiles] } else if self.launcher.everything { &[Part::List] } else { &[Part::Tiles] } }

    /// The folders at the side, what's at the foot, and who it is: what stands still.
    fn rail(&self, lay: Lay) -> Vec<(R, Spot)> {
        let n = self.launcher.places.len();
        match lay.look {
            Look::Lumen => {
                let (x, w) = if lay.rail < 60.0 { (4.0, 40.0) } else { (10.0, lay.rail - 20.0) };
                let mut all: Vec<(R, Spot)> = (0..n).map(|i| ((x, 64.0 + i as f32 * PLACE, w, PLACE - 2.0), Spot::Place(i))).filter(|(r, _)| r.1 + r.3 < lay.h - 60.0).collect();
                all.insert(0, ((x, 12.0, w, 42.0), Spot::Person));
                all.push(((x, lay.h - 16.0 - PLACE, w, PLACE), Spot::Power));
                all
            }
            Look::Eleven => {
                let y = lay.h - FOOT / 2.0 - 22.0;
                let wide = (60.0 + Canvas::text_width(&self.fonts, &self.launcher.person, 14.5, Weight::Medium)).min(lay.w - 140.0);
                vec![((34.0, y, wide, 44.0), Spot::Person), ((lay.w - 78.0, y, 44.0, 44.0), Spot::Power)]
            }
            Look::Glass => {
                let (x, w) = (lay.list + 24.0, lay.w - lay.list - 36.0);
                let mut all = vec![(lay.portrait(), Spot::Person), ((20.0, lay.h - 94.0, lay.list - 22.0, 32.0), Spot::Everything)];
                let mut y = lay.up + 68.0;
                for i in 0..n {
                    if self.launcher.rules.contains(&i) { y += 15.0; }
                    if y + 34.0 < lay.h - 60.0 { all.push(((x, y, w, 34.0), Spot::Place(i))); }
                    y += 37.0;
                }
                let (x, y) = (lay.w - 169.0, lay.h - 51.0);
                all.extend([((x, y, 124.0, 36.0), Spot::ShutDown), ((x + 124.0, y, 32.0, 36.0), Spot::Power)]);
                all
            }
        }
    }

    /// Everything that can be pressed, where it stands now in the menu; what's scrolled away too, for the keyboard.
    fn spots(&self, lay: Lay) -> Vec<(R, Spot, Option<Part>)> {
        let mut all: Vec<(R, Spot, Option<Part>)> = self.rail(lay).into_iter().map(|(r, s)| (r, s, None)).collect();
        for part in self.parts() {
            let (px, py, ..) = lay.part(*part);
            let up = self.launcher.scrolled(*part);
            all.extend(self.pieces(*part, lay).0.into_iter().filter_map(|(r, p)| Some(((r.0 + px, r.1 + py - up, r.2, r.3), p.spot()?, Some(*part)))));
        }
        all
    }

    pub fn launcher_hit(&self, output: Rectangle<i32, Logical>, pos: Point<f64, Logical>) -> Hit {
        let card = self.start_card(output);
        let local = pos - (output.loc + card.loc).to_f64();
        let (x, y) = (local.x as f32, local.y as f32);
        if x < 0.0 || y < 0.0 || x >= card.size.w as f32 || y >= card.size.h as f32 { return Hit::LauncherBackdrop; }
        let lay = Lay::of(card.size.w as f32, card.size.h as f32, &self.start);
        // (beside Glass's picture there's only the desktop)
        if y < lay.up && !within(lay.portrait(), x, y) { return Hit::LauncherBackdrop; }
        if within(lay.search(), x, y) { return Hit::Start(Spot::Search); }
        let Some((r, spot, _)) = self.spots(lay).into_iter().find(|(r, _, part)| within(*r, x, y) && part.is_none_or(|p| within(lay.part(p), x, y))) else { return Hit::LauncherSearch };
        if lay.look == Look::Glass && x > r.0 + r.2 - 32.0 && matches!(spot, Spot::Tile(..) | Spot::Inside(_)) && self.spot_app(&spot).is_some_and(|i| !self.apps[i].can.is_empty()) { return Hit::Start(Spot::Jump(Box::new(spot))); }
        if let Spot::Tile(g, t) = spot {
            if self.launcher.edit && within(off_at(r), x, y) { return Hit::Start(Spot::Off(g, t)); }
            if !self.launcher.edit && self.song_on(g, t).is_some() {
                for (at, what) in song_buttons(r) { if within(at, x, y) { return Hit::Start(Spot::Song(what)); } }
            }
        }
        Hit::Start(spot)
    }

    /// The song, when this is the wide tile of the music app and something plays.
    fn song_on(&self, g: usize, t: usize) -> Option<&Song> {
        let groups = self.groups();
        let tile = groups.get(g)?.tiles.get(t)?;
        self.start_song.as_ref().filter(|s| self.start.look == Look::Lumen && tile.wide && tile.app == "brackhorn-music" && !s.title.is_empty())
    }

    /// `steps` of the wheel, over the part that's there.
    pub fn scroll_start(&mut self, output: Rectangle<i32, Logical>, pos: Point<f64, Logical>, steps: i32) {
        let card = self.start_card(output);
        let lay = Lay::of(card.size.w as f32, card.size.h as f32, &self.start);
        let local = pos - (output.loc + card.loc).to_f64();
        let Some(part) = self.parts().iter().copied().find(|p| within(lay.part(*p), local.x as f32, local.y as f32)) else { return };
        self.scroll_to(part, lay, self.launcher.scrolled(part) + steps as f32 * ROW * 2.0);
    }

    fn scroll_to(&mut self, part: Part, lay: Lay, to: f32) {
        let most = (self.pieces(part, lay).1 - lay.part(part).3).max(0.0);
        self.launcher.scroll.insert(part as u8, to.clamp(0.0, most));
        self.launcher.touch();
        self.mark_dirty();
    }

    /// A key while it's open. Arrows go to what's next to where they are; anything typed is looked for.
    pub fn start_key(&mut self, output: Rectangle<i32, Logical>, sym: Keysym, mods: &ModifiersState, text: Option<String>) -> Act {
        let card = self.start_card(output);
        let lay = Lay::of(card.size.w as f32, card.size.h as f32, &self.start);
        let text = text.filter(|t| !t.is_empty() && !t.chars().any(char::is_control) && !mods.ctrl && !mods.logo);
        self.mark_dirty();
        self.launcher.touch();
        if let Some((_, name)) = &mut self.launcher.naming {
            match sym {
                Keysym::Escape => self.launcher.naming = None,
                Keysym::Return | Keysym::KP_Enter => return self.launcher.take_name().map_or(Act::None, Act::Change),
                Keysym::BackSpace => { if mods.ctrl { name.clear(); } else { name.pop(); } }
                _ => if let Some(t) = text.filter(|_| name.chars().count() < 40) { name.push_str(&t); },
            }
            return Act::None;
        }
        match sym {
            Keysym::Escape => {
                // One thing at a time: what's typed, then the folder, then changing the tiles, then the menu.
                if !self.launcher.query.is_empty() { self.launcher.query.clear(); self.launcher.search(&[]); }
                else if self.launcher.folder.is_some() { self.launcher.open_folder(None); }
                else if self.launcher.everything { self.launcher.show_everything(false); }
                else if self.launcher.edit { self.launcher.edit = false; }
                else { return Act::Close; }
            }
            Keysym::Return | Keysym::KP_Enter => return self.launcher.at.clone().map_or(Act::None, Act::Press),
            Keysym::BackSpace if !self.launcher.query.is_empty() => {
                if mods.ctrl { self.launcher.query.clear(); } else { self.launcher.query.pop(); }
                let apps = std::mem::take(&mut self.apps);
                self.launcher.search(&apps);
                self.apps = apps;
            }
            Keysym::Down | Keysym::Up | Keysym::Left | Keysym::Right | Keysym::Tab | Keysym::ISO_Left_Tab => {
                let all = self.spots(lay);
                let now = self.launcher.at.as_ref().and_then(|a| all.iter().position(|s| s.1 == *a));
                let to = match (sym, now) {
                    // (the first step goes to the list, or to the first that's found)
                    (_, None) => all.iter().position(|s| matches!(s.1, Spot::New(_) | Spot::App(_) | Spot::Found(_) | Spot::Tile(..) | Spot::Inside(_))),
                    (Keysym::Tab, Some(i)) => Some((i + 1) % all.len()),
                    (Keysym::ISO_Left_Tab, Some(i)) => Some((i + all.len() - 1) % all.len()),
                    (way, Some(i)) => toward(all[i].0, &all.iter().map(|s| (s.0, s.1.clone())).collect::<Vec<_>>(), way).or(Some(i)),
                };
                let Some((r, spot, part)) = to.map(|i| all[i].clone()) else { return Act::None };
                self.launcher.at = Some(spot);
                if let Some(part) = part {
                    let (_, py, _, ph) = lay.part(part);
                    let up = self.launcher.scrolled(part);
                    let to = if r.1 < py + 34.0 { up - (py + 34.0 - r.1) } else if r.1 + r.3 > py + ph - 12.0 { up + (r.1 + r.3 - (py + ph - 12.0)) } else { up };
                    self.scroll_to(part, lay, to);
                }
            }
            _ => if let Some(t) = text.filter(|_| self.launcher.query.chars().count() < 200) {
                self.launcher.query.push_str(&t);
                let apps = std::mem::take(&mut self.apps);
                self.launcher.search(&apps);
                self.apps = apps;
            },
        }
        Act::None
    }

    pub fn launcher_elements(&mut self, renderer: &mut GlesRenderer, output_name: &str, output: Rectangle<i32, Logical>, scale: f64, out: &mut Vec<BrackhornElement>) {
        if !self.launcher.visible() { return; }
        let card = self.start_card(output);
        let hover = match &self.hover { Some(Hit::Start(s)) => format!("{s:?}"), _ => String::new() };
        let song = self.start_song.as_ref().map(|s| (s.title.clone(), s.playing, s.art.as_ref().map_or(0, |a| Arc::as_ptr(a) as usize)));
        let key = hash_of(&(self.launcher.turn, hover, song, rk(card), (scale * 1000.0) as i64));
        let cache_key = format!("{output_name}/launcher");
        if self.overlays.get(&cache_key).and_then(|v| v.first()).is_none_or(|l| l.key != key) {
            let t = Instant::now();
            let canvas = self.draw_start(card, output.size, scale as f32);
            tracing::debug!(elapsed = ?t.elapsed(), "drew start menu");
            self.overlays.insert(cache_key.clone(), vec![Layer::from_canvas(&canvas, card, key)]);
        }
        // Fades in where it opens, with no motion.
        let alpha = self.launcher.progress().clamp(0.0, 1.0) as f32;
        if let Some(layer) = self.overlays.get(&cache_key).and_then(|v| v.first()) && let Some(e) = layer.element(renderer, output.loc, scale, alpha, (0.0, 0.0).into()) { out.push(e); }
    }

    /// Development: time repeated start-menu draws with warm caches.
    pub fn bench(&mut self, output: Rectangle<i32, Logical>, scale: f64) {
        let card = self.start_card(output);
        self.open_launcher();
        for i in 0..4 {
            let t = Instant::now();
            let _ = self.draw_start(card, output.size, scale as f32);
            tracing::info!(run = i, elapsed = ?t.elapsed(), "bench start menu");
        }
        self.launcher.close();
    }

    fn app_picture(&mut self, c: &mut Canvas, app: usize, x: f32, y: f32, size: f32) {
        let px = (size * c.scale).round() as u32;
        let icon = self.apps.get(app).and_then(|a| a.icon.clone());
        let picture = icon.as_deref().and_then(|n| self.icons.get(n, px).cloned()).or_else(|| self.icons.get("application-x-executable", px).cloned());
        match picture { Some(p) => c.image(&p, x, y, size, size, 1.0), None => c.rounded_rect(x, y, size, size, size * 0.25, self.palette.tertiary_container) }
    }

    /// A file's own kind of picture.
    fn file_picture(&mut self, c: &mut Canvas, path: &std::path::Path, x: f32, y: f32, size: f32) {
        let kind = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
        let p = self.palette.clone();
        let (symbol, tint) = match kind.as_str() {
            _ if path.is_dir() => (Symbol::Folder, Color::from_u8(240, 178, 60)),
            "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "heic" | "bmp" | "tif" | "tiff" | "avif" => (Symbol::Image, Color::from_u8(63, 174, 154)),
            "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" => (Symbol::Play, Color::from_u8(216, 79, 107)),
            "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" => (Symbol::Music, Color::from_u8(181, 107, 224)),
            _ => (Symbol::Document, Color::from_u8(95, 143, 224)),
        };
        c.rounded_rect(x, y, size, size, size * 0.25, p.surface_container_highest.layer(tint, 0.75));
        c.symbol(symbol, x + size / 2.0, y + size / 2.0, size * 0.55, Color::from_u8(255, 255, 255));
    }

    fn draw_start(&mut self, card: Rectangle<i32, Logical>, screen: Size<i32, Logical>, scale: f32) -> Canvas {
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        let (w, h) = (card.size.w as f32, card.size.h as f32);
        let lay = Lay::of(w, h, &self.start);
        let mut c = Canvas::new(w, h, scale);
        match lay.look {
            Look::Lumen => self.draw_rail(&mut c, lay),
            Look::Eleven => self.draw_eleven(&mut c, lay, card, screen),
            Look::Glass => self.draw_glass(&mut c, lay, card, screen),
        }
        // Glass's left half is white paper whatever the desktop is.
        if lay.look == Look::Glass { self.palette = on_paper(&p); }
        self.draw_search(&mut c, lay);
        for part in self.parts() {
            let (px, py, pw, ph) = lay.part(*part);
            let up = self.launcher.scrolled(*part);
            let (pieces, tall) = self.pieces(*part, lay);
            let mut inner = Canvas::new(pw, ph, scale);
            for (r, piece) in pieces {
                let r = (r.0, r.1 - up, r.2, r.3);
                if r.1 + r.3 < 0.0 || r.1 > ph { continue; }
                let spot = piece.spot();
                let on = spot.is_some() && matches!((&self.hover, &spot), (Some(Hit::Start(h)), Some(s)) if h == s || matches!(h, Spot::Jump(j) if **j == *s));
                let keyed = spot.is_some() && self.launcher.at == spot;
                self.draw_piece(&mut inner, r, &piece, on, keyed);
            }
            if tall > ph + 1.0 { let long = (ph * ph / tall).max(30.0); inner.rounded_rect(pw - 6.0, up / (tall - ph) * (ph - long), 3.0, long, 1.5, self.palette.on_surface.with_alpha(0.25)); }
            c.blit(&inner.pixmap, (px * scale).round() as i32, (py * scale).round() as i32);
            if *part == Part::List && lay.look == Look::Lumen { c.rounded_rect(px + pw - 1.0, py, 1.0, ph, 0.0, p.outline_variant); }
        }
        self.palette = p.clone();
        let _ = &fonts;
        if lay.look != Look::Glass {
            let round = if lay.look == Look::Eleven { 12.0 } else if self.start.size == Big::Whole { 0.0 } else { 14.0 };
            c.rounded_rect_outline(0.0, 0.0, w, h, round, 1.0, p.outline_variant);
        }
        c
    }

    fn face(&mut self, c: &mut Canvas, x: f32, y: f32, r: f32) {
        let p = &self.palette;
        c.circle(x, y, r, p.primary_container);
        c.text(&self.fonts, &self.launcher.person.chars().next().unwrap_or('?').to_string(), x, y, r * 0.9, Weight::Medium, Align::Center, p.on_primary_container);
    }

    /// Under what stands still: whether the pointer or the keyboard is at it.
    fn draw_under(&self, c: &mut Canvas, r: R, spot: &Spot, round: f32, rest: f32) {
        let p = &self.palette;
        let on = matches!(&self.hover, Some(Hit::Start(h)) if h == spot);
        let alpha = if on { 0.12 } else { rest };
        if alpha > 0.0 { c.rounded_rect(r.0, r.1, r.2, r.3, round, p.on_surface.with_alpha(alpha)); }
        if self.launcher.at.as_ref() == Some(spot) { c.rounded_rect_outline(r.0, r.1, r.2, r.3, round, 2.0, p.primary); }
    }

    /// Lumen's own: who it is and their folders at the side.
    fn draw_rail(&mut self, c: &mut Canvas, lay: Lay) {
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        let round = if self.start.size == Big::Whole { 0.0 } else { 14.0 };
        c.rounded_rect(0.0, 0.0, lay.w, lay.h, round, p.surface_container.with_alpha(self.solid));
        c.corners_rect(0.0, 0.0, lay.rail, lay.h, [round, 0.0, 0.0, round], p.surface_container_low);
        c.rounded_rect(lay.rail, TOP - 1.0, lay.w - lay.rail, 1.0, 0.0, p.outline_variant);
        let words = lay.rail > 60.0;
        for (r, spot) in self.rail(lay) {
            self.draw_under(c, r, &spot, 9.0, if spot == Spot::Power { 0.07 } else { 0.0 });
            let (symbol, name) = match spot {
                Spot::Place(i) => (self.launcher.places[i].0, self.launcher.places[i].1.clone()),
                Spot::Person => {
                    self.face(c, if words { 35.0 } else { 24.0 }, 33.0, if words { 17.0 } else { 15.0 });
                    if words { c.text(&fonts, &Canvas::ellipsize(&fonts, &self.launcher.person, 15.0, Weight::Medium, lay.rail - 76.0), 63.0, 33.0, 15.0, Weight::Medium, Align::Start, p.on_surface); }
                    continue;
                }
                _ => (Symbol::Power, "Turn off".into()),
            };
            let (sx, sy) = (if words { r.0 + 22.0 } else { r.0 + r.2 / 2.0 }, r.1 + r.3 / 2.0);
            if name == "Downloads" {
                c.symbol(symbol, sx, sy - 2.0, 15.0, p.on_surface_variant);
                c.line(sx - 7.0, sy + 8.0, sx + 7.0, sy + 8.0, 1.5, p.on_surface_variant);
            } else { c.symbol(symbol, sx, sy, 18.0, p.on_surface_variant); }
            if words {
                c.text(&fonts, &name, r.0 + 45.0, sy, 14.5, Weight::Medium, Align::Start, p.on_surface);
                if spot == Spot::Power { c.symbol(Symbol::ChevronRight, r.0 + r.2 - 16.0, sy, 10.0, p.on_surface_variant); }
            }
        }
    }

    /// The one like Windows 11's: frosted, with a darker foot.
    fn draw_eleven(&mut self, c: &mut Canvas, lay: Lay, card: Rectangle<i32, Logical>, screen: Size<i32, Logical>) {
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        self.frosted(c, (0.0, 0.0, lay.w, lay.h), 12.0, (card.loc.x as f32, card.loc.y as f32), screen, p.surface_container.with_alpha(0.86));
        let y = lay.h - FOOT;
        c.corners_rect(0.0, y, lay.w, FOOT, [0.0, 0.0, 12.0, 12.0], p.surface_container_lowest.with_alpha(0.6));
        c.rounded_rect(0.0, y, lay.w, 1.0, 0.0, p.outline_variant.with_alpha(0.5));
        for (r, spot) in self.rail(lay) {
            self.draw_under(c, r, &spot, 7.0, 0.0);
            let mid = r.1 + r.3 / 2.0;
            if spot == Spot::Person {
                self.face(c, r.0 + 25.0, mid, 17.0);
                c.text(&fonts, &Canvas::ellipsize(&fonts, &self.launcher.person, 14.5, Weight::Medium, r.2 - 58.0), r.0 + 54.0, mid, 14.5, Weight::Medium, Align::Start, p.on_surface);
            } else { c.symbol(Symbol::Power, r.0 + r.2 / 2.0, mid, 19.0, p.on_surface); }
        }
    }

    /// The one like Windows 7's: clear glass, with white paper for the programs.
    fn draw_glass(&mut self, c: &mut Canvas, lay: Lay, card: Rectangle<i32, Logical>, screen: Size<i32, Logical>) {
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        let white = Color::from_u8(255, 255, 255);
        let dark = Color::from_u8(20, 10, 8).layer(p.primary_container, 0.22);
        let (top, h) = (lay.up, lay.h - lay.up);
        self.frosted(c, (0.0, top, lay.w, h), 8.0, (card.loc.x as f32, card.loc.y as f32), screen, dark.with_alpha(0.5));
        // (light from above, and a bright edge inside a dark one)
        c.corners_rect(1.0, top + 1.0, lay.w - 2.0, h * 0.12, [7.0, 7.0, 0.0, 0.0], white.with_alpha(0.08));
        c.rounded_rect_outline(0.0, top, lay.w, h, 8.0, 1.0, Color::rgba(0.0, 0.0, 0.0, 0.7));
        c.rounded_rect_outline(1.0, top + 1.0, lay.w - 2.0, h - 2.0, 7.0, 1.0, white.with_alpha(0.5));
        c.rounded_rect(8.0, top + 9.0, lay.list + 2.0, h - 17.0, 6.0, Color::rgba(0.0, 0.0, 0.0, 0.45));
        c.rounded_rect(9.0, top + 10.0, lay.list, h - 19.0, 5.0, Color::from_u8(0xff, 0xfa, 0xf6));
        c.rounded_rect(23.0, lay.h - 101.0, lay.list - 28.0, 1.0, 0.0, Color::from_u8(0xdc, 0xcf, 0xc6));

        let ink = |c: &mut Canvas, t: &str, x: f32, y: f32, size: f32, align: Align| {
            // (white words on a picture: a shadow keeps them readable on a light one)
            for (dx, dy, a) in [(0.0, 1.0, 0.75), (1.0, 1.5, 0.4), (-1.0, 1.5, 0.3)] { c.text(&fonts, t, x + dx, y + dy, size, Weight::Medium, align, Color::rgba(0.0, 0.0, 0.0, a)); }
            c.text(&fonts, t, x, y, size, Weight::Medium, align, white);
        };
        let x = lay.list + 32.0;
        for (r, spot) in self.rail(lay) {
            let on = matches!(&self.hover, Some(Hit::Start(h)) if *h == spot) || self.launcher.at.as_ref() == Some(&spot);
            let mid = r.1 + r.3 / 2.0;
            match &spot {
                Spot::Person => {
                    c.rounded_rect(r.0, r.1, r.2, r.3, 9.0, Color::rgba(0.0, 0.0, 0.0, 0.6));
                    c.rounded_rect(r.0 + 1.0, r.1 + 1.0, r.2 - 2.0, r.3 - 2.0, 8.0, white.with_alpha(if on { 0.9 } else { 0.68 }));
                    c.rounded_rect(r.0 + 8.0, r.1 + 8.0, r.2 - 16.0, r.3 - 16.0, 4.0, Color::from_u8(28, 18, 16).layer(p.primary_container, 0.18));
                    c.symbol(Symbol::Start, r.0 + r.2 / 2.0, mid, 68.0, p.primary_container);
                }
                Spot::Place(i) => {
                    if self.launcher.rules.contains(i) { c.rounded_rect(x, r.1 - 9.0, lay.w - x - 26.0, 1.0, 0.0, white.with_alpha(0.4)); }
                    if on { c.rounded_rect(r.0, r.1, r.2, r.3, 4.0, white.with_alpha(0.2)); c.rounded_rect_outline(r.0, r.1, r.2, r.3, 4.0, 1.0, white.with_alpha(0.5)); }
                    let name = Canvas::ellipsize(&fonts, &self.launcher.places[*i].1, 15.0, Weight::Medium, r.2 - 16.0);
                    ink(c, &name, x, mid, 15.0, Align::Start);
                }
                Spot::Everything => {
                    if on { c.rounded_rect(r.0, r.1, r.2, r.3, 4.0, p.primary_container.with_alpha(0.2)); }
                    let (back, dark) = (self.launcher.everything, Color::from_u8(0x24, 0x1a, 0x16));
                    let (ax, d) = (r.0 + 9.0, if back { -4.0 } else { 4.0 });
                    c.polygon(&[(ax - d, mid - 5.0), (ax - d, mid + 5.0), (ax + d, mid)], dark, 0.0, dark);
                    c.text(&fonts, if back { "Back" } else { "All programs" }, r.0 + 20.0, mid, 14.5, Weight::Medium, Align::Start, dark);
                }
                Spot::ShutDown | Spot::Power => {
                    let first = spot == Spot::ShutDown;
                    let round = if first { [4.0, 0.0, 0.0, 4.0] } else { [0.0, 4.0, 4.0, 0.0] };
                    let body = Color::from_u8(0x9c, 0x26, 0x10).layer(white, if on { 0.14 } else { 0.0 });
                    c.corners_rect(r.0 - 1.0, r.1 - 1.0, r.2 + 2.0, r.3 + 2.0, round.map(|v: f32| if v > 0.0 { v + 1.0 } else { 0.0 }), Color::rgba(0.0, 0.0, 0.0, 0.6));
                    c.corners_rect(r.0, r.1, r.2, r.3, round, body.layer(white, 0.3));
                    c.corners_rect(r.0 + 1.0, r.1 + 1.0, r.2 - 2.0, r.3 - 2.0, round, body);
                    c.corners_rect(r.0 + 1.0, r.1 + 1.0, r.2 - 2.0, r.3 / 2.0 - 1.0, [round[0], round[1], 0.0, 0.0], white.with_alpha(0.25));
                    if first { ink(c, "Shut down", r.0 + r.2 / 2.0, mid, 14.5, Align::Center); } else { let ax = r.0 + r.2 / 2.0; c.polygon(&[(ax - 3.5, mid - 5.0), (ax - 3.5, mid + 5.0), (ax + 4.5, mid)], white, 0.0, white); }
                }
                _ => {}
            }
        }
    }

    fn draw_search(&mut self, c: &mut Canvas, lay: Lay) {
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        let (x, y, w, h) = lay.search();
        let glass = lay.look == Look::Glass;
        let (round, mid, typed) = (if glass { 3.0 } else { h / 2.0 }, y + h / 2.0, self.launcher.query.clone());
        c.rounded_rect(x, y, w, h, round, p.surface_container_lowest);
        c.rounded_rect_outline(x, y, w, h, round, 1.0, if typed.is_empty() { p.outline_variant } else { p.primary });
        c.symbol(Symbol::Search, if glass { x + w - 21.0 } else { x + 25.0 }, mid, 17.0, p.on_surface_variant);
        let (left, most, size) = if glass { (x + 12.0, w - 50.0, 14.0) } else { (x + 46.0, w - 74.0, 15.0) };
        if typed.is_empty() {
            let asks = match lay.look { Look::Lumen => "Find apps, files, settings, or type a sum", Look::Eleven => "Find apps, files and settings", Look::Glass => "Search programs and files" };
            c.text(&fonts, &Canvas::ellipsize(&fonts, asks, size, Weight::Regular, most), left, mid, size, Weight::Regular, Align::Start, p.on_surface_variant);
            return;
        }
        // (of something long, its end is what's being typed)
        let mut shown = typed;
        while Canvas::text_width(&fonts, &shown, size, Weight::Regular) > most && !shown.is_empty() { shown.remove(0); }
        c.text(&fonts, &shown, left, mid, size, Weight::Regular, Align::Start, p.on_surface);
        c.rounded_rect(left + 1.0 + Canvas::text_width(&fonts, &shown, size, Weight::Regular), mid - 9.0, 1.5, 18.0, 0.0, p.primary);
    }

    fn draw_piece(&mut self, c: &mut Canvas, r: R, piece: &Piece, on: bool, keyed: bool) {
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        let (x, y, w, h) = r;
        let mid = y + h / 2.0;
        let text = |c: &mut Canvas, t: &str, x: f32, y: f32, size: f32, most: f32, heavy: bool, ink: Color| {
            let weight = if heavy { Weight::Medium } else { Weight::Regular };
            c.text(&fonts, &Canvas::ellipsize(&fonts, t, size, weight, most), x, y, size, weight, Align::Start, ink);
        };
        let look = self.start.look;
        let back = |c: &mut Canvas, round: f32| {
            if look == Look::Glass {
                if on || keyed {
                    c.rounded_rect(x, y, w, h, 4.0, p.primary_container.with_alpha(0.16));
                    c.rounded_rect(x + 1.0, y + 1.0, w - 2.0, h / 2.0 - 1.0, 3.0, Color::from_u8(255, 255, 255).with_alpha(0.35));
                    c.rounded_rect_outline(x, y, w, h, 4.0, if keyed { 2.0 } else { 1.0 }, p.primary_container.with_alpha(0.7));
                }
                return;
            }
            if on || keyed { c.rounded_rect(x, y, w, h, round, p.on_surface.with_alpha(0.08)); }
            if keyed { c.rounded_rect_outline(x + 1.0, y + 1.0, w - 2.0, h - 2.0, round, 2.0, p.primary); }
        };
        match piece {
            Piece::Head(t) => text(c, t, x, mid, 14.0, w - 90.0, true, p.on_surface),
            Piece::Side(t, _) => {
                if look == Look::Eleven { c.rounded_rect(x, y + 1.0, w, h - 2.0, 7.0, p.on_surface.with_alpha(0.08)); }
                back(c, 7.0);
                // (the little arrow is drawn: not every font has one)
                let (t, arrow) = t.strip_suffix(" ▾").map_or((t.as_str(), false), |t| (t, true));
                text(c, t, x + 8.0, mid, 13.5, w, true, if on || look == Look::Eleven { p.on_surface } else { p.on_surface_variant });
                if arrow { c.symbol(Symbol::ChevronDown, x + w - 11.0, mid + 1.0, 9.0, p.on_surface_variant); }
            }
            Piece::Letter(l) => { c.text(&fonts, &l.to_string(), x + 10.0, mid + 3.0, 13.5, Weight::Medium, Align::Start, p.primary); }
            Piece::App(i, new) => {
                back(c, 8.0);
                self.app_picture(c, *i, x + 10.0, mid - 13.0, 26.0);
                let name = self.apps.get(*i).map(|a| a.name.clone()).unwrap_or_default();
                text(c, &name, x + 48.0, mid, 14.5, w - 58.0 - if *new { 34.0 } else { 0.0 }, true, p.on_surface);
                if *new { c.text(&fonts, "New", x + w - 10.0, mid, 12.5, Weight::Medium, Align::End, p.primary); }
            }
            Piece::Inside(i) if look != Look::Lumen => { back(c, 8.0); self.pinned_app(c, r, *i); }
            Piece::Inside(i) => {
                c.rounded_rect(x, y, w, h, 12.0, if on { p.surface_container_highest } else { p.surface_container_high });
                back(c, 12.0);
                self.tile_app(c, r, *i);
            }
            Piece::Tile(g, t) => {
                let Some(tile) = self.groups().get(*g).and_then(|g| g.tiles.get(*t).cloned()) else { return };
                if look != Look::Lumen {
                    back(c, 8.0);
                    if let Some(i) = self.app_by_id(&tile.app) { self.pinned_app(c, r, i); return; }
                    let holds: Vec<usize> = tile.holds.iter().filter_map(|id| self.app_by_id(id)).take(4).collect();
                    let (ix, iy, small) = if look == Look::Glass { (x + 9.0, mid - 19.0, 18.0) } else { (x + w / 2.0 - 21.0, y + 14.0, 20.0) };
                    for (n, i) in holds.into_iter().enumerate() { self.app_picture(c, i, ix + (n % 2) as f32 * (small + 2.0), iy + (n / 2) as f32 * (small + 2.0), small); }
                    self.pinned_name(c, r, &tile.folder, true);
                    return;
                }
                let held = self.launcher.held.as_deref() == Some(known_by(&tile));
                c.rounded_rect(x, y, w, h, 12.0, if on { p.surface_container_highest } else { p.surface_container_high });
                back(c, 12.0);
                if held || (on && self.launcher.held.is_some()) { c.rounded_rect_outline(x, y, w, h, 12.0, 2.0, p.primary.with_alpha(if held { 0.5 } else { 1.0 })); }
                let app = self.app_by_id(&tile.app);
                let weather = self.launcher.weather.clone().filter(|_| tile.wide && tile.app.ends_with("-weather"));
                if tile.is_folder() {
                    let holds: Vec<usize> = tile.holds.iter().filter_map(|id| self.app_by_id(id)).take(4).collect();
                    let left = x + w / 2.0 - 27.5;
                    for (n, i) in holds.into_iter().enumerate() { self.app_picture(c, i, left + (n % 2) as f32 * 31.0, y + 12.0 + (n / 2) as f32 * 29.0, 24.0); }
                    let name = Canvas::ellipsize(&fonts, &tile.folder, 13.0, Weight::Medium, w - 16.0);
                    c.text(&fonts, &name, x + w / 2.0, y + h - 20.0, 13.0, Weight::Medium, Align::Center, p.on_surface);
                } else if let Some(song) = self.song_on(*g, *t).cloned() {
                    match &song.art { Some(a) => c.image_cover(a, x + 13.0, y + 13.0, 44.0, 44.0, 8.0), None => if let Some(i) = app { self.app_picture(c, i, x + 13.0, y + 13.0, 44.0); } }
                    text(c, &song.title, x + 68.0, y + 35.0, 13.5, w - 68.0 - 76.0, true, p.on_surface);
                    text(c, "Music", x + 13.0, y + h - 20.0, 13.0, w - 26.0, true, p.on_surface);
                    for (at, what) in song_buttons(r) {
                        let over = self.hover == Some(Hit::Start(Spot::Song(what)));
                        let (bx, by) = (at.0 + at.2 / 2.0, at.1 + at.3 / 2.0);
                        if over { c.circle(bx, by, 15.0, p.on_surface.with_alpha(0.14)); }
                        match what {
                            "Next" => { c.polygon(&[(bx - 6.0, by - 5.5), (bx - 6.0, by + 5.5), (bx + 2.5, by)], p.on_surface, 0.0, p.on_surface); c.rounded_rect(bx + 3.5, by - 5.5, 2.2, 11.0, 0.5, p.on_surface); }
                            _ if song.playing => for dx in [-4.5, 1.5] { c.rounded_rect(bx + dx, by - 5.5, 3.0, 11.0, 0.8, p.on_surface); },
                            _ => c.polygon(&[(bx - 3.5, by - 6.0), (bx - 3.5, by + 6.0), (bx + 6.0, by)], p.on_surface, 0.0, p.on_surface),
                        }
                    }
                } else if let Some(sky) = weather {
                    draw_sky(c, x + 32.0, y + 32.0, 18.0, &sky, &p);
                    c.text(&fonts, &sky.temp, x + 64.0, y + 32.0, 26.0, Weight::Medium, Align::Start, p.on_surface);
                    text(c, &sky.said, x + 13.0, y + h - 20.0, 13.0, w - 26.0, true, p.on_surface);
                } else if let Some(i) = app { self.tile_app(c, r, i); }
                if self.launcher.edit {
                    let b = off_at(r);
                    let over = self.hover == Some(Hit::Start(Spot::Off(*g, *t)));
                    c.circle(b.0 + b.2 / 2.0, b.1 + b.3 / 2.0, 11.0, if over { p.error } else { p.surface_container_lowest });
                    c.symbol(Symbol::Close, b.0 + b.2 / 2.0, b.1 + b.3 / 2.0, 8.0, if over { Color::from_u8(255, 255, 255) } else { p.on_surface });
                }
            }
            Piece::Name(g) => {
                let naming = self.launcher.naming.clone().filter(|n| n.0 == *g);
                c.rounded_rect(x, y, w, h, 7.0, p.surface_container_lowest);
                c.rounded_rect_outline(x, y, w, h, 7.0, 1.0, if naming.is_some() || on || keyed { p.primary } else { p.outline_variant });
                let name = naming.as_ref().map(|n| n.1.clone()).or_else(|| self.groups().get(*g).map(|g| g.name.clone())).unwrap_or_default();
                text(c, &name, x + 8.0, mid, 14.0, w - 20.0, true, p.on_surface);
                if naming.is_some() { c.rounded_rect(x + 9.0 + Canvas::text_width(&fonts, &name, 14.0, Weight::Medium).min(w - 20.0), y + 6.0, 1.5, h - 12.0, 0.0, p.primary); }
            }
            Piece::Add => {
                back(c, 8.0);
                c.symbol(Symbol::Plus, x + 18.0, mid, 13.0, p.primary);
                text(c, "New group", x + 34.0, mid, 14.0, w, true, p.on_surface);
            }
            Piece::Back(name) => {
                if on || keyed { c.rounded_rect(x, y, Canvas::text_width(&fonts, name, 14.0, Weight::Medium) + 44.0, h, 8.0, p.on_surface.with_alpha(0.08)); }
                c.symbol(Symbol::ArrowLeft, x + 17.0, mid, 13.0, p.on_surface);
                text(c, name, x + 34.0, mid, 14.0, w - 40.0, true, p.on_surface);
            }
            Piece::Late(i) => {
                back(c, 9.0);
                let Some(late) = self.launcher.late.get(*i).cloned() else { return };
                let (name, game) = match &late.what {
                    LateOf::File(f) => { self.file_picture(c, f, x + 10.0, mid - 16.0, 32.0); (f.file_name().unwrap_or_default().to_string_lossy().into_owned(), false) }
                    LateOf::App(id) => { let Some(i) = self.app_by_id(id) else { return }; self.app_picture(c, i, x + 10.0, mid - 16.0, 32.0); (self.apps[i].name.clone(), true) }
                };
                text(c, &name, x + 54.0, mid - 9.0, 14.5, w - 62.0, true, p.on_surface);
                text(c, &start::when_said(late.when, game, chrono::Local::now()), x + 54.0, mid + 10.0, 12.5, w - 62.0, false, p.on_surface_variant);
            }
            Piece::Found(i) => {
                back(c, 9.0);
                let Some(found) = self.launcher.found.get(*i).cloned() else { return };
                match found {
                    Found::Sum(is) => {
                        text(c, &format!("= {is}"), x + 14.0, mid, 24.0, w - 190.0, true, p.on_surface);
                        c.text(&fonts, "Enter copies it", x + w - 14.0, mid, 13.0, Weight::Regular, Align::End, p.on_surface_variant);
                    }
                    Found::App(a) => { self.app_picture(c, a, x + 12.0, mid - 14.0, 28.0); let name = self.apps.get(a).map(|a| a.name.clone()).unwrap_or_default(); text(c, &name, x + 54.0, mid, 14.5, w - 64.0, true, p.on_surface); }
                    Found::Page(n) => { c.symbol(Symbol::Settings, x + 26.0, mid, 19.0, p.on_surface_variant); text(c, start::PAGES[n].1, x + 54.0, mid, 14.5, w - 64.0, true, p.on_surface); }
                    Found::File(f) => {
                        self.file_picture(c, &f, x + 10.0, mid - 16.0, 32.0);
                        let home = config::home();
                        let dir = f.parent().map(|d| d.strip_prefix(&home).map_or_else(|_| d.display().to_string(), |d| if d.as_os_str().is_empty() { "Home".into() } else { d.to_string_lossy().replace('/', " › ") })).unwrap_or_default();
                        text(c, &f.file_name().unwrap_or_default().to_string_lossy(), x + 54.0, mid - 9.0, 14.5, w - 64.0, true, p.on_surface);
                        text(c, &dir, x + 54.0, mid + 10.0, 12.5, w - 64.0, false, p.on_surface_variant);
                    }
                }
            }
            Piece::Says(t) => { let t = Canvas::ellipsize(&fonts, t, 15.0, Weight::Regular, w); c.text(&fonts, &t, x + w / 2.0, mid, 15.0, Weight::Regular, Align::Center, p.on_surface_variant); }
        }
    }

    /// What's pinned, in the looks that have no tiles: a picture with its name under it, or beside it.
    fn pinned_app(&mut self, c: &mut Canvas, r: R, app: usize) {
        let (x, y, w, h) = r;
        if self.start.look == Look::Glass { self.app_picture(c, app, x + 9.0, y + h / 2.0 - 19.0, 38.0); } else { self.app_picture(c, app, x + (w - 42.0) / 2.0, y + 14.0, 42.0); }
        let (name, more) = self.apps.get(app).map(|a| (a.name.clone(), !a.can.is_empty())).unwrap_or_default();
        self.pinned_name(c, r, &name, more);
    }

    fn pinned_name(&mut self, c: &mut Canvas, r: R, name: &str, more: bool) {
        let ((x, y, w, h), fonts, p) = (r, self.fonts.clone(), self.palette.clone());
        if self.start.look == Look::Glass {
            c.text(&fonts, &Canvas::ellipsize(&fonts, name, 15.5, Weight::Medium, w - 92.0), x + 59.0, y + h / 2.0, 15.5, Weight::Medium, Align::Start, p.on_surface);
            // (there's more it can do: the arrow opens it)
            if more { let (ax, ay) = (x + w - 16.0, y + h / 2.0); c.polygon(&[(ax - 4.0, ay - 5.0), (ax - 4.0, ay + 5.0), (ax + 4.0, ay)], p.on_surface_variant, 0.0, p.on_surface_variant); }
        } else {
            c.text(&fonts, &Canvas::ellipsize(&fonts, name, 13.0, Weight::Medium, w - 8.0), x + w / 2.0, y + 74.0, 13.0, Weight::Medium, Align::Center, p.on_surface);
        }
    }

    /// An app's picture with its name under it; on a wide tile they stand at the left.
    fn tile_app(&mut self, c: &mut Canvas, r: R, app: usize) {
        let (x, y, w, h) = r;
        let wide = w > 190.0;
        self.app_picture(c, app, if wide { x + 13.0 } else { x + (w - 42.0) / 2.0 }, y + 13.0, 42.0);
        let (fonts, ink) = (self.fonts.clone(), self.palette.on_surface);
        let name = self.apps.get(app).map(|a| Canvas::ellipsize(&fonts, &a.name, 13.0, Weight::Medium, w - 16.0)).unwrap_or_default();
        let (at, align) = if wide { (x + 13.0, Align::Start) } else { (x + w / 2.0, Align::Center) };
        c.text(&fonts, &name, at, y + h - 20.0, 13.0, Weight::Medium, align, ink);
    }
}

/// The desktop's colors on white paper.
fn on_paper(p: &super::Palette) -> super::Palette {
    let of = |r, g, b| Color::from_u8(r, g, b);
    super::Palette {
        on_surface: of(0x24, 0x1a, 0x16), on_surface_variant: of(0x75, 0x66, 0x5d), outline_variant: of(0xa8, 0x9c, 0x94),
        surface_container_lowest: of(255, 255, 255), surface_container_low: of(0xfa, 0xf3, 0xee), surface_container: of(0xff, 0xfa, 0xf6),
        surface_container_high: of(0xf3, 0xe9, 0xe2), surface_container_highest: of(0xea, 0xde, 0xd6),
        primary: p.primary_container.layer(of(0, 0, 0), 0.25), ..p.clone()
    }
}

/// The little cross on a tile while they're being changed.
fn off_at(r: R) -> R { (r.0 + r.2 - 27.0, r.1 + 5.0, 22.0, 22.0) }

fn song_buttons(r: R) -> [(R, &'static str); 2] {
    let y = r.1 + 19.0;
    [((r.0 + r.2 - 74.0, y, 32.0, 32.0), "PlayPause"), ((r.0 + r.2 - 41.0, y, 32.0, 32.0), "Next")]
}

/// The sky in one little picture: sun or moon, and what's in front of it.
pub(super) fn draw_sky(c: &mut Canvas, x: f32, y: f32, r: f32, sky: &start::Weather, p: &super::Palette) {
    let light = if sky.day { Color::from_u8(245, 181, 61) } else { Color::from_u8(255, 224, 150) };
    if sky.code <= 2 { c.circle(x, y, r, light); c.circle(x - r * 0.11, y - r * 0.11, r * 0.72, light.layer(Color::from_u8(255, 255, 255), 0.3)); }
    if sky.code >= 2 {
        let cloud = p.on_surface.with_alpha(if sky.code == 2 { 0.95 } else { 0.8 });
        c.circle(x - 8.0, y + 5.0, 8.0, cloud);
        c.circle(x + 2.0, y, 10.5, cloud);
        c.circle(x + 11.0, y + 6.0, 7.0, cloud);
        c.rounded_rect(x - 9.0, y + 4.0, 21.0, 9.0, 4.0, cloud);
    }
    let (wet, snow) = (matches!(sky.code, 51..=67 | 80..=82 | 95..=99), matches!(sky.code, 71..=77 | 85 | 86));
    if wet || snow { for dx in [-7.0, 1.0, 9.0] { if snow { c.circle(x + dx, y + 18.0, 1.8, p.on_surface); } else { c.line(x + dx, y + 15.0, x + dx - 2.0, y + 21.0, 1.8, Color::from_u8(90, 170, 240)); } } }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ui() -> Ui {
        let config = config::Config::default();
        let seed = crate::theme::Color::from_u8(0, 120, 215);
        Ui::new(&config, &crate::theme::Theme { palette: crate::theme::Palette::windows(seed, false), seed, dark: false, radius: 12.0, wallpaper: None })
    }
    fn screen(w: i32, h: i32) -> Rectangle<i32, Logical> { Rectangle::from_size((w, h).into()) }

    #[test]
    fn whatever_is_seen_is_what_is_pressed() {
        let mut ui = ui();
        ui.open_launcher();
        for (w, h) in [(1920, 1080), (1280, 800), (640, 400), (800, 1280)] {
            for (look, size) in [(Look::Lumen, Big::Small), (Look::Lumen, Big::Big), (Look::Lumen, Big::Whole), (Look::Eleven, Big::Small), (Look::Eleven, Big::Big), (Look::Eleven, Big::Whole), (Look::Glass, Big::Big)] {
                (ui.start.look, ui.start.size) = (look, size);
                ui.launcher.close();
                ui.open_launcher();
                let output = screen(w, h);
                let card = ui.start_card(output);
                ui.launcher.late = (0..9).map(|i| Late { what: LateOf::File(format!("/h/{i}.txt").into()), when: 10 }).collect();
                assert!(card.loc.x >= 0 && card.loc.y >= 0 && card.loc.x + card.size.w <= w && card.loc.y + card.size.h <= h, "{w} {look:?} {size:?}");
                let lay = Lay::of(card.size.w as f32, card.size.h as f32, &ui.start);
                let mut seen = 0;
                for (r, spot, part) in ui.spots(lay) {
                    assert!(r.0 >= 0.0 && r.0 + r.2 <= lay.w + 0.5, "{spot:?} is in it at {w} {look:?} {size:?}");
                    let (x, y) = (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0);
                    if part.is_some_and(|p| !within(lay.part(p), x, y)) { continue; }
                    seen += 1;
                    assert_eq!(ui.launcher_hit(output, (card.loc.x as f64 + x as f64, card.loc.y as f64 + y as f64).into()), Hit::Start(spot));
                }
                assert!(seen > 3, "{seen} at {w} {look:?} {size:?}");
                if size != Big::Whole { assert_eq!(ui.launcher_hit(output, (card.loc.x as f64 + 2.0, card.loc.y as f64 - 2.0).into()), Hit::LauncherBackdrop); }
            }
        }
    }

    #[test]
    fn a_tile_and_the_same_app_in_the_list_are_two_things() {
        let mut ui = ui();
        ui.open_launcher();
        let lay = Lay::of(1120.0, 690.0, &ui.start);
        let both: Vec<Spot> = ui.spots(lay).into_iter().map(|s| s.1).filter(|s| ui.spot_app(s).is_some_and(|i| ui.apps[i].id == "brackhorn-terminal")).collect();
        assert!(both.iter().any(|s| matches!(s, Spot::App(_))) && both.iter().any(|s| matches!(s, Spot::Tile(..))), "{both:?}");
    }

    #[test]
    fn the_keyboard_alone_is_enough() {
        let mut ui = ui();
        ui.open_launcher();
        let (out, none) = (screen(1280, 800), ModifiersState::default());
        let press = |ui: &mut Ui, k: Keysym, t: Option<&str>| ui.start_key(out, k, &none, t.map(String::from));
        press(&mut ui, Keysym::Down, None);
        assert!(matches!(ui.launcher.at, Some(Spot::App(_))));
        press(&mut ui, Keysym::Right, None);
        assert!(matches!(ui.launcher.at, Some(Spot::Tile(..) | Spot::Late(_) | Spot::Edit)), "{:?}", ui.launcher.at);
        for _ in 0..3 { press(&mut ui, Keysym::Left, None); }
        assert!(matches!(ui.launcher.at, Some(Spot::Place(_) | Spot::Power)), "{:?}", ui.launcher.at);
        // Every app in the list is come to, and is in sight when it is.
        ui.launcher.at = None;
        for _ in 0..ui.apps.len() + 2 { press(&mut ui, Keysym::Down, None); }
        let lay = Lay::of(1120.0, 690.0, &ui.start);
        let at = ui.launcher.at.clone().unwrap();
        let r = ui.spots(lay).into_iter().find(|s| s.1 == at).unwrap().0;
        assert!(r.1 >= TOP - 1.0 && r.1 + r.3 <= lay.h + 1.0, "{at:?} {r:?}");
        for c in "calc".chars() { press(&mut ui, Keysym::NoSymbol, Some(&c.to_string())); }
        assert!(matches!(ui.launcher.found.first(), Some(Found::App(i)) if ui.apps[*i].id == "brackhorn-calculator"));
        assert!(matches!(press(&mut ui, Keysym::Return, None), Act::Press(Spot::Found(0))));
        press(&mut ui, Keysym::Escape, None);
        assert!(ui.launcher.query.is_empty());
        for c in ["6", "*", "7"] { press(&mut ui, Keysym::NoSymbol, Some(c)); }
        assert_eq!(ui.launcher.found.first(), Some(&Found::Sum("42".into())));
        press(&mut ui, Keysym::Escape, None);
        assert!(matches!(press(&mut ui, Keysym::Escape, None), Act::Close));
    }

    #[test]
    fn a_folder_opens_and_closes_and_a_group_gets_a_name() {
        let mut ui = ui();
        let mut groups = ui.groups();
        start::change(&mut groups, Change::Fold("brackhorn-terminal".into(), None));
        ui.start.groups = groups;
        ui.open_launcher();
        ui.launcher.open_folder(Some("Folder".into()));
        let lay = Lay::of(1120.0, 690.0, &ui.start);
        assert!(ui.spots(lay).iter().any(|s| matches!(s.1, Spot::Inside(i) if ui.apps[i].id == "brackhorn-terminal")));
        let (out, none) = (screen(1920, 1080), ModifiersState::default());
        ui.start_key(out, Keysym::Escape, &none, None);
        assert!(!ui.spots(lay).iter().any(|s| matches!(s.1, Spot::Inside(_))) && ui.launcher.is_open());
        ui.launcher.start_naming(0, "Pla".into());
        ui.start_key(out, Keysym::NoSymbol, &none, Some("y".into()));
        assert!(matches!(ui.start_key(out, Keysym::Return, &none, None), Act::Change(Change::Name(0, n)) if n == "Play"));
    }
}
