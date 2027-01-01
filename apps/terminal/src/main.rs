//! Brackhorn Terminal: a small Wayland terminal emulator.
//!
//! Terminal state and the PTY come from `alacritty_terminal`; drawing is done on
//! the CPU into a shared-memory buffer with an embedded font, using the colours
//! Brackhorn generated for the desktop.

mod colors;
mod input;
mod layout;
mod panel;
mod part;
mod prefs;
mod render;
mod side;
mod text;

use std::{
    collections::HashMap,
    fs::File,
    io::{Read, Write},
    os::fd::OwnedFd,
    sync::Arc,
    time::{Duration, Instant},
};

use alacritty_terminal::{
    event::Event as TermEvent,
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{TermMode, search::Match},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        DataDeviceManagerState, WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler},
    },
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{EventLoop, LoopHandle, PostAction, channel},
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{
                wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource,
                wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface,
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, PointerEvent, PointerEventKind, PointerHandler},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell, XdgSurface,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
    subcompositor::SubcompositorState,
};

use brackhorn_app::{Typing, TypingHandler, AppPalette, Canvas, Editor, Fonts, Symbol, find::FindHit, tabs::{Shown, TabHit, Tabs, TitleStrip}};

use crate::{
    colors::{Palette, mix},
    layout::{Node, Rect},
    panel::{Do, From as Opened, Menu, Row},
    part::{Begin, Part},
    prefs::Prefs,
    render::{Marks, Renderer},
    side::{Ctl, Panel, Quick},
};

const APP_ID: &str = "brackhorn-terminal";
#[cfg(test)]
const FONT_SIZE: f32 = prefs::SIZE as f32;
/// A blinking cursor stays when nothing was typed for this long, so a window at rest costs nothing.
const BLINKS_FOR: Duration = Duration::from_secs(12);
const BLINK: u128 = 500;
/// The room around the text of each part.
const PAD_X: u32 = 20;
const PAD_Y: u32 = 12;

/// Terminal dimensions in cells.
#[derive(Debug, Clone, Copy, PartialEq)]
struct GridSize {
    cols: usize,
    lines: usize,
}

impl Dimensions for GridSize {
    fn total_lines(&self) -> usize {
        self.lines
    }
    fn screen_lines(&self) -> usize {
        self.lines
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// A tab: the parts it's split into, the one typed in, and what it's called.
struct Tab {
    tree: Node,
    focus: u64,
    name: String,
}

struct Find {
    words: Editor,
    found: Vec<Match>,
    at: usize,
    /// The part `found` is in.
    part: u64,
    typing: bool,
    /// More was said since the last look.
    stale: bool,
    looked: Instant,
    hover: Option<FindHit>,
}

struct App {
    registry: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    data_devices: DataDeviceManagerState,
    data_device: Option<DataDevice>,
    copy_source: Option<(CopyPasteSource, String)>,
    pool: SlotPool,
    window: Window,
    loop_handle: LoopHandle<'static, App>,

    parts: HashMap<u64, Part>,
    tabs: Vec<Tab>,
    tab: usize,
    last_id: u64,
    said: channel::Sender<(u64, TermEvent)>,
    strip: Option<TitleStrip>,
    tab_hover: Option<TabHit>,
    menu: Option<Menu>,
    find: Option<Find>,
    prefs: Prefs,
    shells: Vec<prefs::Shell>,
    pcs: Vec<String>,
    side: Option<Panel>,
    quick_hover: Option<usize>,
    /// Ctrl and Alt from the quick keys: they count for the next key.
    held: (bool, bool),
    /// The part something dragged is over.
    drop_on: Option<u64>,
    /// It's over the window itself, not its tabs.
    drag_here: bool,
    typed: Instant,
    lit: bool,
    fonts: Arc<Fonts>,
    look: AppPalette,
    renderer: Renderer,
    palette: Palette,

    width: u32,
    height: u32,
    scale: brackhorn_app::SurfaceScale,
    configured: bool,
    dirty: bool,
    frame_pending: bool,
    exit: bool,

    keyboard: Option<wl_keyboard::WlKeyboard>,
    typing: Typing,
    pointer: Option<wl_pointer::WlPointer>,
    modifiers: Modifiers,
    last_serial: u32,
    /// The part text is being chosen in.
    selecting: Option<u64>,
    /// The line between parts being dragged.
    dragging: Option<usize>,
    last_click: Option<(Instant, (f64, f64), u32)>,
    pending_copy: bool,
    pointer_pos: (f64, f64),
    focused: bool,
}

impl App {
    /// The text's room: what the settings beside it and the quick keys under it leave.
    fn room(&self) -> Rect {
        let w = if self.side.is_some() { side::beside(self.width as f32) } else { self.width as f32 };
        let under = if self.prefs.quick_keys { side::quick_places(w, &self.fonts).1 } else { 0.0 };
        Rect { x: 0.0, y: 0.0, w, h: (self.height as f32 - under).max(60.0) }
    }

    fn side_place(&self) -> Rect { side::place(self.width as f32, self.height as f32) }

    /// The shell new tabs open: the one chosen while it's there, or the person's own.
    fn shell(&self) -> usize { self.shells.iter().position(|s| s.name == self.prefs.shell).unwrap_or(0) }

    fn shell_name(&self) -> String { self.shells.get(self.shell()).map_or_else(|| "sh".into(), |s| s.name.clone()) }

    /// Changes a setting, shows it at once and keeps it.
    fn set(&mut self, change: impl FnOnce(&mut Prefs)) {
        let before = self.prefs.clone();
        change(&mut self.prefs);
        if self.prefs == before { return; }
        self.prefs.save(&before);
        if self.prefs.colors != before.colors { self.palette = Palette::look(self.prefs.colors); }
        if (self.prefs.cursor, self.prefs.blinks) != (before.cursor, before.blinks) {
            for part in self.parts.values() { part.set_cursor(self.prefs.cursor_style()); }
        }
        if self.prefs.size != before.size { self.renderer.set_size(self.prefs.size as f32); }
        self.typed = Instant::now();
        self.resize_parts();
    }

    fn open_side(&mut self, open: bool) {
        self.side = open.then(Panel::new);
        self.menu = None;
        self.resize_parts();
    }

    fn press_side(&mut self, what: Ctl) {
        match what {
            Ctl::Shut => self.open_side(false),
            Ctl::Back | Ctl::Keys => if let Some(side) = &mut self.side { (side.keys, side.scroll) = (what == Ctl::Keys, 0.0); if side.at.is_some() { side.at = Some(if side.keys { Ctl::Back } else { Ctl::Keys }); } },
            Ctl::Look(i) => self.set(|p| p.colors = i),
            Ctl::Size(by) => self.set(|p| p.size = (p.size + by).clamp(*prefs::SIZES.start(), *prefs::SIZES.end())),
            Ctl::See(by) => self.set(|p| p.see_through = (p.see_through + by).clamp(0, prefs::SEE_THROUGH)),
            Ctl::Cursor(i) => self.set(|p| p.cursor = i),
            Ctl::Blinks => self.set(|p| p.blinks = !p.blinks),
            Ctl::Quick => self.set(|p| p.quick_keys = !p.quick_keys),
            Ctl::Shell => {
                let rows = self.shell_rows(Do::Always);
                let name = self.shell_name();
                let Some(at) = self.side.as_ref().map(|s| s.under(self.side_place(), Ctl::Shell, &name, &self.fonts)) else { return };
                self.show_menu(at.0, at.1, rows, None, Opened::Setting);
            }
        }
        self.dirty = true;
    }

    fn shell_rows(&self, does: fn(usize) -> Do) -> Vec<Row> {
        self.shells.iter().enumerate().map(|(i, s)| Row { what: does(i), text: s.name.clone(), note: if s.yours { "yours".into() } else { String::new() }, can: true }).collect()
    }

    fn show_menu(&mut self, x: f32, y: f32, rows: Vec<Row>, link: Option<String>, from: Opened) {
        self.menu = Some(Menu::at(x, y, (self.width as f32, self.height as f32), rows, link, from));
        self.dirty = true;
    }

    /// What the arrow beside the plus opens: each shell, and other PCs.
    fn open_shells(&mut self) {
        (self.shells, self.pcs) = (prefs::shells(), prefs::pcs());
        let mut rows = self.shell_rows(Do::Shell);
        rows.extend(self.pcs.iter().enumerate().map(|(i, name)| Row { what: Do::Pc(i), text: name.clone(), note: "ssh".into(), can: true }));
        rows.push(Row { what: Do::NewTab, text: "New tab in this folder".into(), note: "Ctrl Shift T".into(), can: true });
        let x = brackhorn_app::tabs::more_at(brackhorn_app::tabs::strip_width(self.width as f32), self.tabs.len(), TOOLS.len());
        self.show_menu(x, 4.0, rows, None, Opened::Arrow);
    }

    /// One of the buttons at the right of the title bar.
    fn press_tool(&mut self, i: usize) {
        match i {
            0 => self.split(false),
            1 => if self.find.is_some() { self.find = None } else { self.open_find() },
            2 => self.set(|p| p.quick_keys = !p.quick_keys),
            3 => self.open_menu(self.room().w as f64 - 4.0, 4.0, Opened::Dots),
            _ => self.open_side(self.side.is_none()),
        }
        self.dirty = true;
    }

    fn press_quick(&mut self, i: usize) {
        self.dirty = true;
        let Some((what, _)) = side::QUICK.get(i) else { return };
        match what {
            Quick::Ctrl => self.held.0 = !self.held.0,
            Quick::Alt => self.held.1 = !self.held.1,
            Quick::Paste => self.paste(),
            Quick::Key(key) => self.press(*key, None),
            Quick::Text(text) => self.press(Keysym::NoSymbol, Some(text)),
        }
    }

    /// A key for the program: the quick keys' Ctrl and Alt count for it and are let go.
    fn press(&mut self, key: Keysym, text: Option<&str>) {
        let Some(part) = self.part() else { return };
        let mut mods = self.modifiers;
        mods.ctrl |= self.held.0;
        mods.alt |= self.held.1;
        let code = text.filter(|_| self.held.0).and_then(input::with_ctrl).and_then(|c| std::str::from_utf8(&[c]).ok().map(str::to_string));
        let bytes = {
            let mut term = part.term.lock();
            let Some(bytes) = input::bytes(key, code.as_deref().or(text), &mods, *term.mode()) else { return };
            // Typing jumps back to the bottom and clears the selection.
            term.scroll_display(Scroll::Bottom);
            term.selection = None;
            bytes
        };
        part.write(bytes);
        self.held = (false, false);
        self.typed = Instant::now();
        self.dirty = true;
    }

    /// Whether a blinking cursor shows now.
    fn cursor_lit(&self) -> bool {
        let since = self.typed.elapsed();
        !self.focused || since > BLINKS_FOR || (since.as_millis() / BLINK) % 2 == 0 || !self.part().is_some_and(|p| p.term.lock().cursor_style().blinking)
    }

    fn places(&self) -> Vec<(u64, Rect)> { self.tabs.get(self.tab).map_or_else(Vec::new, |t| t.tree.parts(self.room())) }

    fn focus(&self) -> u64 { self.tabs.get(self.tab).map_or(0, |t| t.focus) }

    fn part(&self) -> Option<&Part> { self.parts.get(&self.focus()) }

    fn grid_size(&self, r: Rect) -> GridSize {
        let (cw, ch) = self.renderer.cell_size_logical();
        GridSize {
            cols: ((r.w - PAD_X as f32 * 2.0) / cw).floor().max(2.0) as usize,
            lines: ((r.h - PAD_Y as f32 * 2.0) / ch).floor().max(1.0) as usize,
        }
    }

    /// Every part of every tab gets the size its place has now.
    fn resize_parts(&mut self) {
        let (room, cell) = (self.room(), self.renderer.cell_size_logical());
        let places: Vec<_> = self.tabs.iter().flat_map(|t| t.tree.parts(room)).map(|(id, r)| (id, self.grid_size(r))).collect();
        for (id, size) in places {
            if let Some(part) = self.parts.get_mut(&id) { part.resize(size, cell); }
        }
        self.look_again();
        self.dirty = true;
    }

    fn start_part(&mut self, mut begin: Begin) -> Option<u64> {
        let id = self.last_id + 1;
        let size = self.grid_size(self.room());
        if begin.run.is_none() { begin.run = self.shells.get(self.shell()).filter(|s| !s.yours).map(|s| vec![s.program.clone()]); }
        match Part::start(id, self.said.clone(), begin, self.prefs.cursor_style(), size, self.renderer.cell_size_logical()) {
            Ok(part) => {
                self.last_id = id;
                self.parts.insert(id, part);
                Some(id)
            }
            Err(err) => {
                eprintln!("Couldn't start a shell: {err}");
                None
            }
        }
    }

    /// A new tab in the folder this one is in.
    fn new_tab(&mut self) { self.new_tab_with(Begin::default()); }

    fn new_tab_with(&mut self, mut begin: Begin) {
        begin.folder = begin.folder.or_else(|| self.part().and_then(Part::folder));
        let Some(id) = self.start_part(begin) else { return };
        let at = if self.tabs.is_empty() { 0 } else { self.tab + 1 };
        self.tabs.insert(at, Tab { tree: Node::Part(id), focus: id, name: self.parts[&id].name() });
        self.show_tab(at);
    }

    fn show_tab(&mut self, i: usize) {
        if i >= self.tabs.len() { return; }
        self.tab = i;
        self.menu = None;
        self.selecting = None;
        self.dragging = None;
        self.look_again();
        self.title();
        self.dirty = true;
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() { return; }
        let room = self.room();
        let tab = self.tabs.remove(i);
        for (id, _) in tab.tree.parts(room) { self.parts.remove(&id); }
        if self.tabs.is_empty() { self.exit = true; return; }
        let to = if self.tab > i || self.tab == self.tabs.len() { self.tab - 1 } else { self.tab };
        self.show_tab(to);
    }

    /// One part is done: what was beside it takes its room.
    fn close_part(&mut self, id: u64) {
        self.parts.remove(&id);
        let room = self.room();
        let Some(i) = self.tabs.iter().position(|t| t.tree.parts(room).iter().any(|(p, _)| *p == id)) else { return };
        let tab = &mut self.tabs[i];
        let Some(rest) = tab.tree.clone().without(id) else { return self.close_tab(i) };
        tab.tree = rest;
        if tab.focus == id { tab.focus = tab.tree.parts(room)[0].0; }
        self.menu = None;
        self.dragging = None;
        self.resize_parts();
    }

    fn can_split(&self, down: bool) -> bool {
        let id = self.focus();
        self.places().iter().find(|(p, _)| *p == id).is_some_and(|(_, r)| if down { r.h >= layout::LOWEST * 2.0 } else { r.w >= layout::NARROWEST * 2.0 })
    }

    fn split(&mut self, down: bool) {
        if !self.can_split(down) { return; }
        let folder = self.part().and_then(Part::folder);
        let from = self.focus();
        let Some(id) = self.start_part(Begin { folder, ..Begin::default() }) else { return };
        let tab = &mut self.tabs[self.tab];
        tab.tree.split(from, id, down);
        tab.focus = id;
        self.resize_parts();
    }

    fn set_focus(&mut self, id: u64) {
        if self.focus() == id { return; }
        if let Some(tab) = self.tabs.get_mut(self.tab) { tab.focus = id; }
        self.look_again();
        self.title();
        self.dirty = true;
    }

    fn title(&self) {
        if let Some(tab) = self.tabs.get(self.tab) { self.window.set_title(format!("{} - Terminal", tab.name)); }
    }

    /// Folders and PCs change while things run: the tabs follow.
    fn name_tabs(&mut self) {
        let mut changed = false;
        for tab in &mut self.tabs {
            let Some(name) = self.parts.get(&tab.focus).map(Part::name) else { continue };
            if name != tab.name { tab.name = name; changed = true; }
        }
        if changed { self.title(); self.dirty = true; }
    }

    fn look_again(&mut self) { if let Some(find) = &mut self.find { find.stale = true; } }

    /// Finds the words again when they, the part or what's in it changed. A program that talks a lot isn't looked through every time.
    fn look(&mut self, now: bool) {
        let id = self.focus();
        let Some(part) = self.parts.get(&id) else { return };
        let Some(find) = &mut self.find else { return };
        if !now && find.part == id && (!find.stale || find.looked.elapsed() < Duration::from_millis(300)) { return; }
        let term = part.term.lock();
        let found = text::find(&term, &find.words.text);
        // A new search begins at the newest one that shows, or the one before it.
        if now || find.part != id {
            let bottom = Line(alacritty_terminal::grid::Dimensions::screen_lines(&*term) as i32 - term.grid().display_offset() as i32);
            find.at = found.iter().rposition(|m| m.start().line < bottom).unwrap_or(0);
        }
        find.at = find.at.min(found.len().saturating_sub(1));
        (find.found, find.part, find.stale, find.looked) = (found, id, false, Instant::now());
        self.dirty = true;
    }

    fn show_found(&mut self, by: isize) {
        self.look(false);
        let Some(find) = &mut self.find else { return };
        let n = find.found.len() as isize;
        if n == 0 { return; }
        find.at = (find.at as isize + by).rem_euclid(n) as usize;
        let to = *find.found[find.at].start();
        if let Some(part) = self.parts.get(&find.part) { part.term.lock().scroll_to_point(to); }
        self.dirty = true;
    }

    fn open_find(&mut self) {
        // What's chosen is what's looked for, when it's a word or two.
        let chosen = self.part().and_then(|p| p.term.lock().selection_to_string()).filter(|t| !t.is_empty() && !t.contains('\n') && t.chars().count() < 80);
        let words = chosen.or_else(|| self.find.take().map(|f| f.words.text)).unwrap_or_default();
        self.find = Some(Find { words: Editor::new(words), found: Vec::new(), at: 0, part: 0, typing: true, stale: true, looked: Instant::now(), hover: None });
        self.look(true);
        self.show_found(0);
        self.dirty = true;
    }

    fn write_pty(&self, bytes: Vec<u8>) {
        if let Some(part) = self.part() { part.write(bytes); }
    }

    fn request_redraw(&mut self, qh: &QueueHandle<Self>) {
        self.dirty = true;
        if !self.frame_pending && self.configured {
            self.draw(qh);
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        if !self.configured {
            return;
        }
        self.look(false);
        self.lit = self.cursor_lit();
        let scale = self.scale.factor() as f32;
        let (pw, ph) = self.scale.pixels(self.width, self.height);
        let stride = pw * 4;
        let (places, focus, room) = (self.places(), self.focus(), self.room());
        let (side_at, shell_name) = (self.side_place(), self.shell_name());
        brackhorn_app::fields_anew();
        for (_, r) in &places { brackhorn_app::text_goes(r.x, r.y, r.w, r.h); }
        let px = |v: f32| (v * scale).round() as i32;
        let Ok((buffer, canvas)) = self.pool.create_buffer(pw, ph, stride, wl_shm::Format::Argb8888) else {
            return;
        };
        render::fill(canvas, self.palette.background, (255 * (100 - self.prefs.see_through) / 100) as u8);
        for (id, r) in &places {
            let Some(part) = self.parts.get(id) else { continue };
            let term = part.term.lock();
            let links = text::links(&term);
            let top = Line(-(term.grid().display_offset() as i32));
            let bottom = Line(top.0 + alacritty_terminal::grid::Dimensions::screen_lines(&*term) as i32);
            let find = self.find.as_ref().filter(|f| f.part == *id);
            let found: Vec<Match> = find.map_or_else(Vec::new, |f| f.found.iter().filter(|m| m.end().line >= top && m.start().line < bottom).cloned().collect());
            let marks = Marks { links: &links, found: &found, at: find.and_then(|f| f.found.get(f.at)) };
            self.renderer.draw(canvas, pw as u32, ph as u32, (px(r.x), px(r.y)), scale, &term, &self.palette, self.focused && *id == focus, self.lit || *id != focus, &marks);
        }
        let line = mix(self.palette.background, self.palette.foreground, 0.16);
        for d in self.tabs.get(self.tab).map_or_else(Vec::new, |t| t.tree.dividers(room)) {
            render::rect(canvas, pw as u32, ph as u32, px(d.line.x), px(d.line.y), px(d.line.w).max(1), px(d.line.h).max(1), line);
        }
        if let Some((_, r)) = places.iter().find(|(id, _)| *id == focus).filter(|_| places.len() > 1) {
            render::rect(canvas, pw as u32, ph as u32, px(r.x), px(r.y), px(r.w), px(2.0).max(1), self.palette.selection);
        }
        let mut lay = |c: &Canvas, r: Rect| panel::lay(canvas, pw, ph, c, px(r.x - panel::AROUND), px(r.y - panel::AROUND));
        if let Some(find) = &self.find {
            let place = panel::find_place(room.w);
            let said = brackhorn_app::find::count(&find.words.text, find.at, find.found.len(), text::MOST);
            lay(&panel::draw_find(place, &find.words, &said, find.typing, find.hover, &self.fonts, &self.look, scale), place);
        }
        let mut put = |c: &Canvas, x: f32, y: f32| panel::lay(canvas, pw, ph, c, px(x), px(y));
        if let Some((_, r)) = places.iter().find(|(id, _)| Some(*id) == self.drop_on) {
            let r = side::drop_place(*r);
            put(&side::draw_drop(r, &self.fonts, &self.look, scale), r.x, r.y);
        }
        if self.prefs.quick_keys { put(&side::draw_quick(room.w, self.held, self.quick_hover, &self.fonts, &self.look, scale), 0.0, room.h); }
        if let Some(side) = &self.side { put(&side.draw(side_at, &self.prefs, &shell_name, &self.fonts, &self.look, scale), side_at.x, 0.0); }
        let mut lay = |c: &Canvas, r: Rect| panel::lay(canvas, pw, ph, c, px(r.x - panel::AROUND), px(r.y - panel::AROUND));
        if let Some(menu) = &self.menu { lay(&menu.draw(&self.fonts, &self.look, scale), menu.place); }

        // The tabs are above the window, and don't count as part of its size.
        self.window.xdg_surface().set_window_geometry(0, 0, self.width as i32, self.height as i32);
        if let Some(strip) = self.strip.as_mut() {
            let open = [false, self.find.is_some(), self.prefs.quick_keys, self.menu.as_ref().is_some_and(|m| m.from == Opened::Dots), self.side.is_some()];
            let tools: Vec<brackhorn_app::tabs::Tool> = TOOLS.into_iter().zip(open).collect();
            let names: Vec<String> = self.tabs.iter().map(|t| t.name.clone()).collect();
            let tabs = Shown::Tabs(Tabs { names: &names, on: self.tab, hover: self.tab_hover, icon: Some(prompt), arrow: Some(self.menu.as_ref().is_some_and(|m| m.from == Opened::Arrow)), tools: &tools });
            strip.draw(&tabs, &self.fonts, &self.look, self.width as f32, self.scale.factor(), false, &self.compositor);
        }
        let surface = self.window.wl_surface();
        self.scale.apply(surface, self.width, self.height);
        surface.damage_buffer(0, 0, pw, ph);
        surface.frame(qh, smithay_client_toolkit::compositor::FrameCallbackData(surface.clone()));
        let _ = buffer.attach_to(surface);
        self.window.commit();
        self.dirty = false;
        self.frame_pending = true;
    }

    /// Where in a part's text a place in the window is.
    fn point_in(&self, id: u64, x: f64, y: f64) -> Option<(Point, Side)> {
        let r = self.places().into_iter().find(|(p, _)| *p == id)?.1;
        let (cw, ch) = self.renderer.cell_size_logical();
        let term = self.parts.get(&id)?.term.lock();
        let col = ((x - r.x as f64 - PAD_X as f64) / cw as f64).max(0.0);
        let row = ((y - r.y as f64 - PAD_Y as f64) / ch as f64).max(0.0) as usize;
        let row = row.min(term.screen_lines().saturating_sub(1));
        let column = (col as usize).min(term.columns() - 1);
        let side = if col.fract() < 0.5 { Side::Left } else { Side::Right };
        let offset = term.grid().display_offset() as i32;
        Some((Point::new(Line(row as i32 - offset), Column(column)), side))
    }

    fn open_menu(&mut self, x: f64, y: f64, from: Opened) {
        let link = self.point_in(self.focus(), x, y).and_then(|(p, _)| text::link_at(&self.part()?.term.lock(), p));
        let chosen = self.has_chosen();
        let pastes = self.data_device.as_ref().is_some_and(|d| d.data().selection_offer().is_some());
        let can = |what: Do| match what {
            Do::Copy => chosen,
            Do::Paste => pastes,
            Do::Clear => self.at_the_shell(),
            Do::OpenLink => link.is_some(),
            Do::SplitRight => self.can_split(false),
            Do::SplitDown => self.can_split(true),
            _ => true,
        };
        let rows = panel::ITEMS.iter().map(|(what, text, note)| Row { what: *what, text: (*text).into(), note: (*note).into(), can: can(*what) }).collect();
        self.show_menu(x as f32, y as f32, rows, link, from);
    }

    fn has_chosen(&self) -> bool { self.part().is_some_and(|p| p.term.lock().selection_to_string().is_some_and(|t| !t.is_empty())) }

    /// Not in a program that has the window to itself (an editor, a pager).
    fn at_the_shell(&self) -> bool { self.part().is_some_and(|p| !p.term.lock().mode().contains(TermMode::ALT_SCREEN)) }

    fn clear(&mut self) {
        if !self.at_the_shell() { return; }
        if let Some(part) = self.part() { text::clear(&mut part.term.lock()); }
        self.look_again();
    }

    fn run(&mut self, what: Do, link: Option<String>) {
        match what {
            Do::Copy => self.pending_copy = true,
            Do::Paste => self.paste(),
            Do::SelectAll => self.select_all(),
            Do::Clear => self.clear(),
            Do::OpenLink => if let Some(link) = link { open(&link) },
            Do::NewTab => self.new_tab(),
            Do::SplitRight => self.split(false),
            Do::SplitDown => self.split(true),
            Do::Find => self.open_find(),
            Do::Close => self.close_part(self.focus()),
            Do::Shell(i) => if let Some(shell) = self.shells.get(i) { let run = Some(vec![shell.program.clone()]).filter(|_| !shell.yours || self.shell() != i); self.new_tab_with(Begin { run, ..Begin::default() }) },
            Do::Pc(i) => if let Some(pc) = self.pcs.get(i).cloned() { self.new_tab_with(Begin { run: Some(prefs::to_pc(&pc)), called: Some(pc), ..Begin::default() }) },
            Do::Always(i) => if let Some(name) = self.shells.get(i).map(|s| if s.yours { String::new() } else { s.name.clone() }) { self.set(|p| p.shell = name) },
        }
        self.dirty = true;
    }

    fn step_tab(&mut self, by: isize) {
        let n = self.tabs.len() as isize;
        if n > 1 { self.show_tab((self.tab as isize + by).rem_euclid(n) as usize); }
    }

    fn strip_event(&mut self, event: &PointerEvent) {
        let hit = brackhorn_app::tabs::hit_all(brackhorn_app::tabs::strip_width(self.width as f32), self.tabs.len(), true, TOOLS.len(), event.position.0 as f32, event.position.1 as f32);
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } if hit != self.tab_hover => { self.tab_hover = hit; self.dirty = true; }
            PointerEventKind::Leave { .. } => { self.tab_hover = None; self.dirty = true; }
            PointerEventKind::Press { button, serial, .. } => {
                self.last_serial = serial;
                let was = self.menu.take().map(|m| m.from);
                self.dirty = true;
                match (hit, button) {
                    (Some(TabHit::Tab(i)), BTN_LEFT) => self.show_tab(i),
                    (Some(TabHit::Close(i)), BTN_LEFT) | (Some(TabHit::Tab(i) | TabHit::Close(i)), BTN_MIDDLE) => self.close_tab(i),
                    (Some(TabHit::New), BTN_LEFT) => self.new_tab(),
                    // (pressed again, what it opened closes)
                    (Some(TabHit::More), BTN_LEFT) => if was != Some(Opened::Arrow) { self.open_shells() },
                    (Some(TabHit::Tool(i)), BTN_LEFT) => if i != 3 || was != Some(Opened::Dots) { self.press_tool(i) },
                    _ => {}
                }
            }
            PointerEventKind::Axis { vertical, .. } if vertical.discrete != 0 => self.step_tab(vertical.discrete.signum() as isize),
            _ => {}
        }
    }

    fn pasted(&mut self, text: &str) {
        // (the on-screen keyboard's letters come this way too)
        if self.held != (false, false) && text.chars().count() == 1 && self.find.as_ref().is_none_or(|f| !f.typing) { return self.press(Keysym::NoSymbol, Some(text)); }
        if let Some(find) = self.find.as_mut().filter(|f| f.typing) {
            find.words.insert(text);
            self.look(true);
            self.show_found(0);
            return;
        }
        let Some(part) = self.part() else { return };
        let text = text.replace("\r\n", "\r").replace('\n', "\r");
        let bracketed = part.term.lock().mode().contains(TermMode::BRACKETED_PASTE);
        // (nothing pasted can end the paste itself)
        part.write(if bracketed { format!("\x1b[200~{}\x1b[201~", text.replace("\x1b[201~", "")).into_bytes() } else { text.into_bytes() });
    }

    fn copy(&mut self, qh: &QueueHandle<Self>) {
        let text = match self.find.as_ref().filter(|f| f.typing) {
            Some(find) => Some(find.words.selected_text().to_string()).filter(|t| !t.is_empty()),
            None => self.part().and_then(|p| p.term.lock().selection_to_string()),
        };
        let (Some(text), Some(device)) = (text, &self.data_device) else {
            return;
        };
        let source = self
            .data_devices
            .create_copy_paste_source(qh, ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"]);
        source.set_selection(device, self.last_serial);
        self.copy_source = Some((source, text));
    }

    /// All there is, also what's scrolled away, without the empty lines at the end. It's copied, as what's chosen with the mouse is.
    fn select_all(&mut self) {
        let Some(part) = self.part() else { return };
        let mut term = part.term.lock();
        let (top, last) = (term.topmost_line(), term.last_column());
        let mut end = term.bottommost_line();
        while end > top && (0..=last.0).all(|c| term.grid()[end][Column(c)].c == ' ') { end -= 1; }
        let mut all = Selection::new(SelectionType::Simple, Point::new(top, Column(0)), Side::Left);
        all.update(Point::new(end, last), Side::Right);
        term.selection = Some(all);
        drop(term);
        (self.pending_copy, self.dirty) = (true, true);
    }

    fn paste(&mut self) {
        let Some(device) = &self.data_device else { return };
        let Some(offer) = device.data().selection_offer() else { return };
        let mime = offer.with_mime_types(|m| {
            ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"]
                .iter()
                .find(|want| m.iter().any(|x| x == *want))
                .map(|s| s.to_string())
        });
        let Some(mime) = mime else { return };
        let Ok(pipe) = offer.receive(mime) else { return };
        let mut data = Vec::new();
        let _ = self.loop_handle.insert_source(pipe, move |_, file, app| {
            let mut buf = [0u8; 4096];
            // Safety: the pipe stays open until we return PostAction::Remove.
            let f = unsafe { file.get_mut() };
            match f.read(&mut buf) {
                Ok(0) | Err(_) => {
                    app.pasted(&String::from_utf8_lossy(&data));
                    PostAction::Remove
                }
                Ok(n) => {
                    data.extend_from_slice(&buf[..n]);
                    PostAction::Continue
                }
            }
        });
    }
}

/// Opens an address in the program that's for it.
fn open(link: &str) {
    let null = std::process::Stdio::null;
    match std::process::Command::new("xdg-open").arg(link).stdin(null()).stdout(null()).stderr(null()).spawn() {
        Ok(mut child) => { std::thread::spawn(move || child.wait()); }
        Err(err) => eprintln!("Couldn't open a link: {err}"),
    }
}

/// The little prompt in front of a tab's name.
fn prompt(c: &mut Canvas, x: f32, y: f32, size: f32, color: brackhorn_app::Color) {
    let u = size / 18.0;
    c.line(x - 6.0 * u, y - 4.0 * u, x - 2.0 * u, y, 1.4 * u, color);
    c.line(x - 2.0 * u, y, x - 6.0 * u, y + 4.0 * u, 1.4 * u, color);
    c.line(x, y + 4.5 * u, x + 6.0 * u, y + 4.5 * u, 1.4 * u, color);
}

/// The buttons at the right of the title bar: beside each other, find, the quick keys, the menu, the settings.
const TOOLS: [fn(&mut Canvas, f32, f32, brackhorn_app::Color); 5] = [
    |c, x, y, ink| c.symbol(Symbol::Split, x, y, 15.0, ink),
    |c, x, y, ink| c.symbol(Symbol::Search, x, y, 15.0, ink),
    |c, x, y, ink| c.symbol(Symbol::Keyboard, x, y, 17.0, ink),
    |c, x, y, ink| for by in [-5.0, 0.0, 5.0] { c.circle(x + by, y, 1.3, ink) },
    |c, x, y, ink| for (up, knob) in [(-3.5, 3.0), (3.5, -3.0)] {
        for (a, b) in [(-7.0, knob - 2.2), (knob + 2.2, 7.0)] { c.line(x + a, y + up, x + b, y + up, 1.4, ink); }
        c.rounded_rect_outline(x + knob - 2.4, y + up - 2.4, 4.8, 4.8, 2.4, 1.4, ink);
    },
];

fn main() {
    let asked = prefs::asked(std::env::args().skip(1));
    let conn = Connection::connect_to_env().expect("brackhorn-terminal needs a Wayland session");
    let (globals, queue) = registry_queue_init::<App>(&conn).expect("registry");
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue)
        .insert(event_loop.handle())
        .expect("wayland source");

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let xdg = XdgShell::bind(&globals, &qh).expect("xdg_shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let data_devices = DataDeviceManagerState::bind(&globals, &qh).expect("data device manager");

    let surface = compositor.create_surface(&qh);
    let window = xdg.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Terminal");
    window.set_app_id(APP_ID);
    // (the menu fits in it)
    window.set_min_size(Some((360, 310)));
    let scale = brackhorn_app::SurfaceScale::bind(&globals, window.wl_surface(), &qh);
    let strip = SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh).ok().and_then(|sub| {
        let (place, surface) = sub.create_subsurface(window.wl_surface().clone(), &qh);
        let scale = brackhorn_app::SurfaceScale::bind(&globals, &surface, &qh);
        Some(TitleStrip::new(place, surface, scale, SlotPool::new(1024 * 1024, &shm).ok()?))
    });
    window.commit();

    let prefs = Prefs::load();
    let renderer = Renderer::new(prefs.size as f32);
    let palette = Palette::look(prefs.colors);

    let (said, rx) = channel::channel::<(u64, TermEvent)>();
    event_loop
        .handle()
        .insert_source(rx, move |event, _, app: &mut App| {
            let channel::Event::Msg((id, event)) = event else { return };
            match event {
                TermEvent::Wakeup => { app.look_again(); app.dirty = true; }
                TermEvent::CursorBlinkingChange | TermEvent::MouseCursorDirty => app.dirty = true,
                TermEvent::PtyWrite(text) => if let Some(part) = app.parts.get(&id) { part.write(text.into_bytes()) },
                TermEvent::ColorRequest(which, answer) => {
                    let color = match which {
                        0..=255 => app.palette.indexed(which as u8),
                        257 => app.palette.background,
                        258 => app.palette.cursor,
                        _ => app.palette.foreground,
                    };
                    if let Some(part) = app.parts.get(&id) { part.write(answer(color).into_bytes()) }
                }
                TermEvent::ClipboardStore(_, text) => app.copy_source_text(text),
                TermEvent::Exit | TermEvent::ChildExit(_) => app.close_part(id),
                _ => {}
            }
        })
        .expect("term events");

    let mut app = App {
        registry: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        pool: SlotPool::new(1024 * 1024 * 16, &shm).expect("shm pool"),
        shm,
        data_devices,
        data_device: None,
        copy_source: None,
        window,
        loop_handle: event_loop.handle(),
        parts: HashMap::new(),
        tabs: Vec::new(),
        tab: 0,
        last_id: 0,
        said,
        strip,
        tab_hover: None,
        menu: None,
        find: None,
        prefs,
        shells: prefs::shells(),
        pcs: Vec::new(),
        side: None,
        quick_hover: None,
        held: (false, false),
        drop_on: None,
        drag_here: false,
        typed: Instant::now(),
        lit: true,
        fonts: brackhorn_app::fonts(),
        look: AppPalette::load(),
        renderer,
        palette,
        width: 940,
        height: 648,
        scale,
        configured: false,
        dirty: true,
        frame_pending: false,
        exit: false,
        keyboard: None,
        typing: Typing::new(&globals, &qh),
        pointer: None,
        modifiers: Modifiers::default(),
        last_serial: 0,
        selecting: None,
        dragging: None,
        last_click: None,
        pending_copy: false,
        pointer_pos: (0.0, 0.0),
        focused: true,
    };

    app.new_tab_with(Begin { folder: asked.folder, run: asked.run.map(prefs::or_say), called: None });
    if app.tabs.is_empty() { return; }

    let mut named = Instant::now();
    let mut watcher = brackhorn_ui::palette::PaletteWatcher::default();
    while !app.exit {
        if event_loop.dispatch(Duration::from_millis(250), &mut app).is_err() {
            break;
        }
        if let Some(err) = conn.protocol_error() {
            eprintln!("Wayland protocol error: {err}");
            break;
        }
        if let Some(look) = watcher.poll() {
            app.look = look;
            app.palette = Palette::look(app.prefs.colors);
            app.dirty = true;
        }
        if named.elapsed() > Duration::from_millis(500) {
            named = Instant::now();
            app.name_tabs();
        }
        app.look(false);
        if app.cursor_lit() != app.lit { app.dirty = true; }
        if app.dirty && !app.frame_pending {
            app.draw(&qh);
        }
    }
}

impl App {
    fn copy_source_text(&mut self, text: String) {
        if let Some((_, t)) = &mut self.copy_source {
            *t = text;
        }
    }
}

impl brackhorn_app::FractionalScaleHandler for App {
    fn preferred_scale(&mut self, qh: &QueueHandle<Self>, factor: f64) {
        if self.scale.set_preferred(factor) {
            self.renderer.set_scale(factor as f32);
            if self.configured { self.resize_parts(); }
            self.request_redraw(qh);
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if self.scale.set_integer(factor) {
            self.renderer.set_scale(self.scale.factor() as f32);
            if self.configured { self.resize_parts(); }
            self.request_redraw(qh);
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, configure: WindowConfigure, _: u32) {
        let (cw, ch) = self.renderer.cell_size_logical();
        self.width = configure
            .new_size
            .0
            .map(|v| v.get())
            .unwrap_or((cw * 100.0) as u32 + PAD_X * 2);
        self.height = configure
            .new_size
            .1
            .map(|v| v.get())
            .unwrap_or((ch * 26.0) as u32 + PAD_Y * 2);
        self.focused = configure.is_activated();
        self.configured = true;
        self.menu = None;
        self.resize_parts();
        self.dirty = true;
    }
}

impl TypingHandler for App {
    fn typing(&mut self) -> &mut Typing { &mut self.typing }
    fn text_came(&mut self, text: String, _: &QueueHandle<Self>) { self.pasted(&text); self.dirty = true; }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        if self.data_device.is_none() {
            self.data_device = Some(self.data_devices.get_data_device(qh, &seat));
        }
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.typing.seat(&seat, qh);
            let kb = self.seat_state.get_keyboard_with_repeat(
                qh,
                &seat,
                None,
                self.loop_handle.clone(),
                Box::new(|app, _kb, event| app.handle_key(event, true)),
            );
            self.keyboard = kb.ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if self.data_device.is_none() {
            self.data_device = Some(self.data_devices.get_data_device(qh, &seat));
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            if let Some(k) = self.keyboard.take() {
                k.release();
            }
        }
        if capability == Capability::Pointer {
            if let Some(p) = self.pointer.take() {
                p.release();
            }
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl App {
    fn handle_key(&mut self, event: KeyEvent, _repeat: bool) {
        let mods = self.modifiers;
        let key = event.keysym;
        if let Some(menu) = &mut self.menu {
            self.dirty = true;
            match key {
                Keysym::Down => return menu.step(1),
                Keysym::Up => return menu.step(-1),
                Keysym::Return | Keysym::KP_Enter => {
                    let Some(menu) = self.menu.take() else { return };
                    if let Some(i) = menu.hover { self.run(menu.rows[i].what, menu.link); }
                    return;
                }
                Keysym::Escape => { self.menu = None; return; }
                Keysym::Shift_L | Keysym::Shift_R | Keysym::Control_L | Keysym::Control_R => return,
                _ => self.menu = None,
            }
        }
        if mods.ctrl && mods.shift {
            let what = match key {
                Keysym::C | Keysym::c => Some(Do::Copy),
                Keysym::V | Keysym::v => Some(Do::Paste),
                Keysym::A | Keysym::a => Some(Do::SelectAll),
                Keysym::K | Keysym::k => Some(Do::Clear),
                Keysym::T | Keysym::t => Some(Do::NewTab),
                Keysym::D | Keysym::d => Some(Do::SplitRight),
                Keysym::E | Keysym::e => Some(Do::SplitDown),
                Keysym::F | Keysym::f => Some(Do::Find),
                Keysym::W | Keysym::w => Some(Do::Close),
                _ => None,
            };
            if let Some(what) = what { return self.run(what, None); }
            let to = match key { Keysym::Left => (-1, 0), Keysym::Right => (1, 0), Keysym::Up => (0, -1), Keysym::Down => (0, 1), _ => (0, 0) };
            let places = self.places();
            if to != (0, 0) && places.len() > 1 {
                if let Some(id) = layout::beside(&places, self.focus(), to.0, to.1) { self.set_focus(id); }
                return;
            }
        }
        if mods.ctrl && !mods.alt {
            match key {
                Keysym::plus | Keysym::equal | Keysym::KP_Add => return self.press_side(Ctl::Size(1)),
                Keysym::minus | Keysym::KP_Subtract => return self.press_side(Ctl::Size(-1)),
                Keysym::_0 | Keysym::KP_0 => return self.set(|p| p.size = prefs::SIZE),
                // From the keyboard, the keyboard goes through them too.
                Keysym::comma => {
                    let open = self.side.is_none();
                    self.open_side(open);
                    if open { self.side_step(1); self.side_step(1); }
                    return;
                }
                _ => {}
            }
        }
        if self.side.as_ref().is_some_and(|s| s.at.is_some()) {
            let list = self.side.as_ref().is_some_and(|s| s.keys);
            let h = self.height as f32;
            match key {
                Keysym::Escape => return self.press_side(if list { Ctl::Back } else { Ctl::Shut }),
                Keysym::Down | Keysym::Page_Down if list => { if let Some(s) = &mut self.side { s.roll(76.0, h); } self.dirty = true; return; }
                Keysym::Up | Keysym::Page_Up if list => { if let Some(s) = &mut self.side { s.roll(-76.0, h); } self.dirty = true; return; }
                Keysym::Down | Keysym::Right | Keysym::Tab if !mods.ctrl => return self.side_step(1),
                Keysym::Up | Keysym::Left | Keysym::ISO_Left_Tab if !mods.ctrl => return self.side_step(-1),
                Keysym::Return | Keysym::KP_Enter | Keysym::space => { if let Some(at) = self.side.as_ref().and_then(|s| s.at) { self.press_side(at); } return; }
                // (a key by itself, like Ctrl, leaves it be; anything typed goes to the text)
                _ if event.utf8.is_none() => return,
                _ => { if let Some(s) = &mut self.side { s.at = None; } self.dirty = true; }
            }
        }
        if mods.ctrl {
            match key {
                Keysym::Tab | Keysym::Page_Down => return self.step_tab(1),
                Keysym::ISO_Left_Tab | Keysym::Page_Up => return self.step_tab(-1),
                _ => {}
            }
        }
        if key == Keysym::Menu || (mods.shift && key == Keysym::F10) {
            let focus = self.focus();
            if let Some((_, r)) = self.places().into_iter().find(|(id, _)| *id == focus) { self.open_menu((r.x + 40.0) as f64, (r.y + 40.0) as f64, Opened::Text); }
            return;
        }
        if self.find.as_ref().is_some_and(|f| f.typing) { return self.find_key(&event); }
        if mods.shift && matches!(key, Keysym::Page_Up | Keysym::Page_Down) {
            if let Some(part) = self.part() {
                let mut term = part.term.lock();
                let page = term.screen_lines() as i32;
                term.scroll_display(Scroll::Delta(if key == Keysym::Page_Up { page } else { -page }));
            }
            self.dirty = true;
            return;
        }
        // As everywhere else: Ctrl C copies what's chosen (and stops a program when nothing is), Ctrl V pastes. An editor that fills the
        // window keeps its own Ctrl V.
        if !mods.alt {
            match key {
                Keysym::c | Keysym::C if mods.ctrl && !mods.shift && self.has_chosen() => return self.pending_copy = true,
                Keysym::Insert if mods.ctrl && !mods.shift => return self.pending_copy = true,
                Keysym::v | Keysym::V if mods.ctrl && !mods.shift && self.at_the_shell() => return self.paste(),
                Keysym::Insert if mods.shift && !mods.ctrl => return self.paste(),
                _ => {}
            }
        }
        self.press(key, event.utf8.as_deref());
    }

    fn side_step(&mut self, by: isize) {
        let (place, name) = (self.side_place(), self.shell_name());
        if let Some(side) = &mut self.side { side.step(by, place, &name, &self.fonts); }
        self.dirty = true;
    }

    fn find_key(&mut self, event: &KeyEvent) {
        let mods = self.modifiers;
        self.dirty = true;
        match event.keysym {
            Keysym::Escape => self.find = None,
            Keysym::Return | Keysym::KP_Enter => self.show_found(if mods.shift { 1 } else { -1 }),
            Keysym::Up => self.show_found(-1),
            Keysym::Down => self.show_found(1),
            Keysym::v | Keysym::V if mods.ctrl => self.paste(),
            Keysym::c | Keysym::C if mods.ctrl => self.pending_copy = true,
            key => {
                let Some(find) = &mut self.find else { return };
                let before = find.words.text.clone();
                let typed = event.utf8.as_deref().filter(|t| !mods.ctrl && !mods.alt && !t.is_empty() && !t.chars().any(char::is_control));
                match typed { Some(text) => find.words.insert(text), None => find.words.key(key, mods.ctrl, mods.shift) }
                if find.words.text != before { self.look(true); self.show_found(0); }
            }
        }
    }
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, serial: u32, _: &[u32], _: &[Keysym]) {
        self.last_serial = serial;
        self.focused = true;
        self.typed = Instant::now();
        self.dirty = true;
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        self.focused = false;
        self.dirty = true;
    }
    fn press_key(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        self.last_serial = serial;
        self.handle_key(event, false);
        if std::mem::take(&mut self.pending_copy) {
            self.copy(qh);
            // Once it's copied with Ctrl C nothing is chosen, so the next one stops the program.
            if !self.modifiers.shift && self.find.as_ref().is_none_or(|f| !f.typing) {
                if let Some(part) = self.part() { part.term.lock().selection = None; }
                self.dirty = true;
            }
        }
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.handle_key(event, true);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, modifiers: Modifiers, _: RawModifiers, _: u32) {
        self.modifiers = modifiers;
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            if self.strip.as_ref().is_some_and(|s| s.surface == event.surface) {
                self.strip_event(event);
                continue;
            }
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            self.pointer_pos = event.position;
            let (x, y) = event.position;
            self.pointer(event, x, y, qh);
            if std::mem::take(&mut self.pending_copy) { self.copy(qh); }
        }
    }
}

impl App {
    fn pointer(&mut self, event: &PointerEvent, x: f64, y: f64, qh: &QueueHandle<Self>) {
        let (fx, fy) = (x as f32, y as f32);
        let room = self.room();
        let find_place = panel::find_place(room.w);
        let on_side = self.side.as_ref().filter(|_| self.side_place().contains(fx, fy)).map(|s| s.hit(self.side_place(), fx, fy, &self.shell_name(), &self.fonts));
        let on_quick = (on_side.is_none() && self.prefs.quick_keys && fy >= room.h && fx < room.w).then(|| side::quick_places(room.w, &self.fonts).0.iter().position(|r| r.contains(fx, fy - room.h)));
        let under = self.places().into_iter().find(|(_, r)| r.contains(fx, fy)).map(|(id, _)| id);
        match event.kind {
            PointerEventKind::Press { button, serial, .. } => {
                self.last_serial = serial;
                self.dirty = true;
                if button == BTN_LEFT && self.menu.is_none() && on_side.is_none() && on_quick.is_none() { self.typing.pressed(fx, fy); }
                if let Some(menu) = self.menu.take() {
                    if let Some(i) = menu.hit(fx, fy) { return self.run(menu.rows[i].what, menu.link); }
                    // (a click beside the menu only closes it, and one on what can't be done leaves it)
                    if menu.place.contains(fx, fy) { self.menu = Some(menu); return; }
                    if button != BTN_RIGHT { return; }
                }
                if let Some(what) = on_side {
                    if let (Some(what), BTN_LEFT) = (what, button) { if let Some(s) = &mut self.side { s.at = None; } self.press_side(what); }
                    return;
                }
                if let Some(key) = on_quick {
                    if let (Some(i), BTN_LEFT) = (key, button) { self.press_quick(i); }
                    return;
                }
                if let Some(s) = &mut self.side { s.at = None; }
                if self.find.is_some() && let Some(hit) = panel::find_hit(find_place, fx, fy) {
                    match hit {
                        FindHit::Text => if let Some(f) = &mut self.find { f.typing = true },
                        FindHit::Up => self.show_found(-1),
                        FindHit::Down => self.show_found(1),
                        FindHit::Close => self.find = None,
                    }
                    return;
                }
                if button == BTN_LEFT {
                    // The line between two parts is thin: a little beside it counts too.
                    let lines = self.tabs.get(self.tab).map_or_else(Vec::new, |t| t.tree.dividers(self.room()));
                    let near = |r: &Rect| fx >= r.x - 4.0 && fx < r.x + r.w + 4.0 && fy >= r.y - 4.0 && fy < r.y + r.h + 4.0;
                    if let Some(i) = lines.iter().position(|d| near(&d.line)) { self.dragging = Some(i); return; }
                }
                let Some(id) = under else { return };
                self.set_focus(id);
                if let Some(f) = &mut self.find { f.typing = false; }
                match button {
                    BTN_LEFT => self.press_text(id, x, y),
                    BTN_MIDDLE => self.paste(),
                    BTN_RIGHT => self.open_menu(x, y, Opened::Text),
                    _ => {}
                }
            }
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                self.dragging = None;
                let Some(part) = self.selecting.take().and_then(|id| self.parts.get(&id)) else { return };
                let empty = {
                    let mut term = part.term.lock();
                    let empty = term.selection_to_string().is_none_or(|t| t.is_empty());
                    if empty { term.selection = None; }
                    empty
                };
                // Selecting copies, like most Linux terminals.
                if !empty { self.copy(qh); }
                self.dirty = true;
            }
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                if let Some(i) = self.dragging {
                    let room = self.room();
                    let Some(tab) = self.tabs.get_mut(self.tab) else { return };
                    let Some(d) = tab.tree.dividers(room).get(i).copied() else { return };
                    let (at, all, least) = if d.down { (fy - d.room.y, d.room.h, layout::LOWEST) } else { (fx - d.room.x, d.room.w, layout::NARROWEST) };
                    if all > least * 2.0 { tab.tree.set_share(i, at.clamp(least, all - least) / all); }
                    return self.resize_parts();
                }
                if let Some(id) = self.selecting {
                    if let (Some((point, side)), Some(part)) = (self.point_in(id, x, y), self.parts.get(&id))
                        && let Some(sel) = part.term.lock().selection.as_mut() { sel.update(point, side); }
                    self.dirty = true;
                    return;
                }
                let over = on_side.flatten().filter(|_| self.menu.is_none());
                if let Some(s) = self.side.as_mut().filter(|s| s.hover != over) { s.hover = over; self.dirty = true; }
                let over = on_quick.flatten().filter(|_| self.menu.is_none());
                if self.quick_hover != over { self.quick_hover = over; self.dirty = true; }
                if let Some(menu) = &mut self.menu {
                    let hover = menu.hit(fx, fy);
                    if hover != menu.hover { menu.hover = hover; self.dirty = true; }
                }
                if let Some(find) = &mut self.find {
                    let hover = panel::find_hit(find_place, fx, fy);
                    if hover != find.hover { find.hover = hover; self.dirty = true; }
                }
            }
            PointerEventKind::Axis { vertical, .. } => {
                let lines = if vertical.discrete != 0 {
                    -vertical.discrete * 3
                } else {
                    (-vertical.absolute / 12.0).round() as i32
                };
                if on_side.is_some() {
                    let h = self.height as f32;
                    if let Some(s) = &mut self.side { s.roll(-lines as f32 * 18.0, h); }
                    if self.menu.as_ref().is_some_and(|m| m.from == Opened::Setting) { self.menu = None; }
                    self.dirty = true;
                    return;
                }
                let Some(part) = under.filter(|_| lines != 0 && on_quick.is_none()).and_then(|id| self.parts.get(&id)) else { return };
                let mode = *part.term.lock().mode();
                if mode.contains(TermMode::ALT_SCREEN) {
                    let key: &[u8] = if lines > 0 { b"\x1b[A" } else { b"\x1b[B" };
                    part.write(key.repeat(lines.unsigned_abs() as usize));
                } else {
                    part.term.lock().scroll_display(Scroll::Delta(lines));
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    /// A press in the text: Ctrl opens a link, two choose a word and three a line.
    fn press_text(&mut self, id: u64, x: f64, y: f64) {
        let Some((point, side)) = self.point_in(id, x, y) else { return };
        let Some(part) = self.parts.get(&id) else { return };
        if self.modifiers.ctrl && let Some(link) = text::link_at(&part.term.lock(), point) { return open(&link); }
        let again = self.last_click.filter(|(t, at, _)| t.elapsed() < Duration::from_millis(400) && (at.0 - x).hypot(at.1 - y) < 5.0).map_or(1, |(_, _, n)| n % 3 + 1);
        self.last_click = Some((Instant::now(), (x, y), again));
        let kind = match again { 1 => SelectionType::Simple, 2 => SelectionType::Semantic, _ => SelectionType::Lines };
        part.term.lock().selection = Some(Selection::new(kind, point, side));
        self.selecting = Some(id);
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl DataDeviceHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64, surface: &wl_surface::WlSurface) {
        self.drag_here = surface == self.window.wl_surface();
        self.drag_over(x, y, self.drag_here);
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) { if self.drop_on.take().is_some() { self.dirty = true; } }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        self.drag_over(x, y, self.drag_here);
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) { self.dropped(); }
}

impl App {
    fn drag_offer(&self) -> Option<DragOffer> { self.data_device.as_ref().and_then(|d| d.data().drag_offer()) }

    /// Files held over a part: their paths can go there.
    fn drag_over(&mut self, x: f64, y: f64, here: bool) {
        let Some(offer) = self.drag_offer() else { return };
        let files = here && offer.with_mime_types(|m| m.iter().any(|x| x == "text/uri-list"));
        let (x, y) = (x as f32, y as f32);
        let covered = self.side.is_some() && self.side_place().contains(x, y);
        let on = self.places().into_iter().find(|(_, r)| files && !covered && r.contains(x, y)).map(|(id, _)| id);
        offer.accept_mime_type(offer.serial, on.map(|_| "text/uri-list".to_string()));
        let action = if on.is_some() { DndAction::Copy } else { DndAction::None };
        offer.set_actions(action, action);
        if on != self.drop_on { self.drop_on = on; self.dirty = true; }
    }

    fn dropped(&mut self) {
        let Some(offer) = self.drag_offer() else { return };
        self.dirty = true;
        // (finishing what nothing was accepted for is a mistake the desktop ends a program for)
        let Some(id) = self.drop_on.take() else { return offer.destroy() };
        let Ok(pipe) = offer.receive("text/uri-list".into()) else { return offer.destroy() };
        let mut data = Vec::new();
        let _ = self.loop_handle.insert_source(pipe, move |_, file, app| {
            let mut buf = [0u8; 4096];
            // Safety: the pipe stays open until we return PostAction::Remove.
            match unsafe { file.get_mut() }.read(&mut buf) {
                Ok(n) if n > 0 => { data.extend_from_slice(&buf[..n]); PostAction::Continue }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => PostAction::Continue,
                _ => {
                    offer.finish();
                    offer.destroy();
                    let paths: String = prefs::files_in(&String::from_utf8_lossy(&data)).iter().map(|p| prefs::typed(p) + " ").collect();
                    app.set_focus(id);
                    if let Some(find) = &mut app.find { find.typing = false; }
                    if !paths.is_empty() { app.pasted(&paths); }
                    app.dirty = true;
                    PostAction::Remove
                }
            }
        });
    }
}

impl DataOfferHandler for App {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for App {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource, _mime: String, pipe: WritePipe) {
        if let Some((s, text)) = &self.copy_source
            && s.inner() == source
        {
            let mut f = File::from(OwnedFd::from(pipe));
            let _ = f.write_all(text.as_bytes());
        }
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.copy_source.as_ref().is_some_and(|(s, _)| s.inner() == source) {
            self.copy_source = None;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

delegate_registry!(App);

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

smithay_client_toolkit::delegate_dispatch2!(App);
