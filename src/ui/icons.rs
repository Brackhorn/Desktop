//! Icon theme lookup and rasterisation (SVG via resvg, PNG via tiny-skia).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use resvg::{tiny_skia::Pixmap, usvg};

use super::apps::data_dirs;

type Warmed = Vec<((String, u32), Option<Pixmap>)>;

pub struct IconLoader {
    theme: Option<String>,
    incoming: Option<std::sync::mpsc::Receiver<Warmed>>,
    themes: Vec<String>,
    roots: Vec<PathBuf>,
    cache: HashMap<(String, u32), Option<Pixmap>>,
    path_cache: HashMap<String, Option<PathBuf>>,
}

const SUBDIRS: &[&str] = &[
    "scalable/apps",
    "apps/scalable",
    "512x512/apps",
    "256x256/apps",
    "apps/256",
    "128x128/apps",
    "apps/128",
    "96x96/apps",
    "apps/96",
    "64x64/apps",
    "apps/64",
    "48x48/apps",
    "apps/48",
    "32x32/apps",
    "apps/32",
    "scalable/places",
    "places/64",
    "48x48/places",
    "scalable/devices",
    "devices/64",
];

/// Where themes keep monochrome icons, the kind a desktop shows in its tray.
const SYMBOLIC_SUBDIRS: &[&str] = &[
    "symbolic/status",
    "symbolic/apps",
    "symbolic/devices",
    "symbolic/actions",
    "scalable/status",
    "scalable/apps",
    "status/22",
    "status/symbolic",
    "22x22/status",
    "apps/22",
    "22x22/apps",
    "status/16",
    "16x16/status",
    "apps/16",
    "16x16/apps",
    "24x24/status",
    "24x24/apps",
];

/// Names apps and themes give the monochrome version of a tray icon, most
/// specific first (`foo-symbolic`, Breeze's `foo-panel`/`foo_tray_mono`, ...).
pub fn symbolic_names(base: &str) -> Vec<String> {
    if base.is_empty() || base.contains('/') {
        return Vec::new();
    }
    if base.ends_with("-symbolic") || base.ends_with("_mono") || base.ends_with("-mono") {
        return vec![base.to_string()];
    }
    ["-tray-symbolic", "-panel-symbolic", "-symbolic", "_tray_mono", "-tray-mono", "-mono", "-panel"]
        .iter()
        .map(|suffix| format!("{base}{suffix}"))
        .collect()
}

impl IconLoader {
    pub fn new(theme: Option<&str>) -> Self {
        let mut themes = Vec::new();
        if let Some(t) = theme {
            themes.push(t.to_string());
        }
        for t in ["breeze-dark", "breeze", "Papirus-Dark", "Papirus", "Adwaita", "hicolor"] {
            if !themes.iter().any(|x| x == t) {
                themes.push(t.to_string());
            }
        }
        let mut roots = vec![crate::config::home().join(".icons")];
        roots.extend(data_dirs().into_iter().map(|d| d.join("icons")));
        IconLoader {
            theme: theme.map(str::to_string),
            incoming: None,
            themes,
            roots,
            cache: HashMap::new(),
            path_cache: HashMap::new(),
        }
    }

    fn find(&mut self, name: &str) -> Option<PathBuf> {
        if let Some(hit) = self.path_cache.get(name) {
            return hit.clone();
        }
        let result = self.find_uncached(name);
        self.path_cache.insert(name.to_string(), result.clone());
        result
    }

    fn find_uncached(&self, name: &str) -> Option<PathBuf> {
        if let Some(symbolic) = name.strip_prefix("symbolic:") {
            return self.find_in(symbolic, SYMBOLIC_SUBDIRS);
        }
        let p = Path::new(name);
        if p.is_absolute() {
            return p.exists().then(|| p.to_path_buf());
        }
        self.find_in(name, SUBDIRS).or_else(|| {
            data_dirs().into_iter().flat_map(|dir| {
                ["svg", "png"].map(|ext| dir.join("pixmaps").join(format!("{name}.{ext}")))
            }).find(|candidate| candidate.is_file())
        })
    }

    fn find_in(&self, name: &str, subdirs: &[&str]) -> Option<PathBuf> {
        for theme in &self.themes {
            for root in &self.roots {
                let base = root.join(theme);
                if !base.is_dir() {
                    continue;
                }
                for sub in subdirs {
                    for ext in ["svg", "png"] {
                        let candidate = base.join(sub).join(format!("{name}.{ext}"));
                        if candidate.is_file() {
                            return Some(candidate);
                        }
                    }
                }
            }
        }
        None
    }

    /// The first monochrome icon found for any of `names`, rasterised to `px`.
    /// An icon file path is checked for a `-symbolic` sibling next to it, the way
    /// apps that ship their own tray icons lay them out.
    pub fn get_symbolic(&mut self, names: &[String], px: u32) -> Option<Pixmap> {
        for name in names {
            let path = Path::new(name);
            let key = if path.is_absolute() {
                let cache_key = format!("sibling:{name}");
                let found = match self.path_cache.get(&cache_key) {
                    Some(hit) => hit.clone(),
                    None => {
                        let (Some(dir), Some(stem)) = (path.parent(), path.file_stem().and_then(|s| s.to_str())) else { continue };
                        let found = symbolic_names(stem).into_iter()
                            .flat_map(|n| ["svg", "png"].map(|ext| dir.join(format!("{n}.{ext}"))))
                            .find(|candidate| candidate.is_file());
                        self.path_cache.insert(cache_key, found.clone());
                        found
                    }
                };
                match found {
                    Some(found) => found.to_string_lossy().into_owned(),
                    None => continue,
                }
            } else {
                format!("symbolic:{name}")
            };
            if let Some(icon) = self.get(&key, px) {
                return Some(icon.clone());
            }
        }
        None
    }

    /// Rasterises `wanted` icons on a background thread so the first time a
    /// menu shows them doesn't stall a frame.
    pub fn warm(&mut self, wanted: Vec<(String, u32)>) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.incoming = Some(rx);
        let theme = self.theme.clone();
        std::thread::Builder::new()
            .name("icon-warmup".into())
            .spawn(move || {
                let mut loader = IconLoader::new(theme.as_deref());
                let mut batch = Vec::new();
                for (name, px) in wanted {
                    let pm = loader.get(&name, px).cloned();
                    batch.push(((name, px), pm));
                    if batch.len() >= 16 && tx.send(std::mem::take(&mut batch)).is_err() {
                        return;
                    }
                }
                let _ = tx.send(batch);
            })
            .ok();
    }

    fn drain_warmed(&mut self) {
        let Some(rx) = &self.incoming else { return };
        while let Ok(batch) = rx.try_recv() {
            for (key, pm) in batch {
                self.cache.entry(key).or_insert(pm);
            }
        }
    }

    pub(crate) fn install(&mut self, name: &str, images: Vec<(u32, Pixmap)>) {
        for (px, image) in images {
            self.cache.insert((name.to_string(), px), Some(image));
        }
    }

    /// Returns the icon rasterised to `px`×`px` physical pixels.
    pub fn get(&mut self, name: &str, px: u32) -> Option<&Pixmap> {
        self.drain_warmed();
        let key = (name.to_string(), px);
        if !self.cache.contains_key(&key) {
            let pixmap = if let Some(builtin) = name.strip_prefix("brackhorn:") {
                builtin_icon(builtin, px)
            } else {
                self.find(name).and_then(|path| rasterize(&path, px))
            };
            self.cache.insert(key.clone(), pixmap);
        }
        self.cache.get(&key).and_then(|p| p.as_ref())
    }

    /// One that `get` made already.
    pub fn seen(&self, name: &str, px: u32) -> Option<Pixmap> { self.cache.get(&(name.to_string(), px)).cloned().flatten() }
}

/// A picture made of lines and shapes, as big as it fits in the middle.
fn draw_svg(data: &[u8], px: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(px, px)?;
    let tree = usvg::Tree::from_data(data, &usvg::Options::default()).ok()?;
    let size = tree.size();
    let s = px as f32 / size.width().max(size.height());
    let dx = (px as f32 - size.width() * s) / 2.0;
    let dy = (px as f32 - size.height() * s) / 2.0;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_row(s, 0.0, 0.0, s, dx, dy),
        &mut out.as_mut(),
    );
    Some(out)
}

pub(crate) fn rasterize(path: &Path, px: u32) -> Option<Pixmap> {
    let data = std::fs::read(path).ok()?;
    if path.extension().and_then(|e| e.to_str()) == Some("svg") { return draw_svg(&data, px); }
    let mut out = Pixmap::new(px, px)?;
    {
        let src = if path.extension().and_then(|e| e.to_str()) == Some("png") {
            Pixmap::decode_png(&data).ok()?
        } else {
            let rgba = image::load_from_memory(&data).ok()?.to_rgba8();
            let mut pm = Pixmap::new(rgba.width(), rgba.height())?;
            for (out, pixel) in pm.data_mut().chunks_exact_mut(4).zip(rgba.pixels()) {
                let a = u16::from(pixel[3]);
                out.copy_from_slice(&[(u16::from(pixel[0]) * a / 255) as u8,
                    (u16::from(pixel[1]) * a / 255) as u8, (u16::from(pixel[2]) * a / 255) as u8, pixel[3]]);
            }
            pm
        };
        // Exact area-average resample: every source pixel contributes by its
        // coverage, so big downscales (256px PNG -> 36px at 150%) stay smooth.
        let s = px as f32 / src.width().max(src.height()) as f32;
        let (w, h) = (((src.width() as f32 * s).round() as u32).clamp(1, px), ((src.height() as f32 * s).round() as u32).clamp(1, px));
        let scaled = area_resize(&src, w, h)?;
        out.draw_pixmap(
            ((px - w) / 2) as i32,
            ((px - h) / 2) as i32,
            scaled.as_ref(),
            &resvg::tiny_skia::PixmapPaint { quality: resvg::tiny_skia::FilterQuality::Nearest, ..Default::default() },
            resvg::tiny_skia::Transform::identity(),
            None,
        );
    }
    Some(out)
}

/// Resizes a premultiplied pixmap with a box filter that weights each source
/// pixel by how much of it falls inside the destination pixel. Upscales blend linearly.
fn area_resize(src: &Pixmap, w: u32, h: u32) -> Option<Pixmap> {
    let (sw, sh) = (src.width() as usize, src.height() as usize);
    if (sw, sh) == (w as usize, h as usize) {
        return Some(src.clone());
    }
    // Per-axis (source index, weight) lists for each destination index.
    fn spans(src_len: usize, dst_len: usize) -> Vec<Vec<(usize, f32)>> {
        let ratio = src_len as f32 / dst_len as f32;
        (0..dst_len).map(|d| {
            let (a, b) = (d as f32 * ratio, (d as f32 + 1.0) * ratio);
            if ratio <= 1.0 {
                // Upscale: linear blend of the two nearest source pixels.
                let c = ((a + b) / 2.0 - 0.5).clamp(0.0, (src_len - 1) as f32);
                let i = c.floor() as usize;
                let f = c - i as f32;
                return if i + 1 < src_len && f > 0.0 { vec![(i, 1.0 - f), (i + 1, f)] } else { vec![(i, 1.0)] };
            }
            let mut v = Vec::new();
            let mut i = a.floor() as usize;
            while (i as f32) < b && i < src_len {
                let cov = (b.min(i as f32 + 1.0) - a.max(i as f32)).max(0.0);
                if cov > 0.0 { v.push((i, cov / ratio)); }
                i += 1;
            }
            v
        }).collect()
    }
    let (xs, ys) = (spans(sw, w as usize), spans(sh, h as usize));
    let mut out = Pixmap::new(w, h)?;
    let s = src.data();
    let d = out.data_mut();
    for (y, yspan) in ys.iter().enumerate() {
        for (x, xspan) in xs.iter().enumerate() {
            let mut acc = [0f32; 4];
            for &(sy, wy) in yspan {
                let row = sy * sw * 4;
                for &(sx, wx) in xspan {
                    let k = wx * wy;
                    let o = row + sx * 4;
                    for c in 0..4 { acc[c] += s[o + c] as f32 * k; }
                }
            }
            let o = (y * w as usize + x) * 4;
            let a = acc[3].round().clamp(0.0, 255.0);
            d[o + 3] = a as u8;
            // Keep premultiplied invariant (colour <= alpha).
            for c in 0..3 { d[o + c] = acc[c].round().clamp(0.0, a) as u8; }
        }
    }
    Some(out)
}

/// A picture for every app of ours, Lumen's own and the others, by what the app is called in its id.
const OURS: [(&str, &str); 82] = [
    ("3d", include_str!("../../assets/icons/3d.svg")),
    ("accessibility", include_str!("../../assets/icons/accessibility.svg")),
    ("ai", include_str!("../../assets/icons/ai.svg")),
    ("ai-command-center", include_str!("../../assets/icons/ai-command-center.svg")),
    ("archives", include_str!("../../assets/icons/archives.svg")),
    ("beat-maker", include_str!("../../assets/icons/beat-maker.svg")),
    ("benchmark", include_str!("../../assets/icons/benchmark.svg")),
    ("bluetooth", include_str!("../../assets/icons/bluetooth.svg")),
    ("bottles", include_str!("../../assets/icons/bottles.svg")),
    ("browser", include_str!("../../assets/icons/browser.svg")),
    ("cadence", include_str!("../../assets/icons/cadence.svg")),
    ("calculator", include_str!("../../assets/icons/calculator.svg")),
    ("calendar", include_str!("../../assets/icons/calendar.svg")),
    ("camera", include_str!("../../assets/icons/camera.svg")),
    ("cleanup", include_str!("../../assets/icons/cleanup.svg")),
    ("clock", include_str!("../../assets/icons/clock.svg")),
    ("cloud", include_str!("../../assets/icons/cloud.svg")),
    ("connect", include_str!("../../assets/icons/connect.svg")),
    ("contacts", include_str!("../../assets/icons/contacts.svg")),
    ("controller-lab", include_str!("../../assets/icons/controller-lab.svg")),
    ("cooler-screen", include_str!("../../assets/icons/cooler-screen.svg")),
    ("disk-usage", include_str!("../../assets/icons/disk-usage.svg")),
    ("disks", include_str!("../../assets/icons/disks.svg")),
    ("documents", include_str!("../../assets/icons/documents.svg")),
    ("emoji", include_str!("../../assets/icons/emoji.svg")),
    ("family", include_str!("../../assets/icons/family.svg")),
    ("files", include_str!("../../assets/icons/files.svg")),
    ("fonts", include_str!("../../assets/icons/fonts.svg")),
    ("forge", include_str!("../../assets/icons/forge.svg")),
    ("g15", include_str!("../../assets/icons/g15.svg")),
    ("game-fixer", include_str!("../../assets/icons/game-fixer.svg")),
    ("gamestore", include_str!("../../assets/icons/gamestore.svg")),
    ("helper", include_str!("../../assets/icons/helper.svg")),
    ("home", include_str!("../../assets/icons/home.svg")),
    ("imagine", include_str!("../../assets/icons/imagine.svg")),
    ("lights", include_str!("../../assets/icons/lights.svg")),
    ("listen", include_str!("../../assets/icons/listen.svg")),
    ("logs", include_str!("../../assets/icons/logs.svg")),
    ("maps", include_str!("../../assets/icons/maps.svg")),
    ("memory", include_str!("../../assets/icons/memory.svg")),
    ("mods", include_str!("../../assets/icons/mods.svg")),
    ("monitor", include_str!("../../assets/icons/monitor.svg")),
    ("mouse", include_str!("../../assets/icons/mouse.svg")),
    ("music", include_str!("../../assets/icons/music.svg")),
    ("nearby", include_str!("../../assets/icons/nearby.svg")),
    ("network", include_str!("../../assets/icons/network.svg")),
    ("notepad", include_str!("../../assets/icons/notepad.svg")),
    ("notes", include_str!("../../assets/icons/notes.svg")),
    ("overlay", include_str!("../../assets/icons/overlay.svg")),
    ("paint", include_str!("../../assets/icons/paint.svg")),
    ("passwords", include_str!("../../assets/icons/passwords.svg")),
    ("pc-remote-play", include_str!("../../assets/icons/pc-remote-play.svg")),
    ("printers", include_str!("../../assets/icons/printers.svg")),
    ("programs", include_str!("../../assets/icons/programs.svg")),
    ("proton-manager", include_str!("../../assets/icons/proton-manager.svg")),
    ("reader", include_str!("../../assets/icons/reader.svg")),
    ("recorder", include_str!("../../assets/icons/recorder.svg")),
    ("reliability", include_str!("../../assets/icons/reliability.svg")),
    ("remap", include_str!("../../assets/icons/remap.svg")),
    ("restore", include_str!("../../assets/icons/restore.svg")),
    ("retro", include_str!("../../assets/icons/retro.svg")),
    ("retro-to-steam", include_str!("../../assets/icons/retro-to-steam.svg")),
    ("saves", include_str!("../../assets/icons/saves.svg")),
    ("screenshot", include_str!("../../assets/icons/screenshot.svg")),
    ("send-to-tv", include_str!("../../assets/icons/send-to-tv.svg")),
    ("server", include_str!("../../assets/icons/server.svg")),
    ("settings", include_str!("../../assets/icons/settings.svg")),
    ("sheets", include_str!("../../assets/icons/sheets.svg")),
    ("shield", include_str!("../../assets/icons/shield.svg")),
    ("slides", include_str!("../../assets/icons/slides.svg")),
    ("store", include_str!("../../assets/icons/store.svg")),
    ("studio", include_str!("../../assets/icons/studio.svg")),
    ("system-info", include_str!("../../assets/icons/system-info.svg")),
    ("terminal", include_str!("../../assets/icons/terminal.svg")),
    ("theater", include_str!("../../assets/icons/theater.svg")),
    ("trivet", include_str!("../../assets/icons/trivet.svg")),
    ("usb-maker", include_str!("../../assets/icons/usb-maker.svg")),
    ("videos", include_str!("../../assets/icons/videos.svg")),
    ("viewer", include_str!("../../assets/icons/viewer.svg")),
    ("weather", include_str!("../../assets/icons/weather.svg")),
    ("welcome", include_str!("../../assets/icons/welcome.svg")),
    ("write", include_str!("../../assets/icons/write.svg")),
];

/// Which of them an app's id stands for.
pub fn our_picture(id: &str) -> Option<&'static str> {
    let ours = ["hearth-store-part-hearth-", "hearth-store-", "hearth-", "brackhorn-"].into_iter().find_map(|p| id.strip_prefix(p).filter(|r| !r.is_empty()))?;
    let name = ours.strip_suffix("-app").unwrap_or(ours);
    // (the ones that do the same, or have another name inside)
    let name = match name {
        "command-center" => "ai-command-center", "tasks" | "resmon" | "task-manager" => "monitor", "photos" => "viewer", "player" => "videos", "text" => "notepad",
        "capture" => "screenshot", "system-restore" => "restore", "share" => "nearby", "join" | "games" => "gamestore", "link" => "connect", "calendar-app" => "calendar", "picker" => "files",
        other => other,
    };
    OURS.iter().find(|o| o.0 == name).map(|o| o.0)
}

fn builtin_icon(name: &str, px: u32) -> Option<Pixmap> {
    let name = our_picture(name).unwrap_or(name);
    let (_, svg) = OURS.iter().find(|o| o.0 == name)?;
    draw_svg(svg.as_bytes(), px)
}

#[cfg(test)]
mod our_pictures {
    use super::*;

    #[test]
    fn every_app_of_ours_has_one_and_each_is_its_own() {
        let mut seen = std::collections::HashMap::new();
        for (name, _) in OURS {
            for px in [16, 24, 48] {
                let p = builtin_icon(name, px).unwrap_or_else(|| panic!("{name} doesn't draw"));
                let solid = p.pixels().iter().filter(|c| c.alpha() > 200).count();
                assert!(solid * 10 > (px * px) as usize * 7, "{name} is mostly empty at {px}");
                if px == 48 && let Some(other) = seen.insert(p.data().to_vec(), name) { panic!("{name} and {other} look the same"); }
            }
        }
    }

    #[test]
    fn an_apps_id_says_which() {
        assert_eq!(our_picture("brackhorn-files"), Some("files"));
        assert_eq!(our_picture("hearth-notes"), Some("notes"));
        assert_eq!(our_picture("hearth-store-part-hearth-forge-app"), Some("forge"));
        assert_eq!(our_picture("hearth-store-command-center"), Some("ai-command-center"));
        assert_eq!(our_picture("hearth-g15-app"), Some("g15"));
        assert_eq!(our_picture("org.example.Files"), None);
        assert_eq!(our_picture("steam"), None);
    }
}
