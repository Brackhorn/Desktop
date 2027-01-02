//! The icons on the desktop: the same folder, menus, undo and dragging as in a Files window, on the wallpaper under every window.
//! `brackhorn-files --desktop`, started by the desktop and started again if it ever ends.

use std::{collections::BTreeMap, os::unix::fs::PermissionsExt, path::{Path, PathBuf}, time::Instant};

use brackhorn_ui::canvas::Canvas;
use smithay_client_toolkit::{
    compositor::FrameCallbackData,
    reexports::client::{Connection, QueueHandle, globals::GlobalList, protocol::{wl_shm, wl_surface::WlSurface}},
    seat::keyboard::{KeyEvent, Keysym},
    shell::{WaylandSurface, wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure}, xdg::{XdgSurface, window::Window}},
};
use tiny_skia::Pixmap;

use crate::{App, MenuCmd, kind::{self, Kind}, model::{self, Entry}, thumbs, ui::{Field, Grid, Hit, Menu, MenuItem}};

/// What the files are drawn on: a window, or the desktop itself.
pub enum Face { Window(Window), Layer(LayerSurface) }

impl Face {
    pub fn wl_surface(&self) -> &WlSurface { match self { Face::Window(w) => w.wl_surface(), Face::Layer(l) => l.wl_surface() } }
    pub fn commit(&self) { match self { Face::Window(w) => w.commit(), Face::Layer(l) => l.commit() } }
    pub fn set_title(&self, t: String) { if let Face::Window(w) = self { w.set_title(t); } }
    pub fn sized(&self, w: u32, h: u32) { if let Face::Window(x) = self { x.xdg_surface().set_window_geometry(0, 0, w as i32, h as i32); } }
}

/// Small, medium, large.
const SIZES: [f32; 3] = [36.0, 50.0, 76.0];
const EDGE: f32 = 18.0;
const GAP: f32 = 8.0;

/// The menu on a sheet of its own over the windows, so none of them is on top of it.
struct Sheet { surface: LayerSurface, scale: brackhorn_app::SurfaceScale, ready: bool }

pub struct Desk {
    shell: LayerShell,
    globals: GlobalList,
    file: PathBuf,
    /// Where somebody put each thing: its name, then how far across and down.
    places: BTreeMap<String, (usize, usize)>,
    size: usize,
    hidden: bool,
    pub cells: Vec<(usize, usize)>,
    /// The bar's own room: left, top, right, bottom.
    bar: [f32; 4],
    config: Option<std::time::SystemTime>,
    sheet: Option<Sheet>,
    /// The files under an open menu are drawn once, not with every move over it.
    under_drawn: bool,
    /// The one held while icons are dragged.
    pub held: Option<usize>,
    said: (String, Option<Instant>),
    icons: BTreeMap<(PathBuf, u64, u32), Option<Pixmap>>,
}

fn config_file(name: &str) -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| model::home().join(".config")).join("brackhorn").join(name)
}

/// The Desktop folder, made when there isn't one.
pub fn folder() -> PathBuf {
    let d = model::user_dirs().into_iter().find(|(n, _)| n == "Desktop").map(|x| x.1).unwrap_or_else(|| model::home().join("Desktop"));
    let _ = std::fs::create_dir_all(&d);
    d
}

/// The room the bar takes, from the desktop's own settings: (which side, whether it's away).
fn bar_of(text: &str) -> [f32; 4] {
    let (mut here, mut edge, mut hide) = (false, "bottom".to_string(), false);
    for l in text.lines().map(str::trim) {
        if l.starts_with('[') { here = l == "[bar]"; continue }
        let Some((k, v)) = l.split_once('=').filter(|_| here) else { continue };
        match k.trim() { "edge" => edge = v.trim().trim_matches('"').to_string(), "hide" => hide = v.trim() == "true", _ => {} }
    }
    match (hide, edge.as_str()) { (true, _) => [0.0; 4], (_, "top") => [0.0, 44.0, 0.0, 0.0], (_, "left") => [68.0, 0.0, 0.0, 0.0], (_, "right") => [0.0, 0.0, 68.0, 0.0], _ => [0.0, 0.0, 0.0, 44.0] }
}

fn read_places(text: &str) -> (BTreeMap<String, (usize, usize)>, usize, bool) {
    let (mut places, mut size, mut hidden) = (BTreeMap::new(), 1, false);
    for l in text.lines() {
        let p: Vec<&str> = l.split('\t').collect();
        match p.as_slice() {
            ["size", n] => size = n.parse().unwrap_or(1).min(SIZES.len() - 1),
            ["hidden"] => hidden = true,
            ["at", x, y, name] => if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) { places.insert(name.to_string(), (x, y)); },
            _ => {}
        }
    }
    (places, size, hidden)
}

fn write_places(places: &BTreeMap<String, (usize, usize)>, size: usize, hidden: bool) -> String {
    let mut out = format!("size\t{size}\n");
    if hidden { out.push_str("hidden\n"); }
    for (n, (x, y)) in places.iter().filter(|(n, _)| !n.contains(['\n', '\t'])) { out.push_str(&format!("at\t{x}\t{y}\t{n}\n")); }
    out
}

/// Every thing's place: where it was put, or the first free one, down and then across.
fn lay(names: &[&str], places: &BTreeMap<String, (usize, usize)>, (cols, rows): (usize, usize)) -> Vec<(usize, usize)> {
    let mut taken = std::collections::HashSet::new();
    let mut out: Vec<Option<(usize, usize)>> = names.iter().map(|n| places.get(*n).copied().filter(|&(x, y)| x < cols && y < rows && taken.insert((x, y)))).collect();
    let mut free = (0..cols).flat_map(|x| (0..rows).map(move |y| (x, y))).filter(|c| !taken.contains(c)).collect::<Vec<_>>().into_iter();
    for o in out.iter_mut().filter(|o| o.is_none()) { *o = Some(free.next().unwrap_or((cols - 1, rows - 1))); }
    out.into_iter().flatten().collect()
}

/// The things chosen go as far as the one that's held did; what was in the way finds a place near.
fn moved(cells: &[(usize, usize)], chosen: &[usize], by: (isize, isize), (cols, rows): (usize, usize)) -> Vec<(usize, usize)> {
    let mut out = cells.to_vec();
    let mut taken: std::collections::HashSet<(usize, usize)> = cells.iter().enumerate().filter(|(i, _)| !chosen.contains(i)).map(|(_, c)| *c).collect();
    for &i in chosen {
        let want = ((cells[i].0 as isize + by.0).clamp(0, cols as isize - 1), (cells[i].1 as isize + by.1).clamp(0, rows as isize - 1));
        let to = (0..cols).flat_map(|x| (0..rows).map(move |y| (x, y))).filter(|c| !taken.contains(c))
            .min_by_key(|c| (c.0 as isize - want.0).pow(2) + (c.1 as isize - want.1).pow(2)).unwrap_or(cells[i]);
        taken.insert(to);
        out[i] = to;
    }
    out
}

/// A program's own file: its name, what it starts and its picture.
pub fn launcher(path: &Path) -> Option<(String, String, String)> {
    let text = std::fs::read_to_string(path).ok()?;
    let part = text.split("[Desktop Entry]").nth(1)?.split("\n[").next()?;
    let get = |k: &str| part.lines().find_map(|l| l.trim().strip_prefix(k)?.trim_start().strip_prefix('=')).unwrap_or("").trim().to_string();
    Some((get("Name"), get("Exec"), get("Icon"))).filter(|x| !x.1.is_empty())
}

fn icon_file(name: &str) -> Option<PathBuf> {
    if name.starts_with('/') { return Some(PathBuf::from(name)).filter(|p| p.is_file()) }
    if name.is_empty() { return None }
    let roots = [model::home().join(".local/share"), "/usr/local/share".into(), "/usr/share".into(), "/var/lib/flatpak/exports/share".into(), model::home().join(".local/share/flatpak/exports/share")];
    for r in &roots {
        for d in ["icons/hicolor/256x256/apps", "icons/hicolor/128x128/apps", "icons/hicolor/scalable/apps", "icons/hicolor/96x96/apps", "icons/hicolor/64x64/apps", "icons/hicolor/48x48/apps", "icons/breeze/apps/48", "icons/Papirus/64x64/apps", "pixmaps", "icons/hicolor/32x32/apps"] {
            for x in ["png", "svg"] { let p = r.join(d).join(format!("{name}.{x}")); if p.is_file() { return Some(p) } }
        }
    }
    None
}

impl Desk {
    pub fn new(shell: LayerShell, globals: GlobalList) -> Desk {
        let file = config_file("desktop-icons");
        let read = |p: &Path| std::fs::read_to_string(p).ok().filter(|t| t.starts_with("size\t"));
        let (places, size, hidden) = read_places(&read(&file).or_else(|| read(&file.with_extension("bak"))).unwrap_or_default());
        Desk { shell, globals, file, places, size, hidden, cells: Vec::new(), bar: bar_of(&std::fs::read_to_string(config_file("config.toml")).unwrap_or_default()), config: None, sheet: None, under_drawn: false, held: None, said: Default::default(), icons: BTreeMap::new() }
    }

    fn save(&self) {
        let text = write_places(&self.places, self.size, self.hidden);
        let temp = self.file.with_extension("tmp");
        if let Some(d) = self.file.parent() { let _ = std::fs::create_dir_all(d); }
        if std::fs::write(&temp, text).is_ok() {
            if self.file.exists() { let _ = std::fs::copy(&self.file, self.file.with_extension("bak")); }
            let _ = std::fs::rename(temp, &self.file);
        }
    }

    pub fn tile(&self) -> f32 { SIZES[self.size] }
    fn cell(&self) -> (f32, f32) { (self.tile() + 54.0, self.tile() + 62.0) }

    fn many(&self, w: f32, h: f32) -> (usize, usize) {
        let (cw, ch) = self.cell();
        let fit = |room: f32, one: f32| (((room - EDGE * 2.0 + GAP) / (one + GAP)).floor() as usize).max(1);
        (fit(w - self.bar[0] - self.bar[2], cw), fit(h - self.bar[1] - self.bar[3], ch))
    }

    pub fn grid(&self) -> Grid<'_> { Grid { cells: &self.cells, from: (self.bar[0] + EDGE, self.bar[1] + EDGE), cell: self.cell(), gap: GAP } }

    fn cell_at(&self, x: f32, y: f32) -> (isize, isize) {
        let (g, (cw, ch)) = (self.grid(), self.cell());
        (((x - g.from.0) / (cw + GAP)).floor() as isize, ((y - g.from.1) / (ch + GAP)).floor() as isize)
    }
}

/// Home and the Trash are always there: opened, never moved away, renamed or thrown out.
fn fixed(e: &Entry) -> bool { e.path == model::home() || e.path == model::trash_dir().join("files") }

impl App {
    /// What's on the desktop: Home, what's in its folder, the Trash.
    pub fn desk_entries(&mut self) {
        let Some(d) = &self.desk else { return };
        if d.hidden { self.all.clear(); return }
        let place = |name: &str, path: PathBuf| Entry { path, name: name.into(), kind: Kind::Folder, is_dir: true, size: 0, mtime: 0, hidden: false, about: None };
        for e in self.all.iter_mut().filter(|e| !e.is_dir && kind::ext(&e.path) == "desktop") {
            if let Some((name, ..)) = launcher(&e.path).filter(|l| !l.0.is_empty()) { e.name = name; }
        }
        self.all.insert(0, place("Home", model::home()));
        self.all.push(place("Trash", model::trash_dir().join("files")));
    }

    pub fn desk_lay(&mut self) {
        let Some(d) = self.desk.as_mut() else { return };
        let names: Vec<String> = self.entries.iter().map(key).collect();
        d.cells = lay(&names.iter().map(String::as_str).collect::<Vec<_>>(), &d.places, d.many(self.width as f32, self.height as f32));
        self.tile = d.tile();
    }

    pub fn desk_paths(&self, paths: Vec<PathBuf>) -> Vec<PathBuf> {
        if self.desk.is_none() { return paths }
        let trash = model::trash_dir().join("files");
        paths.into_iter().filter(|p| *p != model::home() && *p != trash).collect()
    }

    /// Whether letting go here only puts icons somewhere else on the desktop.
    pub fn desk_moves(&self, x: f32, y: f32) -> bool {
        self.desk.as_ref().is_some_and(|d| d.held.is_some()) && self.drag.is_some() && !self.modifiers.ctrl && match self.view().hit(x, y) {
            Some(Hit::Empty) | None => true,
            Some(Hit::Item(i)) => self.entries.get(i).is_some_and(|e| !e.is_dir || self.selected.contains(&i)),
            _ => false,
        }
    }

    pub fn desk_put(&mut self, x: f32, y: f32) {
        let chosen: Vec<usize> = self.selected.iter().copied().collect();
        let (w, h) = (self.width as f32, self.height as f32);
        let Some(d) = self.desk.as_mut() else { return };
        let Some(held) = d.held.take().and_then(|i| d.cells.get(i).copied()) else { return };
        let to = d.cell_at(x, y);
        let many = d.many(w, h);
        d.cells = moved(&d.cells, &chosen, (to.0 - held.0 as isize, to.1 - held.1 as isize), many);
        // (all of them stay where they are now, so nothing slides into a gap)
        for (e, c) in self.entries.iter().zip(&d.cells) { d.places.insert(key(e), *c); }
        d.save();
        self.dirty = true;
    }

    pub fn desk_icon(&self, e: &Entry, px: u32) -> Option<Pixmap> { self.desk.as_ref()?.icons.get(&(e.path.clone(), e.mtime, px)).cloned().flatten() }

    pub fn desk_icons(&mut self, px: u32) {
        let Some(d) = self.desk.as_mut() else { return };
        for e in self.entries.iter().filter(|e| !e.is_dir && kind::ext(&e.path) == "desktop") {
            d.icons.entry((e.path.clone(), e.mtime, px)).or_insert_with(|| {
                let p = icon_file(&launcher(&e.path)?.2)?;
                let kind = if kind::ext(&p) == "svg" { Kind::Svg } else { Kind::Image };
                thumbs::one(&p, kind, px)
            });
        }
    }

    /// Opened from the desktop: a folder in a window, a program by starting it.
    pub fn desk_open(&mut self, i: usize) -> bool {
        if self.desk.is_none() { return false }
        let Some(e) = self.entries.get(i).cloned() else { return true };
        if e.is_dir {
            let me = std::env::current_exe().unwrap_or_else(|_| "brackhorn-files".into());
            model::spawn(&format!("{} {}", model::shell_quote(&me.to_string_lossy()), model::shell_quote(&e.path.to_string_lossy())));
            return true;
        }
        if kind::ext(&e.path) != "desktop" { return false }
        if e.path.metadata().is_ok_and(|m| m.permissions().mode() & 0o111 != 0) { self.desk_start(&e.path); return true }
        // One that came from somewhere: asked about once.
        let (x, y) = (self.pointer_pos.0 as f32, self.pointer_pos.1 as f32);
        self.menu = Some(Menu::new(x, y, vec![(format!("Start {}?", e.name), MenuCmd::CancelDelete), ("Yes, always".into(), MenuCmd::Start(e.path)), ("No".into(), MenuCmd::CancelDelete)]));
        true
    }

    pub fn desk_start(&mut self, path: &Path) {
        if let Ok(m) = path.metadata() { let mut p = m.permissions(); p.set_mode(p.mode() | 0o100); let _ = std::fs::set_permissions(path, p); }
        match launcher(path) {
            Some((_, exec, _)) => model::spawn(&without_codes(&exec)),
            None => self.status = "Nothing in this file says what to start".into(),
        }
    }

    pub fn desk_menu(&mut self, x: f32, y: f32, on: Option<usize>) {
        let mut items = Vec::new();
        if let Some(i) = on {
            if !self.selected.contains(&i) { self.selected = [i].into(); self.anchor = Some(i); }
            let e = self.entries[i].clone();
            items.push(MenuItem::new("Open", MenuCmd::Open));
            if fixed(&e) {
                if e.name == "Trash" { items.push(MenuItem::new("Empty Trash…", MenuCmd::EmptyTrash)); }
            } else {
                let mime = kind::mime(&e.path, e.kind);
                let with: Vec<MenuItem> = if e.is_dir { Vec::new() } else { model::apps_for(&self.apps, &mime).into_iter().take(9)
                    .filter_map(|app| Some(MenuItem::new(app.name.clone(), MenuCmd::OpenWith(self.apps.iter().position(|a| a.id == app.id)?)))).collect() };
                if !with.is_empty() { items.push(MenuItem { more: with, ..MenuItem::new("Open with", MenuCmd::More) }); }
                items.push(MenuItem::new("Cut", MenuCmd::Cut));
                items.push(MenuItem::new("Copy", MenuCmd::Copy));
                items.push(MenuItem::new("Rename", if self.selected.len() > 1 { MenuCmd::RenameMany } else { MenuCmd::Rename }));
                items.push(MenuItem::new("Move to Trash", MenuCmd::Trash));
                items.push(MenuItem::new("Properties", MenuCmd::Properties));
            }
        } else {
            self.selected.clear();
            items.push(MenuItem::new("New folder", MenuCmd::NewFolder));
            if self.clipboard.is_some() || self.data_device.as_ref().is_some_and(|d| d.data().selection_offer().is_some()) { items.push(MenuItem::new("Paste", MenuCmd::Paste)); }
            if let Some(w) = self.history.undo_words() { items.push(MenuItem::new(format!("Undo {w}"), MenuCmd::Undo)); }
            items.push(MenuItem::new("Open terminal here", MenuCmd::OpenTerminal));
            items.push(MenuItem::new("Change the picture", MenuCmd::Settings("personalization")));
            items.push(MenuItem::new("Display settings", MenuCmd::Settings("display")));
        }
        let (size, hidden) = self.desk.as_ref().map_or((1, false), |d| (d.size, d.hidden));
        if !hidden { items.push(MenuItem::new("Line up the icons", MenuCmd::LineUp)); }
        let mut more: Vec<MenuItem> = ["Small", "Medium", "Large"].iter().enumerate().map(|(i, t)| MenuItem { keys: if i == size { "Now".into() } else { String::new() }, ..MenuItem::new(*t, MenuCmd::IconSize(i)) }).collect();
        more.push(MenuItem::new(if hidden { "Show them" } else { "Hide them" }, MenuCmd::HideIcons(!hidden)));
        items.push(MenuItem { more, ..MenuItem::new("Icons", MenuCmd::More) });
        for item in &mut items { item.keys = crate::keys_of(&item.cmd).into(); }
        self.menu = Some(Menu { x, y, items, open: None });
        self.dirty = true;
    }

    pub fn desk_run(&mut self, cmd: &MenuCmd) {
        let Some(d) = self.desk.as_mut() else { return };
        match cmd {
            MenuCmd::LineUp => d.places.clear(),
            MenuCmd::IconSize(n) => d.size = *n,
            MenuCmd::HideIcons(on) => d.hidden = *on,
            _ => return,
        }
        d.save();
        self.reload();
    }

    /// Keys on the desktop. False for the ones that do what they do in a window.
    pub fn desk_key(&mut self, e: &KeyEvent) -> bool {
        if self.desk.is_none() || self.edit.is_some() { return false }
        let m = self.modifiers;
        let step = match e.keysym { Keysym::Left => (-1, 0), Keysym::Right => (1, 0), Keysym::Up => (0, -1), Keysym::Down => (0, 1), _ => (0, 0) };
        if step != (0, 0) && !m.alt && !m.ctrl && !self.entries.is_empty() {
            let cells = &self.desk.as_ref().unwrap().cells;
            let at = self.anchor.filter(|i| *i < cells.len());
            let next = match at {
                None => 0,
                Some(i) => (0..cells.len()).filter(|&n| {
                    let (dx, dy) = (cells[n].0 as i32 - cells[i].0 as i32, cells[n].1 as i32 - cells[i].1 as i32);
                    if step.0 != 0 { dx * step.0 > 0 } else { dy * step.1 > 0 }
                }).min_by_key(|&n| {
                    let (dx, dy) = ((cells[n].0 as i32 - cells[i].0 as i32).abs(), (cells[n].1 as i32 - cells[i].1 as i32).abs());
                    if step.0 != 0 { dx + dy * 100 } else { dy + dx * 100 }
                }).unwrap_or(i),
            };
            if !m.shift { self.selected.clear(); }
            self.selected.insert(next);
            self.anchor = Some(next);
            self.dirty = true;
            return true;
        }
        match e.keysym {
            Keysym::Return | Keysym::KP_Enter | Keysym::Delete | Keysym::F2 | Keysym::F5 | Keysym::Escape => false,
            Keysym::a | Keysym::z | Keysym::y | Keysym::Z | Keysym::x | Keysym::v | Keysym::c | Keysym::C | Keysym::N if m.ctrl => false,
            _ => {
                // A letter goes to the next thing that begins with it.
                if let Some(t) = e.utf8.as_deref().filter(|t| !t.trim().is_empty() && !m.ctrl && !m.alt && !t.chars().any(char::is_control)) {
                    let (t, n, from) = (t.to_lowercase(), self.entries.len(), self.anchor.map_or(0, |i| i + 1));
                    if let Some(i) = (0..n).map(|i| (from + i) % n).find(|&i| self.entries[i].name.to_lowercase().starts_with(&t)) { self.selected = [i].into(); self.anchor = Some(i); self.dirty = true; }
                }
                true
            }
        }
    }

    /// Once a second: the bar may have moved, and what was said goes by itself.
    pub fn desk_tick(&mut self) {
        let Some(d) = self.desk.as_mut() else { return };
        let now = std::fs::metadata(config_file("config.toml")).and_then(|m| m.modified()).ok();
        if now != d.config {
            d.config = now;
            let bar = bar_of(&std::fs::read_to_string(config_file("config.toml")).unwrap_or_default());
            if bar != d.bar { d.bar = bar; self.desk_lay(); self.dirty = true; }
        }
        let Some(d) = self.desk.as_mut() else { return };
        if self.status.is_empty() { d.said = Default::default(); return }
        if d.said.0 != self.status { d.said = (self.status.clone(), Some(Instant::now())); }
        if d.said.1.is_some_and(|t| t.elapsed().as_secs() >= 6) && self.edit.is_none() { self.status.clear(); self.dirty = true; }
    }

    pub fn on_sheet(&self, s: &WlSurface) -> bool { self.desk.as_ref().and_then(|d| d.sheet.as_ref()).is_some_and(|x| x.surface.wl_surface() == s) }

    /// The menu's own sheet comes and goes with it. True when that's all there was to draw.
    pub fn desk_sheet(&mut self, qh: &QueueHandle<Self>) -> bool {
        let Some(d) = self.desk.as_mut() else { return false };
        if self.menu.is_none() {
            // (its last picture is never answered for)
            if d.sheet.take().is_some() { self.frame_pending = false; }
            d.under_drawn = false;
            return false;
        }
        if d.sheet.is_none() {
            let s = sheet(&d.shell, qh, self.compositor.create_surface(qh), Layer::Top, "brackhorn-desktop-menu");
            let mut scale = brackhorn_app::SurfaceScale::bind(&d.globals, s.wl_surface(), qh);
            scale.set_preferred(self.scale.factor());
            s.commit();
            d.sheet = Some(Sheet { surface: s, scale, ready: false });
        }
        if !std::mem::replace(&mut d.under_drawn, true) { return false }
        let Some(ready) = d.sheet.as_ref().map(|s| s.ready) else { return false };
        self.dirty = false;
        if !ready { return true }
        let mut c = Canvas::new(self.width as f32, self.height as f32, self.scale.factor() as f32);
        self.view().draw_menu(&mut c);
        let (pw, ph) = c.physical_size();
        let format = if self.use_abgr { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };
        let Ok((buffer, out)) = self.pool.create_buffer(pw, ph, pw * 4, format) else { return true };
        let src = c.pixmap.data();
        if self.use_abgr { out[..src.len()].copy_from_slice(src); } else { for (d, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) { d.copy_from_slice(&[s[2], s[1], s[0], s[3]]); } }
        let Some(s) = self.desk.as_ref().and_then(|d| d.sheet.as_ref()) else { return true };
        let surface = s.surface.wl_surface();
        s.scale.apply(surface, self.width, self.height);
        surface.damage_buffer(0, 0, pw, ph);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        let _ = buffer.attach_to(surface);
        s.surface.commit();
        self.frame_pending = true;
        true
    }

    /// A launcher's name is in it, not on it.
    pub fn desk_rename(&mut self, path: &Path, name: &str) -> bool {
        if self.desk.is_none() || kind::ext(path) != "desktop" || launcher(path).is_none() { return false }
        let Ok(text) = std::fs::read_to_string(path) else { return false };
        let mut done = false;
        let new: Vec<String> = text.lines().filter(|l| !l.starts_with("Name[")).map(|l| if !done && l.starts_with("Name=") { done = true; format!("Name={name}") } else { l.into() }).collect();
        if done && let Err(e) = std::fs::write(path, new.join("\n") + "\n") { self.status = format!("Rename failed: {e}"); }
        done
    }
}

/// What a place is remembered by: a launcher by its file, as two may have one name.
fn key(e: &Entry) -> String { if fixed(e) { format!("{}/", e.name) } else { e.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() } }

fn without_codes(exec: &str) -> String {
    let mut out = String::new();
    let mut c = exec.chars();
    while let Some(x) = c.next() { if x != '%' { out.push(x) } else if c.next() == Some('%') { out.push('%') } }
    out.trim().to_string()
}

pub fn sheet(shell: &LayerShell, qh: &QueueHandle<App>, surface: WlSurface, layer: Layer, name: &str) -> LayerSurface {
    let s = shell.create_layer_surface(qh, surface, layer, Some(name.to_string()), None);
    s.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    s.set_exclusive_zone(-1);
    s.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
    s
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &LayerSurface) {
        // (its screen is gone: started again, it's on the one that's left)
        if !self.on_sheet(s.wl_surface()) { std::process::exit(3); }
        self.menu = None;
        self.dirty = true;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, s: &LayerSurface, c: LayerSurfaceConfigure, _: u32) {
        self.dirty = true;
        if self.on_sheet(s.wl_surface()) { if let Some(s) = self.desk.as_mut().and_then(|d| d.sheet.as_mut()) { s.ready = true; } return }
        if c.new_size.0 > 0 && c.new_size.1 > 0 { (self.width, self.height) = c.new_size; }
        self.configured = true;
        self.desk_lay();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_fill_down_and_keep_the_place_theyre_given() {
        let mut p = BTreeMap::new();
        assert_eq!(lay(&["a", "b", "c", "d"], &p, (3, 3)), [(0, 0), (0, 1), (0, 2), (1, 0)]);
        p.insert("c".to_string(), (0, 0));
        p.insert("d".to_string(), (9, 9));
        assert_eq!(lay(&["a", "b", "c", "d"], &p, (3, 3)), [(0, 1), (0, 2), (0, 0), (1, 0)], "one off the screen comes back onto it");
        assert_eq!(lay(&["a", "b", "c"], &BTreeMap::new(), (1, 2)), [(0, 0), (0, 1), (0, 1)], "too many are still all there");
    }

    #[test]
    fn dragging_several_keeps_them_as_they_were_and_off_the_others() {
        let c = [(0, 0), (0, 1), (0, 2), (2, 0)];
        assert_eq!(moved(&c, &[0, 1], (1, 0), (4, 4)), [(1, 0), (1, 1), (0, 2), (2, 0)]);
        let m = moved(&c, &[0], (2, 0), (4, 4));
        assert_ne!(m[0], (2, 0), "somebody's there");
        assert_eq!(m[1..], c[1..]);
        assert_eq!(moved(&c, &[3], (-9, -9), (4, 4))[3], (1, 0), "the nearest free one to the corner");
    }

    #[test]
    fn places_are_read_back_as_written() {
        let p: BTreeMap<String, (usize, usize)> = [("Trip plan.pdf".to_string(), (2, 5)), ("Home/".to_string(), (0, 0))].into();
        assert_eq!(read_places(&write_places(&p, 2, true)), (p, 2, true));
        assert_eq!(read_places(""), (BTreeMap::new(), 1, false));
    }

    #[test]
    fn the_bars_room_is_left_free() {
        assert_eq!(bar_of(""), [0.0, 0.0, 0.0, 44.0]);
        assert_eq!(bar_of("[x]\nedge = \"top\"\n[bar]\nedge = \"left\"\nhide = false\n"), [68.0, 0.0, 0.0, 0.0]);
        assert_eq!(bar_of("[bar]\nedge = \"left\"\nhide = true\n"), [0.0; 4]);
    }

    #[test]
    fn a_games_own_file_is_read_and_started_without_its_codes() {
        let f = std::env::temp_dir().join(format!("brackhorn-{}.desktop", std::process::id()));
        std::fs::write(&f, "[Desktop Entry]\nName=Red Road\nExec=steam steam://rungameid/42 %U\nIcon=steam_icon_42\n[Desktop Action x]\nName=No\n").unwrap();
        let l = launcher(&f).unwrap();
        assert_eq!((l.0.as_str(), without_codes(&l.1).as_str(), l.2.as_str()), ("Red Road", "steam steam://rungameid/42", "steam_icon_42"));
        assert_eq!(without_codes("a 100%% %f"), "a 100%");
        std::fs::remove_file(f).unwrap();
    }
}
