//! Tabs, and two folders side by side. The folder in use lives in [`App`] itself; the others wait here.

use super::*;
use crate::ui::{More, Pane};
use brackhorn_app::tabs::TabHit;

/// A folder that's open but not the one in use.
#[derive(Default)]
pub struct Folder {
    pub cwd: PathBuf,
    all: Vec<Entry>,
    pub entries: Vec<Entry>,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    pub scroll: f32,
    dir_mtime: Option<std::time::SystemTime>,
    room: String,
    sort: SortBy,
}

impl Folder {
    pub fn at(cwd: PathBuf, sort: SortBy) -> Folder { Folder { cwd, sort, ..Default::default() } }

    /// Looks again at what's in it. What's chosen stays chosen.
    fn load(&mut self, show_hidden: bool, names: &Names) {
        let keep: HashSet<PathBuf> = self.selected.iter().filter_map(|&i| self.entries.get(i)).map(|e| e.path.clone()).collect();
        self.all = names.list(&self.cwd, show_hidden, self.sort).unwrap_or_default();
        self.entries = self.all.clone();
        self.selected = self.entries.iter().enumerate().filter(|(_, e)| keep.contains(&e.path)).map(|(i, _)| i).collect();
        self.dir_mtime = mtime(&self.cwd);
    }
}

pub fn mtime(path: &Path) -> Option<std::time::SystemTime> { std::fs::metadata(path).and_then(|m| m.modified()).ok() }

pub struct Tab {
    /// One folder, or two side by side. The one in use is away, in [`App`], while its tab is the one shown.
    sides: Vec<Option<Folder>>,
    on: usize,
}

impl Tab {
    pub fn new(folder: Option<Folder>) -> Tab { Tab { sides: vec![folder], on: 0 } }
}

impl App {
    pub fn two(&self) -> bool { self.tabs[self.tab].sides.len() == 2 }

    /// The second folder when there are two.
    pub fn other(&self) -> Option<&Folder> { self.tabs[self.tab].sides.iter().flatten().next().filter(|_| self.two()) }

    fn other_mut(&mut self) -> Option<&mut Folder> {
        let two = self.two();
        self.tabs[self.tab].sides.iter_mut().flatten().next().filter(|_| two)
    }

    pub fn pane(&self) -> Option<Pane> { self.two().then(|| Pane { right: self.tabs[self.tab].on == 1, on: true }) }

    pub fn other_view(&self) -> Option<View<'_>> {
        let f = self.other()?;
        Some(View {
            cwd: &f.cwd,
            entries: &f.entries,
            selected: &f.selected,
            scroll: f.scroll,
            sort: f.sort,
            hover: self.hover_other.as_ref(),
            edit: None,
            menu: None,
            mode: match model::page(&f.cwd) { None => self.mode, Some(model::Page::Pc) => ViewMode::Grid, Some(_) => ViewMode::List },
            more: More { pane: Some(Pane { right: self.tabs[self.tab].on == 0, on: false }), drop: self.drop_other.as_ref(), ..Default::default() },
            ..self.view()
        })
    }

    /// Whether this is over the folder that's not in use.
    pub fn in_other(&self, x: f32, y: f32) -> bool {
        self.other_view().is_some_and(|v| {
            let (cx, cy, cw, ch) = v.content_rect();
            x >= cx && x < cx + cw && y >= cy - ui::PANE_H && y < cy + ch
        })
    }

    fn put_away(&mut self) -> Folder {
        use std::mem::take;
        Folder {
            cwd: take(&mut self.cwd),
            all: take(&mut self.all),
            entries: take(&mut self.entries),
            back: take(&mut self.back),
            forward: take(&mut self.forward),
            selected: take(&mut self.selected),
            anchor: self.anchor.take(),
            scroll: self.scroll,
            dir_mtime: self.dir_mtime.take(),
            room: take(&mut self.room),
            sort: self.sort,
        }
    }

    fn take_out(&mut self, f: Folder) {
        self.cwd = f.cwd;
        self.all = f.all;
        self.entries = f.entries;
        self.back = f.back;
        self.forward = f.forward;
        self.selected = f.selected;
        self.anchor = f.anchor;
        self.scroll = f.scroll;
        self.dir_mtime = f.dir_mtime;
        self.room = f.room;
        self.sort = f.sort;
    }

    /// Ends what was being typed or drawn in the folder in use.
    fn let_go(&mut self) {
        match self.edit.as_ref().map(|e| &e.field) {
            Some(Field::Rename(_)) => self.commit_edit(),
            Some(_) => {
                self.edit = None;
                self.apply_filter();
            }
            None => {}
        }
        self.edit = None;
        self.path_selected = false;
        self.menu = None;
        self.band = None;
        self.hold = None;
        self.last_click = None;
        self.hover = None;
        self.hover_other = None;
    }

    /// Goes to a tab, and to one side of it.
    pub fn show(&mut self, tab: usize, side: usize) {
        if tab >= self.tabs.len() || (tab == self.tab && side == self.tabs[tab].on) { return }
        self.let_go();
        let f = self.put_away();
        let t = &mut self.tabs[self.tab];
        t.sides[t.on] = Some(f);
        self.tab = tab;
        let t = &mut self.tabs[tab];
        t.on = side.min(t.sides.len() - 1);
        let f = t.sides[t.on].take().unwrap_or_else(|| Folder::at(model::home(), SortBy::Name));
        self.take_out(f);
        // (it may be gone since)
        while model::page(&self.cwd).is_none() && !self.cwd.is_dir() && self.cwd.pop() {}
        self.linux = false;
        self.reload();
        let (hidden, names) = (self.show_hidden, self.names.clone());
        if let Some(o) = self.other_mut() { o.load(hidden, &names); }
        self.retitle();
    }

    pub fn show_tab(&mut self, tab: usize) {
        if let Some(t) = self.tabs.get(tab) { self.show(tab, t.on); }
    }

    /// The next or the one before, round and round.
    pub fn step_tab(&mut self, by: isize) {
        let n = self.tabs.len() as isize;
        self.show_tab((self.tab as isize + by).rem_euclid(n) as usize);
    }

    pub fn other_side(&mut self) {
        if self.two() { self.show(self.tab, 1 - self.tabs[self.tab].on); }
    }

    pub fn new_tab(&mut self, path: PathBuf, go: bool) {
        let at = self.tab + 1;
        self.tabs.insert(at, Tab::new(Some(Folder::at(path, self.sort))));
        if go { self.show_tab(at); }
        self.dirty = true;
    }

    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() { return }
        if self.tabs.len() == 1 {
            self.exit = true;
            return;
        }
        self.closed.push(if i == self.tab { self.cwd.clone() } else { self.tabs[i].sides[self.tabs[i].on].as_ref().map(|f| f.cwd.clone()).unwrap_or_else(model::home) });
        if i == self.tab { self.show_tab(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 }); }
        self.tabs.remove(i);
        if i < self.tab { self.tab -= 1; }
        self.dirty = true;
    }

    /// Two folders side by side, or one again (the one in use stays).
    pub fn split(&mut self) {
        if self.two() {
            self.tabs[self.tab] = Tab::new(None);
            self.hover_other = None;
        } else {
            self.open_beside(self.cwd.clone());
        }
        self.clamp_scroll();
        self.retitle();
    }

    /// Opens a folder on the other side, making one if there's none.
    pub fn open_beside(&mut self, path: PathBuf) {
        let (hidden, sort, names) = (self.show_hidden, self.sort, self.names.clone());
        match self.other_mut() {
            Some(o) => {
                let was = std::mem::replace(&mut o.cwd, path);
                if was != o.cwd { o.back.push(was); }
                o.forward.clear();
                o.selected.clear();
                o.scroll = 0.0;
                o.load(hidden, &names);
            }
            None => {
                let mut f = Folder::at(path, sort);
                f.load(hidden, &names);
                self.tabs[self.tab].sides.push(Some(f));
                debug_assert_eq!(self.tabs[self.tab].on, 0);
            }
        }
        self.clamp_scroll();
        self.retitle();
        self.dirty = true;
    }

    pub fn reload_both(&mut self) {
        self.reload();
        let (hidden, names) = (self.show_hidden, self.names.clone());
        if let Some(o) = self.other_mut() { o.load(hidden, &names); }
    }

    /// The other folder follows what other programs do in it too.
    pub fn look_at_other(&mut self) {
        let (hidden, names) = (self.show_hidden, self.names.clone());
        if let Some(o) = self.other_mut()
            && mtime(&o.cwd) != o.dir_mtime
        {
            o.load(hidden, &names);
            self.dirty = true;
        }
    }

    pub fn scroll_other(&mut self, by: f32) {
        let Some(v) = self.other_view() else { return };
        let most = (v.content_height() - v.content_rect().3).max(0.0);
        if let Some(o) = self.other_mut() { o.scroll = (o.scroll + by).clamp(0.0, most); }
        self.dirty = true;
    }

    /// The other folder again when it's a page: what's on it changes without its folder changing.
    pub fn load_other_page(&mut self) {
        let (hidden, names) = (self.show_hidden, self.names.clone());
        if let Some(o) = self.other_mut().filter(|o| model::page(&o.cwd).is_some()) { o.load(hidden, &names); }
    }

    pub fn tab_names(&self) -> Vec<String> {
        self.tabs.iter().map(|t| t.sides.iter().map(|s| self.names.title(s.as_ref().map_or(&self.cwd, |f| &f.cwd))).collect::<Vec<_>>().join(" and ")).collect()
    }

    pub fn retitle(&mut self) {
        let name = self.tab_names().swap_remove(self.tab);
        self.window.set_title(format!("{name} — Files"));
        self.dirty = true;
    }

    pub fn tab_click(&mut self, hit: Option<TabHit>, button: u32) {
        match (hit, button) {
            (Some(TabHit::Tab(i)), BTN_LEFT) => self.show_tab(i),
            (Some(TabHit::Close(i)), BTN_LEFT) | (Some(TabHit::Tab(i) | TabHit::Close(i)), BTN_MIDDLE) => self.close_tab(i),
            (Some(TabHit::New), BTN_LEFT) => self.new_tab(model::home(), true),
            _ => {}
        }
        self.dirty = true;
    }
}
