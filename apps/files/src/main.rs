//! Brackhorn Files: a fast file manager with thumbnails for nearly every media type.

mod desk;
mod drag;
mod jobs;
mod kind;
mod letters;
mod model;
mod others;
mod panes;
mod preferences;
mod thumbs;
mod ui;
mod undo;
mod windows;

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::File,
    io::{Read, Write},
    os::{fd::OwnedFd, unix::fs::PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use brackhorn_app::tabs::{Shown, TabHit, Tabs, TitleStrip};
use brackhorn_ui::{
    canvas::{Canvas, Fonts, Symbol},
    palette::AppPalette,
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, FrameCallbackData},
    data_device_manager::{
        DataDeviceManagerState, WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler},
    },
    delegate_registry,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle, PostAction, channel,
            timer::{TimeoutAction, Timer},
        },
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
        wlr_layer::{Layer, LayerShell},
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
    subcompositor::SubcompositorState,
};
use tiny_skia::Pixmap;

use crate::{
    kind::Kind,
    model::{AppEntry, Entry, SortBy},
    thumbs::{Job as ThumbJob, ThumbResult, Thumbnailer, bucket},
    drag::{Drag, Hold},
    jobs::{Job, Waiting},
    panes::Tab,
    letters::Names,
    ui::{Edit, Field, Hit, Menu, MenuItem, More, SideItem, View, ViewMode},
    undo::{Done, History},
};

const APP_ID: &str = "brackhorn-files";

#[derive(Debug, Clone, PartialEq)]
pub enum MenuCmd {
    Open,
    OpenWith(usize),
    Cut,
    Copy,
    Paste,
    Rename,
    Trash,
    EmptyTrash,
    ConfirmDelete(Vec<PathBuf>),
    CancelDelete,
    NewFolder,
    CopyPath,
    CopyLinux,
    /// To where it really is, said the Linux way.
    Real,
    /// A drive's other letter: what it's kept under, and whether it's another PC's folder.
    Letter(String, bool, char),
    ToggleHidden,
    OpenTerminal,
    ExtractHere,
    /// A Windows program, with nothing of it kept.
    RunOnce(PathBuf),
    Compress(&'static str),
    Undo,
    Redo,
    Go(PathBuf),
    Pin(PathBuf),
    Unpin(PathBuf),
    Eject(PathBuf),
    NewTab(Vec<PathBuf>),
    Beside(PathBuf),
    RenameMany,
    Properties,
    LineUp,
    IconSize(usize),
    HideIcons(bool),
    Settings(&'static str),
    /// Another PC's folder, and waking it up first.
    Share(String),
    Wake(String),
    /// A program's own file, trusted from now on.
    Start(PathBuf),
    /// Opens what's in it, beside it.
    More,
}

/// A box being drawn with the mouse: where it began in the folder (scrolling doesn't move it), and what was chosen before it.
struct Band {
    x: f32,
    y: f32,
    before: BTreeSet<usize>,
    drawn: bool,
}

struct App {
    registry: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    data_devices: DataDeviceManagerState,
    data_device: Option<DataDevice>,
    copy_source: Option<(CopyPasteSource, Vec<PathBuf>, bool)>,
    pool: SlotPool,
    window: desk::Face,
    desk: Option<desk::Desk>,
    loop_handle: LoopHandle<'static, App>,
    use_abgr: bool,

    palette: AppPalette,
    fonts: Arc<Fonts>,
    apps: Vec<AppEntry>,
    side: Vec<SideItem>,
    names: Arc<Names>,
    /// The address as it's shown: C:\Users\…, or the Linux path after "Go to the real folder".
    address: String,
    linux: bool,
    /// The letters' file as it was last read.
    lettered: Option<std::time::SystemTime>,

    cwd: PathBuf,
    all: Vec<Entry>,
    entries: Vec<Entry>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    mode: ViewMode,
    tile: f32,
    scroll: f32,
    sort: SortBy,
    show_hidden: bool,
    edit: Option<Edit>,
    path_selected: bool,
    menu: Option<Menu>,
    hover: Option<Hit>,
    status: String,
    clipboard: Option<(Vec<PathBuf>, bool)>,
    dir_mtime: Option<std::time::SystemTime>,

    thumbnailer: Thumbnailer,
    thumbs: HashMap<(PathBuf, u64, u32), Option<Pixmap>>,
    requested: HashSet<(PathBuf, u64, u32)>,

    width: u32,
    height: u32,
    scale: brackhorn_app::SurfaceScale,
    configured: bool,
    dirty: bool,
    frame_pending: bool,
    exit: bool,

    keyboard: Option<wl_keyboard::WlKeyboard>,
    typing: brackhorn_app::Typing,
    pointer: Option<wl_pointer::WlPointer>,
    modifiers: Modifiers,
    last_serial: u32,
    pointer_pos: (f64, f64),
    last_click: Option<(usize, Instant)>,
    band: Option<Band>,
    history: History,
    busy: bool,
    mounts: String,
    room: String,
    /// Every tab; the folder in use is away from its own, in here.
    tabs: Vec<Tab>,
    tab: usize,
    closed: Vec<PathBuf>,
    strip: Option<TitleStrip>,
    over_tabs: bool,
    tab_hover: Option<TabHit>,
    hover_other: Option<Hit>,
    side_scroll: f32,
    hold: Option<Hold>,
    drag: Option<Drag>,
    drop: Option<Hit>,
    drop_other: Option<Hit>,
    job: Option<Job>,
    waiting: Waiting,
    /// When other PCs were last found.
    found: Option<std::time::SystemTime>,
}

impl App {
    fn view(&self) -> View<'_> {
        View {
            width: self.width as f32,
            height: self.height as f32,
            palette: &self.palette,
            fonts: &self.fonts,
            cwd: &self.cwd,
            entries: &self.entries,
            selected: &self.selected,
            mode: self.shown_mode(),
            tile: self.tile,
            scroll: self.scroll,
            sort: self.sort,
            side: &self.side,
            hover: self.hover.as_ref(),
            edit: self.edit.as_ref(),
            can_back: !self.back.is_empty(),
            can_forward: !self.forward.is_empty(),
            file_actions: true,
            can_paste: !self.in_trash_tree() && (self.clipboard.is_some() || self.data_device.as_ref().and_then(|d| d.data().selection_offer()).is_some_and(|o|o.with_mime_types(|m|m.iter().any(|t|t=="text/uri-list")))),
            path_selected: self.path_selected,
            menu: self.menu.as_ref(),
            status: &self.status,
            more: More {
                room: &self.room,
                band: self.band_rect(),
                pane: self.pane(),
                side_scroll: self.side_scroll,
                can_undo: self.history.can(false),
                can_redo: self.history.can(true),
                drop: self.drop.as_ref(),
                desk: self.desk.as_ref().map(|d| d.grid()),
                address: &self.address,
            },
        }
    }

    /// The box in the window, once it's more than a click's tremble, kept to the files' own place.
    fn band_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let b = self.band.as_ref().filter(|b| b.drawn)?;
        let (left, right) = self.pane_x();
        let (top, bottom) = if self.desk.is_some() { (0.0, self.height as f32) } else { (ui::TOOLBAR_H, self.height as f32 - ui::STATUS_H) };
        let (px, py) = (self.pointer_pos.0 as f32, self.pointer_pos.1 as f32);
        let (x0, x1) = (b.x.min(px).max(left), b.x.max(px).min(right));
        let start = b.y - self.scroll;
        let (y0, y1) = (start.min(py), start.max(py));
        // (what it touches goes by all of it; what's drawn ends at the edges anyway)
        Some((x0, y0.max(top - 20_000.0), (x1 - x0).max(0.0), (y1.min(bottom + 20_000.0) - y0).max(0.0)))
    }

    /// From where to where the folder in use is (without [`App::view`], which asks for the box itself).
    fn pane_x(&self) -> (f32, f32) {
        let (left, right) = (if self.desk.is_some() { 0.0 } else { ui::SIDEBAR_W }, self.width as f32);
        let middle = left + ((right - left) / 2.0).floor();
        match self.pane() {
            None => (left, right),
            Some(p) if p.right => (middle, right),
            Some(_) => (left, middle - 1.0),
        }
    }

    /// The pointer moved while the button is down, or the folder scrolled under it.
    fn draw_band(&mut self) {
        let (px, py) = (self.pointer_pos.0 as f32, self.pointer_pos.1 as f32);
        let scroll = self.scroll;
        let Some(b) = self.band.as_mut() else { return };
        if !b.drawn && (px - b.x).abs() < 5.0 && (py - (b.y - scroll)).abs() < 5.0 {
            return;
        }
        b.drawn = true;
        let before = b.before.clone();
        let Some(rect) = self.band_rect() else { return };
        let mut chosen = before.clone();
        for i in self.view().in_box(rect) {
            // with Ctrl a box also takes away what was chosen
            if !chosen.remove(&i) {
                chosen.insert(i);
            }
        }
        if chosen != self.selected {
            self.anchor = chosen.iter().next().copied();
            self.selected = chosen;
            self.update_status();
        }
        self.last_click = None;
        self.dirty = true;
    }

    /// Held over the upper or lower edge, the folder scrolls on.
    fn band_scroll(&mut self) {
        if !self.band.as_ref().is_some_and(|b| b.drawn) { return }
        let y = self.pointer_pos.1 as f32;
        let (top, bottom) = (ui::TOOLBAR_H + 16.0, self.height as f32 - ui::STATUS_H - 16.0);
        let by = if y < top { (y - top) / 3.0 } else if y > bottom { (y - bottom) / 3.0 } else { return };
        let was = self.scroll;
        self.scroll += by.clamp(-24.0, 24.0);
        self.clamp_scroll();
        if self.scroll != was {
            self.draw_band();
        }
    }

    fn undo(&mut self, redo: bool) {
        if self.busy {
            self.status = "Wait until the last one is done".into();
            self.dirty = true;
            return;
        }
        let Some(d) = self.history.take(redo) else {
            self.status = if redo { "Nothing to do again" } else { "Nothing to undo" }.into();
            self.dirty = true;
            return;
        };
        let words = d.words();
        self.busy = true;
        self.status = format!("{} {words}…", if redo { "Doing again:" } else { "Undoing" });
        self.dirty = true;
        let (tx, rx) = channel::channel::<(Option<Done>, Vec<String>)>();
        let _ = self.loop_handle.insert_source(rx, move |event, _, app| {
            if let channel::Event::Msg((back, wrong)) = event {
                app.busy = false;
                app.history.taken(redo, back);
                app.reload();
                app.status = match wrong.first() {
                    Some(w) => format!("{} couldn't go back. {w}", wrong.len()),
                    None => format!("{} {words}", if redo { "Done again:" } else { "Undone:" }),
                };
                app.dirty = true;
            }
        });
        std::thread::spawn(move || { let _ = tx.send(d.reverse()); });
    }

    fn pin(&mut self, folder: &Path, on: bool) {
        match preferences::set_pinned(&preferences::pinned_path(), folder, on) {
            Ok(_) => self.side = sidebar(&self.names, &self.mounts),
            Err(e) => self.status = format!("Couldn't pin it: {e}"),
        }
        self.dirty = true;
    }

    /// Everything written, then it may be pulled out.
    fn eject(&mut self, path: PathBuf) {
        let Some((_, _, dev)) = model::drives_in(&self.mounts).into_iter().find(|(_, p, _)| *p == path) else { return };
        let name = self.names.title(&path);
        if self.cwd.starts_with(&path) {
            self.navigate(model::home(), true);
        }
        self.status = format!("Writing the last of it to {name}…");
        self.dirty = true;
        let (tx, rx) = channel::channel::<Result<(), String>>();
        let said = name.clone();
        let _ = self.loop_handle.insert_source(rx, move |event, _, app| {
            if let channel::Event::Msg(r) = event {
                app.status = match r {
                    Ok(()) => format!("{said} can be pulled out now"),
                    Err(e) => format!("{said} is still in use: {e}"),
                };
                app.refresh_drives();
                app.dirty = true;
            }
        });
        std::thread::spawn(move || {
            let run = |args: &[&str]| std::process::Command::new("udisksctl").args(args).output().map_err(|e| e.to_string()).and_then(|o| {
                if o.status.success() { Ok(()) } else { Err(plain_reason(&String::from_utf8_lossy(&o.stderr))) }
            });
            let r = run(&["unmount", "--no-user-interaction", "-b", &dev]);
            if r.is_ok() {
                // (a drive built in can't be switched off: unmounted is enough)
                let _ = run(&["power-off", "--no-user-interaction", "-b", &dev]);
            }
            let _ = tx.send(r);
        });
    }

    /// Drives that came or went are at the side at once.
    fn refresh_drives(&mut self) {
        let now = model::mounts();
        let lettered = panes::mtime(&letters::letters_file());
        if now != self.mounts || lettered != self.lettered {
            let new = now != self.mounts;
            self.mounts = now;
            self.look_at_places();
            if new { self.ask_for_letters(); }
        }
    }

    /// Names, letters and what's at the side, as they are now.
    fn look_at_places(&mut self) {
        self.lettered = panes::mtime(&letters::letters_file());
        self.names = Arc::new(Names::now(&self.mounts, &self.apps, &others::hosts()));
        self.side = sidebar(&self.names, &self.mounts);
        if self.desk.is_none() {
            if model::page(&self.cwd).is_some() { self.reload(); } else { self.readdress(); }
            self.load_other_page();
            self.retitle();
        }
        self.dirty = true;
    }

    /// A drive without a letter gets one from the PC's own helper, which writes it down for everything else too.
    fn ask_for_letters(&mut self) {
        if self.desk.is_some() || !self.names.one_without() || !others::helper().is_file() { return }
        std::thread::spawn(|| { others::ask(&["this-pc"], None); });
    }

    fn readdress(&mut self) {
        self.address = if self.linux { self.cwd.to_string_lossy().into_owned() } else { self.names.show(&self.cwd) };
    }

    /// A page of places has a look of its own.
    fn shown_mode(&self) -> ViewMode {
        match model::page(&self.cwd) { None => self.mode, Some(model::Page::Pc) => ViewMode::Grid, Some(_) => ViewMode::List }
    }

    fn set_letter(&mut self, key: String, net: bool, letter: char) {
        if net {
            if let Err(e) = letters::set_network(&key, letter) { self.status = format!("The letter couldn't be changed: {e}"); self.dirty = true; return }
            self.look_at_places();
            return;
        }
        let (tx, rx) = channel::channel::<String>();
        let _ = self.loop_handle.insert_source(rx, |event, _, app: &mut App| if let channel::Event::Msg(said) = event {
            app.look_at_places();
            if let Some(why) = others::refused(&said) { app.status = why; app.dirty = true; }
        });
        std::thread::spawn(move || { let _ = tx.send(others::ask(&["letter-set", &key, &letter.to_string()], None)); });
    }

    /// "Change drive letter", with the letters nothing else has.
    fn letter_item(&self, path: &Path) -> Option<MenuItem> {
        let more = if model::page(path) == Some(model::Page::C) || (model::page(path).is_none() && self.names.drive_of(path).is_none()) {
            vec![MenuItem { off: true, ..MenuItem::new("C: is Brackhorn’s own, always", MenuCmd::More) }]
        } else {
            let d = self.names.drive_of(path).filter(|d| !d.key.is_empty())?;
            self.names.free_letters(d.net).into_iter().map(|l| MenuItem::new(format!("{l}:"), MenuCmd::Letter(d.key.clone(), d.net, l))).collect()
        };
        Some(MenuItem { more, ..MenuItem::new("Change drive letter", MenuCmd::More) })
    }

    /// Where it really is, said the Linux way.
    fn go_to_real(&mut self) {
        let chosen = self.selected.iter().next().and_then(|&i| self.entries.get(i)).map(|e| e.path.clone());
        let on_page = model::page(&self.cwd).is_some();
        let at = self.names.place(chosen.as_deref().unwrap_or(&self.cwd));
        let real = std::fs::canonicalize(&at).unwrap_or(at);
        let (folder, show) = match (chosen, real.parent()) {
            (Some(_), Some(up)) if !on_page => (up.to_path_buf(), Some(real.clone())),
            _ => (real, None),
        };
        self.navigate(folder, true);
        self.linux = true;
        self.readdress();
        if let Some(i) = show.and_then(|p| self.entries.iter().position(|e| e.path == p)) {
            self.selected = [i].into();
            self.anchor = Some(i);
            self.ensure_visible(i);
            self.update_status();
        }
    }

    fn side_menu(&mut self, i: usize, x: f32, y: f32) {
        let path = self.side[i].path.clone();
        let letter = self.names.drives.iter().any(|d| d.path == path).then(|| self.letter_item(&path)).flatten();
        let mut items = vec![("Open".to_string(), MenuCmd::Go(path.clone())), ("Open in a new tab".into(), MenuCmd::NewTab(vec![path.clone()])), ("Open on the other side".into(), MenuCmd::Beside(path.clone()))];
        if preferences::load_pinned(&preferences::pinned_path()).contains(&path) {
            items.push(("Unpin".into(), MenuCmd::Unpin(path.clone())));
        }
        if model::drives_in(&self.mounts).iter().any(|(_, p, _)| *p == path) {
            items.push(("Eject".into(), MenuCmd::Eject(path)));
        }
        let mut menu = Menu::new(x, y, items);
        menu.items.extend(letter);
        self.menu = Some(menu);
        self.dirty = true;
    }

    fn thumb_px(&self) -> u32 {
        let logical = match self.shown_mode() {
            ViewMode::Grid => self.tile,
            ViewMode::List => 24.0,
        };
        bucket((logical * self.scale.factor() as f32) as u32).1
    }

    fn reload(&mut self) {
        let keep: HashSet<PathBuf> = self.selected.iter().filter_map(|&i| self.entries.get(i)).map(|e| e.path.clone()).collect();
        self.readdress();
        match self.names.list(&self.cwd, self.show_hidden, self.sort) {
            Ok(list) => self.all = list,
            Err(err) => {
                self.all.clear();
                self.status = format!("Can't open {}: {err}", self.address);
            }
        }
        self.desk_entries();
        self.dir_mtime = std::fs::metadata(&self.cwd).and_then(|m| m.modified()).ok();
        self.room = model::room(&self.cwd).map(|(free, all)| format!("{} free of {}", model::human_size(free), model::human_size(all))).unwrap_or_default();
        // (what a box was drawn over may be somewhere else now)
        self.band = None;
        self.apply_filter();
        self.selected = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| keep.contains(&e.path))
            .map(|(i, _)| i)
            .collect();
        self.update_status();
        self.dirty = true;
    }

    /// Filters by the search box's text after it changes, and selects the first match.
    fn sync_search(&mut self) {
        self.dirty = true;
        let Some(edit) = self.edit.as_mut() else { return };
        let Some(search) = &edit.search else { return };
        if edit.text == search.text { return; }
        edit.text.clone_from(&search.text);
        self.apply_filter();
        self.selected.clear();
        if !self.entries.is_empty() {
            self.selected.insert(0);
            self.anchor = Some(0);
        }
        self.update_status();
    }

    fn apply_filter(&mut self) {
        let query = match &self.edit {
            Some(Edit { field: Field::Search, text, .. }) if !text.is_empty() => Some(text.to_lowercase()),
            _ => None,
        };
        self.entries = match query {
            Some(q) => self.all.iter().filter(|e| e.name.to_lowercase().contains(&q)).cloned().collect(),
            None => self.all.clone(),
        };
        if let Some(pending) = self.edit.as_ref().and_then(Edit::pending_folder) {
            self.entries.push(pending);
        }
        self.selected.retain(|&i| i < self.entries.len());
        self.desk_lay();
        self.clamp_scroll();
    }

    fn update_status(&mut self) {
        if self.desk.is_some() { self.status.clear(); return }
        let n = self.entries.len();
        if let Some(page) = model::page(&self.cwd) { self.status = self.names.status(page, &self.entries); return }
        let mut s = format!("{n} item{}", if n == 1 { "" } else { "s" });
        if !self.selected.is_empty() {
            let size: u64 = self.selected.iter().filter_map(|&i| self.entries.get(i)).filter(|e| !e.is_dir).map(|e| e.size).sum();
            s.push_str(&format!("   ·   {} selected", self.selected.len()));
            if size > 0 {
                s.push_str(&format!("   {}", model::human_size(size)));
            }
        }
        if let Some((paths, cut)) = &self.clipboard {
            s.push_str(&format!("   ·   {} {} on clipboard", paths.len(), if *cut { "cut" } else { "copied" }));
        }
        self.status = s;
    }

    fn navigate(&mut self, path: PathBuf, record: bool) {
        if model::page(&path).is_none() && !path.is_dir() {
            self.status = format!("{} is not a folder", self.names.show(&path));
            self.dirty = true;
            return;
        }
        if record && path != self.cwd {
            self.back.push(self.cwd.clone());
            self.forward.clear();
        }
        self.linux = false;
        self.cwd = path;
        self.selected.clear();
        self.anchor = None;
        self.scroll = 0.0;
        self.edit = None;
        self.menu = None;
        self.retitle();
        self.reload();
    }

    fn go_back(&mut self) {
        if let Some(p) = self.back.pop() {
            self.forward.push(self.cwd.clone());
            self.navigate(p, false);
        }
    }

    fn go_forward(&mut self) {
        if let Some(p) = self.forward.pop() {
            self.back.push(self.cwd.clone());
            self.navigate(p, false);
        }
    }

    fn go_up(&mut self) {
        if let Some(parent) = self.names.up(&self.cwd) {
            let from = self.cwd.clone();
            let linux = self.linux;
            self.navigate(parent, true);
            if linux && model::page(&self.cwd).is_none() { self.linux = true; self.readdress(); }
            // Select the folder we came from, like Explorer.
            if let Some(i) = self.entries.iter().position(|e| e.path == from) {
                self.selected.insert(i);
                self.anchor = Some(i);
                self.ensure_visible(i);
            }
        }
    }

    fn clamp_scroll(&mut self) {
        let v = self.view();
        let (_, _, _, ch) = v.content_rect();
        let max = (v.content_height() - ch).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max);
    }

    fn ensure_visible(&mut self, i: usize) {
        let v = self.view();
        let (_, cy, _, ch) = v.content_rect();
        let (_, y, _, h) = v.item_rect(i);
        let top = if self.shown_mode() == ViewMode::List { cy + ui::HEADER_H } else { cy };
        if y < top {
            self.scroll -= top - y + 8.0;
        } else if y + h > cy + ch {
            self.scroll += y + h - (cy + ch) + 8.0;
        }
        self.clamp_scroll();
    }

    fn open_entry(&mut self, i: usize) {
        if self.desk_open(i) { return }
        let Some(e) = self.entries.get(i).cloned() else { return };
        if e.is_dir {
            self.navigate(e.path, true);
            return;
        }
        if e.kind == Kind::Archive
            && let Some(archives) = sibling_binary("brackhorn-archives")
        {
            model::spawn(&format!("{} {}", model::shell_quote(&archives), model::shell_quote(&e.path.to_string_lossy())));
            return;
        }
        if e.kind == Kind::Windows && self.open_windows(&e.path, false) { return }
        // A kind of file somebody picked a Windows program for.
        if let Some(r) = brackhorn_programs::space::opener(&kind::ext(&e.path)) && let Some(programs) = sibling_binary("brackhorn-programs") {
            model::spawn(&format!("{} --run {} {}", model::shell_quote(&programs), r.id, model::shell_quote(&e.path.to_string_lossy())));
            return;
        }
        // Executable AppImages and binaries are applications in their own right.
        // Run them directly instead of sending them through MIME association
        // lookup. Desktop launchers and Flatpak references still use handlers.
        let executable = e
            .path
            .metadata()
            .map(|metadata| metadata.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
        let extension = kind::ext(&e.path);
        if matches!(e.kind, Kind::Executable | Kind::Windows)
            && executable
            && !matches!(extension.as_str(), "desktop" | "flatpakref")
        {
            model::spawn(&model::shell_quote(&e.path.to_string_lossy()));
            return;
        }
        let mime = kind::mime(&e.path, e.kind);
        // A default chosen in Settings wins over Brackhorn's own apps below.
        if let Some(app) = model::chosen_default(&self.apps, &mime) {
            model::launch(&app, &e.path);
            return;
        }
        if e.kind == Kind::Video
            && let Some(player) = sibling_binary("brackhorn-videos")
        {
            model::spawn(&format!("{} {}", model::shell_quote(&player), model::shell_quote(&e.path.to_string_lossy())));
            return;
        }
        if e.kind == Kind::Audio
            && let Some(player) = sibling_binary("brackhorn-music")
        {
            model::spawn(&format!("{} {}", model::shell_quote(&player), model::shell_quote(&e.path.to_string_lossy())));
            return;
        }
        // Brackhorn's own viewer handles images and PDFs when installed.
        if matches!(e.kind, Kind::Image | Kind::Svg | Kind::Pdf)
            && let Some(viewer) = sibling_binary("brackhorn-viewer")
        {
            model::spawn(&format!("{} {}", model::shell_quote(&viewer), model::shell_quote(&e.path.to_string_lossy())));
            return;
        }
        match model::apps_for(&self.apps, &mime).into_iter().next() {
            Some(app) => model::launch(&app, &e.path),
            None => {
                self.status = format!("No app installed opens {} files", e.kind.label().to_lowercase());
                self.dirty = true;
            }
        }
    }

    /// A program made for Windows has a window of its own to open or install it. False: that isn't on this PC.
    fn open_windows(&mut self, path: &Path, once: bool) -> bool {
        let Some(programs) = sibling_binary("brackhorn-programs") else { return false };
        model::spawn(&format!("{} {}{}", model::shell_quote(&programs), if once { "--once " } else { "" }, model::shell_quote(&path.to_string_lossy())));
        true
    }

    fn selection_paths(&self) -> Vec<PathBuf> {
        self.desk_paths(self.selected.iter().filter_map(|&i| self.entries.get(i)).map(|e| e.path.clone()).collect())
    }

    fn set_clipboard(&mut self, qh: &QueueHandle<Self>, cut: bool) {
        if (cut && self.block_trash_mutation()) || self.only_a_name() { return; }
        let paths = self.selection_paths();
        if paths.is_empty() {
            return;
        }
        self.clipboard = Some((paths.clone(), cut));
        if let Some(device) = &self.data_device {
            let source = self.data_devices.create_copy_paste_source(
                qh,
                ["x-special/gnome-copied-files", "text/uri-list", "text/plain;charset=utf-8", "text/plain"],
            );
            source.set_selection(device, self.last_serial);
            self.copy_source = Some((source, paths, cut));
        }
        self.update_status();
        self.dirty = true;
    }

    fn copy_text(&mut self, qh: &QueueHandle<Self>, text: String) {
        if let Some(device) = &self.data_device {
            let source = self.data_devices.create_copy_paste_source(
                qh, ["text/plain;charset=utf-8", "text/plain"],
            );
            source.set_selection(device, self.last_serial);
            self.copy_source = Some((source, vec![PathBuf::from(text)], false));
            self.clipboard = None;
            self.update_status();
            self.dirty = true;
        }
    }

    fn copy_paths(&mut self, qh: &QueueHandle<Self>, linux: bool) {
        let mut paths = self.selection_paths();
        if paths.is_empty() {
            paths.push(self.cwd.clone());
        }
        let said: Vec<String> = paths.iter().map(|p| if linux { self.names.place(p).to_string_lossy().into_owned() } else { self.names.show(p) }).collect();
        self.copy_text(qh, said.join("\n"));
    }

    fn in_trash(&self) -> bool {
        let files = model::trash_dir().join("files");
        self.cwd == files || std::fs::canonicalize(&self.cwd).ok().zip(std::fs::canonicalize(files).ok()).is_some_and(|(cwd, files)| cwd == files)
    }

    fn in_trash_tree(&self) -> bool {
        let files = model::trash_dir().join("files");
        self.cwd.starts_with(&files)
            || std::fs::canonicalize(&self.cwd).ok().zip(std::fs::canonicalize(&files).ok()).is_some_and(|(cwd, files)| cwd.starts_with(files))
    }

    /// A page of places only has names for folders that are somewhere else: nothing is put in it or taken out of it.
    fn only_a_name(&mut self) -> bool {
        let on = model::page(&self.cwd).is_some();
        if on {
            self.status = format!("{} only has names for places that are somewhere else: open one first", self.names.title(&self.cwd));
            self.dirty = true;
        }
        on
    }

    fn block_trash_mutation(&mut self) -> bool {
        if self.only_a_name() { return true }
        if self.in_trash_tree() {
            self.status = "Trash contents cannot be modified here. Select top-level items in Trash for permanent deletion, or use Empty Trash.".into();
            self.dirty = true;
            true
        } else {
            false
        }
    }

    fn confirm_delete(&mut self, paths: Vec<PathBuf>, empty: bool) {
        if paths.is_empty() {
            self.status = "Trash is empty or no items are selected".into();
            self.dirty = true;
            return;
        }
        self.edit = None;
        self.status = format!("Permanently delete {} item(s)? Cannot be restored. Ctrl+Delete confirms; Enter/Esc cancels.", paths.len());
        self.menu = Some(Menu::new(
            self.width as f32 / 2.0 - 130.0,
            self.height as f32 / 2.0,
            vec![
                ("Cancel (Enter / Esc)".into(), MenuCmd::CancelDelete),
                (if empty { "Empty Trash (Ctrl+Del)" } else { "Delete (Ctrl+Del)" }.into(), MenuCmd::ConfirmDelete(paths)),
            ],
        ));
        self.dirty = true;
    }

    fn paste_edit(&mut self) {
        let Some(edit) = self.edit.as_ref() else { return; };
        let expected = edit.clone();
        if let Some((_,paths,_)) = &self.copy_source {
            self.insert_edit_text(&expected, &path_text(paths));
            return;
        }
        let Some(offer) = self.data_device.as_ref().and_then(|d| d.data().selection_offer()) else { return; };
        let mime = offer.with_mime_types(|types| ["text/plain;charset=utf-8","text/plain"].into_iter().find(|mime|types.iter().any(|t|t==mime)).map(str::to_owned));
        let Some(mime) = mime else {return;};
        let Ok(pipe) = offer.receive(mime) else {return;};
        let mut data = Vec::new();
        let _ = self.loop_handle.insert_source(pipe, move |_, file, app| {
            let mut buffer=[0u8;4096];
            match unsafe {file.get_mut()}.read(&mut buffer) {
                Ok(0) => {app.insert_edit_text(&expected,&String::from_utf8_lossy(&data));PostAction::Remove},
                Ok(n) if data.len()+n<=65536 => {data.extend_from_slice(&buffer[..n]);PostAction::Continue},
                Err(e) if matches!(e.kind(),std::io::ErrorKind::WouldBlock|std::io::ErrorKind::Interrupted) => PostAction::Continue,
                _ => PostAction::Remove,
            }
        });
    }

    fn insert_edit_text(&mut self, expected: &Edit, text: &str) {
        let Some(edit) = self.edit.as_mut().filter(|edit| *edit == expected) else {return;};
        if let Some(search) = edit.search.as_mut() {
            search.insert(text);
            self.sync_search();
            return;
        }
        if edit.select_all || (edit.field == Field::Path && self.path_selected) {edit.text.clear();edit.select_all=false;self.path_selected=false;}
        edit.text.extend(text.chars().filter(|c|!c.is_control()));
        self.dirty=true;
    }

    fn paste(&mut self) {
        if self.block_trash_mutation() { return; }
        if let Some((paths, cut)) = self.clipboard.clone() {
            self.do_paste(paths, cut);
            return;
        }
        // Files copied in another app arrive as a URI list.
        let Some(device) = &self.data_device else { return };
        let Some(offer) = device.data().selection_offer() else { return };
        let has = offer.with_mime_types(|m| m.iter().any(|x| x == "text/uri-list"));
        if !has {
            return;
        }
        let Ok(pipe) = offer.receive("text/uri-list".into()) else { return };
        let mut data = Vec::new();
        let _ = self.loop_handle.insert_source(pipe, move |_, file, app| {
            let mut buf = [0u8; 4096];
            // Safety: the pipe stays open until we return PostAction::Remove.
            let f = unsafe { file.get_mut() };
            match f.read(&mut buf) {
                Ok(0) | Err(_) => {
                    let text = String::from_utf8_lossy(&data);
                    let paths: Vec<PathBuf> = text
                        .lines()
                        .filter_map(|l| l.trim().strip_prefix("file://"))
                        .map(|p| PathBuf::from(percent_decode(p)))
                        .collect();
                    if !paths.is_empty() {
                        app.do_paste(paths, false);
                    }
                    PostAction::Remove
                }
                Ok(n) => {
                    data.extend_from_slice(&buf[..n]);
                    PostAction::Continue
                }
            }
        });
    }

    fn do_paste(&mut self, paths: Vec<PathBuf>, cut: bool) {
        if self.block_trash_mutation() { return; }
        if cut {
            self.clipboard = None;
        }
        self.start_job(paths, self.cwd.clone(), cut);
    }

    fn trash_selected(&mut self) {
        let paths = self.selection_paths();
        if self.in_trash() {
            let files = model::trash_dir().join("files");
            self.confirm_delete(paths.into_iter().filter_map(|p| p.file_name().map(|name| files.join(name))).collect(), false);
            return;
        }
        if self.block_trash_mutation() { return; }
        let mut failed = 0;
        let mut gone = Vec::new();
        for p in paths {
            match model::trash(&p) {
                Ok(is) => gone.push((p, is)),
                Err(_) => failed += 1,
            }
        }
        self.history.did(Done::Trashed(gone));
        self.reload();
        if failed > 0 {
            self.status = format!("{failed} item(s) couldn't be moved to the trash");
        }
    }

    fn start_rename(&mut self) {
        if self.block_trash_mutation() { return; }
        let Some(&i) = self.selected.iter().next() else { return };
        let Some(e) = self.entries.get(i) else { return };
        if self.desk_paths(vec![e.path.clone()]).is_empty() { return }
        self.edit = Some(Edit {
            field: Field::Rename(e.path.clone()),
            text: e.name.clone(),
            select_all: false,
            search: None,
        });
        self.dirty = true;
    }

    fn commit_edit(&mut self) {
        let Some(edit) = self.edit.take() else { return };
        match &edit.field {
            Field::Path => {
                let raw = edit.text.trim();
                let path = if let Some(said) = self.names.real(raw) {
                    match said {
                        Ok(path) => path,
                        Err(why) => { self.status = why; self.dirty = true; return }
                    }
                } else if let Some(rest) = raw.strip_prefix('~') {
                    model::home().join(rest.trim_start_matches('/'))
                } else {
                    PathBuf::from(raw)
                };
                self.navigate(path, true);
            }
            Field::Search => {
                // Keep the filter applied; Escape clears it.
                self.edit = Some(edit);
                if let Some(&i) = self.selected.iter().next().or(Some(&0)).filter(|_| !self.entries.is_empty()) {
                    self.open_entry(i);
                }
            }
            Field::Rename(old) => {
                let name = edit.text.trim();
                if !name.is_empty() && self.desk_rename(old, name) {
                    // (its name is in the file)
                } else if !name.is_empty() && !name.contains('/') {
                    let new = old.with_file_name(name);
                    if new != *old {
                        if new.exists() {
                            self.status = format!("\"{name}\" already exists");
                        } else {
                            match std::fs::rename(old, &new) {
                                Ok(()) => self.history.did(Done::Moved(vec![(old.clone(), new)])),
                                Err(e) => self.status = format!("Rename failed: {e}"),
                            }
                        }
                    }
                }
                self.reload();
                if let Some(i) = self.entries.iter().position(|e| e.name == name) {
                    self.selected = [i].into();
                }
            }
            Field::NewFolder(_) => {
                match model::create_folder(&self.cwd, &edit.text) {
                    Ok(path) => {
                        self.history.did(Done::Made(vec![path.clone()]));
                        self.selected.clear();
                        self.anchor = None;
                        self.reload();
                        if let Some(i) = self.entries.iter().position(|e| e.path == path) {
                            self.selected = [i].into();
                            self.anchor = Some(i);
                            self.ensure_visible(i);
                        }
                    }
                    Err(err) => {
                        self.edit = Some(edit);
                        self.status = format!("Couldn't create folder: {err}");
                    }
                }
            }
        }
        self.dirty = true;
    }

    fn open_menu(&mut self, x: f32, y: f32, on_item: Option<usize>) {
        if self.desk.is_some() { return self.desk_menu(x, y, on_item) }
        let mut items = Vec::new();
        if model::page(&self.cwd).is_some() {
            items = self.page_menu(on_item);
        } else if let Some(i) = on_item {
            if !self.selected.contains(&i) {
                self.selected = [i].into();
                self.anchor = Some(i);
            }
            let e = &self.entries[i];
            let (path, link) = (e.path.clone(), e.path.to_string_lossy().into_owned());
            let many = self.selected.len();
            let folders: Vec<PathBuf> = self.selected.iter().filter_map(|&i| self.entries.get(i)).filter(|e| e.is_dir).map(|e| e.path.clone()).collect();
            items.push(MenuItem::new("Open", MenuCmd::Open));
            if !folders.is_empty() {
                items.push(MenuItem::new("Open in a new tab", MenuCmd::NewTab(folders.clone())));
                if let [one] = folders.as_slice() { items.push(MenuItem::new("Open on the other side", MenuCmd::Beside(one.clone()))); }
            }
            if !e.is_dir {
                let mime = kind::mime(&e.path, e.kind);
                let with: Vec<MenuItem> = model::apps_for(&self.apps, &mime).into_iter().take(9)
                    .filter_map(|app| Some(MenuItem::new(app.name.clone(), MenuCmd::OpenWith(self.apps.iter().position(|a| a.id == app.id)?)))).collect();
                if !with.is_empty() { items.push(MenuItem { more: with, ..MenuItem::new("Open with", MenuCmd::More) }); }
            }
            if many == 1 && e.kind == Kind::Windows && sibling_binary("brackhorn-programs").is_some() {
                items.push(MenuItem::new("Only run it once", MenuCmd::RunOnce(path.clone())));
            }
            if e.kind == Kind::Archive {
                items.push(MenuItem::new("Extract here", MenuCmd::ExtractHere));
            }
            items.push(MenuItem::new("Cut", MenuCmd::Cut).after_line());
            items.push(MenuItem::new("Copy", MenuCmd::Copy));
            items.push(MenuItem { keys: beginning(&self.names.show(&path), '\\'), ..MenuItem::new("Copy path", MenuCmd::CopyPath) });
            items.push(MenuItem { keys: beginning(&link, '/'), ..MenuItem::new("Copy Linux path", MenuCmd::CopyLinux) });
            items.push(if many > 1 { MenuItem::new(format!("Rename {many} items"), MenuCmd::RenameMany) } else { MenuItem::new("Rename", MenuCmd::Rename) });
            items.push(MenuItem { more: ["zip", "7z", "tar.zst"].map(|x| MenuItem::new(format!("To .{x}"), MenuCmd::Compress(x))).into(), ..MenuItem::new("Compress", MenuCmd::More) });
            if e.is_dir && !self.side.iter().any(|s| s.path == e.path) {
                items.push(MenuItem::new("Pin to the side", MenuCmd::Pin(e.path.clone())));
            }
            items.push(MenuItem::new(if self.in_trash() { "Delete permanently…" } else { "Move to Trash" }, MenuCmd::Trash));
            items.push(MenuItem::new("Go to the real folder", MenuCmd::Real).after_line());
            items.extend(self.letter_item(&path));
            items.push(MenuItem::new("Properties", MenuCmd::Properties));
        } else {
            self.selected.clear();
            items.push(MenuItem::new("New folder", MenuCmd::NewFolder));
            if self.clipboard.is_some() || self.data_device.as_ref().is_some_and(|d| d.data().selection_offer().is_some()) {
                items.push(MenuItem::new("Paste", MenuCmd::Paste));
            }
            if let Some(w) = self.history.undo_words() {
                items.push(MenuItem::new(format!("Undo {w}"), MenuCmd::Undo));
            }
            items.push(MenuItem::new("Open terminal here", MenuCmd::OpenTerminal));
            if !self.side.iter().any(|s| s.path == self.cwd) {
                items.push(MenuItem::new("Pin this folder to the side", MenuCmd::Pin(self.cwd.clone())));
            }
            items.push(MenuItem::new(if self.show_hidden { "Hide hidden files" } else { "Show hidden files" }, MenuCmd::ToggleHidden));
            items.push(MenuItem::new("Properties", MenuCmd::Properties));
        }
        if self.in_trash() {
            items.push(MenuItem::new("Empty Trash…", MenuCmd::EmptyTrash));
        }
        if self.in_trash_tree() {
            let root = self.in_trash();
            items.retain(|item| if item.more.is_empty() { trash_menu_allowed(&item.cmd, root) } else { item.more.iter().any(|m| trash_menu_allowed(&m.cmd, root)) });
        }
        for item in items.iter_mut().filter(|i| i.keys.is_empty()) { item.keys = keys_of(&item.cmd).into(); }
        self.menu = Some(Menu { x, y, items, open: None });
        self.update_status();
        self.dirty = true;
    }

    /// What can be done with the names on a page of places.
    fn page_menu(&mut self, on: Option<usize>) -> Vec<MenuItem> {
        let Some(i) = on else {
            self.selected.clear();
            let mut items = vec![MenuItem::new("Open terminal here", MenuCmd::OpenTerminal)];
            if model::page(&self.cwd) == Some(model::Page::C) { items.push(MenuItem::new("Go to the real folder", MenuCmd::Real)); }
            return items;
        };
        self.selected = [i].into();
        self.anchor = Some(i);
        let e = &self.entries[i];
        let (path, named) = (e.path.clone(), model::page(&e.path));
        let mut items = vec![MenuItem::new("Open", MenuCmd::Open), MenuItem::new("Open in a new tab", MenuCmd::NewTab(vec![path.clone()])), MenuItem::new("Open on the other side", MenuCmd::Beside(path.clone()))];
        items.push(MenuItem { keys: beginning(&self.names.show(&path), '\\'), ..MenuItem::new("Copy path", MenuCmd::CopyPath) }.after_line());
        // (Program Files is many places at once)
        if named.is_none() || named == Some(model::Page::C) {
            items.push(MenuItem { keys: beginning(&self.names.place(&path).to_string_lossy(), '/'), ..MenuItem::new("Copy Linux path", MenuCmd::CopyLinux) });
            items.push(MenuItem::new("Go to the real folder", MenuCmd::Real).after_line());
        }
        if e.about.as_ref().is_some_and(|a| a.drive.is_some()) { items.extend(self.letter_item(&path)); }
        if model::drives_in(&self.mounts).iter().any(|(_, p, _)| *p == path) { items.push(MenuItem::new("Eject", MenuCmd::Eject(path.clone()))); }
        if named.is_none() {
            if !self.side.iter().any(|s| s.path == path) { items.push(MenuItem::new("Pin to the side", MenuCmd::Pin(path))); }
            items.push(MenuItem::new("Properties", MenuCmd::Properties));
        }
        items
    }

    fn run_menu(&mut self, qh: &QueueHandle<Self>, cmd: MenuCmd) {
        self.menu = None;
        if matches!(cmd, MenuCmd::NewFolder | MenuCmd::ExtractHere | MenuCmd::Compress(_)) && self.block_trash_mutation() {
            return;
        }
        match cmd {
            MenuCmd::Open => {
                if let Some(&i) = self.selected.iter().next() {
                    self.open_entry(i);
                }
            }
            MenuCmd::OpenWith(idx) => {
                if let (Some(app), Some(&i)) = (self.apps.get(idx).cloned(), self.selected.iter().next()) {
                    model::launch(&app, &self.entries[i].path);
                }
            }
            MenuCmd::Cut => self.set_clipboard(qh, true),
            MenuCmd::Copy => self.set_clipboard(qh, false),
            MenuCmd::Paste => self.paste(),
            MenuCmd::Rename => self.start_rename(),
            MenuCmd::Trash => self.trash_selected(),
            MenuCmd::EmptyTrash => match model::trash_items(&model::trash_dir()) {
                Ok(paths) => self.confirm_delete(paths, true),
                Err(err) => self.status = format!("Couldn't read Trash: {err}"),
            },
            MenuCmd::CancelDelete => self.update_status(),
            MenuCmd::ConfirmDelete(paths) => {
                let root = model::trash_dir();
                let (tx, rx) = channel::channel::<Vec<String>>();
                let _ = self.loop_handle.insert_source(rx, |event, _, app| {
                    if let channel::Event::Msg(errors) = event {
                        app.reload();
                        if !errors.is_empty() {
                            app.status = format!("Couldn't delete {} item(s): {}", errors.len(), errors[0]);
                        }
                    }
                });
                self.status = format!("Permanently deleting {} item(s)…", paths.len());
                std::thread::spawn(move || {
                    let errors = paths.into_iter().filter_map(|path| {
                        model::delete_trash_item(&root, &path).err().map(|err| format!("{}: {err}", path.display()))
                    }).collect();
                    let _ = tx.send(errors);
                });
            }
            MenuCmd::NewFolder => {
                self.edit = Some(Edit::new_folder(&self.cwd));
                self.apply_filter();
                let i = self.entries.len() - 1;
                self.selected = [i].into();
                self.anchor = Some(i);
                self.last_click = None;
                self.ensure_visible(i);
                self.status = "Type a name for the new folder and press Enter (Esc cancels)".into();
            }
            MenuCmd::CopyPath => self.copy_paths(qh, false),
            MenuCmd::CopyLinux => self.copy_paths(qh, true),
            MenuCmd::Real => self.go_to_real(),
            MenuCmd::Letter(key, net, letter) => self.set_letter(key, net, letter),
            MenuCmd::Undo => self.undo(false),
            MenuCmd::Redo => self.undo(true),
            MenuCmd::Go(path) => self.navigate(path, true),
            MenuCmd::Pin(path) => self.pin(&path, true),
            MenuCmd::Unpin(path) => self.pin(&path, false),
            MenuCmd::Eject(path) => self.eject(path),
            MenuCmd::NewTab(paths) => {
                for path in paths.into_iter().rev() { self.new_tab(path, true); }
            }
            MenuCmd::Beside(path) => self.open_beside(path),
            MenuCmd::RenameMany => self.rename_many(),
            MenuCmd::Properties => self.properties(),
            MenuCmd::More => {}
            MenuCmd::RunOnce(path) => { self.open_windows(&path, true); }
            MenuCmd::LineUp | MenuCmd::IconSize(_) | MenuCmd::HideIcons(_) => self.desk_run(&cmd),
            MenuCmd::Settings(page) => model::spawn(&format!("brackhorn-settings {page}")),
            MenuCmd::Start(path) => self.desk_start(&path),
            MenuCmd::Share(net) => self.open_share(net, None),
            MenuCmd::Wake(net) => self.wake_other(net),
            MenuCmd::ToggleHidden => {
                self.show_hidden = !self.show_hidden;
                self.reload();
            }
            MenuCmd::ExtractHere => {
                let archives = sibling_binary("brackhorn-archives").unwrap_or_else(|| "brackhorn-archives".into());
                let files: Vec<String> = self.selection_paths().iter().map(|p| model::shell_quote(&p.to_string_lossy())).collect();
                model::spawn(&format!("{} --extract-here {}", model::shell_quote(&archives), files.join(" ")));
            }
            MenuCmd::Compress(ext) => {
                let paths = self.selection_paths();
                let base = if paths.len() == 1 {
                    paths[0].file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Archive".into())
                } else {
                    "Archive".into()
                };
                let out = model::unique_name(&self.cwd, &format!("{base}.{ext}"));
                let archives = sibling_binary("brackhorn-archives").unwrap_or_else(|| "brackhorn-archives".into());
                let files: Vec<String> = paths.iter().map(|p| model::shell_quote(&p.to_string_lossy())).collect();
                model::spawn(&format!(
                    "{} --compress {} {}",
                    model::shell_quote(&archives),
                    model::shell_quote(&out.to_string_lossy()),
                    files.join(" ")
                ));
            }
            MenuCmd::OpenTerminal => {
                let term = sibling_binary("brackhorn-terminal").unwrap_or_else(|| "brackhorn-terminal".into());
                model::spawn(&format!("cd {} && {}", model::shell_quote(&self.names.place(&self.cwd).to_string_lossy()), model::shell_quote(&term)));
            }
        }
        self.dirty = true;
    }

    fn request_thumbs(&mut self) {
        let px = self.thumb_px();
        let range = self.view().visible_range(1.5);
        let beside = self.other_view().map(|v| v.visible_range(1.5)).and_then(|r| self.other().map(|f| &f.entries[r])).unwrap_or(&[]);
        let jobs: Vec<ThumbJob> = self.entries[range]
            .iter()
            .chain(beside)
            .filter(|e| e.kind.thumbnailable())
            .filter(|e| !self.thumbs.contains_key(&(e.path.clone(), e.mtime, px)))
            .map(|e| ThumbJob {
                path: e.path.clone(),
                kind: e.kind,
                mtime: e.mtime,
                size: px,
            })
            .collect();
        let keys: HashSet<(PathBuf, u64, u32)> = jobs.iter().map(|j| (j.path.clone(), j.mtime, j.size)).collect();
        if keys != self.requested {
            self.requested = keys;
            self.thumbnailer.request(jobs);
        }
        // Bound memory: drop thumbnails far outside the current folder.
        if self.thumbs.len() > 4000 {
            let (cwd, beside) = (self.cwd.clone(), self.other().map(|f| f.cwd.clone()));
            self.thumbs.retain(|(p, _, _), _| p.parent().is_some_and(|d| d == cwd || beside.as_deref() == Some(d)));
        }
    }

    fn draw(&mut self, qh: &QueueHandle<Self>) {
        if !self.configured {
            return;
        }
        self.clamp_scroll();
        self.scroll_other(0.0);
        self.scroll_side(0.0);
        if self.desk_sheet(qh) { return }
        self.request_thumbs();
        let icon_px = self.thumb_px();
        self.desk_icons(icon_px);
        let scale = self.scale.factor() as f32;
        let px = self.thumb_px();
        let mut canvas = Canvas::new(self.width as f32, self.height as f32, scale);
        {
            let thumbs = &self.thumbs;
            let lookup = |e: &Entry| thumbs.get(&(e.path.clone(), e.mtime, px)).cloned().flatten().or_else(|| self.desk_icon(e, px));
            self.view().draw(&mut canvas, &lookup, self.other_view().as_ref());
            self.draw_panel(&mut canvas);
        }
        let (pw, ph) = canvas.physical_size();
        let format = if self.use_abgr { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };
        let Ok((buffer, out)) = self.pool.create_buffer(pw, ph, pw * 4, format) else { return };
        let src = canvas.pixmap.data();
        if self.use_abgr {
            out[..src.len()].copy_from_slice(src);
        } else {
            for (d, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                d.copy_from_slice(&[s[2], s[1], s[0], s[3]]);
            }
        }
        // The tabs, in the title bar: they show with the window's own commit below. Without saying so they'd count as part of the window's size.
        self.window.sized(self.width, self.height);
        let names = self.tab_names();
        if let Some(strip) = self.strip.as_mut() {
            let tabs = Shown::Tabs(Tabs { names: &names, on: self.tab, hover: self.tab_hover, icon: Some(|c, x, y, size, _| ui::small_folder(c, x, y, size)), arrow: None, tools: &[] });
            strip.draw(&tabs, &self.fonts, &self.palette, self.width as f32, self.scale.factor(), self.use_abgr, &self.compositor);
        }
        let surface = self.window.wl_surface();
        self.scale.apply(surface, self.width, self.height);
        surface.damage_buffer(0, 0, pw, ph);
        surface.frame(qh, FrameCallbackData(surface.clone()));
        let _ = buffer.attach_to(surface);
        self.window.commit();
        self.dirty = false;
        self.frame_pending = true;
    }

    fn select_click(&mut self, i: usize) {
        if self.modifiers.ctrl {
            if !self.selected.remove(&i) {
                self.selected.insert(i);
            }
            self.anchor = Some(i);
        } else if self.modifiers.shift {
            let a = self.anchor.unwrap_or(i);
            self.selected = (a.min(i)..=a.max(i)).collect();
        } else {
            self.selected = [i].into();
            self.anchor = Some(i);
        }
        self.update_status();
    }

    fn move_selection(&mut self, delta: i32) {
        if self.entries.is_empty() {
            return;
        }
        let cur = self.anchor.unwrap_or(0) as i32;
        let next = (cur + delta).clamp(0, self.entries.len() as i32 - 1) as usize;
        if self.modifiers.shift {
            let a = self.anchor.unwrap_or(next);
            self.selected = (a.min(next)..=a.max(next)).collect();
        } else {
            self.selected = [next].into();
            self.anchor = Some(next);
        }
        if !self.modifiers.shift {
            self.anchor = Some(next);
        }
        self.ensure_visible(next);
        self.update_status();
    }

    fn handle_key(&mut self, qh: &QueueHandle<Self>, event: KeyEvent) {
        let m = self.modifiers;
        // Enter defaults to Cancel; permanent deletion requires Ctrl+Delete.
        if let Some(paths) = self.menu.as_ref().and_then(|menu| menu.items.iter().find_map(|item| {
            if let MenuCmd::ConfirmDelete(paths) = &item.cmd { Some(paths.clone()) } else { None }
        })) {
            if let Some(cmd) = confirmation_command(event.keysym, m.ctrl, paths) {
                self.run_menu(qh, cmd);
            }
            return;
        }
        if self.desk_key(&event) { return; }
        if self.desk.is_none() && self.tab_key(event.keysym) { return; }
        if m.ctrl && matches!(event.keysym, Keysym::c | Keysym::C) {
            if let Some(edit) = &self.edit {
                let text = edit.search.as_ref().map_or_else(|| edit.text.clone(), |search| search.selected_text().to_string());
                self.copy_text(qh, text);
            } else if m.shift {
                self.copy_paths(qh, false);
            } else {
                self.set_clipboard(qh, false);
            }
            return;
        }
        if m.ctrl && matches!(event.keysym, Keysym::v | Keysym::V) && self.edit.is_some() {
            self.paste_edit();
            return;
        }
        if m.ctrl && matches!(event.keysym, Keysym::x | Keysym::X)
            && let Some(search) = self.edit.as_mut().and_then(|edit| edit.search.as_mut())
        {
            let text = search.selected_text().to_string();
            search.insert("");
            self.copy_text(qh, text);
            self.sync_search();
            return;
        }
        if !matches!(event.keysym, Keysym::Escape | Keysym::Return | Keysym::KP_Enter)
            && let Some(search) = self.edit.as_mut().and_then(|edit| edit.search.as_mut())
        {
            search.key(event.keysym, m.ctrl, m.shift);
            if !m.ctrl && !m.alt && let Some(text) = event.utf8.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control)) {
                search.insert(text);
            }
            self.sync_search();
            return;
        }
        if let Some(edit) = &mut self.edit {
            match event.keysym {
                Keysym::a | Keysym::A if m.ctrl => {
                    if edit.field == Field::Path { self.path_selected = true; } else { edit.select_all = true; }
                },
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End => {self.path_selected = false;edit.select_all = false;},
                Keysym::Delete if edit.select_all || (edit.field == Field::Path && self.path_selected) => {edit.text.clear();edit.select_all=false;self.path_selected = false;},
                Keysym::Escape => {
                    let refresh = matches!(edit.field, Field::Search | Field::NewFolder(_));
                    if matches!(edit.field, Field::NewFolder(_)) {
                        self.selected.clear();
                        self.anchor = None;
                    }
                    self.edit = None;
                    if refresh {
                        self.apply_filter();
                        self.update_status();
                    }
                }
                Keysym::Return | Keysym::KP_Enter => self.commit_edit(),
                Keysym::BackSpace => {
                    if m.ctrl || edit.select_all || (edit.field == Field::Path && self.path_selected) {
                        edit.select_all = false;
                        self.path_selected = false;
                        edit.text.clear();
                    } else {
                        edit.text.pop();
                    }
                }
                _ => {
                    if let Some(t) = event.utf8.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                        && !m.ctrl
                    {
                        if edit.select_all || (edit.field == Field::Path && self.path_selected) {edit.text.clear();edit.select_all=false;self.path_selected = false;}
                        edit.text.push_str(t);
                    }
                }
            }
            self.dirty = true;
            return;
        }
        if model::page(&self.cwd) == Some(model::Page::Pc) && !m.alt && !m.ctrl
            && let Some(way) = match event.keysym { Keysym::Left => Some((-1, 0)), Keysym::Right => Some((1, 0)), Keysym::Up => Some((0, -1)), Keysym::Down => Some((0, 1)), _ => None }
            && !self.entries.is_empty()
        {
            let to = self.anchor.map_or(0, |i| self.view().beside(i.min(self.entries.len() - 1), way));
            self.selected = [to].into();
            self.anchor = Some(to);
            self.ensure_visible(to);
            self.dirty = true;
            return;
        }
        let per_row = if self.shown_mode() == ViewMode::Grid { self.view().columns() as i32 } else { 1 };
        match event.keysym {
            Keysym::Left if m.alt => self.go_back(),
            Keysym::Right if m.alt => self.go_forward(),
            Keysym::Up if m.alt => self.go_up(),
            Keysym::BackSpace => self.go_back(),
            Keysym::Left if self.shown_mode() == ViewMode::Grid => self.move_selection(-1),
            Keysym::Right if self.shown_mode() == ViewMode::Grid => self.move_selection(1),
            Keysym::Up => self.move_selection(-per_row),
            Keysym::Down => self.move_selection(per_row),
            Keysym::Home => self.move_selection(-(self.entries.len() as i32)),
            Keysym::End => self.move_selection(self.entries.len() as i32),
            Keysym::Return | Keysym::KP_Enter if m.alt => self.properties(),
            Keysym::Return | Keysym::KP_Enter => {
                if let Some(&i) = self.selected.iter().next() {
                    self.open_entry(i);
                }
            }
            Keysym::Delete => self.trash_selected(),
            Keysym::F2 if self.selected.len() > 1 => self.rename_many(),
            Keysym::F2 => self.start_rename(),
            Keysym::F5 => self.reload(),
            Keysym::Escape => {
                self.menu = None;
                self.selected.clear();
                self.update_status();
            }
            Keysym::a if m.ctrl => {
                self.selected = (0..self.entries.len()).collect();
                self.update_status();
            }
            Keysym::z if m.ctrl => self.undo(false),
            Keysym::y | Keysym::Z if m.ctrl => self.undo(true),
            Keysym::x if m.ctrl => self.set_clipboard(qh, true),
            Keysym::v if m.ctrl => self.paste(),
            Keysym::h if m.ctrl => {
                self.show_hidden = !self.show_hidden;
                self.reload();
            }
            Keysym::l if m.ctrl => {
                self.path_selected = true;
                self.edit = Some(Edit {
                    field: Field::Path,
                    text: self.address.clone(),
                    select_all: false,
                    search: None,
                });
            }
            Keysym::f if m.ctrl => {
                self.edit = Some(Edit::search(String::new()));
            }
            Keysym::N if m.ctrl && m.shift => self.run_menu(qh, MenuCmd::NewFolder),
            Keysym::plus | Keysym::equal if m.ctrl => self.zoom(16.0),
            Keysym::minus if m.ctrl => self.zoom(-16.0),
            _ => {
                // Typing starts a search, like the Windows search box.
                if let Some(t) = event.utf8.as_deref().filter(|t| !t.is_empty() && !t.chars().any(char::is_control))
                    && !m.ctrl
                    && !m.alt
                {
                    self.edit = Some(Edit::search(t.to_string()));
                    self.apply_filter();
                    self.selected.clear();
                    if !self.entries.is_empty() {
                        self.selected.insert(0);
                        self.anchor = Some(0);
                    }
                    self.update_status();
                }
            }
        }
        self.dirty = true;
    }

    fn zoom(&mut self, delta: f32) {
        if model::page(&self.cwd).is_some() { return }
        self.tile = preferences::clamp_zoom(self.tile + delta);
        if let Err(err) = preferences::save_zoom(&preferences::zoom_path(), self.tile) {
            eprintln!("Could not save Files zoom: {err}");
        }
        self.mode = ViewMode::Grid;
        self.dirty = true;
    }

    fn scroll_side(&mut self, by: f32) {
        let v = self.view();
        let end = v.side_rects().last().map_or(0.0, |(y, h, _)| y + h + self.side_scroll);
        let most = (end + 8.0 - (self.height as f32 - ui::STATUS_H)).max(0.0);
        let to = (self.side_scroll + by).clamp(0.0, most);
        if to != self.side_scroll {
            self.side_scroll = to;
            self.dirty = true;
        }
    }

    fn strip_event(&mut self, event: &PointerEvent) {
        let hit = brackhorn_app::tabs::hit(brackhorn_app::tabs::strip_width(self.width as f32), self.tabs.len(), event.position.0 as f32, event.position.1 as f32);
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } if hit != self.tab_hover => { self.tab_hover = hit; self.dirty = true; }
            PointerEventKind::Leave { .. } => { self.tab_hover = None; self.dirty = true; }
            PointerEventKind::Press { button, serial, .. } => {
                self.last_serial = serial;
                self.tab_click(hit, button);
            }
            PointerEventKind::Axis { vertical, .. } if vertical.discrete != 0 => self.step_tab(vertical.discrete.signum() as isize),
            _ => {}
        }
    }

    /// Tabs and the two sides from the keyboard, whatever is being typed.
    fn tab_key(&mut self, key: Keysym) -> bool {
        let m = self.modifiers;
        match key {
            Keysym::t if m.ctrl => self.new_tab(model::home(), true),
            Keysym::T if m.ctrl => {
                let Some(path) = self.closed.pop() else { return true };
                self.new_tab(path, true);
            }
            Keysym::w | Keysym::W if m.ctrl => self.close_tab(self.tab),
            Keysym::Tab | Keysym::Page_Down if m.ctrl => self.step_tab(1),
            Keysym::ISO_Left_Tab | Keysym::Page_Up if m.ctrl => self.step_tab(-1),
            Keysym::_1 | Keysym::_2 | Keysym::_3 | Keysym::_4 | Keysym::_5 | Keysym::_6 | Keysym::_7 | Keysym::_8 | Keysym::_9 if m.ctrl => {
                self.show_tab((key.raw() - Keysym::_1.raw()) as usize);
            }
            Keysym::F3 => self.split(),
            Keysym::Tab if self.edit.is_none() && self.two() => self.other_side(),
            _ => return false,
        }
        self.dirty = true;
        true
    }

    fn rename_many(&mut self) {
        if self.block_trash_mutation() { return }
        self.small_window("--rename", self.selection_paths());
    }

    fn properties(&mut self) {
        let mut paths = self.selection_paths();
        if paths.is_empty() { paths.push(self.cwd.clone()); }
        self.small_window("--properties", paths);
    }

    /// A window of its own for something chosen. What it renamed comes back from it, so it can be undone here.
    fn small_window(&mut self, what: &str, paths: Vec<PathBuf>) {
        let Ok(mut child) = std::env::current_exe().and_then(|me| std::process::Command::new(me).arg(what).args(&paths).stdout(std::process::Stdio::piped()).spawn()) else {
            self.status = "Couldn't open a window for it".into();
            return;
        };
        let (tx, rx) = channel::channel::<Vec<(PathBuf, PathBuf)>>();
        let _ = self.loop_handle.insert_source(rx, |event, _, app| {
            if let channel::Event::Msg(moved) = event {
                let new: Vec<PathBuf> = moved.iter().map(|(_, to)| to.clone()).collect();
                app.history.did(Done::Moved(moved));
                app.reload_both();
                let there: BTreeSet<usize> = app.entries.iter().enumerate().filter(|(_, e)| new.contains(&e.path)).map(|(i, _)| i).collect();
                if !there.is_empty() { app.selected = there; }
                app.update_status();
                app.dirty = true;
            }
        });
        std::thread::spawn(move || {
            let mut said = Vec::new();
            if let Some(mut out) = child.stdout.take() { let _ = out.read_to_end(&mut said); }
            let _ = child.wait();
            let moved = windows::read_moved(&said);
            if !moved.is_empty() { let _ = tx.send(moved); }
        });
    }

    fn begin_band(&mut self, x: f32, y: f32) {
        let before = if self.modifiers.ctrl { self.selected.clone() } else { BTreeSet::new() };
        self.band = Some(Band { x, y: y + self.scroll, before, drawn: false });
    }

    fn click(&mut self, qh: &QueueHandle<Self>, button: u32, x: f32, y: f32) {
        if self.menu.is_none() {
            if self.panel_click(x, y) { return; }
            // The other folder is the one in use from the moment it's touched.
            if self.in_other(x, y) { self.other_side(); }
        }
        let hit = self.view().hit(x, y);
        if button != BTN_LEFT && self.menu.as_ref().is_some_and(|m| m.items.iter().any(|item| matches!(item.cmd, MenuCmd::ConfirmDelete(_)))) {
            self.run_menu(qh, MenuCmd::CancelDelete);
            return;
        }
        if let Some(Hit::Menu(i)) = &hit {
            let i = *i;
            match self.menu.as_ref().and_then(|m| m.items.get(i)).map(|item| item.cmd.clone()) {
                Some(MenuCmd::More) => {
                    if let Some(m) = self.menu.as_mut() { m.open = Some(i); }
                    self.dirty = true;
                }
                Some(cmd) => self.run_menu(qh, cmd),
                None => {}
            }
            return;
        }
        if let Some(Hit::Sub(i)) = &hit {
            if let Some(cmd) = self.menu.as_ref().and_then(|m| m.items.get(m.open?)?.more.get(*i).filter(|x| !x.off).map(|x| x.cmd.clone())) { self.run_menu(qh, cmd); }
            return;
        }
        if self.menu.take().is_some() && button != BTN_RIGHT {
            self.dirty = true;
            return;
        }
        // New folders are created only by Enter; clicking away cancels the draft.
        if let Some(Field::NewFolder(path)) = self.edit.as_ref().map(|e| &e.field) {
            if button == BTN_LEFT && matches!(hit, Some(Hit::Item(i)) if self.entries[i].path == *path) {
                return;
            }
            self.edit = None;
            self.apply_filter();
            self.selected.clear();
            self.anchor = None;
            self.update_status();
            self.dirty = true;
            // The draft disappeared, so item indices must be hit-tested again.
            return self.click(qh, button, x, y);
        }
        // Clicking elsewhere commits a rename.
        if matches!(self.edit.as_ref().map(|e| &e.field), Some(Field::Rename(_))) {
            self.commit_edit();
        } else if matches!(self.edit.as_ref().map(|e| &e.field), Some(Field::Path)) && hit != Some(Hit::PathBar) {
            self.edit = None;
        }
        if button == BTN_MIDDLE {
            if let Some(Hit::Item(i)) = hit
                && self.entries[i].is_dir
            {
                if self.desk_open(i) { return }
                self.new_tab(self.entries[i].path.clone(), false);
            } else if let Some(Hit::Side(i)) = hit.filter(|h| matches!(h, Hit::Side(i) if self.side[*i].net.is_none())) {
                self.new_tab(self.side[i].path.clone(), false);
            }
            return;
        }
        match hit {
            Some(Hit::Back) => self.go_back(),
            Some(Hit::Forward) => self.go_forward(),
            Some(Hit::Up) => self.go_up(),
            Some(Hit::Refresh) => self.reload(),
            Some(Hit::Crumb(_)) => {},
            Some(Hit::Undo) => self.undo(false),
            Some(Hit::Redo) => self.undo(true),
            Some(Hit::Split) => self.split(),
            Some(Hit::Eject(i)) => self.eject(self.side[i].path.clone()),
            Some(Hit::Copy) => self.set_clipboard(qh, false),
            Some(Hit::Paste) => self.paste(),
            Some(Hit::PathBar) => {
                self.path_selected = true;
                self.edit = Some(Edit {
                    field: Field::Path,
                    text: self.address.clone(),
                    select_all: false,
                    search: None,
                });
            }
            Some(Hit::Search) => {
                if !matches!(self.edit.as_ref().map(|e| &e.field), Some(Field::Search)) {
                    self.edit = Some(Edit::search(String::new()));
                }
            }
            Some(Hit::ViewToggle) if model::page(&self.cwd).is_some() => {}
            Some(Hit::ViewToggle) => {
                self.mode = if self.mode == ViewMode::Grid { ViewMode::List } else { ViewMode::Grid };
                self.requested.clear();
            }
            Some(Hit::Side(i)) if self.side[i].net.is_some() => {
                let net = self.side[i].net.clone().unwrap_or_default();
                return self.open_other(&net, x, y);
            }
            Some(Hit::Side(i)) if button == BTN_RIGHT => return self.side_menu(i, x, y),
            Some(Hit::Side(i)) => {
                let path = self.side[i].path.clone();
                self.navigate(path, true);
            }
            Some(Hit::Header(sort)) => {
                self.sort = sort;
                self.reload();
            }
            Some(Hit::Item(i)) => {
                if button == BTN_RIGHT {
                    self.open_menu(x, y, Some(i));
                    return;
                }
                let now = Instant::now();
                let double = self
                    .last_click
                    .is_some_and(|(j, t)| j == i && now.duration_since(t) < Duration::from_millis(450));
                self.last_click = Some((i, now));
                if double && !self.modifiers.ctrl && !self.modifiers.shift {
                    self.last_click = None;
                    self.open_entry(i);
                } else {
                    let box_ = self.view().draws_box(x, y);
                    let before = self.selected.clone();
                    // One of several chosen may be the start of dragging them all: only letting go says it isn't.
                    let alone = !box_ && self.selected.len() > 1 && self.selected.contains(&i) && !self.modifiers.ctrl && !self.modifiers.shift;
                    if !alone { self.select_click(i); }
                    self.hold = (!box_).then_some(Hold { item: i, x, y, alone });
                    if box_ {
                        self.begin_band(x, y);
                        if let Some(b) = self.band.as_mut().filter(|_| self.modifiers.ctrl) {
                            b.before = before;
                        }
                    }
                }
            }
            Some(Hit::Empty) => {
                if button == BTN_RIGHT {
                    self.open_menu(x, y, None);
                    return;
                }
                if !self.modifiers.ctrl {
                    self.selected.clear();
                    self.update_status();
                }
                self.begin_band(x, y);
            }
            _ => {}
        }
        self.dirty = true;
    }
}

fn sibling_binary(name: &str) -> Option<String> {
    let dir = std::env::current_exe().ok()?.parent()?.to_path_buf();
    let p = dir.join(name);
    p.is_file().then(|| p.to_string_lossy().into_owned())
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn percent_encode(path: &Path) -> String {
    let mut out = String::new();
    for b in path.to_string_lossy().bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// udisks' own words for why a drive can't go, without what's in front of them.
fn plain_reason(e: &str) -> String {
    let l = e.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if l.contains("target is busy") || l.contains("in use") {
        return "a program still has something open on it".into();
    }
    l.rsplit(": ").next().unwrap_or(l).trim_end_matches('.').to_string()
}

fn sidebar(names: &Names, mounts: &str) -> Vec<SideItem> {
    let inside = |name: String, path, symbol| SideItem { inside: true, ..SideItem::new(name, path, symbol, None) };
    let mut side = vec![SideItem::new("Quick access", model::home(), Symbol::Pin, None)];
    for (name, path) in model::user_dirs() {
        let symbol = match name.as_str() { "Documents" => Symbol::Document, "Downloads" => Symbol::ArrowDown, _ => continue };
        // (Downloads first, as it's the one most used)
        side.insert(if name == "Downloads" { 1 } else { side.len() }, inside(name, path, symbol));
    }
    for path in preferences::load_pinned(&preferences::pinned_path()) {
        if path.is_dir() && !side.iter().any(|s| s.path == path) { side.push(inside(names.title(&path), path, Symbol::Pin)); }
    }
    side.push(SideItem::new("This PC", model::PC.into(), Symbol::Monitor, None));
    side.push(inside("Brackhorn (C:)".into(), model::C.into(), Symbol::Drive));
    let out = model::drives_in(mounts);
    for d in names.drives.iter().filter(|d| !d.net) {
        side.push(SideItem { eject: out.iter().any(|(_, p, _)| *p == d.path), ..inside(d.label(), d.path.clone(), d.symbol) });
    }
    side.extend(others::at_the_side());
    side.push(SideItem::new("Trash", model::trash_dir().join("files"), Symbol::Trash, None));
    side
}

/// "C:\Users\…": where a path begins, at the right of a menu's line.
fn beginning(path: &str, by: char) -> String {
    let mut ends = path.match_indices(by).map(|(i, _)| i + 1);
    let Some(end) = ends.nth(1).or_else(|| path.find(by).map(|i| i + 1)) else { return path.into() };
    if end >= path.len() { path.into() } else { format!("{}…", &path[..end]) }
}

/// Where to open, and what's picked there: a folder itself, or the folder a file is in ("Show in folder") with that file chosen.
fn start_at(asked: Option<String>) -> (PathBuf, Option<PathBuf>) {
    match asked.map(|a| PathBuf::from(a.strip_prefix("file://").map(percent_decode).unwrap_or(a))) {
        Some(p) if p.is_dir() || model::page(&p).is_some() => (p, None),
        Some(p) if p.exists() => (p.parent().map(PathBuf::from).unwrap_or_else(model::home), Some(p)),
        _ => (model::home(), None),
    }
}

#[cfg(test)]
mod start_tests {
    use super::*;

    #[test]
    fn a_file_opens_the_folder_its_in_with_it_chosen() {
        let d = std::env::temp_dir().join(format!("brackhorn files {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = d.join("a b.txt");
        std::fs::write(&f, "x").unwrap();
        assert_eq!(start_at(Some(f.to_string_lossy().into())), (d.clone(), Some(f.clone())));
        assert_eq!(start_at(Some(format!("file://{}", f.to_string_lossy().replace(' ', "%20")))), (d.clone(), Some(f)));
        assert_eq!(start_at(Some(d.to_string_lossy().into())), (d.clone(), None));
        assert_eq!(start_at(Some("/not/there".into())).0, model::home());
        std::fs::remove_dir_all(d).unwrap();
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Its own small windows: what's to know about something, and many names at once.
    if args.first().is_some_and(|a| a == "--sign-in") { return windows::sign_in(&args[1..]); }
    if let Some((what @ ("--properties" | "--rename"), paths)) = args.split_first().map(|(a, b)| (a.as_str(), b)) {
        return windows::open(what, paths.iter().map(PathBuf::from).collect());
    }
    let on_desk = args.first().is_some_and(|a| a == "--desktop");
    let (start, shown) = if on_desk { (desk::folder(), None) } else { start_at(std::env::args().nth(1)) };

    let conn = Connection::connect_to_env().expect("brackhorn-files needs a Wayland session");
    let (globals, queue) = registry_queue_init::<App>(&conn).expect("registry");
    let qh = queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().expect("event loop");
    WaylandSource::new(conn.clone(), queue).insert(event_loop.handle()).expect("wayland source");

    let compositor = CompositorState::bind(&globals, &qh).expect("wl_compositor");
    let xdg = XdgShell::bind(&globals, &qh).expect("xdg_shell");
    let shm = Shm::bind(&globals, &qh).expect("wl_shm");
    let data_devices = DataDeviceManagerState::bind(&globals, &qh).expect("data device manager");

    let surface = compositor.create_surface(&qh);
    let shell = if on_desk { Some(LayerShell::bind(&globals, &qh).expect("layer shell")) } else { None };
    let window = match &shell {
        Some(s) => desk::Face::Layer(desk::sheet(s, &qh, surface, Layer::Bottom, "brackhorn-desktop")),
        None => {
            let window = xdg.create_window(surface, WindowDecorations::RequestServer, &qh);
            window.set_title("Files");
            window.set_app_id(APP_ID);
            window.set_min_size(Some((560, 360)));
            desk::Face::Window(window)
        }
    };
    let scale = brackhorn_app::SurfaceScale::bind(&globals, window.wl_surface(), &qh);
    let strip = SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &qh).ok().filter(|_| !on_desk).and_then(|sub| {
        let (place, surface) = sub.create_subsurface(window.wl_surface().clone(), &qh);
        let scale = brackhorn_app::SurfaceScale::bind(&globals, &surface, &qh);
        Some(TitleStrip::new(place, surface, scale, SlotPool::new(1024 * 1024, &shm).ok()?))
    });
    window.commit();

    let (tx, rx) = channel::channel::<ThumbResult>();
    event_loop
        .handle()
        .insert_source(rx, |event, _, app: &mut App| {
            if let channel::Event::Msg(r) = event {
                let key = (r.job.path, r.job.mtime, r.job.size);
                app.requested.remove(&key);
                app.thumbs.insert(key, r.image);
                app.dirty = true;
            }
        })
        .expect("thumb channel");

    // Pick up changes made by other programs.
    event_loop
        .handle()
        .insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, app| {
            app.refresh_drives();
            app.look_at_other();
            app.desk_tick();
            let found = others::found_at();
            if found != app.found && app.desk.is_none() { app.found = found; app.look_at_places(); }
            let now = std::fs::metadata(&app.cwd).and_then(|m| m.modified()).ok();
            if now != app.dir_mtime && app.band.is_none() && app.menu.is_none() && app.edit.as_ref().is_none_or(|e| e.field == Field::Search) {
                app.reload();
            }
            TimeoutAction::ToDuration(Duration::from_secs(1))
        })
        .expect("refresh timer");

    let typing = brackhorn_app::Typing::new(&globals, &qh);
    let mut app = App {
        registry: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        pool: SlotPool::new(1024 * 1024 * 32, &shm).expect("shm pool"),
        use_abgr: false,
        shm,
        data_devices,
        data_device: None,
        copy_source: None,
        window,
        desk: shell.map(|s| desk::Desk::new(s, globals)),
        loop_handle: event_loop.handle(),
        palette: AppPalette::load(),
        fonts: Fonts::load(None),
        apps: model::load_apps(),
        side: Vec::new(),
        names: Arc::default(),
        address: String::new(),
        linux: false,
        lettered: None,
        cwd: start.clone(),
        all: Vec::new(),
        entries: Vec::new(),
        back: Vec::new(),
        forward: Vec::new(),
        selected: BTreeSet::new(),
        anchor: None,
        mode: ViewMode::Grid,
        tile: preferences::load_zoom(&preferences::zoom_path()),
        scroll: 0.0,
        sort: SortBy::Name,
        show_hidden: false,
        edit: None,
        path_selected: false,
        menu: None,
        hover: None,
        status: String::new(),
        clipboard: None,
        dir_mtime: None,
        thumbnailer: Thumbnailer::new(tx),
        thumbs: HashMap::new(),
        requested: HashSet::new(),
        width: 1100,
        height: 700,
        scale,
        configured: false,
        dirty: true,
        frame_pending: false,
        exit: false,
        keyboard: None,
        typing,
        pointer: None,
        modifiers: Modifiers::default(),
        last_serial: 0,
        pointer_pos: (0.0, 0.0),
        last_click: None,
        band: None,
        history: History::default(),
        busy: false,
        mounts: model::mounts(),
        room: String::new(),
        tabs: vec![Tab::new(None)],
        tab: 0,
        closed: Vec::new(),
        strip,
        over_tabs: false,
        tab_hover: None,
        hover_other: None,
        side_scroll: 0.0,
        hold: None,
        drag: None,
        drop: None,
        drop_other: None,
        job: None,
        waiting: Waiting::new(),
        found: others::found_at(),
    };
    app.use_abgr = app.shm.formats().contains(&wl_shm::Format::Abgr8888);
    app.look_at_places();
    app.ask_for_letters();
    // (C:\Users\… works here too)
    let said = (!on_desk).then(|| std::env::args().nth(1)).flatten().and_then(|a| app.names.real(&a)?.ok());
    app.navigate(said.unwrap_or(start), false);
    if let Some(i) = shown.and_then(|p| app.entries.iter().position(|e| e.path == p)) { app.selected = [i].into(); app.anchor = Some(i); app.dirty = true; }

    // (what was found a minute ago is still there)
    if app.desk.is_none() && app.found.is_none_or(|t| t.elapsed().is_ok_and(|d| d.as_secs() > 60)) { app.look_for_others(false); }
    let mut watcher = brackhorn_ui::palette::PaletteWatcher::default();
    while !app.exit {
        // Asleep unless something moves by itself: a box held at an edge, or work with a picture of how far it is.
        let wait = if app.band.is_some() || app.job.is_some() || app.dirty { 16 } else { 250 };
        if event_loop.dispatch(Duration::from_millis(wait), &mut app).is_err() {
            break;
        }
        if let Some(err) = conn.protocol_error() {
            eprintln!("Wayland protocol error: {err}");
            break;
        }
        if let Some(p) = watcher.poll() {
            app.palette = p;
            app.dirty = true;
        }
        if !app.frame_pending {
            app.band_scroll();
            app.job_tick();
        }
        if app.dirty && !app.frame_pending {
            app.draw(&qh);
        }
    }
}

impl brackhorn_app::FractionalScaleHandler for App {
    fn preferred_scale(&mut self, _: &QueueHandle<Self>, factor: f64) {
        if self.scale.set_preferred(factor) {
            self.requested.clear();
            self.dirty = true;
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if self.scale.set_integer(factor) {
            self.requested.clear();
            self.dirty = true;
        }
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        // Draw once after dispatch, after all queued resize configurations and
        // buffer releases have been processed.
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
        self.width = configure.new_size.0.map(|v| v.get()).unwrap_or(self.width);
        self.height = configure.new_size.1.map(|v| v.get()).unwrap_or(self.height);
        self.configured = true;
        self.dirty = true;
        // A configure is not a frame callback. Rendering every configure here
        // can allocate gigabytes before the queued wl_buffer.release events
        // run, eventually overflowing wl_shm_pool's signed 32-bit size.
    }
}

impl brackhorn_app::TypingHandler for App {
    fn typing(&mut self) -> &mut brackhorn_app::Typing { &mut self.typing }
    fn text_came(&mut self, text: String, _: &QueueHandle<Self>) { if let Some(edit) = self.edit.clone() { self.insert_edit_text(&edit, &text); } }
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
            let qh2 = qh.clone();
            self.keyboard = self
                .seat_state
                .get_keyboard_with_repeat(
                    qh,
                    &seat,
                    None,
                    self.loop_handle.clone(),
                    Box::new(move |app, _kb, event| app.handle_key(&qh2, event)),
                )
                .ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            self.pointer = self.seat_state.get_pointer(qh, &seat).ok();
        }
        if self.data_device.is_none() {
            self.data_device = Some(self.data_devices.get_data_device(qh, &seat));
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard
            && let Some(k) = self.keyboard.take()
        {
            k.release();
        }
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.take()
        {
            p.release();
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, serial: u32, _: &[u32], _: &[Keysym]) {
        self.last_serial = serial;
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, serial: u32, event: KeyEvent) {
        self.last_serial = serial;
        self.handle_key(qh, event);
    }
    fn repeat_key(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        if self.menu.as_ref().is_some_and(|menu| menu.items.iter().any(|item| matches!(item.cmd, MenuCmd::ConfirmDelete(_)))) {
            return;
        }
        self.handle_key(qh, event);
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
            if &event.surface != self.window.wl_surface() && !self.on_sheet(&event.surface) {
                continue;
            }
            self.pointer_pos = event.position;
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            match event.kind {
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } if self.band.is_some() => self.draw_band(),
                PointerEventKind::Release { button: BTN_LEFT, .. } if self.band.is_some() => {
                    self.band = None;
                    self.dirty = true;
                }
                PointerEventKind::Motion { .. } if self.hold.as_ref().is_some_and(|h| (x - h.x).abs() > 6.0 || (y - h.y).abs() > 6.0) => self.start_drag(qh),
                PointerEventKind::Release { button: BTN_LEFT, .. } => {
                    if let Some(h) = self.hold.take().filter(|h| h.alone) {
                        self.select_click(h.item);
                        self.dirty = true;
                    }
                }
                PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                    let other = if self.menu.is_none() && self.in_other(x, y) { self.other_view().and_then(|v| v.hit(x, y)) } else { None };
                    let hover = self.view().hit(x, y);
                    if hover != self.hover || other != self.hover_other {
                        // The menu beside one opens when the pointer comes to it, and goes when it comes to another.
                        if let (Some(Hit::Menu(i)), Some(m)) = (&hover, self.menu.as_mut()) { m.open = m.items.get(*i).filter(|item| !item.more.is_empty()).map(|_| *i); }
                        self.hover = hover;
                        self.hover_other = other;
                        self.dirty = true;
                    }
                }
                PointerEventKind::Leave { .. } => {
                    self.hover = None;
                    self.hover_other = None;
                    self.dirty = true;
                }
                PointerEventKind::Press { button, serial, .. } => {
                    self.last_serial = serial;
                    // Mouse back/forward buttons.
                    match button {
                        0x113 | 0x114 if self.desk.is_some() => {}
                        0x113 => self.go_back(),
                        0x114 => self.go_forward(),
                        BTN_LEFT | BTN_RIGHT | BTN_MIDDLE => self.click(qh, button, x, y),
                        _ => {}
                    }
                    self.typing.written(self.edit.is_some());
                    self.dirty = true;
                }
                PointerEventKind::Axis { vertical, .. } => {
                    let delta = if vertical.discrete != 0 {
                        vertical.discrete as f32 * 48.0
                    } else {
                        vertical.absolute as f32
                    };
                    if self.menu.is_some() {
                        // (the folder stays where it is under an open menu)
                    } else if self.desk.is_some() {
                        // (nothing to scroll)
                    } else if x < ui::SIDEBAR_W {
                        self.scroll_side(delta);
                    } else if self.in_other(x, y) && !self.modifiers.ctrl {
                        self.scroll_other(delta);
                    } else if self.modifiers.ctrl {
                        self.zoom(if delta < 0.0 { 16.0 } else { -16.0 });
                    } else {
                        self.scroll += delta;
                        self.clamp_scroll();
                        let hover = self.view().hit(x, y);
                        self.hover = hover;
                    }
                    self.dirty = true;
                }
                _ => {}
            }
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl DataDeviceHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64, surface: &wl_surface::WlSurface) {
        self.over_tabs = self.strip.as_ref().is_some_and(|s| s.surface == *surface);
        self.drag_over(x, y, self.over_tabs);
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) { self.drag_left(); }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) { self.drag_over(x, y, self.over_tabs); }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {self.dirty=true;}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) { self.dropped(); }
}

impl DataOfferHandler for App {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for App {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource, mime: String, pipe: WritePipe) {
        let (paths, cut) = match (&self.drag, &self.copy_source) {
            (Some(d), _) if self.is_drag(source) => (&d.paths, &false),
            (_, Some((s, paths, cut))) if s.inner() == source => (paths, cut),
            _ => return,
        };
        let uris: Vec<String> = paths.iter().map(|p| format!("file://{}", percent_encode(p))).collect();
        let body = match mime.as_str() {
            "x-special/gnome-copied-files" => format!("{}\n{}", if *cut { "cut" } else { "copy" }, uris.join("\n")),
            "text/uri-list" => uris.join("\r\n") + "\r\n",
            _ => paths.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n"),
        };
        let mut f = File::from(OwnedFd::from(pipe));
        let _ = f.write_all(body.as_bytes());
    }
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.is_drag(source) {
            self.end_drag();
        } else if self.copy_source.as_ref().is_some_and(|(s, _, _)| s.inner() == source) {
            self.copy_source = None;
            self.clipboard = None;
            self.update_status();
            self.dirty = true;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.is_drag(source) { self.end_drag(); }
    }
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

// Keep menu availability aligned with keyboard/action guards. Only top-level
// trash payloads can be deleted together with their .trashinfo metadata.
fn trash_menu_allowed(cmd: &MenuCmd, root: bool) -> bool {
    match cmd {
        MenuCmd::Cut | MenuCmd::Paste | MenuCmd::Rename | MenuCmd::NewFolder
        | MenuCmd::ExtractHere | MenuCmd::Compress(_) | MenuCmd::Pin(_) | MenuCmd::Undo | MenuCmd::Redo | MenuCmd::RenameMany => false,
        MenuCmd::Trash | MenuCmd::EmptyTrash => root,
        _ => true,
    }
}

/// The keys that do the same, at the right of a menu's line.
fn keys_of(cmd: &MenuCmd) -> &'static str {
    match cmd {
        MenuCmd::Open => "Enter",
        MenuCmd::Cut => "Ctrl X",
        MenuCmd::Copy => "Ctrl C",
        MenuCmd::Paste => "Ctrl V",
        MenuCmd::CopyPath => "Ctrl Shift C",
        MenuCmd::Rename | MenuCmd::RenameMany => "F2",
        MenuCmd::Trash => "Del",
        MenuCmd::NewFolder => "Ctrl Shift N",
        MenuCmd::Undo => "Ctrl Z",
        MenuCmd::ToggleHidden => "Ctrl H",
        MenuCmd::Properties => "Alt Enter",
        _ => "",
    }
}

fn confirmation_command(key: Keysym, ctrl: bool, paths: Vec<PathBuf>) -> Option<MenuCmd> {
    match key {
        Keysym::Escape | Keysym::Return | Keysym::KP_Enter => Some(MenuCmd::CancelDelete),
        Keysym::Delete if ctrl => Some(MenuCmd::ConfirmDelete(paths)),
        _ => None,
    }
}

fn path_text(paths: &[PathBuf]) -> String {
    paths.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod clipboard_tests {
    use super::*;

    #[test]
    fn why_a_drive_cant_go_is_said_plainly() {
        assert_eq!(plain_reason("Error unmounting /dev/sdb1: GDBus.Error:org.freedesktop.UDisks2.Error.DeviceBusy: Error unmounting /dev/sdb1: target is busy\n"), "a program still has something open on it");
        assert_eq!(plain_reason("Error looking up object: Not authorized to perform operation.\n"), "Not authorized to perform operation");
    }

    #[test]
    fn a_box_takes_what_it_touches() {
        let fonts = Fonts::load(None);
        let palette = AppPalette::load();
        let entries: Vec<Entry> = (0..12).map(|i| Entry { path: format!("/x/{i}").into(), name: format!("{i}.txt"), kind: Kind::Text, is_dir: false, size: 1, mtime: 0, hidden: false, about: None }).collect();
        let none = BTreeSet::new();
        let mut v = View { width: 1000.0, height: 700.0, palette: &palette, fonts: &fonts, cwd: Path::new("/x"), entries: &entries, selected: &none, mode: ViewMode::Grid, tile: 64.0, scroll: 0.0, sort: SortBy::Name, side: &[], hover: None, edit: None,
            can_back: false, can_forward: false, file_actions: true, can_paste: false, path_selected: false, menu: None, status: "", more: More::default() };
        let (x, y, w, h) = v.item_rect(1);
        assert_eq!(v.in_box((x + 20.0, y + 20.0, 5.0, 5.0)), [1]);
        assert_eq!(v.in_box((x + 20.0, y + 20.0, w + 20.0, h)), [1, 2, 1 + v.columns(), 2 + v.columns()]);
        assert!(v.in_box((x + w - 4.0, y + 20.0, 3.0, 3.0)).is_empty(), "the room between two isn't either of them");
        v.mode = ViewMode::List;
        let (x, y, w, h) = v.item_rect(3);
        assert_eq!(v.in_box((x + w - 90.0, y + 4.0, 40.0, h)), [3, 4]);
        assert!(v.draws_box(x + w - 90.0, y + 10.0) && !v.draws_box(x + 60.0, y + 10.0), "beside a name, not on it");
    }

    #[test]
    fn trash_menus_exclude_metadata_breaking_mutations_at_root_and_below() {
        for root in [true, false] {
            for cmd in [MenuCmd::Cut, MenuCmd::Paste, MenuCmd::Rename, MenuCmd::NewFolder,
                MenuCmd::ExtractHere, MenuCmd::Compress("zip")] {
                assert!(!trash_menu_allowed(&cmd, root));
            }
            for cmd in [MenuCmd::Open, MenuCmd::Copy, MenuCmd::CopyPath] {
                assert!(trash_menu_allowed(&cmd, root));
            }
            assert_eq!(trash_menu_allowed(&MenuCmd::Trash, root), root);
            assert_eq!(trash_menu_allowed(&MenuCmd::EmptyTrash, root), root);
        }
    }

    #[test]
    fn confirmation_defaults_to_cancel_and_requires_explicit_confirm() {
        let paths = vec![PathBuf::from("/disposable/Trash/files/selected")];
        for key in [Keysym::Escape, Keysym::Return, Keysym::KP_Enter] {
            assert_eq!(confirmation_command(key, false, paths.clone()), Some(MenuCmd::CancelDelete));
        }
        assert_eq!(confirmation_command(Keysym::Delete, false, paths.clone()), None);
        assert_eq!(confirmation_command(Keysym::space, false, paths.clone()), None);
        assert_eq!(confirmation_command(Keysym::Delete, true, paths.clone()), Some(MenuCmd::ConfirmDelete(paths)));
    }

    #[test]
    fn paths_are_plain_text_in_selection_order() {
        assert_eq!(path_text(&["/tmp/a b".into(), "/tmp/é#c".into()]), "/tmp/a b\n/tmp/é#c");
    }
}
