//! What the start menu's parts do when they're pressed, and what opens with the right button on them.

use std::path::Path;

use smithay::utils::{Logical, Point};

use crate::{
    menus::{Doing, row},
    start::{self, Change, LateOf, known_by},
    state::Brackhorn,
    ui::{Hit, MenuAction, MenuRow, Spot, launcher::{Found, Place}},
};

const LEFT: u32 = 0x110;

pub fn quoted(path: &Path) -> String { format!("'{}'", path.to_string_lossy().replace('\'', "'\\''")) }

/// The Store, when it's here: the program, as the Store's own updates put it or as the system has it.
fn store() -> Option<&'static str> {
    ["/usr/libexec/hearth/apps/hearth-store-app", "/usr/libexec/brackhorn/apps/brackhorn-store-app"].into_iter().find(|p| Path::new(p).is_file())
}

/// What the Store calls an app by its menu entry: its page, and how it's asked to remove it. None for what the system brought itself.
fn in_store(id: &str, flatpak: bool) -> Option<(String, String)> {
    if flatpak { let page = format!("--page {}", quoted(Path::new(&format!("flatpak:{id}")))); return Some((page.clone(), page)); }
    let name = ["hearth-store-part-", "hearth-store-"].iter().find_map(|p| id.strip_prefix(p))?;
    Some((format!("--page {}", quoted(Path::new(&format!("app:{name}")))), format!("--show {}", quoted(Path::new(&format!("uninstall:{name}"))))))
}

fn is_flatpak(id: &str) -> bool {
    let at = format!("flatpak/exports/share/applications/{id}.desktop");
    Path::new("/var/lib").join(&at).exists() || crate::config::home().join(".local/share").join(at).exists()
}

impl Brackhorn {
    pub(crate) fn start_clicked(&mut self, spot: Spot, button: u32) {
        if button != LEFT { return; }
        // A name that was being typed is kept by pressing anywhere else.
        if let Some(what) = self.ui.launcher.take_name() { self.start_change(what); }
        if self.ui.launcher.edit && let Some(tile) = self.ui.spot_tile(&spot) { self.ui.launcher.hold(known_by(&tile).to_string()); return; }
        self.start_pressed(spot);
    }

    /// A tile that was held is let go: it goes where it is now.
    pub(crate) fn start_released(&mut self, pos: Point<f64, Logical>) {
        let Some(held) = self.ui.launcher.let_go() else { return };
        self.queue_redraw_all();
        let Some(output) = self.output_under(pos) else { return };
        let Some(geo) = self.output_geometry(&output) else { return };
        match self.ui.launcher_hit(geo, pos) {
            Hit::Start(s @ (Spot::Tile(..) | Spot::Off(..))) => {
                let s = if let Spot::Off(g, t) = s { Spot::Tile(g, t) } else { s };
                if let Some(on) = self.ui.spot_tile(&s).filter(|t| known_by(t) != held) { self.start_change(Change::Before(held, known_by(&on).to_string())); }
            }
            Hit::Start(Spot::Name(g)) => self.start_change(Change::Group(held, Some(g))),
            Hit::Start(Spot::AddGroup) => self.start_change(Change::Group(held, None)),
            _ => {}
        }
    }

    pub(crate) fn start_change(&mut self, what: Change) {
        let mut groups = self.ui.groups();
        start::change(&mut groups, what);
        self.config.start.groups = groups;
        self.config.save();
        self.ui.set_start(self.config.start.clone());
        self.queue_redraw_all();
    }

    fn open_path(&mut self, path: &Path) {
        self.ui.close_all();
        // (through Files, which knows what opens what and says it when nothing does)
        crate::session::spawn(&if path.is_dir() { format!("{} {}", self.config.files(), quoted(path)) } else { format!("xdg-open {}", quoted(path)) });
    }

    pub(crate) fn start_pressed(&mut self, spot: Spot) {
        if let Some(app) = self.ui.spot_app(&spot).and_then(|i| self.ui.apps.get(i).cloned()) {
            self.ui.close_all();
            self.launch_app(&app);
            return;
        }
        match spot {
            Spot::Place(i) => match self.ui.launcher.place(i) {
                Some(Place::Folder(None)) => { self.ui.close_all(); crate::session::spawn(&self.config.files()); }
                Some(Place::Folder(Some(dir))) => self.open_path(&dir),
                Some(Place::Computer) => self.open_path(Path::new("/")),
                Some(Place::Settings) => { self.ui.close_all(); self.open_settings_app(); }
                Some(Place::Page(page)) => { self.ui.close_all(); crate::session::spawn(&format!("brackhorn-settings {page}")); }
                Some(Place::App(id)) => if let Some(app) = self.ui.app_by_id(&id).and_then(|i| self.ui.apps.get(i).cloned()) { self.ui.close_all(); self.launch_app(&app); },
                None => {}
            },
            Spot::Power => self.toggle_power_menu(),
            Spot::ShutDown => { self.ui.close_all(); self.power_action(crate::ui::PowerAction::Shutdown); }
            Spot::Person => { self.ui.close_all(); crate::session::spawn("brackhorn-settings accounts"); }
            Spot::Everything => { let on = !self.ui.launcher.everything_shown(); self.ui.launcher.show_everything(on); }
            Spot::Jump(of) => { self.open_context_menu(&Hit::Start(*of)); }
            Spot::Tile(..) => if let Some(t) = self.ui.spot_tile(&spot).filter(|t| t.is_folder()) { self.ui.launcher.open_folder(Some(t.folder)); },
            Spot::Off(g, t) => if let Some(t) = self.ui.spot_tile(&Spot::Tile(g, t)) { self.start_change(Change::Off(known_by(&t).to_string())); },
            Spot::Name(g) => if let Some(group) = self.ui.groups().get(g) { self.ui.launcher.start_naming(g, group.name.clone()); },
            Spot::AddGroup => self.start_change(Change::Add),
            Spot::Edit => { self.ui.launcher.edit = !self.ui.launcher.edit; self.ui.launcher.touch(); }
            Spot::Back => self.ui.launcher.back(),
            Spot::Sort => { self.open_context_menu(&Hit::Start(Spot::Sort)); }
            Spot::More => self.ui.launcher.show_all_late(),
            Spot::Late(i) => if let Some(LateOf::File(f)) = self.ui.launcher.late.get(i).map(|l| l.what.clone()) { self.open_path(&f); },
            Spot::Found(i) => match self.ui.launcher.found.get(i).cloned() {
                Some(Found::Sum(is)) => { self.copy_words(&is); self.ui.close_all(); }
                Some(Found::Page(n)) => { self.ui.close_all(); crate::session::spawn(&format!("brackhorn-settings {}", start::PAGES[n].0)); }
                Some(Found::File(f)) => self.open_path(&f),
                _ => {}
            },
            Spot::Song(what) => self.song_do(what),
            Spot::Search | Spot::App(_) | Spot::New(_) | Spot::Inside(_) => {}
        }
        self.ui.mark_dirty();
        self.queue_redraw_all();
    }

    pub(crate) fn start_spot_rows(&self, spot: &Spot) -> Vec<MenuRow> {
        let change = |label: &str, what: Change| row(label, Doing::Start(what));
        match spot {
            Spot::Sort => { let by = self.config.start.by_use; return vec![row("A to Z", Doing::ByUse(false)).tick(!by), row("Used last", Doing::ByUse(true)).tick(by)]; }
            Spot::Jump(of) => return self.start_spot_rows(of),
            Spot::Place(_) | Spot::Search | Spot::Power | Spot::ShutDown | Spot::Person | Spot::Everything | Spot::Back | Spot::More | Spot::Song(_) | Spot::AddGroup | Spot::Edit => return Vec::new(),
            Spot::Name(g) => return self.ui.groups().get(*g).map(|x| vec![row("Give it another name", Doing::Naming(*g, x.name.clone()))]).unwrap_or_default(),
            _ => {}
        }
        let groups = self.ui.groups();
        let to_groups = |what: &str| {
            let mut all: Vec<MenuRow> = groups.iter().enumerate().map(|(i, g)| change(&g.name, Change::Group(what.into(), Some(i))).tick(g.tiles.iter().any(|t| known_by(t) == what))).collect();
            all.push(MenuRow::rule());
            all.push(change("New group", Change::Group(what.into(), None)));
            MenuRow::more("Move it to", all)
        };
        let sizes = |what: &str, wide: bool| MenuRow::more("Size", vec![change("Normal", Change::Wide(what.into(), false)).tick(!wide), change("Wide", Change::Wide(what.into(), true)).tick(wide)]);
        if let Some(t) = self.ui.spot_tile(spot).filter(|t| t.is_folder()) {
            let name = t.folder.clone();
            return vec![row("Open", Doing::OpenFolder(name.clone())), MenuRow::rule(), sizes(&name, t.wide), to_groups(&name), change("Take the folder apart", Change::Apart(name.clone())), MenuRow::rule(), change("Take it off Start", Change::Off(name))];
        }
        let late = if let Spot::Late(i) = spot { self.ui.launcher.late.get(*i).map(|l| l.what.clone()) } else { None };
        let off_list = |what: LateOf| [MenuRow::rule(), row("Take it off this list", Doing::Forget(Some(what))), row("Clear the whole list", Doing::Forget(None))];
        let file = match (&late, spot) {
            (Some(LateOf::File(f)), _) => Some(f.clone()),
            (_, Spot::Found(i)) => match self.ui.launcher.found.get(*i) { Some(Found::File(f)) => Some(f.clone()), _ => None },
            _ => None,
        };
        if let Some(f) = file {
            let mut out = vec![row("Open", Doing::Run(format!("xdg-open {}", quoted(&f)))), row("Show it in its folder", Doing::Beside(f))];
            if let Some(what) = late { out.extend(off_list(what)); }
            return out;
        }
        let Some(i) = self.ui.spot_app(spot) else { return Vec::new() };
        let a = &self.ui.apps[i];
        let id = || a.id.clone();
        let mut out = vec![MenuRow::new("Open", MenuAction::Launch(i))];
        // (a window can't be another person's here: what runs in the Terminal can be the admin's)
        let admin = if a.id == "brackhorn-terminal" { Some("sudo -i".to_string()) } else { a.terminal.then(|| format!("sudo {}", a.exec)) };
        if let Some(cmd) = admin { out.push(row("Open as admin", Doing::Run(format!("{} -e {cmd}", self.config.terminal())))); }
        out.extend(a.can.iter().take(5).map(|(name, exec)| row(name, Doing::Run(exec.clone()))));
        out.push(MenuRow::rule());
        out.push(if self.ui.is_pinned_taskbar(&a.id) { MenuRow::new("Unpin from the bar", MenuAction::UnpinTaskbar(id())) } else { MenuRow::new("Pin to the bar", MenuAction::PinTaskbar(id())) });
        let tile = groups.iter().flat_map(|g| &g.tiles).find(|t| t.app == a.id);
        let inside = groups.iter().flat_map(|g| &g.tiles).find(|t| t.holds.contains(&a.id)).map(|t| t.folder.clone());
        if tile.is_none() && inside.is_none() { out.push(change("Pin to Start", Change::On(id()))); } else {
            out.push(change("Take it off Start", Change::Off(id())));
            if let Some(t) = tile { out.extend([sizes(&a.id, t.wide), to_groups(&a.id)]); }
            let mut folders: Vec<MenuRow> = groups.iter().flat_map(|g| &g.tiles).filter(|t| t.is_folder()).map(|t| change(&t.folder, Change::Fold(id(), Some(t.folder.clone()))).tick(Some(&t.folder) == inside.as_ref())).collect();
            if !folders.is_empty() { folders.push(MenuRow::rule()); }
            folders.push(change("New folder", Change::Fold(id(), None)));
            out.push(MenuRow::more("Put it in a folder", folders));
            if inside.is_some() { out.push(change("Out of the folder", Change::Unfold(id()))); }
        }
        out.extend([MenuRow::rule(), row("What it may use", Doing::Settings("privacy"))]);
        if let Some(store) = store() {
            // (what came with the system isn't in the Store and can't be removed)
            let at = in_store(&a.id, is_flatpak(&a.id));
            let (page, remove) = at.clone().unwrap_or_default();
            out.push(row("See it in the Store", Doing::Run(format!("{store} {page}"))).can(at.is_some()));
            out.push(row("Remove", Doing::Run(format!("{store} {remove}"))).danger().can(at.is_some()));
        }
        if let Some(what) = late { out.extend(off_list(what)); }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_came_from_the_store_is_in_it() {
        assert_eq!(in_store("brackhorn-files", false), None);
        assert_eq!(in_store("hearth-store-part-hearth-forge-app", false).unwrap(), ("--page 'app:hearth-forge-app'".into(), "--show 'uninstall:hearth-forge-app'".into()));
        assert_eq!(in_store("org.gimp.GIMP", true).unwrap().0, "--page 'flatpak:org.gimp.GIMP'");
        assert_eq!(quoted(Path::new("/h/Kit's trip")), "'/h/Kit'\\''s trip'");
    }
}
