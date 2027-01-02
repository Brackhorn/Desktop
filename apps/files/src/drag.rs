//! Dragging files: onto a folder, a place at the side, the other folder, another tab or another program, and from those in here.

use super::*;
use brackhorn_app::tabs;
use brackhorn_ui::canvas::{Align, Weight};
use smithay_client_toolkit::data_device_manager::data_source::DragSource;
use std::os::unix::fs::MetadataExt;

/// An item held down, that may become a drag.
pub struct Hold {
    pub item: usize,
    pub x: f32,
    pub y: f32,
    /// It was one of several chosen: let go without a drag, it alone is.
    pub alone: bool,
}

pub struct Drag {
    source: DragSource,
    icon: wl_surface::WlSurface,
    pub paths: Vec<PathBuf>,
    said: String,
}

/// Where something would go, and what's lit up for it.
struct Target { dest: PathBuf, hit: Hit, other: bool, trash: bool }

/// Room round the label so it's beside the pointer, not under it.
const OFF: f32 = 18.0;

pub fn uri_paths(text: &str) -> Vec<PathBuf> {
    text.lines().filter_map(|l| l.trim().strip_prefix("file://")).map(|p| PathBuf::from(percent_decode(p.strip_prefix("localhost").unwrap_or(p)))).collect()
}

/// Moved when it stays on the same drive, copied to another one; Ctrl copies and Shift moves whatever it is.
fn moves(paths: &[PathBuf], dest: &Path, ctrl: bool, shift: bool) -> bool {
    let device = |p: &Path| std::fs::metadata(p).map(|m| m.dev()).ok();
    if ctrl { return false }
    if shift { return true }
    let to = device(dest);
    to.is_some() && paths.iter().all(|p| device(p.parent().unwrap_or(p)) == to)
}

impl App {
    pub fn start_drag(&mut self, qh: &QueueHandle<Self>) {
        let hold = self.hold.take().map(|h| h.item);
        if self.in_trash_tree() || model::page(&self.cwd).is_some() { return }
        let paths = self.selection_paths();
        let held = self.entries.iter().enumerate().find(|(i, _)| self.selected.contains(i) && self.view().hit(self.pointer_pos.0 as f32, self.pointer_pos.1 as f32) == Some(Hit::Item(*i))).map(|x| x.0).or(hold);
        if let Some(d) = self.desk.as_mut() { d.held = held; }
        let Some(device) = self.data_device.as_ref().filter(|_| !paths.is_empty() || self.desk.is_some()) else { return };
        let source = self.data_devices.create_drag_and_drop_source(qh, ["text/uri-list", "text/plain;charset=utf-8", "text/plain"], DndAction::Copy | DndAction::Move);
        let icon = self.compositor.create_surface(qh);
        source.start_drag(device, self.window.wl_surface(), Some(&icon), self.last_serial);
        self.last_click = None;
        self.drag = Some(Drag { source, icon, paths, said: String::new() });
        self.say_drag(None);
    }

    pub fn is_drag(&self, source: &WlDataSource) -> bool { self.drag.as_ref().is_some_and(|d| d.source.inner() == source) }

    pub fn end_drag(&mut self) {
        if let Some(d) = self.drag.take() { d.icon.destroy(); }
        self.drop = None;
        self.drop_other = None;
        self.dirty = true;
    }

    fn target(&self, x: f32, y: f32, paths: &[PathBuf]) -> Option<Target> {
        if self.desk_moves(x, y) { return None }
        let other = self.in_other(x, y);
        let (hit, entries, cwd) = if other {
            let f = self.other()?;
            (self.other_view()?.hit(x, y).unwrap_or(Hit::Empty), &f.entries, &f.cwd)
        } else {
            (self.view().hit(x, y).or_else(|| (x >= ui::SIDEBAR_W && y >= ui::TOOLBAR_H).then_some(Hit::Empty))?, &self.entries, &self.cwd)
        };
        let trash = model::trash_dir().join("files");
        let (dest, hit) = match hit {
            Hit::Side(i) | Hit::Eject(i) => (self.side.get(i).filter(|s| s.net.is_none())?.path.clone(), Hit::Side(i)),
            Hit::Item(i) if entries.get(i).is_some_and(|e| e.is_dir && !paths.contains(&e.path)) => (entries[i].path.clone(), Hit::Item(i)),
            Hit::Item(_) | Hit::Empty | Hit::Header(_) => (cwd.clone(), Hit::Empty),
            _ => return None,
        };
        if dest.starts_with(&trash) { return Some(Target { trash: true, dest, hit, other }) }
        // (a page of places only has names: nothing goes in it)
        if model::page(&dest).is_some() || paths.iter().any(|p| dest.starts_with(p)) { return None }
        // (back where it came from is nothing, unless a copy is asked for)
        if !self.modifiers.ctrl && paths.iter().all(|p| p.parent() == Some(dest.as_path())) { return None }
        Some(Target { dest, hit, other, trash: false })
    }

    fn say_drag(&mut self, target: Option<&Target>) {
        let Some(d) = &self.drag else { return };
        let n = match d.paths.as_slice() {
            [one] => one.file_name().unwrap_or_default().to_string_lossy().into_owned(),
            [] => "Icon".into(),
            many => format!("{} items", many.len()),
        };
        let said = match target {
            None => n,
            Some(t) if t.trash => format!("Move {n} to Trash"),
            Some(t) => {
                let to = if t.dest == model::home() { "Home".into() } else { t.dest.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_else(|| "This PC".into()) };
                format!("{} {n} to {to}", if moves(&d.paths, &t.dest, self.modifiers.ctrl, self.modifiers.shift) { "Move" } else { "Copy" })
            }
        };
        if said == d.said { return }
        let scale = self.scale.factor().ceil().max(1.0) as i32;
        let label = Canvas::ellipsize(&self.fonts, &said, 13.0, Weight::Regular, 380.0);
        let w = (Canvas::text_width(&self.fonts, &label, 13.0, Weight::Regular) + 52.0).ceil();
        let mut c = Canvas::new(w + OFF + 2.0, 40.0 + OFF + 2.0, scale as f32);
        let p = &self.palette;
        c.rounded_rect(OFF, OFF, w, 40.0, 10.0, p.surface_container);
        c.rounded_rect_outline(OFF, OFF, w, 40.0, 10.0, 1.0, if target.is_some() { p.primary } else { p.outline_variant });
        let folder = d.paths.first().is_some_and(|p| p.is_dir());
        c.symbol(if folder { Symbol::Folder } else { Symbol::Document }, OFF + 20.0, OFF + 20.0, 18.0, if folder { ui::FOLDER_FRONT } else { p.on_surface });
        c.text(&self.fonts, &label, OFF + 38.0, OFF + 20.0, 13.0, Weight::Regular, Align::Start, p.on_surface);
        let (pw, ph) = c.physical_size();
        let format = if self.use_abgr { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };
        let Ok((buffer, out)) = self.pool.create_buffer(pw, ph, pw * 4, format) else { return };
        let src = c.pixmap.data();
        if self.use_abgr { out[..src.len()].copy_from_slice(src); } else {
            for (d, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) { d.copy_from_slice(&[s[2], s[1], s[0], s[3]]); }
        }
        d.icon.set_buffer_scale(scale);
        d.icon.damage_buffer(0, 0, pw, ph);
        let _ = buffer.attach_to(&d.icon);
        d.icon.commit();
        if let Some(d) = self.drag.as_mut() { d.said = said; }
    }

    fn offer(&self) -> Option<DragOffer> { self.data_device.as_ref().and_then(|d| d.data().drag_offer()) }

    /// Something dragged is over the window.
    pub fn drag_over(&mut self, x: f64, y: f64, on_tabs: bool) {
        let Some(offer) = self.offer() else { return };
        let files = offer.with_mime_types(|m| m.iter().any(|x| x == "text/uri-list"));
        let ours: Vec<PathBuf> = self.drag.as_ref().map(|d| d.paths.clone()).unwrap_or_default();
        let (x, y) = (x as f32, y as f32);
        if on_tabs {
            // held over a tab: it opens, and the files can go in there
            if let Some(tabs::TabHit::Tab(i) | tabs::TabHit::Close(i)) = tabs::hit(tabs::strip_width(self.width as f32), self.tabs.len(), x, y) { self.show_tab(i); }
            offer.accept_mime_type(offer.serial, None);
            return;
        }
        self.pointer_pos = (x as f64, y as f64);
        if self.desk_moves(x, y) {
            offer.accept_mime_type(offer.serial, Some("text/uri-list".into()));
            offer.set_actions(DndAction::Copy | DndAction::Move, DndAction::Move);
            if self.drop.take().is_some() { self.dirty = true; }
            self.say_drag(None);
            return;
        }
        let t = if files { self.target(x, y, &ours) } else { None };
        offer.accept_mime_type(offer.serial, t.is_some().then(|| "text/uri-list".to_string()));
        let action = match &t {
            None => DndAction::None,
            Some(t) if t.trash || (!ours.is_empty() && moves(&ours, &t.dest, self.modifiers.ctrl, self.modifiers.shift)) => DndAction::Move,
            Some(_) => DndAction::Copy,
        };
        // (a program that only lets its files be moved is asked for that)
        offer.set_actions(if t.is_some() { DndAction::Copy | DndAction::Move } else { DndAction::None }, action);
        let lit = t.as_ref().map(|t| (t.hit.clone(), t.other));
        let (here, there) = match lit { Some((h, false)) => (Some(h), None), Some((h, true)) => (None, Some(h)), None => (None, None) };
        if (&here, &there) != (&self.drop, &self.drop_other) {
            self.drop = here;
            self.drop_other = there;
            self.dirty = true;
        }
        self.say_drag(t.as_ref());
    }

    pub fn drag_left(&mut self) {
        self.drop = None;
        self.drop_other = None;
        self.say_drag(None);
        self.dirty = true;
    }

    pub fn dropped(&mut self) {
        let Some(offer) = self.offer() else { return };
        let (x, y) = (self.pointer_pos.0 as f32, self.pointer_pos.1 as f32);
        self.drop = None;
        self.drop_other = None;
        self.dirty = true;
        if self.desk_moves(x, y) {
            offer.finish();
            offer.destroy();
            self.desk_put(x, y);
            return;
        }
        if let Some(paths) = self.drag.as_ref().map(|d| d.paths.clone()) {
            let t = self.target(x, y, &paths);
            // (finishing what nothing was accepted for is a mistake the desktop ends a program for)
            if t.is_some() { offer.finish(); }
            offer.destroy();
            if let Some(t) = t { self.put(paths, t); }
            return;
        }
        let Some(t) = self.target(x, y, &[]) else { offer.destroy(); return };
        let Ok(pipe) = offer.receive("text/uri-list".into()) else { offer.destroy(); return };
        let mut data = Vec::new();
        let mut target = Some(t);
        let _ = self.loop_handle.insert_source(pipe, move |_, file, app| {
            let mut buf = [0u8; 4096];
            // Safety: the pipe stays open until we return PostAction::Remove.
            match unsafe { file.get_mut() }.read(&mut buf) {
                Ok(n) if n > 0 => { data.extend_from_slice(&buf[..n]); PostAction::Continue }
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted) => PostAction::Continue,
                _ => {
                    offer.finish();
                    offer.destroy();
                    let paths = uri_paths(&String::from_utf8_lossy(&data));
                    if let Some(t) = target.take() { app.put(paths, t); }
                    PostAction::Remove
                }
            }
        });
    }

    fn put(&mut self, paths: Vec<PathBuf>, t: Target) {
        if paths.is_empty() { return }
        if t.trash {
            let mut gone = Vec::new();
            for p in &paths { if let Ok(is) = model::trash(p) { gone.push((p.clone(), is)); } }
            let failed = paths.len() - gone.len();
            self.history.did(Done::Trashed(gone));
            self.reload_both();
            if failed > 0 { self.status = format!("{failed} item(s) couldn't be moved to the trash"); }
            return;
        }
        let cut = moves(&paths, &t.dest, self.modifiers.ctrl, self.modifiers.shift);
        self.start_job(paths, t.dest, cut);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_moves_on_the_same_drive_and_keys_decide_otherwise() {
        let d = std::env::temp_dir().join(format!("brackhorn-drag-{}", std::process::id()));
        std::fs::create_dir_all(d.join("b")).unwrap();
        std::fs::write(d.join("a"), "").unwrap();
        let a = [d.join("a")];
        assert!(moves(&a, &d.join("b"), false, false));
        assert!(!moves(&a, &d.join("b"), true, false));
        assert!(!moves(&a, Path::new("/proc"), false, false));
        assert!(moves(&a, Path::new("/proc"), false, true));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn what_another_program_hands_over_is_read() {
        assert_eq!(uri_paths("# list\r\nfile:///a%20b\r\nfile://localhost/c\r\nhttps://x.y\r\n"), [PathBuf::from("/a b"), "/c".into()]);
    }
}
