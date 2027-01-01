//! What opens with the right mouse button on the bar and on the start menu's apps, and what each line of it does.

use serde_json::{Value, json};
use smithay::desktop::Window;

use crate::{
    config::{Edge, Names, Size},
    flyouts::Fly,
    shell::is_managed,
    start::Look,
    state::{Brackhorn, WindowMode, wstate},
    ui::{Hit, MenuAction, MenuRow, PowerAction},
};

/// What a line of a menu does, beyond starting and pinning apps.
#[derive(Debug, Clone, PartialEq)]
pub enum Doing {
    /// A page of Settings.
    Settings(&'static str),
    Run(String),
    AllWindows,
    ShowDesktop,
    SideBySide,
    Lock,
    Power(PowerAction),
    /// Something of the bar's own, by the name Settings uses for it.
    Bar(&'static str, Value),
    ToDesktop(Vec<usize>, usize),
    ToScreen(Vec<usize>, String),
    Half(usize, bool),
    OnTop(Vec<usize>, bool),
    MuteApp(Vec<u64>),
    Minimize(Vec<usize>),
    End(Vec<usize>),
    Output(String),
    Mute,
    Panel(Fly),
    Quiet(bool),
    Start(crate::start::Change),
    /// How the list of everything is ordered: by when it was used.
    ByUse(bool),
    Forget(Option<crate::start::LateOf>),
    Naming(usize, String),
    OpenFolder(String),
    /// The folder something is in.
    Beside(std::path::PathBuf),
    ClearNotes,
}

pub(crate) fn row(label: impl Into<String>, what: Doing) -> MenuRow { MenuRow::new(label, MenuAction::Do(what)) }

/// "super+e" as it's said: Win E.
fn said(keys: &str) -> String {
    keys.split('+').map(|k| match k {
        "super" => "Win".into(), "ctrl" => "Ctrl".into(), "alt" => "Alt".into(), "shift" => "Shift".into(), "Escape" => "Esc".into(), "Return" => "Enter".into(),
        k if k.chars().count() == 1 => k.to_uppercase(), k => k.replace('_', " "),
    }).collect::<Vec<String>>().join(" ")
}

/// Whether `pid` is `of`, or was started by it (a browser's sound comes from a helper of its own).
fn belongs(mut pid: i32, of: i32) -> bool {
    for _ in 0..8 {
        if pid == of { return true; }
        if pid <= 1 { return false; }
        let Some(up) = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| s.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()) else { return false };
        pid = up;
    }
    false
}

impl Brackhorn {
    fn keys_of(&self, id: &str) -> String {
        crate::shortcuts::SHORTCUTS.iter().find(|s| s.id == id).and_then(|s| crate::shortcuts::keys(s, &self.config).0.first().map(|k| said(k))).unwrap_or_default()
    }

    fn windows_of(&self, ids: &[usize]) -> Vec<Window> { self.window_list().into_iter().filter(|w| ids.contains(&w.id())).collect() }

    /// The program a window belongs to.
    fn pid_of(&self, w: &Window) -> Option<i32> {
        use smithay::reexports::wayland_server::Resource;
        let pid = match (w.toplevel(), w.x11_surface()) {
            (Some(t), _) => t.wl_surface().client()?.get_credentials(&self.display_handle).ok()?.pid,
            (_, Some(x)) => x.get_client_pid().ok().or_else(|| x.pid())? as i32,
            _ => return None,
        };
        (pid > 1 && pid != std::process::id() as i32).then_some(pid)
    }

    /// What of what's playing now comes from these windows, and whether all of it is quiet.
    fn playing_of(&self, ids: &[usize], name: &str) -> (Vec<u64>, bool) {
        let pids: Vec<i32> = self.windows_of(ids).iter().filter_map(|w| self.pid_of(w)).collect();
        let its: Vec<(u64, bool)> = self.playing_now().into_iter().filter(|p| p.pid.is_some_and(|p| pids.iter().any(|of| belongs(p, *of))) || p.name.eq_ignore_ascii_case(name)).map(|p| (p.id, p.muted)).collect();
        (its.iter().map(|p| p.0).collect(), !its.is_empty() && its.iter().all(|p| p.1))
    }

    fn start_rows(&self) -> Vec<MenuRow> {
        let mut out = vec![row("Settings", Doing::Settings("")).keys(self.keys_of("settings")), row("Task Manager", Doing::Run("brackhorn-monitor".into())).keys(self.keys_of("monitor")),
            row("Terminal", Doing::Run(self.config.terminal())), row("Files", Doing::Run(self.config.files())).keys(self.keys_of("files")), row("This PC", Doing::Run(format!("{} /", self.config.files()))),
            MenuRow::rule(), row("Updates", Doing::Settings("updates")), row("Apps", Doing::Settings("apps"))];
        if let Some(i) = self.ui.apps.iter().position(|a| a.name == "Disks" || a.id.ends_with("-disks")) { out.push(MenuRow::new("Disks", MenuAction::Launch(i))); }
        out.extend([MenuRow::rule(), row("Show the desktop", Doing::ShowDesktop).keys(self.keys_of("desktop")), MenuRow::rule(), row("Lock", Doing::Lock).keys(self.keys_of("lock")),
            row("Sleep", Doing::Power(PowerAction::Suspend)), row("Restart", Doing::Power(PowerAction::Reboot)), row("Turn off", Doing::Power(PowerAction::Shutdown))]);
        out
    }

    fn bar_rows(&self) -> Vec<MenuRow> {
        let b = &self.config.bar;
        // (Eleven's bar has its own shape: what it has no place for isn't asked)
        let eleven = self.ui.eleven();
        let on = |label: &str, what: &'static str, is: bool| row(label, Doing::Bar(what, json!(!is))).tick(is);
        let mut shown = vec![on("Search box", "bar-search", b.search)];
        if !eleven {
            shown.extend([on("All windows button", "bar-windows", b.windows), row("Names beside the icons", Doing::Bar("bar-names", json!(if b.names == Names::Never { "open" } else { "never" }))).tick(b.names != Names::Never), on("CPU and memory", "bar-meters", b.meters)]);
        }
        shown.extend([on("Seconds on the clock", "bar-seconds", b.seconds), on("Bell", "bar-bell", b.bell)]);
        // (with a touchscreen it's always there)
        if !self.ui.touched { shown.push(on("Keyboard button", "bar-keyboard", b.keyboard)); }
        if !eleven { shown.push(on("Edge that shows the desktop", "bar-end", b.end)); }
        let edges = [("Bottom", "bottom", Edge::Bottom), ("Top", "top", Edge::Top), ("Left", "left", Edge::Left), ("Right", "right", Edge::Right)].map(|(t, v, e)| row(t, Doing::Bar("bar-edge", json!(v))).tick(b.edge == e));
        let look = self.config.start.look;
        let looks = [("Lumen", "lumen", Look::Lumen), ("Eleven", "eleven", Look::Eleven), ("Glass", "glass", Look::Glass)].map(|(t, v, l)| row(t, Doing::Bar("start-look", json!(v))).tick(look == l));
        let mut out = vec![MenuRow::more("What’s on the bar", shown), MenuRow::more("Where the bar is", edges.into()), MenuRow::more("How Start looks", looks.into()), MenuRow::rule()];
        if !eleven { out.push(on("Icons in the middle", "bar-middle", b.middle)); }
        out.extend([row("Small bar", Doing::Bar("bar-size", json!(if b.size == Size::Small { "normal" } else { "small" }))).tick(b.size == Size::Small),
            on("Hide it by itself", "bar-hide", b.hide), on("Lock the bar", "bar-lock", b.lock), MenuRow::rule(),
            row("Show all windows", Doing::AllWindows).keys(self.keys_of("windows")), row("Show the desktop", Doing::ShowDesktop).keys(self.keys_of("desktop")), row("Put windows side by side", Doing::SideBySide), MenuRow::rule(),
            row("Task Manager", Doing::Run("brackhorn-monitor".into())), row("Bar settings", Doing::Settings("bar"))]);
        out
    }

    fn sound_rows(&self) -> Vec<MenuRow> {
        let (list, now) = self.outputs_now();
        let mut out = vec![MenuRow::heading("Play on")];
        out.extend(list.iter().take(8).map(|(id, name)| row(name, Doing::Output(id.clone())).tick(*id == now)));
        if list.is_empty() { out.push(row("Looking…", Doing::Mute).can(false)); }
        let muted = self.ui.volume.is_some_and(|v| v.1);
        out.extend([MenuRow::rule(), row(if muted { "Play sound again" } else { "Mute" }, Doing::Mute), row("Volume of each app", Doing::Panel(Fly::Sound { outputs: false })), row("Sound settings", Doing::Settings("sound"))]);
        out
    }

    fn app_rows(&self, item: &crate::ui::BarItem) -> Vec<MenuRow> {
        let mut out = Vec::new();
        let app = item.app.map(|a| &self.ui.apps[a]);
        if let Some(a) = app.filter(|a| !a.can.is_empty()) {
            out.push(MenuRow::heading("This app can"));
            out.extend(a.can.iter().take(6).map(|(name, exec)| row(name, Doing::Run(exec.clone()))));
            out.push(MenuRow::rule());
        }
        let n = item.windows.len();
        if let (Some(i), Some(a)) = (item.app, app) {
            let open = MenuRow::new(if n > 0 { "New window" } else { "Open" }, MenuAction::Launch(i));
            out.push(if n > 0 { open.keys("Middle click") } else { open });
            out.push(if self.ui.is_pinned_taskbar(&a.id) { MenuRow::new("Unpin from the bar", MenuAction::UnpinTaskbar(a.id.clone())) } else { MenuRow::new("Pin to the bar", MenuAction::PinTaskbar(a.id.clone())) });
        }
        let windows = self.windows_of(&item.windows);
        let Some(lead) = windows.iter().find(|w| matches!(item.hit, Hit::Task(id) if id == w.id())).or(windows.first()) else { return out };
        let ids = item.windows.clone();
        if !out.is_empty() { out.push(MenuRow::rule()); }
        let (at, on) = (self.workspace_of(lead).unwrap_or(self.active_ws), self.output_for_window(lead).map(|o| o.name()));
        out.push(MenuRow::more("Move to desktop", (0..self.workspaces.len()).map(|i| row(format!("Desktop {}", i + 1), Doing::ToDesktop(ids.clone(), i)).tick(i == at)).collect()));
        if self.outputs.len() > 1 {
            let name = |o: &smithay::output::Output| { let p = o.physical_properties(); let m = p.model.trim().to_string(); if m.is_empty() || m == "Unknown" { o.name() } else { format!("{m} ({})", o.name()) } };
            out.push(MenuRow::more("Move to screen", self.outputs.iter().map(|o| row(name(o), Doing::ToScreen(ids.clone(), o.name())).tick(Some(o.name()) == on)).collect()));
        }
        out.push(MenuRow::more("Put side by side", vec![row("Left half", Doing::Half(lead.id(), false)), row("Right half", Doing::Half(lead.id(), true))]));
        let top = wstate(lead).on_top.get();
        let keep = row("Keep on top", Doing::OnTop(ids.clone(), !top));
        out.push(if top { keep.tick(true) } else { keep });
        let (playing, muted) = self.playing_of(&ids, app.map_or("", |a| a.name.as_str()));
        out.push(row(if muted { "Play its sound again" } else { "Mute this app" }, Doing::MuteApp(playing.clone())).can(!playing.is_empty()));
        out.push(row("Minimize", Doing::Minimize(ids.clone())).can(!item.all_minimized));
        out.push(MenuRow::rule());
        out.push(MenuRow::new(if n > 1 { format!("Close all {n} windows") } else { "Close the window".into() }, MenuAction::CloseWindows(ids.clone())));
        out.push(row("End it now", Doing::End(ids)).danger().can(self.pid_of(lead).is_some()));
        out
    }

    /// What opens for this part of the bar or of the start menu: its heading, its lines.
    fn rows_for(&mut self, hit: &Hit) -> Option<(String, Vec<MenuRow>)> {
        let none = String::new();
        Some(match hit {
            Hit::LauncherButton => (none, self.start_rows()),
            Hit::BarEmpty | Hit::Search | Hit::Sky | Hit::TaskView | Hit::Meters | Hit::DeskEnd => (none, self.bar_rows()),
            Hit::Quick => (none, vec![row("Show networks", Doing::Panel(Fly::Wifi { asks: None, scroll: 0 })), row("Show devices", Doing::Panel(Fly::Bluetooth)), row("Volume of each app", Doing::Panel(Fly::Sound { outputs: false })), MenuRow::rule(), row("Network settings", Doing::Settings("network")), row("Sound settings", Doing::Settings("sound"))]),
            Hit::Volume => (none, self.sound_rows()),
            Hit::Network => (none, vec![row("Show networks", Doing::Panel(Fly::Wifi { asks: None, scroll: 0 })), row("Network settings", Doing::Settings("network"))]),
            Hit::Bluetooth => (none, vec![row("Show devices", Doing::Panel(Fly::Bluetooth)), row("Bluetooth settings", Doing::Settings("bluetooth"))]),
            Hit::Status => (none, vec![row("Show the battery", Doing::Panel(Fly::Battery)), row("Power settings", Doing::Settings("system"))]),
            Hit::Clock => (none, vec![row("Show the calendar", Doing::Panel(Fly::Calendar { month: 0 })), row("Seconds on the clock", Doing::Bar("bar-seconds", json!(!self.config.bar.seconds))).tick(self.config.bar.seconds), row("Time settings", Doing::Settings("time"))]),
            Hit::Bell => (none, vec![row("Quiet", Doing::Quiet(!self.config.comfort.quiet)).tick(self.config.comfort.quiet), row("Clear all", Doing::ClearNotes).can(!self.ui.notes.is_empty()), row("Notification settings", Doing::Settings("notices"))]),
            Hit::Keyboard => (none, vec![row("Keyboard settings", Doing::Settings("access"))]),
            Hit::Task(_) | Hit::Pinned(_) => {
                let output = self.output_under(self.pointer.current_location())?;
                let info = self.ui_info(&output);
                let item = self.ui.bar_items(&info).into_iter().find(|i| &i.hit == hit)?;
                (none, self.app_rows(&item))
            }
            Hit::Start(spot) => (none, self.start_spot_rows(spot)),
            _ => return None,
        })
    }

    /// Opens what belongs to this place. False when nothing does.
    pub(crate) fn open_context_menu(&mut self, hit: &Hit) -> bool {
        let Some(output) = self.output_under(self.pointer.current_location()) else { return false };
        let Some(geo) = self.output_geometry(&output) else { return false };
        let local = (self.pointer.current_location() - geo.loc.to_f64()).to_i32_round();
        if let Hit::Tray(index) = hit {
            self.ui.close_all();
            self.fly_close();
            if let (Some(item), Some(events)) = (self.ui.tray_items.get(*index).cloned(), self.tray_events.clone()) {
                let (at, _) = self.ui.bar_menu_anchor(geo, local);
                item.open_menu(local.x, local.y, (at.x, at.y), events);
            }
            self.queue_redraw_all();
            return true;
        }
        let Some((title, rows)) = self.rows_for(hit).filter(|r| !r.1.is_empty()) else { return false };
        let in_start = matches!(hit, Hit::Start(_));
        let (anchor, up) = if in_start { (local, false) } else { self.ui.close_all(); self.fly_close(); self.ui.bar_menu_anchor(geo, local) };
        self.ui.show_menu(anchor, up, title, rows, Some(hit.clone()));
        // (what plays and where is looked for while it's open)
        if matches!(hit, Hit::Volume | Hit::Task(_)) { self.look_at_sound(); }
        self.queue_redraw_all();
        true
    }

    /// Something a menu shows has changed while it's open.
    pub(crate) fn refresh_menu(&mut self) {
        let Some(hit) = self.ui.context_menu.as_ref().and_then(|m| m.of.clone()) else { return };
        if let Some((_, rows)) = self.rows_for(&hit) { self.ui.renew_menu(rows); }
    }

    /// A line of the menu that was pressed: opens what's behind it, or does it.
    pub(crate) fn menu_pressed(&mut self, i: usize, more: bool) {
        let Some(menu) = self.ui.context_menu.as_mut() else { return };
        let row = if more { menu.more.and_then(|m| menu.rows.get(m)).and_then(|r| r.more.get(i)) } else { menu.rows.get(i) };
        let Some(row) = row.filter(|r| r.usable()).cloned() else { return };
        if !row.more.is_empty() { menu.more = Some(i); self.ui.measure_more(); self.ui.mark_dirty(); return; }
        self.ui.context_menu = None;
        if let Some(action) = row.action { self.menu_action(action); }
        self.ui.mark_dirty();
    }

    /// Keys while a menu is open: arrows, Enter, Escape. True when it was for the menu.
    pub(crate) fn menu_key(&mut self, sym: smithay::input::keyboard::Keysym) -> bool {
        use smithay::input::keyboard::Keysym as K;
        let Some(menu) = self.ui.context_menu.as_ref() else { return false };
        let (at, more) = match menu.keyed.as_ref().or(self.ui.hover.as_ref()) { Some(Hit::MenuItem(i)) => (Some(*i), false), Some(Hit::MenuMore(i)) => (Some(*i), true), _ => (None, false) };
        let rows: Vec<bool> = if more { menu.more.and_then(|m| menu.rows.get(m)).map(|r| r.more.iter().map(MenuRow::usable).collect()).unwrap_or_default() } else { menu.rows.iter().map(MenuRow::usable).collect() };
        let parent = menu.more;
        let hit = |i: usize| Some(if more { Hit::MenuMore(i) } else { Hit::MenuItem(i) });
        match sym {
            K::Down | K::Up => if let Some(i) = next(&rows, at, sym == K::Down) { self.menu_at(hit(i), if more { parent } else { None }); },
            K::Right if !more => if let Some(i) = at.filter(|i| menu.rows.get(*i).is_some_and(|r| !r.more.is_empty())) {
                let first = menu.rows[i].more.iter().position(MenuRow::usable);
                self.menu_at(first.map(Hit::MenuMore), Some(i));
            },
            K::Left if more => self.menu_at(parent.map(Hit::MenuItem), None),
            K::Escape if more => self.menu_at(parent.map(Hit::MenuItem), None),
            K::Escape => self.ui.context_menu = None,
            K::Return | K::KP_Enter | K::space => if let Some(i) = at { self.menu_pressed(i, more); if self.ui.context_menu.as_ref().is_some_and(|m| m.more == Some(i)) && !more { self.menu_key(K::Right); } },
            _ => return true,
        }
        self.ui.mark_dirty();
        self.queue_redraw_all();
        true
    }

    fn menu_at(&mut self, at: Option<Hit>, more: Option<usize>) {
        if let Some(m) = self.ui.context_menu.as_mut() { (m.keyed, m.more) = (at, more); }
        self.ui.measure_more();
    }

    pub(crate) fn do_from_menu(&mut self, what: Doing) {
        match what {
            Doing::Settings(page) => { self.ui.close_all(); if page.is_empty() { self.open_settings_app(); } else { crate::session::spawn(&format!("brackhorn-settings {page}")); } }
            Doing::Run(cmd) => { self.ui.close_all(); crate::session::spawn(&cmd); }
            Doing::Start(what) => self.start_change(what),
            Doing::ByUse(on) => { self.config.start.by_use = on; self.config.save(); self.ui.set_start(self.config.start.clone()); }
            Doing::Forget(what) => { crate::start::forget(what.as_ref()); self.ui.launcher.late.retain(|l| what.as_ref().is_some_and(|w| l.what != *w)); self.ui.launcher.touch(); }
            Doing::Naming(g, name) => { self.ui.launcher.edit = true; self.ui.launcher.start_naming(g, name); }
            Doing::OpenFolder(name) => self.ui.launcher.open_folder(Some(name)),
            Doing::Beside(path) => { self.ui.close_all(); if let Some(dir) = path.parent() { crate::session::spawn(&format!("{} {}", self.config.files(), crate::start_press::quoted(dir))); } }
            Doing::AllWindows => self.overview_toggle(),
            Doing::ShowDesktop => self.show_desktop(),
            Doing::SideBySide => self.side_by_side(),
            Doing::Lock => self.lock_screen(),
            Doing::Power(what) => self.power_action(what),
            Doing::Bar(what, value) => if let Some(Err(why)) = self.set_personal(what, &value) { tracing::warn!(what, "the bar: {why}"); },
            Doing::ToDesktop(ids, to) => for w in self.windows_of(&ids) { self.move_window_to_workspace(&w, to); },
            Doing::ToScreen(ids, name) => if let Some(o) = self.outputs.iter().find(|o| o.name() == name).cloned() {
                for w in self.windows_of(&ids) {
                    let mode = wstate(&w).mode.get();
                    if mode == WindowMode::Floating { self.move_window_to_output(&w, &o); } else { self.set_window_mode_on_output(&w, mode, &o); }
                }
            },
            Doing::Half(id, right) => for w in self.windows_of(&[id]) { self.activate_window(&w); self.set_window_mode(&w, if right { WindowMode::TiledRight } else { WindowMode::TiledLeft }); },
            Doing::OnTop(ids, on) => for w in self.windows_of(&ids) { self.keep_on_top(&w, on); },
            Doing::MuteApp(ids) => self.mute_apps(&ids),
            Doing::Minimize(ids) => for w in self.windows_of(&ids) { self.minimize_window(&w); },
            Doing::End(ids) => {
                let mut pids: Vec<i32> = self.windows_of(&ids).iter().filter_map(|w| self.pid_of(w)).collect();
                pids.sort_unstable();
                pids.dedup();
                for pid in pids { tracing::info!(pid, "ended from the bar"); crate::session::spawn(&format!("kill -KILL {pid}")); }
            }
            Doing::Output(name) => self.play_on(name),
            Doing::Mute => self.toggle_mute(),
            Doing::Panel(fly) => self.fly_toggle(fly),
            Doing::Quiet(on) => { self.config.comfort.quiet = on; self.config.save(); }
            Doing::ClearNotes => self.clear_notes(),
        }
    }

    /// Everything on this desktop out of the way, and back again.
    pub(crate) fn show_desktop(&mut self) {
        let here: Vec<Window> = self.space().elements().filter(|w| is_managed(w)).cloned().collect();
        if here.is_empty() {
            let back = std::mem::take(&mut self.put_away);
            for w in back { if self.minimized.iter().any(|(_, m)| *m == w) { self.unminimize_window(&w); } }
        } else {
            self.put_away = here.clone();
            for w in &here { self.minimize_window(w); }
        }
        self.queue_redraw_all();
    }
}

/// The next line that can be used, going round.
fn next(rows: &[bool], at: Option<usize>, down: bool) -> Option<usize> {
    let n = rows.len();
    let from = at.unwrap_or(if down { n.wrapping_sub(1) } else { 0 });
    (1..=n).map(|k| if down { (from + k) % n } else { (from + n - k % n) % n }).find(|i| rows[*i])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_said_as_on_the_keyboard() {
        assert_eq!(said("super+i"), "Win I");
        assert_eq!(said("ctrl+shift+Escape"), "Ctrl Shift Esc");
        assert_eq!(said("super+Tab"), "Win Tab");
    }

    #[test]
    fn the_arrows_skip_what_cant_be_used_and_go_round() {
        let rows = [false, true, false, true];
        assert_eq!(next(&rows, None, true), Some(1));
        assert_eq!(next(&rows, Some(1), true), Some(3));
        assert_eq!(next(&rows, Some(3), true), Some(1));
        assert_eq!(next(&rows, Some(1), false), Some(3));
        assert_eq!(next(&rows, None, false), Some(3));
        assert_eq!(next(&[false, false], None, true), None);
        assert_eq!(next(&[], None, true), None);
    }

    #[test]
    fn a_helper_belongs_to_who_started_it() {
        let me = std::process::id() as i32;
        let up: i32 = std::fs::read_to_string("/proc/self/stat").unwrap().rsplit_once(')').unwrap().1.split_whitespace().nth(1).unwrap().parse().unwrap();
        assert!(belongs(me, me) && belongs(me, up));
        assert!(!belongs(1, me) && !belongs(up, me));
    }
}
