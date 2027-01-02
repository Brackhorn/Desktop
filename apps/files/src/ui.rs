//! Layout, drawing and hit testing for the Files window.

use std::path::PathBuf;

use brackhorn_app::Editor;
use brackhorn_ui::{
    Color,
    canvas::{Align, Canvas, Fonts, Symbol, Weight, rounded_rect_path},
    palette::AppPalette,
};
use tiny_skia::Pixmap;

use crate::{
    kind::{Kind, ext},
    model::{Entry, Page, SortBy, human_size, page, round_size},
};

pub const TOOLBAR_H: f32 = 52.0;
pub const SIDEBAR_W: f32 = 238.0;
pub const STATUS_H: f32 = 28.0;
pub const ROW_H: f32 = 36.0;
pub const HEADER_H: f32 = 32.0;
pub const SIDE_ROW: f32 = 36.0;
/// A drive at the side, with the room on it.
pub const DRIVE_ROW: f32 = 52.0;
/// The name above each of two folders side by side.
pub const PANE_H: f32 = 40.0;

/// A list this narrow goes without the kind of file.
const NARROW: f32 = 620.0;
const MENU_W: f32 = 250.0;
/// A line between two parts of a menu.
pub const LINE: f32 = 9.0;
/// More than this in a menu beside a menu stand in columns.
const LONG: usize = 12;
/// This PC: the room around it, its headings, a folder, a drive.
const PC_PAD: f32 = 20.0;
const PC_HEAD: f32 = 34.0;
const PC_TILE: f32 = 88.0;
const PC_CARD: f32 = 76.0;
/// A drive fuller than this is said in red.
const FULL: f32 = 0.85;

// Folders keep their familiar file-manager yellow instead of inheriting the
// wallpaper/accent palette. This also keeps folder icons consistent in dark
// and light themes.
const FOLDER_BACK: Color = Color::rgba(0.86, 0.58, 0.10, 1.0);
pub const FOLDER_FRONT: Color = Color::rgba(0.98, 0.75, 0.20, 1.0);
const FOLDER_GLYPH: Color = Color::rgba(0.34, 0.22, 0.04, 1.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    Grid,
    List,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Field {
    Path,
    Search,
    Rename(PathBuf),
    NewFolder(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Edit {
    pub field: Field,
    pub text: String,
    pub select_all: bool,
    /// The search box's caret and selection. `text` mirrors its contents.
    pub search: Option<Editor>,
}

impl Edit {
    pub fn search(text: String) -> Self {
        Self { field: Field::Search, search: Some(Editor::at_end(text.clone())), text, select_all: false }
    }

    pub fn new_folder(cwd: &std::path::Path) -> Self {
        let path = crate::model::unique_name(cwd, "New folder");
        let text = path.file_name().unwrap().to_string_lossy().into_owned();
        Self { field: Field::NewFolder(path), text, select_all: true, search: None }
    }

    /// A UI-only entry; no filesystem mutation happens until Enter.
    pub fn pending_folder(&self) -> Option<Entry> {
        let Field::NewFolder(path) = &self.field else { return None; };
        Some(Entry {
            path: path.clone(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            kind: Kind::Folder,
            is_dir: true,
            size: 0,
            mtime: 0,
            hidden: false,
            about: None,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    Back,
    Forward,
    Up,
    Refresh,
    Crumb(usize),
    Undo,
    Redo,
    Split,
    Copy,
    Paste,
    PathBar,
    Search,
    ViewToggle,
    Side(usize),
    Eject(usize),
    Item(usize),
    Empty,
    Header(SortBy),
    Menu(usize),
    Sub(usize),
    MenuBackdrop,
}

pub struct SideItem {
    pub label: String,
    pub path: PathBuf,
    pub symbol: Symbol,
    pub section: Option<&'static str>,
    /// Free and all of the room on it.
    pub room: Option<(u64, u64)>,
    pub eject: bool,
    /// Another PC: how to open what it shares.
    pub net: Option<String>,
    /// It's off or asleep.
    pub faint: bool,
    /// It belongs to the one above it.
    pub inside: bool,
}

impl SideItem {
    pub fn new(label: impl Into<String>, path: PathBuf, symbol: Symbol, section: Option<&'static str>) -> Self {
        Self { label: label.into(), path, symbol, section, room: None, eject: false, net: None, faint: false, inside: false }
    }

    fn height(&self) -> f32 { if self.room.is_some() { DRIVE_ROW } else { SIDE_ROW } }
}

pub struct MenuItem {
    pub text: String,
    pub keys: String,
    pub cmd: crate::MenuCmd,
    /// What opens beside it.
    pub more: Vec<MenuItem>,
    /// A line above it.
    pub line: bool,
    /// Only said: it can't be picked.
    pub off: bool,
}

pub struct Menu {
    pub x: f32,
    pub y: f32,
    pub items: Vec<MenuItem>,
    /// The one whose own menu is open.
    pub open: Option<usize>,
}

impl MenuItem {
    pub fn new(text: impl Into<String>, cmd: crate::MenuCmd) -> Self { Self { text: text.into(), keys: String::new(), cmd, more: Vec::new(), line: false, off: false } }

    pub fn after_line(self) -> Self { Self { line: true, ..self } }
}

impl Menu {
    pub fn new(x: f32, y: f32, items: Vec<(String, crate::MenuCmd)>) -> Self {
        Self { x, y, items: items.into_iter().map(|(text, cmd)| MenuItem::new(text, cmd)).collect(), open: None }
    }
}

/// One of two folders side by side.
#[derive(Clone, Copy)]
pub struct Pane { pub right: bool, pub on: bool }

/// The icons on the desktop: which place each has (across, down), and how big places are.
#[derive(Clone, Copy)]
pub struct Grid<'a> { pub cells: &'a [(usize, usize)], pub from: (f32, f32), pub cell: (f32, f32), pub gap: f32 }

/// What only the Files window has; the file chooser goes without.
#[derive(Default, Clone, Copy)]
pub struct More<'a> {
    /// The room on this drive, at the right of the line below.
    pub room: &'a str,
    /// The box drawn with the mouse, in the window.
    pub band: Option<(f32, f32, f32, f32)>,
    pub pane: Option<Pane>,
    pub side_scroll: f32,
    pub can_undo: bool,
    pub can_redo: bool,
    /// Where what's being dragged would go.
    pub drop: Option<&'a Hit>,
    /// On the desktop, with nothing around the files.
    pub desk: Option<Grid<'a>>,
    /// What the address says, when that isn't the path itself.
    pub address: &'a str,
}

/// Everything the renderer needs, borrowed from the app state.
pub struct View<'a> {
    pub width: f32,
    pub height: f32,
    pub palette: &'a AppPalette,
    pub fonts: &'a Fonts,
    pub cwd: &'a std::path::Path,
    pub entries: &'a [Entry],
    pub selected: &'a std::collections::BTreeSet<usize>,
    pub mode: ViewMode,
    pub tile: f32,
    pub scroll: f32,
    pub sort: SortBy,
    pub side: &'a [SideItem],
    pub hover: Option<&'a Hit>,
    pub edit: Option<&'a Edit>,
    pub can_back: bool,
    pub can_forward: bool,
    pub file_actions: bool,
    pub can_paste: bool,
    pub path_selected: bool,
    pub menu: Option<&'a Menu>,
    pub status: &'a str,
    pub more: More<'a>,
}

impl View<'_> {
    pub fn content_rect(&self) -> (f32, f32, f32, f32) {
        if self.more.desk.is_some() { return (0.0, 0.0, self.width, self.height) }
        let (all, h) = (self.width - SIDEBAR_W, self.height - TOOLBAR_H - STATUS_H);
        match self.more.pane {
            None => (SIDEBAR_W, TOOLBAR_H, all, h),
            Some(p) => {
                let half = (all / 2.0).floor();
                (SIDEBAR_W + if p.right { half } else { 0.0 }, TOOLBAR_H + PANE_H, if p.right { all - half } else { half - 1.0 }, h - PANE_H)
            }
        }
    }

    /// A page of places, which has a look of its own.
    pub fn page(&self) -> Option<Page> { page(self.cwd) }

    /// This PC: how many folders there are, how many go beside each other, and how many drives do.
    fn pc(&self) -> (usize, usize, usize) {
        let w = self.content_rect().2 - 2.0 * PC_PAD;
        (self.entries.iter().take_while(|e| !is_drive(e)).count(), ((w / 128.0) as usize).clamp(1, 6), if w < 520.0 { 1 } else { 2 })
    }

    /// Where the folders and the drives of This PC begin, and where it all ends.
    fn pc_tops(&self) -> (f32, f32, f32) {
        let (folders, across, cards) = self.pc();
        let first = PC_PAD + PC_HEAD;
        let second = if folders == 0 { first } else { first + folders.div_ceil(across) as f32 * PC_TILE + 14.0 + PC_HEAD };
        (first, second, second + (self.entries.len() - folders).div_ceil(cards) as f32 * (PC_CARD + 10.0) + PC_PAD)
    }

    fn tile_w(&self) -> f32 {
        self.tile + 28.0
    }

    fn tile_h(&self) -> f32 {
        self.tile + 52.0
    }

    pub fn columns(&self) -> usize {
        let (_, _, w, _) = self.content_rect();
        (((w - 16.0) / self.tile_w()).floor() as usize).max(1)
    }

    pub fn row_height(&self) -> f32 {
        match self.mode {
            ViewMode::Grid => self.tile_h(),
            ViewMode::List => ROW_H,
        }
    }

    pub fn content_height(&self) -> f32 {
        if self.more.desk.is_some() { return 0.0 }
        if self.page() == Some(Page::Pc) { return self.pc_tops().2 }
        match self.mode {
            ViewMode::Grid => self.entries.len().div_ceil(self.columns()) as f32 * self.tile_h() + 16.0,
            ViewMode::List => HEADER_H + self.entries.len() as f32 * ROW_H + 8.0,
        }
    }

    /// Item rect in window coordinates.
    pub fn item_rect(&self, i: usize) -> (f32, f32, f32, f32) {
        if let Some(d) = self.more.desk {
            let (x, y) = d.cells.get(i).copied().unwrap_or((usize::MAX >> 40, 0));
            return (d.from.0 + x as f32 * (d.cell.0 + d.gap), d.from.1 + y as f32 * (d.cell.1 + d.gap), d.cell.0, d.cell.1);
        }
        let (cx, cy, cw, _) = self.content_rect();
        if self.page() == Some(Page::Pc) {
            let (folders, across, cards) = self.pc();
            let (first, second, _) = self.pc_tops();
            let w = cw - 2.0 * PC_PAD;
            if i < folders {
                let one = w / across as f32;
                return (cx + PC_PAD + (i % across) as f32 * one, cy + first + (i / across) as f32 * PC_TILE - self.scroll, one, PC_TILE);
            }
            let (i, one) = (i - folders, (w - 10.0 * (cards - 1) as f32) / cards as f32);
            return (cx + PC_PAD + (i % cards) as f32 * (one + 10.0), cy + second + (i / cards) as f32 * (PC_CARD + 10.0) - self.scroll, one, PC_CARD);
        }
        match self.mode {
            ViewMode::Grid => {
                let cols = self.columns();
                let gap = (cw - 16.0 - cols as f32 * self.tile_w()) / cols as f32;
                let x = cx + 8.0 + (i % cols) as f32 * (self.tile_w() + gap) + gap / 2.0;
                let y = cy + 8.0 + (i / cols) as f32 * self.tile_h() - self.scroll;
                (x, y, self.tile_w(), self.tile_h())
            }
            ViewMode::List => (cx, cy + HEADER_H + i as f32 * ROW_H - self.scroll, cw, ROW_H),
        }
    }

    /// Indices of items at least partly on screen, plus `ahead` screens below.
    pub fn visible_range(&self, ahead: f32) -> std::ops::Range<usize> {
        if self.more.desk.is_some() || self.page() == Some(Page::Pc) { return 0..self.entries.len() }
        let (_, _, _, ch) = self.content_rect();
        let rh = self.row_height();
        let per_row = if self.mode == ViewMode::Grid { self.columns() } else { 1 };
        let first_row = (self.scroll / rh).floor().max(0.0) as usize;
        let rows = ((ch * (1.0 + ahead)) / rh).ceil() as usize + 1;
        let start = first_row * per_row;
        let end = ((first_row + rows) * per_row).min(self.entries.len());
        start.min(end)..end
    }

    fn crumbs(&self) -> Vec<(String, PathBuf)> {
        let mut out = Vec::new();
        let home = crate::model::home();
        let mut acc = PathBuf::new();
        let rel = self.cwd.strip_prefix(&home).ok();
        if let Some(rel) = rel {
            out.push(("Home".to_string(), home.clone()));
            acc = home;
            for c in rel.components() {
                acc.push(c);
                out.push((c.as_os_str().to_string_lossy().into_owned(), acc.clone()));
            }
        } else {
            for c in self.cwd.components() {
                acc.push(c);
                let label = c.as_os_str().to_string_lossy().into_owned();
                out.push((if label == "/" { "File System".into() } else { label }, acc.clone()));
            }
        }
        out
    }

    pub fn crumb_rects(&self) -> Vec<(f32, f32, String, PathBuf)> {
        let mut x = 182.0;
        let max = self.width - 300.0;
        let mut out = Vec::new();
        for (label, path) in self.crumbs() {
            let w = Canvas::text_width(self.fonts, &label, 13.0, Weight::Regular) + 20.0;
            out.push((x, w, label, path));
            x += w + 14.0;
        }
        // Keep the deepest crumbs visible if the path is long.
        let overflow = (x - max).max(0.0);
        for c in out.iter_mut() {
            c.0 -= overflow;
        }
        out.retain(|c| c.0 >= 176.0);
        out
    }

    /// Where each thing at the side is: top, height, which.
    pub fn side_rects(&self) -> Vec<(f32, f32, usize)> {
        let mut y = TOOLBAR_H + 8.0 - self.more.side_scroll;
        let mut out = Vec::new();
        for (i, item) in self.side.iter().enumerate() {
            if item.section.is_some() {
                y += 30.0;
            }
            out.push((y, item.height(), i));
            y += item.height();
        }
        out
    }

    /// The thing to go to from `i`, that way: the nearest one there.
    pub fn beside(&self, i: usize, (dx, dy): (i32, i32)) -> usize {
        let mid = |i| { let (x, y, w, h) = self.item_rect(i); (x + w / 2.0, y + h / 2.0) };
        let (x, y) = mid(i);
        let far = |n: usize| {
            let (nx, ny) = mid(n);
            let (along, across) = if dx != 0 { ((nx - x) * dx as f32, (ny - y).abs()) } else { ((ny - y) * dy as f32, (nx - x).abs()) };
            // (beside means in the same row)
            (along > 1.0 && (dx == 0 || across < 1.0)).then_some(along * 3.0 + across)
        };
        (0..self.entries.len()).filter_map(|n| Some((far(n)?, n))).min_by(|a, b| a.0.total_cmp(&b.0)).map_or(i, |x| x.1)
    }

    pub fn menu_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let m = self.menu?;
        let w = MENU_W;
        let h = rows_of(&m.items).1;
        let x = m.x.min(self.width - w - 4.0).max(4.0);
        let y = if m.y + h > self.height - 4.0 { (m.y - h).max(4.0) } else { m.y };
        Some((x, y, w, h))
    }

    /// The menu beside the open one.
    pub fn sub_rect(&self) -> Option<(f32, f32, f32, f32)> {
        let i = self.menu?.open?;
        let (x, y, w, _) = self.menu_rect()?;
        let more = &self.menu?.items.get(i)?.more;
        let h = if more.len() > LONG { more.len().div_ceil(4) as f32 * 36.0 + 12.0 } else { rows_of(more).1 };
        let sx = if x + w + MENU_W - 4.0 <= self.width { x + w - 4.0 } else { (x - MENU_W + 4.0).max(4.0) };
        let sy = (y + rows_of(&self.menu?.items).0[i] - 6.0).min(self.height - h - 4.0).max(4.0);
        Some((sx, sy, MENU_W, h))
    }

    /// Where a drag from here draws a box instead of taking hold of what's under it: the empty places, and in the list right of a name.
    pub fn draws_box(&self, x: f32, y: f32) -> bool {
        match self.hit(x, y) {
            Some(Hit::Empty) => true,
            Some(Hit::Item(i)) if self.mode == ViewMode::List => {
                let name = Canvas::text_width(self.fonts, &self.entries[i].name, 13.0, Weight::Regular);
                let (cx, _, cw, _) = self.content_rect();
                x > cx + 56.0 + name.min(cw * 0.5 - 64.0) + 12.0
            }
            _ => false,
        }
    }

    /// What a box in the window touches.
    pub fn in_box(&self, (bx, by, bw, bh): (f32, f32, f32, f32)) -> Vec<usize> {
        // (a tile's picture and name, not the room around them)
        let inset = if self.mode == ViewMode::Grid { 12.0 } else { 0.0 };
        (0..self.entries.len()).filter(|&i| {
            let (x, y, w, h) = self.item_rect(i);
            bx < x + w - inset && bx + bw > x + inset && by < y + h - inset && by + bh > y + inset
        }).collect()
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some((mx, my, mw, mh)) = self.sub_rect()
            && x >= mx && x < mx + mw && y >= my && y < my + mh
        {
            let more = &self.menu?.items.get(self.menu?.open?)?.more;
            return at(&cells(more, (mx, my, mw, mh)), x, y).map(Hit::Sub);
        }
        if let Some((mx, my, mw, mh)) = self.menu_rect() {
            if x >= mx && x < mx + mw && y >= my && y < my + mh {
                return at(&cells(&self.menu?.items, (mx, my, mw, mh)), x, y).map(Hit::Menu);
            }
            return Some(Hit::MenuBackdrop);
        }
        if self.more.desk.is_some() {
            return Some((0..self.entries.len()).find(|&i| { let (ix, iy, iw, ih) = self.item_rect(i); x >= ix && x < ix + iw && y >= iy && y < iy + ih }).map_or(Hit::Empty, Hit::Item));
        }
        if y < TOOLBAR_H {
            let in_btn = |bx: f32| x >= bx && x < bx + 36.0 && (8.0..44.0).contains(&y);
            if in_btn(8.0) {
                return Some(Hit::Back);
            }
            if in_btn(48.0) {
                return Some(Hit::Forward);
            }
            if in_btn(88.0) {
                return Some(Hit::Up);
            }
            if in_btn(128.0) {
                return Some(Hit::Refresh);
            }
            if x >= self.width - 48.0 {
                return Some(Hit::ViewToggle);
            }
            if self.file_actions {
                if in_btn(self.width - 90.0) { return Some(Hit::Split); }
                if roomy(self.width) {
                    if in_btn(172.0) { return Some(Hit::Undo); }
                    if in_btn(212.0) { return Some(Hit::Redo); }
                    if (252.0..300.0).contains(&x) && (8.0..44.0).contains(&y) { return Some(Hit::Copy); }
                    if (304.0..352.0).contains(&x) && (8.0..44.0).contains(&y) { return Some(Hit::Paste); }
                }
            }
            let (px, pw, sx, sw) = toolbar_fields(self.width, self.file_actions);
            if x >= sx && x < sx + sw {
                return Some(Hit::Search);
            }
            if x >= px && x < px + pw {
                if !self.file_actions { for (i,(cx,cw,_,_)) in self.crumb_rects().iter().enumerate() { if x>=*cx && x<cx+cw {return Some(Hit::Crumb(i));} } }
                return Some(Hit::PathBar);
            }
            return None;
        }
        if y >= self.height - STATUS_H {
            return None;
        }
        if x < SIDEBAR_W {
            for (sy, sh, i) in self.side_rects() {
                if y >= sy && y < sy + sh {
                    if self.side[i].eject && x >= SIDEBAR_W - 46.0 { return Some(Hit::Eject(i)); }
                    return Some(Hit::Side(i));
                }
            }
            return None;
        }
        let (cx, cy, cw, _) = self.content_rect();
        if x < cx || x >= cx + cw || y < cy {
            return None;
        }
        if self.page().is_some() && self.mode == ViewMode::List && y < cy + HEADER_H { return None; }
        if self.mode == ViewMode::List && y < cy + HEADER_H {
            let rel = (x - cx) / cw;
            return Some(Hit::Header(if rel < 0.5 {
                SortBy::Name
            } else if rel < 0.7 || (cw < NARROW && rel < 0.82) {
                SortBy::Modified
            } else if rel < 0.86 && cw >= NARROW {
                SortBy::Type
            } else {
                SortBy::Size
            }));
        }
        for i in self.visible_range(0.0) {
            let (ix, iy, iw, ih) = self.item_rect(i);
            if x >= ix && x < ix + iw && y >= iy && y < iy + ih {
                return Some(Hit::Item(i));
            }
        }
        Some(Hit::Empty)
    }

    /// `other` is the second folder when there are two side by side.
    pub fn draw(&self, c: &mut Canvas, thumb: &dyn Fn(&Entry) -> Option<Pixmap>, other: Option<&View>) {
        let p = self.palette;
        let f = self.fonts;
        let desk = self.more.desk.is_some();
        if !desk { c.rounded_rect(0.0, 0.0, self.width, self.height, 0.0, p.surface); }

        self.draw_content(c, thumb);
        if let Some((x, y, w, h)) = self.more.band {
            c.rounded_rect(x, y, w, h, 3.0, p.primary.with_alpha(0.16));
            c.rounded_rect_outline(x, y, w, h, 3.0, 1.0, p.primary.with_alpha(0.8));
        }

        if desk {
            if !self.status.is_empty() {
                let said = Canvas::ellipsize(f, self.status, 13.0, Weight::Regular, self.width - 120.0);
                let w = Canvas::text_width(f, &said, 13.0, Weight::Regular) + 40.0;
                let (x, y) = ((self.width - w) / 2.0, self.height - 112.0);
                c.rounded_rect(x, y, w, 40.0, 20.0, p.surface_container);
                c.rounded_rect_outline(x, y, w, 40.0, 20.0, 1.0, p.outline_variant);
                c.text(f, &said, x + w / 2.0, y + 20.0, 13.0, Weight::Regular, Align::Center, p.on_surface);
            }
            return;
        }

        if let Some(other) = other {
            other.draw_content(c, thumb);
            other.draw_name(c);
            self.draw_name(c);
        }

        // Sidebar.
        c.rounded_rect(0.0, TOOLBAR_H, SIDEBAR_W, self.height - TOOLBAR_H, 0.0, p.surface_container_low);
        c.rounded_rect(0.0 + SIDEBAR_W - 1.0, TOOLBAR_H, 1.0, self.height - TOOLBAR_H, 0.0, p.outline_variant);
        for (y, h, i) in self.side_rects() {
            let item = &self.side[i];
            if let Some(section) = item.section {
                c.text(f, section, 20.0, y - 14.0, 12.0, Weight::Medium, Align::Start, p.on_surface_variant);
            }
            let active = item.path == self.cwd;
            if active {
                c.rounded_rect(8.0, y, SIDEBAR_W - 16.0, h - 2.0, 18.0, p.secondary_container);
            } else if matches!(self.hover, Some(Hit::Side(n) | Hit::Eject(n)) if *n == i) {
                c.rounded_rect(8.0, y, SIDEBAR_W - 16.0, h - 2.0, 18.0, p.secondary_container.with_alpha(0.3));
            }
            if self.more.drop == Some(&Hit::Side(i)) {
                c.rounded_rect_outline(9.0, y + 1.0, SIDEBAR_W - 18.0, h - 4.0, 17.0, 2.0, p.primary);
            }
            let to = if item.inside { 20.0 } else { 0.0 };
            let icon_fg = if item.symbol == Symbol::Folder && item.label != "Home" {
                FOLDER_FRONT
            } else {
                p.on_surface
            };
            c.symbol(item.symbol, 32.0 + to, y + h / 2.0 - 1.0, 18.0, icon_fg);
            let label = Canvas::ellipsize(f, &item.label, 13.0, Weight::Regular, SIDEBAR_W - if item.eject { 102.0 } else { 72.0 } - to);
            let mut ly = y + h / 2.0 - 1.0;
            if let Some((free, all)) = item.room {
                ly = y + 13.0;
                let (bx, bw) = (52.0, SIDEBAR_W - 52.0 - if item.eject { 52.0 } else { 24.0 });
                c.rounded_rect(bx, y + 25.0, bw, 4.0, 2.0, p.on_surface.with_alpha(0.2));
                let used = 1.0 - free as f32 / all.max(1) as f32;
                // (nearly full is said in red)
                c.rounded_rect(bx, y + 25.0, (bw * used).max(4.0), 4.0, 2.0, if used > FULL { p.error } else { p.primary });
                let sub = if active { p.on_secondary_container } else { p.on_surface_variant };
                c.text(f, &format!("{} free of {}", human_size(free), human_size(all)), bx, y + 39.0, 10.5, Weight::Regular, Align::Start, sub);
            }
            if item.eject {
                if self.hover == Some(&Hit::Eject(i)) { c.circle(SIDEBAR_W - 28.0, y + h / 2.0 - 1.0, 14.0, p.on_surface.with_alpha(0.14)); }
                c.symbol(Symbol::Eject, SIDEBAR_W - 28.0, y + h / 2.0 - 1.0, 15.0, if active { p.on_secondary_container } else { p.on_surface_variant });
            }
            c.text(f, &label, 52.0 + to, ly, 13.0, if active { Weight::Medium } else { Weight::Regular }, Align::Start, if active { p.on_secondary_container } else if item.faint { p.on_surface.with_alpha(0.5) } else { p.on_surface });
        }

        // Toolbar.
        c.rounded_rect(0.0, 0.0, self.width, TOOLBAR_H, 0.0, p.surface_container);
        c.rounded_rect(0.0, 0.0 + TOOLBAR_H - 1.0, self.width, 1.0, 0.0, p.outline_variant);
        let btn = |c: &mut Canvas, x: f32, hit: Hit, sym: Symbol, enabled: bool| {
            if enabled && self.hover == Some(&hit) {
                c.circle(x + 18.0, 26.0, 18.0, p.secondary_container.with_alpha(0.3));
            }
            let fg = if enabled { p.on_surface } else { p.on_surface.with_alpha(0.38) };
            c.symbol(sym, x + 18.0, 26.0, 20.0, fg);
        };
        btn(c, 8.0, Hit::Back, Symbol::ArrowLeft, self.can_back);
        btn(c, 48.0, Hit::Forward, Symbol::ArrowRight, self.can_forward);
        btn(c, 88.0, Hit::Up, Symbol::ArrowUp, if self.file_actions { self.page() != Some(Page::Pc) } else { self.cwd.parent().is_some() });
        btn(c, 128.0, Hit::Refresh, Symbol::Restart, true);

        if self.file_actions {
            let split = self.width - 90.0;
            if self.more.pane.is_some() { c.circle(split + 18.0, 26.0, 18.0, p.secondary_container); }
            btn(c, split, Hit::Split, Symbol::Split, true);
            if roomy(self.width) {
                btn(c, 172.0, Hit::Undo, Symbol::Undo, self.more.can_undo);
                btn(c, 212.0, Hit::Redo, Symbol::Redo, self.more.can_redo);
            }
            let words = if roomy(self.width) { vec![(252.0, Hit::Copy, "Copy", !self.selected.is_empty() && self.page().is_none()), (304.0, Hit::Paste, "Paste", self.can_paste && self.page().is_none())] } else { Vec::new() };
            for (x, hit, label, enabled) in words {
            if enabled && self.hover == Some(&hit) { c.rounded_rect(x, 8.0, 48.0, 36.0, 18.0, p.secondary_container.with_alpha(0.3)); }
            c.text(f, label, x+24.0, 26.0, 12.0, Weight::Medium, Align::Center, if enabled {p.on_surface} else {p.on_surface.with_alpha(0.38)});
        }

        }

        // Click the address to select its complete editable path.
        let (px, pw, sx, sw) = toolbar_fields(self.width, self.file_actions);
        let editing_path = self.edit.filter(|e| e.field == Field::Path);
        { c.rounded_rect(px, 8.0, pw, 36.0, 18.0, p.surface_container_highest); c.rounded_rect_outline(px, 8.0, pw, 36.0, 18.0, 1.0, p.outline_variant) };
        if !self.file_actions && editing_path.is_none() {
            let crumbs = self.crumb_rects();
            let last = crumbs.len().saturating_sub(1);
            for (i, (cx, cw, label, _)) in crumbs.iter().enumerate() {
                if self.hover == Some(&Hit::Crumb(i)) {
                    c.rounded_rect(*cx, 12.0, *cw, 28.0, 14.0, p.secondary_container.with_alpha(0.3));
                }
                let w = if i == last { Weight::Medium } else { Weight::Regular };
                c.text(f, label, cx + cw / 2.0, 26.0, 13.0, w, Align::Center, p.on_surface);
                if i != last {
                    c.symbol(Symbol::ChevronRight, cx + cw + 7.0, 26.0, 12.0, p.on_surface_variant);
                }
            }
        } else {
        let path_text = editing_path.map(|e|e.text.as_str()).unwrap_or_else(|| if self.more.address.is_empty() { self.cwd.to_str().unwrap_or("") } else { self.more.address });
        let label = Canvas::ellipsize(f, path_text, 13.0, Weight::Regular, (pw-32.0).max(1.0));
        let selected = editing_path.is_some() && self.path_selected;
        let tw = Canvas::text_width(f, &label, 13.0, Weight::Regular);
        if selected { c.rounded_rect(px+14.0, 16.0, tw+4.0, 20.0, 2.0, p.secondary_container); }
        c.text(f, &label, px+16.0, 26.0, 13.0, Weight::Regular, Align::Start, if selected {p.on_secondary_container} else {p.on_surface});
        if editing_path.is_some() {
            if !selected { c.rounded_rect(px+17.0+tw, 16.0, 1.5, 20.0, 0.0, p.primary); }
            c.rounded_rect_outline(px, 8.0, pw, 36.0, 18.0, 2.0, p.primary);
        }

        }

        // Search.
        let editing_search = self.edit.filter(|e| e.field == Field::Search);
        if let Some(editor) = editing_search.and_then(|e| e.search.as_ref()) {
            editor.draw(c, f, p, sx, sw);
        } else {
            { c.rounded_rect(sx, 8.0, sw, 36.0, 18.0, p.surface_container_highest); c.rounded_rect_outline(sx, 8.0, sw, 36.0, 18.0, 1.0, p.outline_variant) };
            c.symbol(Symbol::Search, sx + 20.0, 26.0, 16.0, p.on_surface_variant);
            let name = self.cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "/".into());
            let hint = if self.page().is_some() { "Search".into() } else { format!("Search {name}") };
            let label = Canvas::ellipsize(f, &hint, 13.0, Weight::Regular, sw - 52.0);
            c.text(f, &label, sx + 38.0, 26.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
        }
        btn(
            c,
            self.width - 46.0,
            Hit::ViewToggle,
            if self.mode == ViewMode::Grid && self.page().is_none() { Symbol::List } else { Symbol::Grid },
            // (a page of places has one look)
            self.page().is_none(),
        );

        // Status bar.
        let sy = self.height - STATUS_H;
        c.rounded_rect(0.0, sy, self.width, STATUS_H, 0.0, p.surface_container_low);
        c.rounded_rect(0.0, sy, self.width, 1.0, 0.0, p.outline_variant);
        let room = Canvas::text_width(f, self.more.room, 12.0, Weight::Regular);
        let said = Canvas::ellipsize(f, self.status, 12.0, Weight::Regular, (self.width - room - 48.0).max(60.0));
        c.text(f, &said, 16.0, sy + STATUS_H / 2.0, 12.0, Weight::Regular, Align::Start, p.on_surface_variant);
        c.text(f, self.more.room, self.width - 16.0, sy + STATUS_H / 2.0, 12.0, Weight::Regular, Align::End, p.on_surface_variant);

        self.draw_menu(c);
    }

    /// The name of one of two folders, with a line in the accent under the one in use.
    fn draw_name(&self, c: &mut Canvas) {
        let Some(pane) = self.more.pane else { return };
        let p = self.palette;
        let (cx, cy, cw, ch) = self.content_rect();
        let y = cy - PANE_H;
        c.rounded_rect(cx, y, cw, PANE_H, 0.0, p.surface);
        small_folder(c, cx + 24.0, y + 19.0, 18.0);
        let name = Canvas::ellipsize(self.fonts, &place_name(self.cwd, self.side), 13.0, Weight::Medium, cw - 60.0);
        c.text(self.fonts, &name, cx + 42.0, y + 19.0, 13.0, Weight::Medium, Align::Start, if pane.on { p.on_surface } else { p.on_surface_variant });
        c.rounded_rect(cx, cy - 2.0, cw, 2.0, 0.0, if pane.on { p.primary } else { p.outline_variant });
        if pane.right { c.rounded_rect(cx - 1.0, y, 1.0, PANE_H + ch, 0.0, p.outline_variant); }
    }

    fn draw_content(&self, c: &mut Canvas, thumb: &dyn Fn(&Entry) -> Option<Pixmap>) {
        let p = self.palette;
        let f = self.fonts;
        let (cx, cy, cw, ch) = self.content_rect();
        let desk = self.more.desk.is_some();
        if self.entries.is_empty() && !desk {
            let msg = if self.edit.is_some_and(|e| e.field == Field::Search && !e.text.is_empty()) {
                "No matches"
            } else if self.page().is_some() {
                "Nothing here yet: apps you get show up by themselves"
            } else {
                "This folder is empty"
            };
            c.text(f, msg, cx + cw / 2.0, cy + ch / 2.0, 15.0, Weight::Regular, Align::Center, p.on_surface_variant);
        }
        let renaming = self.edit.and_then(|e| match &e.field {
            Field::Rename(path) | Field::NewFolder(path) => Some((path, e)),
            _ => None,
        });
        let pc = self.page() == Some(Page::Pc);
        if pc { self.draw_pc(c); }
        for i in self.visible_range(0.0).filter(|_| !pc) {
            let e = &self.entries[i];
            let (x, y, w, h) = self.item_rect(i);
            let selected = self.selected.contains(&i);
            let hovered = self.hover == Some(&Hit::Item(i));
            let rename_edit = renaming.as_ref().filter(|(p, _)| **p == e.path).map(|(_, edit)| *edit);
            match self.mode {
                ViewMode::Grid => {
                    if desk {
                        let white = |a: f32| Color::rgba(1.0, 1.0, 1.0, a);
                        if selected {
                            c.rounded_rect(x, y, w, h, 8.0, white(0.2));
                            c.rounded_rect_outline(x, y, w, h, 8.0, 1.0, white(0.35));
                        } else if hovered { c.rounded_rect(x, y, w, h, 8.0, white(0.1)); }
                    } else if selected {
                        c.rounded_rect(x + 2.0, y + 2.0, w - 4.0, h - 4.0, 12.0, p.secondary_container);
                    } else if hovered {
                        c.rounded_rect(x + 2.0, y + 2.0, w - 4.0, h - 4.0, 12.0, p.secondary_container.with_alpha(0.3));
                    }
                    if self.more.drop == Some(&Hit::Item(i)) { c.rounded_rect_outline(x + 3.0, y + 3.0, w - 6.0, h - 6.0, 11.0, 2.0, p.primary); }
                    let (bx, by, bs) = (x + if desk { (w - self.tile) / 2.0 } else { 14.0 }, y + 10.0, self.tile);
                    match thumb(e) {
                        Some(img) if desk && ext(&e.path) == "desktop" => c.image(&img, bx, by, bs, bs, 1.0),
                        Some(img) => draw_thumb(c, &img, bx, by, bs, e, p),
                        None => draw_icon(c, f, e, bx, by, bs, p),
                    }
                    let fg = if desk { Color::rgba(1.0, 1.0, 1.0, 1.0) } else if selected { p.on_secondary_container } else { p.on_surface };
                    match rename_edit {
                        Some(edit) => draw_field(c, f, edit, x + 6.0, by + bs + 8.0, w - 12.0, p),
                        None => {
                            let (l1, l2) = two_lines(f, &e.name, w - 12.0);
                            // (readable on any picture)
                            if desk {
                                for (dx, dy, a) in [(0.0, 1.0, 0.75), (1.0, 1.0, 0.45), (-1.0, 1.0, 0.45), (0.0, 2.0, 0.35)] {
                                    for (t, at) in [(&l1, 16.0), (&l2, 32.0)] { c.text(f, t, x + w / 2.0 + dx, by + bs + at + dy, 12.5, Weight::Regular, Align::Center, Color::rgba(0.0, 0.0, 0.0, a)); }
                                }
                            }
                            c.text(f, &l1, x + w / 2.0, by + bs + 16.0, 12.5, Weight::Regular, Align::Center, fg);
                            if !l2.is_empty() {
                                c.text(f, &l2, x + w / 2.0, by + bs + 32.0, 12.5, Weight::Regular, Align::Center, fg);
                            }
                        }
                    }
                }
                ViewMode::List => {
                    if y + h < cy + HEADER_H {
                        continue;
                    }
                    if selected {
                        c.rounded_rect(x + 8.0, y + 1.0, w - 16.0, h - 2.0, 8.0, p.secondary_container);
                    } else if hovered {
                        c.rounded_rect(x + 8.0, y + 1.0, w - 16.0, h - 2.0, 8.0, p.secondary_container.with_alpha(0.3));
                    }
                    match thumb(e) {
                        Some(img) => draw_thumb(c, &img, x + 20.0, y + 6.0, 24.0, e, p),
                        None => draw_icon(c, f, e, x + 20.0, y + 6.0, 24.0, p),
                    }
                    let fg = if selected { p.on_secondary_container } else { p.on_surface };
                    let col = |r: f32| x + w * r;
                    match rename_edit {
                        Some(edit) => draw_field(c, f, edit, x + 54.0, y + 4.0, w * 0.5 - 60.0, p),
                        None => {
                            let name = Canvas::ellipsize(f, &e.name, 13.0, Weight::Regular, w * if e.about.is_some() { 0.46 } else { 0.5 } - 64.0);
                            c.text(f, &name, x + 56.0, y + h / 2.0, 13.0, Weight::Regular, Align::Start, fg);
                        }
                    }
                    if self.more.drop == Some(&Hit::Item(i)) { c.rounded_rect_outline(x + 9.0, y + 2.0, w - 18.0, h - 4.0, 7.0, 2.0, p.primary); }
                    if let Some(a) = &e.about {
                        for (at, text) in [(0.46, &a.what), (0.755, &a.linux)] {
                            let text = Canvas::ellipsize(f, text, 12.5, Weight::Regular, w * if at < 0.5 { 0.755 - at } else { 1.0 - at } - 20.0);
                            c.text(f, &text, col(at), y + h / 2.0, 12.5, Weight::Regular, Align::Start, p.on_surface_variant);
                        }
                        continue;
                    }
                    let date = chrono::DateTime::from_timestamp(e.mtime as i64, 0)
                        .map(|d| d.with_timezone(&chrono::Local).format("%-m/%-d/%Y %-I:%M %p").to_string())
                        .unwrap_or_default();
                    let sub = p.on_surface_variant;
                    c.text(f, &date, col(0.5), y + h / 2.0, 12.5, Weight::Regular, Align::Start, sub);
                    if w >= NARROW { c.text(f, e.kind.label(), col(0.7), y + h / 2.0, 12.5, Weight::Regular, Align::Start, sub); }
                    if !e.is_dir {
                        c.text(f, &human_size(e.size), col(1.0) - 24.0, y + h / 2.0, 12.5, Weight::Regular, Align::End, sub);
                    }
                }
            }
        }
        if self.mode == ViewMode::List {
            c.rounded_rect(cx, cy, cw, HEADER_H, 0.0, p.surface);
            let col = |r: f32| cx + cw * r;
            if self.page().is_some() {
                for (label, x) in [("Name", cx + 20.0), ("What it is", col(0.46)), ("On Linux", col(0.755))] { c.text(f, label, x, cy + HEADER_H / 2.0, 12.0, Weight::Medium, Align::Start, p.on_surface_variant); }
            }
            for (label, x, sort, align) in [
                ("Name", cx + 56.0, SortBy::Name, Align::Start),
                ("Date modified", col(0.5), SortBy::Modified, Align::Start),
                ("Type", col(0.7), SortBy::Type, Align::Start),
                ("Size", col(1.0) - 24.0, SortBy::Size, Align::End),
            ] {
                if self.page().is_some() || (sort == SortBy::Type && cw < NARROW) { continue; }
                let active = self.sort == sort;
                let fg = if active { p.primary } else { p.on_surface_variant };
                c.text(f, label, x, cy + HEADER_H / 2.0, 12.0, Weight::Medium, align, fg);
            }
            c.rounded_rect(cx + 8.0, cy + HEADER_H - 1.0, cw - 16.0, 1.0, 0.0, p.outline_variant);
        }
        // Scrollbar.
        let total = self.content_height();
        if total > ch && !desk {
            let thumb_h = (ch * ch / total).max(32.0);
            let ty = cy + (ch - thumb_h) * (self.scroll / (total - ch)).clamp(0.0, 1.0);
            c.rounded_rect(cx + cw - 8.0, ty, 4.0, thumb_h, 2.0, p.outline.with_alpha(0.5));
        }
    }

    /// This PC: your folders, and a card for each drive.
    fn draw_pc(&self, c: &mut Canvas) {
        let (p, f) = (self.palette, self.fonts);
        let (cx, cy, ..) = self.content_rect();
        let (folders, ..) = self.pc();
        let (first, second, _) = self.pc_tops();
        for (n, text, y) in [(folders, "Folders", first), (self.entries.len() - folders, "Drives", second)] {
            if n > 0 { c.text(f, text, cx + PC_PAD, cy + y - PC_HEAD / 2.0 - 4.0 - self.scroll, 13.5, Weight::Medium, Align::Start, p.on_surface); }
        }
        for (i, e) in self.entries.iter().enumerate() {
            let (x, y, w, h) = self.item_rect(i);
            let (selected, hovered) = (self.selected.contains(&i), self.hover == Some(&Hit::Item(i)));
            let (fg, sub) = if selected { (p.on_secondary_container, p.on_secondary_container) } else { (p.on_surface, p.on_surface_variant) };
            let round = if i < folders { 10.0 } else { 12.0 };
            if i >= folders { c.rounded_rect(x, y, w, h, round, p.surface_container_highest); }
            if selected { c.rounded_rect(x, y, w, h, round, p.secondary_container); } else if hovered { c.rounded_rect(x, y, w, h, round, p.secondary_container.with_alpha(0.3)); }
            if self.more.drop == Some(&Hit::Item(i)) { c.rounded_rect_outline(x + 1.0, y + 1.0, w - 2.0, h - 2.0, round, 2.0, p.primary); }
            let Some((symbol, room)) = e.about.as_ref().and_then(|a| a.drive) else {
                draw_icon(c, f, e, x + w / 2.0 - 24.0, y + 8.0, 48.0, p);
                let name = Canvas::ellipsize(f, &e.name, 13.0, Weight::Regular, w - 12.0);
                c.text(f, &name, x + w / 2.0, y + 70.0, 13.0, Weight::Regular, Align::Center, fg);
                continue;
            };
            c.symbol(symbol, x + 33.0, y + h / 2.0, 28.0, sub);
            let (bx, bw) = (x + 64.0, w - 64.0 - 16.0);
            let name = Canvas::ellipsize(f, &e.name, 13.5, Weight::Regular, bw);
            c.text(f, &name, bx, y + 21.0, 13.5, Weight::Regular, Align::Start, fg);
            match room {
                Some((free, all)) => {
                    let used = 1.0 - free as f32 / all.max(1) as f32;
                    c.rounded_rect(bx, y + 38.0, bw, 7.0, 3.5, p.on_surface.with_alpha(0.2));
                    c.rounded_rect(bx, y + 38.0, (bw * used).clamp(7.0, bw.max(7.0)), 7.0, 3.5, if used > FULL { p.error } else { p.primary });
                    c.text(f, &format!("{} free of {}", round_size(free), round_size(all)), bx, y + 60.0, 12.0, Weight::Regular, Align::Start, sub);
                }
                None => { c.text(f, "It doesn’t say how much room it has", bx, y + 50.0, 12.0, Weight::Regular, Align::Start, sub); }
            }
        }
    }

    pub fn draw_menu(&self, c: &mut Canvas) {
        let (Some(menu), Some(rect)) = (self.menu, self.menu_rect()) else { return };
        self.draw_items(c, &menu.items, rect, |i| self.hover == Some(&Hit::Menu(i)) || menu.open == Some(i));
        if let (Some(rect), Some(i)) = (self.sub_rect(), menu.open) {
            self.draw_items(c, &menu.items[i].more, rect, |i| self.hover == Some(&Hit::Sub(i)));
        }
    }

    fn draw_items(&self, c: &mut Canvas, items: &[MenuItem], (x, y, w, h): (f32, f32, f32, f32), lit: impl Fn(usize) -> bool) {
        let p = self.palette;
        c.shadow(x, y, w, h, 8.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        c.rounded_rect(x, y, w, h, 8.0, p.surface_container);
        c.rounded_rect_outline(x, y, w, h, 8.0, 1.0, p.outline_variant.with_alpha(0.6));
        for (i, (item, (ix, iy, iw, ih))) in items.iter().zip(cells(items, (x, y, w, h))).enumerate() {
            if item.line { c.rounded_rect(x + 16.0, iy - LINE / 2.0, w - 32.0, 1.0, 0.0, p.outline_variant.with_alpha(0.6)); }
            if lit(i) && !item.off { c.rounded_rect(ix + 4.0, iy, iw - 8.0, ih, 6.0, p.secondary_container.with_alpha(0.3)); }
            let keys = Canvas::text_width(self.fonts, &item.keys, 12.0, Weight::Regular);
            let text = Canvas::ellipsize(self.fonts, &item.text, 13.0, Weight::Regular, iw - 32.0 - if keys > 0.0 { keys + 8.0 } else { 0.0 });
            c.text(self.fonts, &text, ix + 16.0, iy + 18.0, 13.0, Weight::Regular, Align::Start, if item.off { p.on_surface.with_alpha(0.5) } else { p.on_surface });
            c.text(self.fonts, &item.keys, ix + iw - 16.0, iy + 18.0, 12.0, Weight::Regular, Align::End, p.on_surface_variant);
            if !item.more.is_empty() { c.symbol(Symbol::ChevronRight, ix + iw - 20.0, iy + 18.0, 12.0, p.on_surface_variant); }
        }
    }
}

/// The yellow folder, small, in the middle of a place.
pub fn small_folder(c: &mut Canvas, cx: f32, cy: f32, size: f32) {
    let (x, y, u) = (cx - size / 2.0, cy - size / 2.0, size / 48.0);
    c.rounded_rect(x + 3.0 * u, y + 7.0 * u, 20.0 * u, 12.0 * u, 3.0 * u, FOLDER_BACK);
    c.rounded_rect(x + 3.0 * u, y + 13.0 * u, 42.0 * u, 28.0 * u, 4.0 * u, FOLDER_FRONT);
}

/// A folder's short name: from the place at the side it's in ("USB STICK › Backup").
fn is_drive(e: &Entry) -> bool { e.about.as_ref().is_some_and(|a| a.drive.is_some()) }

/// Where each line of a menu begins, and how high it all is.
pub fn rows_of(items: &[MenuItem]) -> (Vec<f32>, f32) {
    let mut y = 6.0;
    let tops = items.iter().map(|i| { if i.line { y += LINE; } y += 36.0; y - 36.0 }).collect();
    (tops, y + 6.0)
}

/// The place of each thing in a menu. A long list of short ones stands four beside each other.
pub fn cells(items: &[MenuItem], (x, y, w, _): (f32, f32, f32, f32)) -> Vec<(f32, f32, f32, f32)> {
    if items.len() > LONG {
        let one = w / 4.0;
        return (0..items.len()).map(|i| (x + (i % 4) as f32 * one, y + 6.0 + (i / 4) as f32 * 36.0, one, 36.0)).collect();
    }
    rows_of(items).0.into_iter().map(|t| (x, y + t, w, 36.0)).collect()
}

pub fn at(cells: &[(f32, f32, f32, f32)], x: f32, y: f32) -> Option<usize> { cells.iter().position(|c| x >= c.0 && x < c.0 + c.2 && y >= c.1 && y < c.1 + c.3) }

pub fn place_name(cwd: &std::path::Path, side: &[SideItem]) -> String {
    let base = side.iter().filter(|s| cwd.starts_with(&s.path) && s.path != std::path::Path::new("/")).max_by_key(|s| s.path.components().count());
    let (first, rest) = match base {
        Some(b) => (if b.path == crate::model::home() { "Home".into() } else { b.label.clone() }, cwd.strip_prefix(&b.path).ok()),
        None => ("This PC".into(), cwd.strip_prefix("/").ok()),
    };
    let mut out = vec![first];
    out.extend(rest.into_iter().flat_map(|r| r.components()).map(|c| c.as_os_str().to_string_lossy().into_owned()));
    if out.len() > 3 { out = vec![out[0].clone(), "…".into(), out[out.len() - 1].clone()]; }
    out.join(" › ")
}

fn draw_field(c: &mut Canvas, f: &Fonts, edit: &Edit, x: f32, y: f32, w: f32, p: &AppPalette) {
    { c.rounded_rect(x, y, w, 28.0, 6.0, p.surface_container_highest); c.rounded_rect_outline(x, y, w, 28.0, 6.0, 1.0, p.outline_variant) };
    c.rounded_rect_outline(x, y, w, 28.0, 6.0, 2.0, p.primary);
    let shown = Canvas::ellipsize(f, &edit.text, 12.5, Weight::Regular, w - 16.0);
    let tw = Canvas::text_width(f, &shown, 12.5, Weight::Regular);
    if edit.select_all {
        c.rounded_rect(x + 6.0, y + 4.0, tw + 4.0, 20.0, 2.0, p.secondary_container);
    }
    c.text(f, &shown, x + 8.0, y + 14.0, 12.5, Weight::Regular, Align::Start,
        if edit.select_all { p.on_secondary_container } else { p.on_surface });
    if !edit.select_all {
        c.rounded_rect(x + 9.0 + tw, y + 6.0, 1.5, 16.0, 0.0, p.primary);
    }
}

/// Splits a file name over at most two centred lines.
fn two_lines(f: &Fonts, name: &str, w: f32) -> (String, String) {
    if Canvas::text_width(f, name, 12.5, Weight::Regular) <= w {
        return (name.to_string(), String::new());
    }
    let chars: Vec<char> = name.chars().collect();
    let mut split = chars.len();
    while split > 1 && Canvas::text_width(f, &chars[..split].iter().collect::<String>(), 12.5, Weight::Regular) > w {
        split -= 1;
    }
    // Prefer breaking at a space or separator near the limit.
    if let Some(pos) = chars[..split].iter().rposition(|c| matches!(c, ' ' | '-' | '_' | '.'))
        && pos > split / 2
    {
        split = pos + 1;
    }
    let first: String = chars[..split].iter().collect();
    let rest: String = chars[split..].iter().collect();
    (first.trim_end().to_string(), Canvas::ellipsize(f, rest.trim_start(), 12.5, Weight::Regular, w))
}

/// Room around a tile for the shadow's spread and offset.
const TILE_MARGIN: f32 = 7.0;
const TILE_CACHE_BYTES: usize = 64 * 1024 * 1024;

type TileKey = (PathBuf, u64, u32, u32);

thread_local! {
    /// Shadowed, scaled thumbnails. Drawing these with paths on every frame
    /// costs far more than the rest of the window put together.
    static TILES: std::cell::RefCell<(std::collections::HashMap<TileKey, Pixmap>, usize)> = Default::default();
}

fn draw_tile(c: &mut Canvas, img: &Pixmap, x: f32, y: f32, w: f32, h: f32, e: &Entry) {
    let key = (e.path.clone(), e.mtime, (w * c.scale) as u32, (h * c.scale) as u32);
    let (scale, margin) = (c.scale, TILE_MARGIN);
    TILES.with_borrow_mut(|(tiles, bytes)| {
        if !tiles.contains_key(&key) {
            if *bytes > TILE_CACHE_BYTES {
                tiles.clear();
                *bytes = 0;
            }
            let mut tile = Canvas::new(w + margin * 2.0, h + margin * 2.0, scale);
            tile.shadow(margin, margin, w, h, 6.0, 4.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
            tile.image_cover(img, margin, margin, w, h, 6.0);
            *bytes += tile.pixmap.data().len();
            tiles.insert(key.clone(), tile.pixmap);
        }
        c.blit(&tiles[&key], ((x - margin) * scale).round() as i32, ((y - margin) * scale).round() as i32);
    });
}

fn draw_thumb(c: &mut Canvas, img: &Pixmap, x: f32, y: f32, size: f32, e: &Entry, p: &AppPalette) {
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    let s = size / iw.max(ih);
    let (w, h) = (iw * s, ih * s);
    let (dx, dy) = (x + (size - w) / 2.0, y + (size - h) / 2.0);
    if e.kind == Kind::Windows {
        // (its own picture, which has the shape it should have)
        c.image(img, dx, dy, w, h, 1.0);
    } else if size > 40.0 {
        draw_tile(c, img, dx, dy, w, h, e);
    } else {
        c.image_cover(img, dx, dy, w, h, 2.0);
    }
    if size > 40.0 {
        match e.kind {
            Kind::Video => {
                c.circle(dx + w / 2.0, dy + h / 2.0, size * 0.13, Color::rgba(0.0, 0.0, 0.0, 0.55));
                c.symbol(Symbol::Play, dx + w / 2.0, dy + h / 2.0, size * 0.14, Color::rgba(1.0, 1.0, 1.0, 1.0));
            }
            Kind::Audio => {
                c.circle(dx + w - 14.0, dy + h - 14.0, 11.0, p.primary_container);
                c.symbol(Symbol::Music, dx + w - 14.0, dy + h - 14.0, 13.0, p.on_primary_container);
            }
            _ => {}
        }
    }
}

fn kind_color(kind: Kind) -> Color {
    let hex = match kind {
        Kind::Image | Kind::Svg => 0x2e7d6b,
        Kind::Video => 0xb5446e,
        Kind::Audio => 0x8e5bd6,
        Kind::Pdf => 0xc8432f,
        Kind::Ebook | Kind::Comic => 0x9a6b1f,
        Kind::Document => 0x2f6fd6,
        Kind::Spreadsheet => 0x2f8a4a,
        Kind::Presentation => 0xd0762a,
        Kind::Text => 0x6b7280,
        Kind::Code => 0x3b6c9e,
        Kind::Font => 0x5a4fb3,
        Kind::Archive => 0x8a6a3c,
        Kind::DiskImage => 0x56606e,
        Kind::Executable | Kind::Windows => 0x4b5563,
        Kind::Folder | Kind::Other => 0x7a7f88,
    };
    Color::from_u8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Brackhorn's own file icons: Material-style folders and labelled pages.
fn draw_icon(c: &mut Canvas, f: &Fonts, e: &Entry, x: f32, y: f32, size: f32, _p: &AppPalette) {
    let u = size / 48.0;
    if e.kind == Kind::Folder {
        let back = FOLDER_BACK;
        let front = FOLDER_FRONT;
        c.rounded_rect(x + 3.0 * u, y + 8.0 * u, 18.0 * u, 8.0 * u, 2.5 * u, back);
        c.rounded_rect(x + 3.0 * u, y + 11.0 * u, 42.0 * u, 29.0 * u, 3.5 * u, back);
        c.rounded_rect(x + 3.0 * u, y + 15.0 * u, 42.0 * u, 26.0 * u, 3.5 * u, front);
        if size > 40.0 {
            if let Some(sym) = folder_symbol(&e.name) {
                c.symbol(sym, x + 24.0 * u, y + 28.5 * u, 13.0 * u, FOLDER_GLYPH);
            }
        }
        return;
    }
    let color = kind_color(e.kind);
    let (px, py, pw, ph) = (x + 9.0 * u, y + 3.0 * u, 30.0 * u, 42.0 * u);
    let fold = 9.0 * u;
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(px, py);
    pb.line_to(px + pw - fold, py);
    pb.line_to(px + pw, py + fold);
    pb.line_to(px + pw, py + ph);
    pb.line_to(px, py + ph);
    pb.close();
    if let Some(path) = pb.finish() {
        c.fill_path(&path, Color::rgba(0.95, 0.95, 0.97, 1.0));
    }
    let mut pb = tiny_skia::PathBuilder::new();
    pb.move_to(px + pw - fold, py);
    pb.line_to(px + pw - fold, py + fold);
    pb.line_to(px + pw, py + fold);
    pb.close();
    if let Some(path) = pb.finish() {
        c.fill_path(&path, Color::rgba(0.78, 0.79, 0.83, 1.0));
    }
    // Coloured band with the extension.
    if let Some(path) = rounded_rect_path(px - 3.0 * u, py + 22.0 * u, pw + 6.0 * u, 12.0 * u, 2.0 * u) {
        c.fill_path(&path, color);
    }
    if size > 30.0 {
        let raw = ext(&e.path).to_uppercase();
        let label: String = if raw == "APPIMAGE" { "APP".into() } else { raw.chars().take(4).collect() };
        let label = if label.is_empty() { "FILE".to_string() } else { label };
        c.text(f, &label, px + pw / 2.0, py + 28.0 * u, 7.5 * u, Weight::Medium, Align::Center, Color::rgba(1.0, 1.0, 1.0, 1.0));
    }
}

fn folder_symbol(name: &str) -> Option<Symbol> {
    Some(match name {
        "Downloads" => Symbol::ArrowDown,
        "Music" => Symbol::Music,
        "Videos" => Symbol::Play,
        "Pictures" => Symbol::Image,
        "Documents" => Symbol::Document,
        "Desktop" => Symbol::Monitor,
        _ => return None,
    })
}

/// Wide enough for undo, redo, Copy and Paste in the toolbar too (they're in the menus and on the keyboard anyway).
fn roomy(width: f32) -> bool { width >= 820.0 }

/// Leave useful space for the address even in the minimum-sized window.
pub fn toolbar_fields(width: f32, file_actions: bool) -> (f32, f32, f32, f32) {
    if !file_actions {return (172.0,width-468.0,width-288.0,232.0);}
    let path_x = if roomy(width) { 360.0 } else { 172.0 };
    let search_width = (width-path_x-212.0).clamp(112.0,232.0);
    let search_x = width-search_width-98.0;
    (path_x,(search_x-path_x-8.0).max(1.0),search_x,search_width)
}

#[cfg(test)]
mod toolbar_tests {
    use super::*;
    use crate::model::{About, PC};

    #[test]
    fn two_folders_share_the_window_and_each_knows_its_own() {
        let fonts = Fonts::load(None);
        let palette = AppPalette::load();
        let entries: Vec<Entry> = (0..9).map(|i| Entry { path: format!("/x/{i}").into(), name: i.to_string(), kind: Kind::Other, is_dir: false, size: 0, mtime: 0, hidden: false, about: None }).collect();
        let none = Default::default();
        let view = |right, mode| View {
            width: 1300.0, height: 700.0, palette: &palette, fonts: &fonts, cwd: std::path::Path::new("/x"), entries: &entries, selected: &none, mode, tile: 64.0,
            scroll: 0.0, sort: SortBy::Name, side: &[], hover: None, edit: None, can_back: false, can_forward: false, file_actions: true, can_paste: false,
            path_selected: false, menu: None, status: "", more: More { pane: Some(Pane { right, on: !right }), ..Default::default() },
        };
        for mode in [ViewMode::Grid, ViewMode::List] {
            let (left, right) = (view(false, mode), view(true, mode));
            assert!(left.content_rect().0 + left.content_rect().2 <= right.content_rect().0);
            let (x, y, w, h) = right.item_rect(4);
            assert_eq!(right.hit(x + w / 2.0, y + h / 2.0), Some(Hit::Item(4)));
            assert_eq!(left.hit(x + w / 2.0, y + h / 2.0), None);
        }
    }

    #[test]
    fn this_pc_has_a_place_for_everything_at_every_size() {
        let (fonts, palette) = (Fonts::load(None), AppPalette::load());
        let one = |name: &str, drive| Entry { path: name.into(), name: name.into(), kind: Kind::Folder, is_dir: true, size: 0, mtime: 0, hidden: false, about: Some(About { what: String::new(), linux: String::new(), drive }) };
        let mut entries: Vec<Entry> = ["Desktop", "Documents", "Downloads", "Music", "Pictures", "Videos"].map(|n| one(n, None)).into();
        entries.extend(["C", "D", "E", "Z"].map(|n| one(n, Some((Symbol::Drive, Some((236 << 30, 2000 << 30)))))));
        let none = Default::default();
        for width in [560.0, 800.0, 1100.0, 1920.0] {
            let view = View {
                width, height: 2000.0, palette: &palette, fonts: &fonts, cwd: std::path::Path::new(PC), entries: &entries, selected: &none, mode: ViewMode::Grid, tile: 112.0,
                scroll: 0.0, sort: SortBy::Name, side: &[], hover: None, edit: None, can_back: false, can_forward: false, file_actions: true, can_paste: false,
                path_selected: false, menu: None, status: "", more: More::default(),
            };
            for i in 0..entries.len() {
                let (x, y, w, h) = view.item_rect(i);
                assert_eq!(view.hit(x + w / 2.0, y + h / 2.0), Some(Hit::Item(i)), "{width} {i}");
                assert!(x + w <= width && y + h <= TOOLBAR_H + view.content_height());
            }
            // with the keys: down from the folders is the drives, and back
            let (mut at, mut steps) = (0, 0);
            while !is_drive(&entries[at]) { at = view.beside(at, (0, 1)); steps += 1; assert!(steps < 9); }
            while is_drive(&entries[at]) { at = view.beside(at, (0, -1)); steps += 1; assert!(steps < 20); }
            assert_eq!(view.beside(0, (-1, 0)), 0);
            view.draw(&mut Canvas::new(width, 700.0, 1.0), &|_| None, None);
        }
    }

    #[test]
    fn a_folder_is_named_from_the_place_it_is_in() {
        let side = [SideItem::new("Home", "/home/me".into(), Symbol::Folder, None), SideItem::new("USB STICK", "/run/media/me/USB STICK".into(), Symbol::Stick, None), SideItem::new("This PC", "/".into(), Symbol::Drive, None)];
        for (path, name) in [("/home/me", "Home"), ("/home/me/a/b/c", "Home › … › c"), ("/run/media/me/USB STICK/Backup", "USB STICK › Backup"), ("/usr", "This PC › usr"), ("/", "This PC")] {
            assert_eq!(place_name(std::path::Path::new(path), &side), name);
        }
    }
    #[test]
    fn new_folder_editor_is_drawn_in_grid_and_list() {
        let fonts = Fonts::load(None);
        let palette = AppPalette::load();
        let cwd = std::path::Path::new("/brackhorn-ui-draft-test");
        let edit = Edit::new_folder(cwd);
        let entries = vec![edit.pending_folder().unwrap()];
        let selected = [0].into();
        for mode in [ViewMode::Grid, ViewMode::List] {
            let mut view = View {
                width: 900.0, height: 600.0, palette: &palette, fonts: &fonts,
                cwd, entries: &entries, selected: &selected, mode, tile: 112.0,
                scroll: 0.0, sort: SortBy::Name, side: &[], hover: None,
                edit: Some(&edit), can_back: false, can_forward: false,
                file_actions: true, can_paste: false, path_selected: false,
                menu: None, status: "", more: More::default(),
            };
            let (x, y, w, h) = view.item_rect(0);
            assert_eq!(view.hit(x + w / 2.0, y + h / 2.0), Some(Hit::Item(0)));
            let mut editing = Canvas::new(900.0, 600.0, 1.0);
            view.draw(&mut editing, &|_| None, None);
            view.edit = None;
            let mut normal = Canvas::new(900.0, 600.0, 1.0);
            view.draw(&mut normal, &|_| None, None);
            // The draft must use the inline editor, not the ordinary folder label.
            assert_ne!(editing.pixmap.data(), normal.pixmap.data());
        }
    }

    #[test]
    fn address_and_search_do_not_overlap_toolbar_at_supported_sizes() {
        for width in [560.0,720.0,819.0,820.0,1100.0,1920.0] {
            let (path_x,path_width,search_x,search_width) = toolbar_fields(width, true);
            assert!(path_x>=172.0 && path_width>=100.0, "{width}: {path_width}");
            assert!(path_x+path_width+8.0<=search_x);
            assert!(search_x+search_width<=width-92.0);
        }
    }
}
