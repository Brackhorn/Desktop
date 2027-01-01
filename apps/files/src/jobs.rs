//! Copying and moving, with how far it is, how fast, and a way to stop it.

use std::{
    collections::VecDeque,
    fs, io::{self, Read, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}},
    time::Instant,
};

use brackhorn_ui::{Color, canvas::{Align, Canvas, Fonts, Symbol, Weight}, palette::AppPalette};
use smithay_client_toolkit::reexports::calloop::channel;

use crate::{App, model, undo::Done};

#[derive(Default)]
pub struct Progress {
    pub items: AtomicU64,
    pub total: AtomicU64,
    pub done: AtomicU64,
    pub stop: AtomicBool,
}

pub struct Job { progress: Arc<Progress>, cut: bool, start: Instant, shown: Instant }

pub type Waiting = VecDeque<(Vec<PathBuf>, PathBuf, bool)>;

fn stopped() -> io::Error { io::Error::new(io::ErrorKind::Interrupted, "stopped") }

fn count(path: &Path, p: &Progress) {
    let Ok(meta) = fs::symlink_metadata(path) else { return };
    if p.stop.load(Relaxed) { return }
    if meta.is_dir() {
        for e in fs::read_dir(path).into_iter().flatten().flatten() { count(&e.path(), p); }
    } else {
        p.items.fetch_add(1, Relaxed);
        if meta.is_file() { p.total.fetch_add(meta.len(), Relaxed); }
    }
}

/// One file or a whole folder. What was begun and not finished is taken away again when it's stopped or fails.
fn copy(from: &Path, to: &Path, p: &Progress) -> io::Result<()> {
    if p.stop.load(Relaxed) { return Err(stopped()) }
    let meta = fs::symlink_metadata(from)?;
    if meta.file_type().is_symlink() {
        return std::os::unix::fs::symlink(fs::read_link(from)?, to);
    }
    if meta.is_dir() {
        fs::create_dir(to)?;
        for e in fs::read_dir(from)? {
            let e = e?;
            copy(&e.path(), &to.join(e.file_name()), p)?;
        }
        // (last: a folder nobody may write in still gets its files)
        return fs::set_permissions(to, meta.permissions());
    }
    if !meta.is_file() { return Err(io::Error::other("it isn't a file that can be copied")) }
    let mut src = fs::File::open(from)?;
    let mut dst = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let r = (|| {
        let mut buf = vec![0u8; 1 << 20];
        loop {
            if p.stop.load(Relaxed) { return Err(stopped()) }
            let n = match src.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            };
            dst.write_all(&buf[..n])?;
            p.done.fetch_add(n as u64, Relaxed);
        }
        // (a drive that can't keep these isn't a reason to fail)
        let _ = dst.set_permissions(meta.permissions());
        if let Ok(t) = meta.modified() { let _ = dst.set_modified(t); }
        Ok(())
    })();
    if r.is_err() { let _ = fs::remove_file(to); }
    r
}

/// Copies or moves `paths` into `dest`: what is where now, and what went wrong.
pub fn run(paths: &[PathBuf], dest: &Path, cut: bool, p: &Progress) -> (Vec<(PathBuf, PathBuf)>, Result<(), String>) {
    let mut there = Vec::new();
    let named = |path: &Path| path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let device = |path: &Path| fs::symlink_metadata(path).map(|m| m.dev()).ok();
    for path in paths {
        if dest.starts_with(path) {
            return (there, Err(format!("{} can't go inside itself", named(path))));
        }
    }
    let same = |path: &Path| cut && device(path).is_some() && device(path) == device(dest);
    for path in paths.iter().filter(|path| !same(path)) { count(path, p); }
    let need = p.total.load(Relaxed);
    if let Some((free, _)) = model::room(dest).filter(|(free, _)| *free < need) {
        return (there, Err(format!("this needs {} and there's {} free", model::human_size(need), model::human_size(free))));
    }
    for path in paths {
        let Some(name) = path.file_name() else { continue };
        if cut && path.parent() == Some(dest) { continue }
        let to = model::unique_name(dest, &name.to_string_lossy());
        let r = if same(path) && fs::rename(path, &to).is_ok() {
            Ok(())
        } else {
            copy(path, &to, p)
                // (what it came from is still whole then, so half a copy is of no use)
                .inspect_err(|e| if e.kind() != io::ErrorKind::AlreadyExists { let _ = model::remove_recursive(&to); })
                .and_then(|()| if cut { model::remove_recursive(path) } else { Ok(()) })
        };
        if let Err(e) = r {
            return (there, Err(if e.kind() == io::ErrorKind::Interrupted { "stopped".into() } else { format!("{}: {e}", named(path)) }));
        }
        there.push((path.clone(), to));
    }
    (there, Ok(()))
}

/// "2.1 of 3.4 GB": both in the bigger one's unit.
fn so_far(done: u64, total: u64) -> String {
    let all = model::human_size(total);
    let unit = all.rsplit(' ').next().unwrap_or("B").to_string();
    let step = ["B", "KB", "MB", "GB", "TB"].iter().position(|u| *u == unit).unwrap_or(0) as i32;
    format!("{:.*} of {all}", usize::from(step > 0), done as f64 / 1024f64.powi(step))
}

fn left(seconds: f64) -> String {
    match seconds {
        s if s < 60.0 => format!("{} seconds left", s.ceil().max(1.0)),
        s if s < 90.0 * 60.0 => { let m = (s / 60.0).ceil(); format!("{m} minute{} left", if m == 1.0 { "" } else { "s" }) }
        s => format!("{:.1} hours left", s / 3600.0),
    }
}

pub const PANEL: (f32, f32) = (370.0, 92.0);

impl App {
    pub fn start_job(&mut self, paths: Vec<PathBuf>, dest: PathBuf, cut: bool) {
        if paths.is_empty() { return }
        if self.busy {
            self.waiting.push_back((paths, dest, cut));
            self.status = "It starts when the one before is done".into();
            self.dirty = true;
            return;
        }
        self.busy = true;
        self.status = format!("{} {} item{}…", if cut { "Moving" } else { "Copying" }, paths.len(), if paths.len() == 1 { "" } else { "s" });
        self.dirty = true;
        let progress = Arc::new(Progress::default());
        self.job = Some(Job { progress: progress.clone(), cut, start: Instant::now(), shown: Instant::now() });
        let (tx, rx) = channel::channel();
        let _ = self.loop_handle.insert_source(rx, move |event, _, app: &mut App| {
            let channel::Event::Msg((there, result)): channel::Event<(Vec<(PathBuf, PathBuf)>, Result<(), String>)> = event else { return };
            app.busy = false;
            app.job = None;
            on_the_bar(None);
            let new: Vec<PathBuf> = there.iter().map(|(_, to)| to.clone()).collect();
            app.history.did(if cut { Done::Moved(there) } else { Done::Made(new.clone()) });
            app.reload_both();
            // what came in is chosen, when it came here
            let came: std::collections::BTreeSet<usize> = app.entries.iter().enumerate().filter(|(_, e)| new.contains(&e.path)).map(|(i, _)| i).collect();
            if let Some(first) = came.first().copied() {
                app.selected = came;
                app.anchor = Some(first);
                app.ensure_visible(first);
                app.update_status();
            }
            if let Err(e) = result {
                app.status = if e == "stopped" { "Stopped. What was done already is still there, and Ctrl Z takes it back.".into() } else { format!("Couldn't {} everything: {e}", if cut { "move" } else { "copy" }) };
            }
            if let Some((paths, dest, cut)) = app.waiting.pop_front() { app.start_job(paths, dest, cut); }
        });
        std::thread::spawn(move || { let _ = tx.send(run(&paths, &dest, cut, &progress)); });
    }

    fn panel_rect(&self) -> Option<(f32, f32, f32, f32)> {
        // (a quick one is done before anybody could read it)
        self.job.as_ref().filter(|j| j.start.elapsed().as_millis() > 400)?;
        let (w, h) = PANEL;
        Some((self.width as f32 - w - 18.0, self.height as f32 - crate::ui::STATUS_H - h - 14.0, w, h))
    }

    /// Whether this is on the panel; its cross stops the work.
    pub fn panel_click(&mut self, x: f32, y: f32) -> bool {
        let Some((px, py, w, h)) = self.panel_rect() else { return false };
        if x < px || x >= px + w || y < py || y >= py + h { return false }
        if x >= px + w - 44.0 && y < py + 40.0 && let Some(j) = &self.job { j.progress.stop.store(true, Relaxed); }
        true
    }

    /// A picture every so often while it works.
    pub fn job_tick(&mut self) {
        if let Some(j) = self.job.as_mut().filter(|j| j.shown.elapsed().as_millis() >= 150) {
            j.shown = Instant::now();
            self.dirty = true;
            let (all, done) = (j.progress.total.load(Relaxed), j.progress.done.load(Relaxed));
            if all > 0 && j.start.elapsed().as_millis() > 400 { on_the_bar(Some(done as f32 / all as f32)); }
        }
    }

    pub fn draw_panel(&self, c: &mut Canvas) {
        let (Some((x, y, w, h)), Some(j)) = (self.panel_rect(), &self.job) else { return };
        draw_panel(c, &self.fonts, &self.palette, (x, y, w, h), j);
    }
}

/// Says on the bar how far it is; nothing when it's done. (Only the desktop listens, on its own line.)
fn on_the_bar(at: Option<f32>) {
    use std::io::Write;
    let (Some(dir), Ok(display)) = (std::env::var_os("XDG_RUNTIME_DIR"), std::env::var("WAYLAND_DISPLAY")) else { return };
    let name = display.rsplit('/').next().unwrap_or_default();
    let Ok(mut line) = std::os::unix::net::UnixStream::connect(PathBuf::from(dir).join(format!("brackhorn-{name}.settings"))) else { return };
    let _ = line.write_all(match at { Some(p) => format!("{{\"badge\":\"brackhorn-files\",\"progress\":{p:.3}}}\n"), None => "{\"badge\":\"brackhorn-files\"}\n".into() }.as_bytes());
}

fn draw_panel(c: &mut Canvas, f: &Fonts, p: &AppPalette, (x, y, w, h): (f32, f32, f32, f32), j: &Job) {
    let (items, total, done) = (j.progress.items.load(Relaxed), j.progress.total.load(Relaxed), j.progress.done.load(Relaxed));
    c.shadow(x, y, w, h, 12.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
    c.rounded_rect(x, y, w, h, 12.0, p.surface_container);
    c.rounded_rect_outline(x, y, w, h, 12.0, 1.0, p.outline_variant.with_alpha(0.6));
    let what = format!("{} {items} item{}", if j.cut { "Moving" } else { "Copying" }, if items == 1 { "" } else { "s" });
    c.text(f, &what, x + 18.0, y + 22.0, 14.0, Weight::Medium, Align::Start, p.on_surface);
    c.symbol(Symbol::Close, x + w - 24.0, y + 22.0, 14.0, p.on_surface);
    let at = if total == 0 { 0.0 } else { (done as f32 / total as f32).clamp(0.0, 1.0) };
    c.rounded_rect(x + 18.0, y + 42.0, w - 36.0, 6.0, 3.0, p.on_surface.with_alpha(0.2));
    c.rounded_rect(x + 18.0, y + 42.0, ((w - 36.0) * at).max(6.0), 6.0, 3.0, p.primary);
    let speed = done as f64 / j.start.elapsed().as_secs_f64().max(0.1);
    let says = if done == 0 { "Looking at what's in it".to_string() } else {
        format!("{}, {} a second, {}", so_far(done, total), model::human_size(speed as u64), left((total.saturating_sub(done)) as f64 / speed.max(1.0)))
    };
    c.text(f, &Canvas::ellipsize(f, &says, 12.0, Weight::Regular, w - 36.0), x + 18.0, y + 68.0, 12.0, Weight::Regular, Align::Start, p.on_surface_variant);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("brackhorn-job-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("from/in")).unwrap();
        fs::create_dir_all(d.join("to")).unwrap();
        fs::write(d.join("from/a"), vec![7u8; 3 << 20]).unwrap();
        fs::write(d.join("from/in/b"), "b").unwrap();
        std::os::unix::fs::symlink("a", d.join("from/link")).unwrap();
        d
    }

    #[test]
    fn a_folder_is_copied_whole_with_its_dates_and_links() {
        let d = dir("copy");
        let old = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        fs::File::options().write(true).open(d.join("from/a")).unwrap().set_modified(old).unwrap();
        let p = Progress::default();
        let (there, r) = run(&[d.join("from")], &d.join("to"), false, &p);
        r.unwrap();
        assert_eq!(there, [(d.join("from"), d.join("to/from"))]);
        assert_eq!(fs::metadata(d.join("to/from/a")).unwrap().modified().unwrap(), old);
        assert_eq!(fs::read_link(d.join("to/from/link")).unwrap(), PathBuf::from("a"));
        assert_eq!((p.items.load(Relaxed), p.done.load(Relaxed)), (3, (3 << 20) + 1));
        // again: beside it, never over it
        let (there, _) = run(&[d.join("from")], &d.join("to"), false, &Progress::default());
        assert_eq!(there[0].1, d.join("to/from (2)"));
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn stopping_leaves_nothing_half_done() {
        let d = dir("stop");
        let p = Progress::default();
        p.stop.store(true, Relaxed);
        let (there, r) = run(&[d.join("from")], &d.join("to"), false, &p);
        assert_eq!((there.len(), r), (0, Err("stopped".to_string())));
        assert_eq!(fs::read_dir(d.join("to")).unwrap().count(), 0);
        assert!(d.join("from/in/b").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn a_folder_never_goes_inside_itself() {
        let d = dir("itself");
        for cut in [true, false] {
            let (there, r) = run(&[d.join("from")], &d.join("from/in"), cut, &Progress::default());
            assert!(there.is_empty() && r.unwrap_err().contains("inside itself"));
        }
        assert!(d.join("from/a").exists());
        fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn how_far_and_how_long_are_said_plainly() {
        assert_eq!(so_far(2_254_857_830, 3_650_722_202), "2.1 of 3.4 GB");
        assert_eq!(so_far(10, 200), "10 of 200 B");
        assert_eq!(left(14.2), "15 seconds left");
        assert_eq!(left(59.0 * 60.0), "59 minutes left");
        assert_eq!(left(7200.0), "2.0 hours left");
    }
}
