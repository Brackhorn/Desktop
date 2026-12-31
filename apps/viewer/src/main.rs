//! Brackhorn Photos: an image and PDF viewer with smooth zoom and pan, and changing photos.

mod edit;
mod facts;

use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, BTN_RIGHT, Canvas, Ctx, Fonts, KeyEvent, Keysym, Placement, Pointer, Symbol, Weight};
use edit::{Edits, Grip};
use image::{ImageDecoder, ImageEncoder, RgbaImage};
use tiny_skia::Pixmap;

const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jpe", "jfif", "png", "webp", "gif", "bmp", "tif", "tiff", "ico", "tga", "qoi", "hdr", "pnm", "pbm",
    "pgm", "ppm", "dds", "svg", "svgz", "avif", "heic", "heif", "jxl",
];

fn ext(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).unwrap_or_default()
}

fn is_pdf(p: &Path) -> bool {
    ext(p) == "pdf"
}

enum Doc {
    /// Opened without a file.
    Empty,
    Loading,
    /// Decoded on a worker thread, waiting to be uploaded.
    Pending(Vec<u8>, u32, u32),
    Failed(String),
    /// Uploaded to the picture layer; we only keep its size.
    Image(u32, u32),
    Pdf {
        pages: usize,
        page: usize,
        /// Page size in points.
        size: (f32, f32),
        /// Size of the uploaded page render and its pixels-per-point.
        rendered: Option<(u32, u32, f32)>,
        rendering: bool,
    },
}

struct Viewer {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    files: Vec<PathBuf>,
    index: usize,
    doc: Doc,
    /// Displayed logical pixels per content pixel (image px or PDF point).
    zoom: f32,
    fit: bool,
    /// Content point shown at the centre of the view.
    center: (f32, f32),
    rotation: u32,
    drag: Option<(f32, f32, (f32, f32))>,
    last_click: Option<Instant>,
    hover: Option<Hit>,
    generation: u64,
    /// Pixel size of the image the app was launched on, for the first window size.
    opened_size: Option<(u32, u32)>,
    details: Option<Vec<(&'static str, String)>>,
    editing: Option<Editing>,
    /// Which show is on, so an old one's turn doesn't count.
    show: Option<u64>,
    paused: bool,
    message: Option<(String, bool)>,
    trashed: Option<brackhorn_app::trash::Trashed>,
}

/// A photo being changed.
struct Editing {
    /// The photo as it is, for saving, and a smaller one to try things on. None until it's read.
    photo: Option<(Arc<RgbaImage>, Arc<RgbaImage>)>,
    /// What the camera said, to go with what's saved.
    exif: Option<Vec<u8>>,
    edits: Edits,
    shape: usize,
    drag: Option<Pull>,
    /// The panel is longer than a low window.
    scroll: f32,
    busy: bool,
    /// Leaving with changes that aren't saved asks first.
    leaving: Option<Leave>,
}

#[derive(Clone, Copy, PartialEq)]
enum Pull { Slider(usize), Cut(Grip, f32, f32, [f32; 4]) }

#[derive(Clone, Copy, PartialEq)]
enum Leave { Step(i32), Stop, Close }

const SHAPES: [(&str, f32); 4] = [("Free", 0.0), ("Square", 1.0), ("4:3", 4.0 / 3.0), ("16:9", 16.0 / 9.0)];
const SLIDERS: [&str; 5] = ["Straighten", "Brightness", "Contrast", "Color", "Warmth"];
const PANEL: f32 = 330.0;
const PANEL_H: f32 = 540.0;

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Prev,
    Next,
    ZoomIn,
    ZoomOut,
    Fit,
    Edit,
    Show,
    Copy,
    Background,
    Details,
    Delete,
    Undo,
    Shape(usize),
    Turn,
    Mirror,
    Slider(usize),
    SaveCopy,
    Save,
    StartOver,
    ThrowAway,
    Stay,
}

struct Button { x: f32, y: f32, w: f32, h: f32, hit: Hit, label: &'static str, on: bool, can: bool, primary: bool }

const BAR_H: f32 = 52.0;

fn to_pixmap(img: image::RgbaImage) -> Option<Pixmap> {
    let (w, h) = img.dimensions();
    let mut data = img.into_raw();
    for px in data.chunks_exact_mut(4) {
        let a = px[3] as u16;
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((*c as u16 * a) / 255) as u8;
            }
        }
    }
    Pixmap::from_vec(data, tiny_skia::IntSize::from_wh(w, h)?)
}

/// Rasterises vectors generously so zooming stays sharp: (scale, width, height).
fn svg_raster(tree: &resvg::usvg::Tree) -> (f32, u32, u32) {
    let size = tree.size();
    let s = (4096.0 / size.width().max(size.height())).clamp(1.0, 8.0);
    (s, (size.width() * s).ceil() as u32, (size.height() * s).ceil() as u32)
}

/// An image's pixel size, without decoding it.
fn image_size(path: &Path) -> Option<(u32, u32)> {
    let e = ext(path);
    if e == "svg" || e == "svgz" {
        let data = std::fs::read(path).ok()?;
        let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).ok()?;
        let (_, w, h) = svg_raster(&tree);
        return Some((w, h));
    }
    if let Ok(mut d) = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder() {
        let ((w, h), turned) = (d.dimensions(), d.orientation().map_or(1, |o| o.to_exif()));
        return Some(if turned >= 5 { (h, w) } else { (w, h) });
    }
    // AVIF/HEIC/JXL and friends, as in `load_image`.
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height", "-of", "csv=p=0:s=x"])
        .arg(path)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    let (w, h) = text.lines().next()?.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?))
}

/// The window that shows an image at 100% with the view's margin, shrunk to
/// fit 90% of the available room when the image is too big for that.
fn window_around(image: (u32, u32), bounds: Option<(u32, u32)>, scale: f32, min: (u32, u32)) -> (u32, u32) {
    const MARGIN: f32 = 32.0;
    let (iw, ih) = (image.0 as f32 / scale, image.1 as f32 / scale);
    let (max_w, max_h) = bounds.map_or((1100.0, 760.0), |(w, h)| (w as f32 * 0.9, h as f32 * 0.9));
    let fit = ((max_w - MARGIN) / iw).min((max_h - BAR_H - MARGIN) / ih).min(1.0);
    (((iw * fit + MARGIN).ceil() as u32).max(min.0), ((ih * fit + BAR_H + MARGIN).ceil() as u32).max(min.1))
}

fn load_image(path: &Path) -> Result<Pixmap, String> {
    let e = ext(path);
    if e == "svg" || e == "svgz" {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let tree = resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default()).map_err(|e| e.to_string())?;
        let (s, w, h) = svg_raster(&tree);
        let mut pm = Pixmap::new(w, h).ok_or("empty SVG")?;
        resvg::render(&tree, tiny_skia::Transform::from_scale(s, s), &mut pm.as_mut());
        return Ok(pm);
    }
    to_pixmap(read_photo(path)?.0).ok_or_else(|| "empty image".into())
}

/// A photo the right way up, and what the camera said about it.
fn read_photo(path: &Path) -> Result<(RgbaImage, Option<Vec<u8>>), String> {
    let read = || -> image::ImageResult<(RgbaImage, Option<Vec<u8>>)> {
        let mut d = image::ImageReader::open(path)?.with_guessed_format()?.into_decoder()?;
        let (exif, way) = (d.exif_metadata().unwrap_or(None), d.orientation()?);
        let mut img = image::DynamicImage::from_decoder(d)?;
        img.apply_orientation(way);
        Ok((img.into_rgba8(), exif))
    };
    read().or_else(|err| {
        // AVIF/HEIC/JXL and friends via ffmpeg when available.
        let out = Command::new("ffmpeg")
            .args(["-v", "error", "-nostdin", "-i"])
            .arg(path)
            .args(["-frames:v", "1", "-f", "image2pipe", "-c:v", "png", "-"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|_| err.to_string())?;
        image::load_from_memory(&out.stdout).map(|i| (i.into_rgba8(), None)).map_err(|_| err.to_string())
    })
}

/// Whether Save can write a photo back as what it is; the others are saved as a copy.
fn writes(path: &Path) -> bool { matches!(ext(path).as_str(), "jpg" | "jpeg" | "jpe" | "jfif" | "png" | "webp" | "bmp" | "tif" | "tiff") }

/// Writes it whole or not at all, with what the camera said.
fn write_photo(img: &RgbaImage, exif: Option<Vec<u8>>, path: &Path) -> Result<(), String> {
    let said = |e: &dyn std::fmt::Display| e.to_string();
    let mut out = Vec::new();
    // (it's the right way up now)
    let exif = exif.map(|mut e| { let _ = image::metadata::Orientation::remove_from_exif_chunk(&mut e); e });
    let (w, h) = img.dimensions();
    match ext(path).as_str() {
        "png" => {
            let mut to = image::codecs::png::PngEncoder::new(&mut out);
            if let Some(e) = exif { let _ = to.set_exif_metadata(e); }
            to.write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| said(&e))?;
        }
        "webp" => {
            let mut to = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
            if let Some(e) = exif { let _ = to.set_exif_metadata(e); }
            to.write_image(img.as_raw(), w, h, image::ExtendedColorType::Rgba8).map_err(|e| said(&e))?;
        }
        kind @ ("bmp" | "tif" | "tiff") => {
            let kind = if kind == "bmp" { image::ImageFormat::Bmp } else { image::ImageFormat::Tiff };
            img.write_to(&mut std::io::Cursor::new(&mut out), kind).map_err(|e| said(&e))?;
        }
        _ => {
            let flat = image::DynamicImage::ImageRgba8(img.clone()).into_rgb8();
            let mut to = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 95);
            if let Some(e) = exif.filter(|e| e.len() < 65_000) { let _ = to.set_exif_metadata(e); }
            to.write_image(flat.as_raw(), w, h, image::ExtendedColorType::Rgb8).map_err(|e| said(&e))?;
        }
    }
    let part = path.with_file_name(format!(".{}.part", path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
    let done = std::fs::write(&part, &out).and_then(|_| {
        if let Ok(m) = std::fs::metadata(path) { std::fs::set_permissions(&part, m.permissions())?; }
        std::fs::rename(&part, path)
    });
    if done.is_err() { let _ = std::fs::remove_file(&part); }
    done.map_err(|e| said(&e))
}

/// "Lake (edited).jpg", or "(edited 2)" when that's there.
fn copy_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let ending = if writes(path) { ext(path) } else { "jpg".into() };
    (1..).map(|n| path.with_file_name(if n == 1 { format!("{stem} (edited).{ending}") } else { format!("{stem} (edited {n}).{ending}") })).find(|p| !p.exists()).unwrap_or_else(|| path.to_path_buf())
}

fn pdf_info(path: &Path) -> Result<(usize, (f32, f32)), String> {
    let out = Command::new("pdfinfo")
        .arg(path)
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "Opening PDFs needs poppler (pdfinfo/pdftoppm)".to_string())?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut pages = 1;
    let mut size = (612.0, 792.0);
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("Pages:") {
            pages = v.trim().parse().unwrap_or(1);
        } else if let Some(v) = line.strip_prefix("Page size:") {
            let nums: Vec<f32> = v.split_whitespace().filter_map(|t| t.parse().ok()).collect();
            if nums.len() >= 2 {
                size = (nums[0], nums[1]);
            }
        }
    }
    Ok((pages, size))
}

fn render_pdf_page(path: &Path, page: usize, px_per_pt: f32) -> Result<Pixmap, String> {
    let dpi = (px_per_pt * 72.0).clamp(24.0, 600.0).round() as u32;
    let out = Command::new("pdftoppm")
        .args(["-png", "-singlefile", "-f", &page.to_string(), "-l", &page.to_string(), "-r", &dpi.to_string()])
        .arg(path)
        .arg("-")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let img = image::load_from_memory(&out.stdout).map_err(|e| e.to_string())?;
    to_pixmap(img.to_rgba8()).ok_or_else(|| "empty page".into())
}

impl Viewer {
    fn path(&self) -> Option<&PathBuf> {
        self.files.get(self.index)
    }

    /// Content size, after rotation.
    fn content_size(&self) -> Option<(f32, f32)> {
        let (w, h) = match &self.doc {
            Doc::Image(w, h) => (*w as f32, *h as f32),
            Doc::Pdf { size, .. } => *size,
            _ => return None,
        };
        Some(if self.rotation % 2 == 1 { (h, w) } else { (w, h) })
    }

    /// The toolbar takes two rows where one is too narrow.
    fn bar_h(&self, w: f32) -> f32 { if self.show.is_some() { 0.0 } else if w < 860.0 { BAR_H * 2.0 - 10.0 } else { BAR_H } }

    fn view_rect(&self, ctx: &Ctx<Self>) -> (f32, f32, f32, f32) {
        let top = self.bar_h(ctx.width);
        (0.0, top, if self.editing.is_some() { (ctx.width - PANEL).max(80.0) } else { ctx.width }, (ctx.height - top).max(40.0))
    }

    fn fit_zoom(&self, ctx: &Ctx<Self>) -> f32 {
        let (_, _, vw, vh) = self.view_rect(ctx);
        let Some((cw, ch)) = self.content_size() else { return 1.0 };
        let edge = if self.show.is_some() { 0.0 } else { 32.0 };
        let fit = ((vw - edge) / cw).min((vh - edge) / ch);
        if self.editing.is_some() || self.show.is_some() { return fit; }
        // Small images aren't blown up beyond 100% when fitting (PDFs are).
        if matches!(self.doc, Doc::Image(..)) { fit.min(1.0 / ctx.scale) } else { fit }
    }

    fn reset_view(&mut self, ctx: &Ctx<Self>) {
        self.fit = true;
        self.zoom = self.fit_zoom(ctx);
        if let Some((w, h)) = self.content_size() {
            self.center = (w / 2.0, h / 2.0);
        }
    }

    fn open(&mut self, index: usize, ctx: &mut Ctx<Self>) {
        self.index = index;
        self.doc = Doc::Loading;
        ctx.place_picture(None);
        self.editing = None;
        self.message = None;
        self.rotation = 0;
        self.generation += 1;
        let generation = self.generation;
        let Some(path) = self.path().cloned() else { return };
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        ctx.set_title(name);
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let facts = details(&path);
            let result: Result<Doc, String> = if is_pdf(&path) {
                pdf_info(&path).map(|(pages, size)| Doc::Pdf {
                    pages,
                    page: 1,
                    size,
                    rendered: None,
                    rendering: false,
                })
            } else {
                // Decoded here; uploaded to the picture layer on the UI thread.
                load_image(&path).map(|pm| {
                    let (w, h) = (pm.width(), pm.height());
                    Doc::Pending(pm.take(), w, h)
                })
            };
            let _ = sender.send(Box::new(move |v: &mut Viewer, ctx: &mut Ctx<Viewer>| {
                if v.generation != generation {
                    return;
                }
                if v.details.is_some() { v.details = Some(facts); }
                v.doc = match result {
                    Ok(Doc::Pending(data, w, h)) => {
                        ctx.set_picture(data, w, h);
                        Doc::Image(w, h)
                    }
                    Ok(doc) => doc,
                    Err(e) => {
                        ctx.place_picture(None);
                        Doc::Failed(e)
                    }
                };
                v.reset_view(ctx);
                v.ensure_pdf_render(ctx);
                v.sync_picture(ctx);
                ctx.redraw();
            }));
        });
        ctx.redraw();
    }

    /// Re-renders the PDF page when the current zoom needs more (or far fewer) pixels.
    fn ensure_pdf_render(&mut self, ctx: &mut Ctx<Self>) {
        let want = self.zoom * ctx.scale;
        let Some(path) = self.path().cloned() else { return };
        let generation = self.generation;
        let Doc::Pdf { page, rendered, rendering, .. } = &mut self.doc else { return };
        if *rendering {
            return;
        }
        let good = rendered.as_ref().is_some_and(|(_, _, ppp)| *ppp >= want * 0.9 && *ppp <= want * 2.5);
        if good {
            return;
        }
        *rendering = true;
        let page = *page;
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let result = render_pdf_page(&path, page, want);
            let _ = sender.send(Box::new(move |v: &mut Viewer, ctx: &mut Ctx<Viewer>| {
                if v.generation != generation {
                    return;
                }
                if let Doc::Pdf { page: cur, rendered, rendering, .. } = &mut v.doc {
                    *rendering = false;
                    if *cur == page
                        && let Ok(pm) = result
                    {
                        let (w, h) = (pm.width(), pm.height());
                        ctx.set_picture(pm.take(), w, h);
                        *rendered = Some((w, h, want));
                    }
                }
                // The zoom may have changed while we rendered.
                v.ensure_pdf_render(ctx);
                v.sync_picture(ctx);
                ctx.redraw();
            }));
        });
    }

    fn set_page(&mut self, delta: i32, ctx: &mut Ctx<Self>) -> bool {
        let Doc::Pdf { pages, page, rendered, .. } = &mut self.doc else { return false };
        let next = (*page as i32 + delta).clamp(1, *pages as i32) as usize;
        if next == *page {
            return true;
        }
        *page = next;
        *rendered = None;
        self.generation += 1;
        ctx.place_picture(None);
        self.center.1 = 0.0;
        self.reset_view(ctx);
        self.ensure_pdf_render(ctx);
        true
    }

    fn step(&mut self, delta: i32, ctx: &mut Ctx<Self>) {
        if self.set_page(delta, ctx) {
            ctx.redraw();
            return;
        }
        if self.files.len() > 1 {
            let n = self.files.len() as i32;
            let i = (self.index as i32 + delta).rem_euclid(n) as usize;
            self.open(i, ctx);
        }
    }

    /// Zooms by `factor`, keeping the content under (x, y) fixed.
    fn zoom_at(&mut self, factor: f32, x: f32, y: f32, ctx: &mut Ctx<Self>) {
        let (vx, vy, vw, vh) = self.view_rect(ctx);
        let (cx, cy) = (vx + vw / 2.0, vy + vh / 2.0);
        let before = (self.center.0 + (x - cx) / self.zoom, self.center.1 + (y - cy) / self.zoom);
        let min = self.fit_zoom(ctx).min(0.05);
        self.zoom = (self.zoom * factor).clamp(min, 40.0);
        self.fit = false;
        self.center = (before.0 - (x - cx) / self.zoom, before.1 - (y - cy) / self.zoom);
        self.ensure_pdf_render(ctx);
        self.sync_picture(ctx);
        // The toolbar shows the zoom level.
        ctx.redraw();
    }

    /// Positions the GPU picture layer for the current zoom and pan.
    fn sync_picture(&mut self, ctx: &mut Ctx<Self>) {
        if self.fit {
            self.zoom = self.fit_zoom(ctx);
        }
        let Some((cw, ch)) = self.content_size() else {
            ctx.place_picture(None);
            return;
        };
        // Picture pixels per content unit (1 for images, render ppp for PDFs).
        let ppu = match &self.doc {
            Doc::Image(..) => 1.0,
            Doc::Pdf { rendered: Some((_, _, ppp)), .. } => *ppp,
            _ => {
                ctx.place_picture(None);
                return;
            }
        };
        let (vx, vy, vw, vh) = self.view_rect(ctx);
        let (cx, cy) = (vx + vw / 2.0, vy + vh / 2.0);
        let x = cx - self.center.0 * self.zoom;
        let y = cy - self.center.1 * self.zoom;
        let (dw, dh) = (cw * self.zoom, ch * self.zoom);
        // Clip to the view and snap to whole logical pixels.
        let x0 = x.max(vx).round();
        let y0 = y.max(vy).round();
        let x1 = (x + dw).min(vx + vw).round();
        let y1 = (y + dh).min(vy + vh).round();
        if x1 <= x0 || y1 <= y0 {
            ctx.place_picture(None);
            return;
        }
        let k = ppu / self.zoom;
        // (a photo being tried on is a smaller one)
        let k = k * self.tried().unwrap_or(1.0);
        ctx.place_picture(Some(Placement {
            src: (
                ((x0 - x) * k) as f64,
                ((y0 - y) * k) as f64,
                ((x1 - x0) * k) as f64,
                ((y1 - y0) * k) as f64,
            ),
            dst: (x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32),
            rotation: self.rotation,
            below: self.over(),
        }));
    }

    /// Whether something is drawn over the picture, which is then under the window's own page.
    fn over(&self) -> bool { self.editing.is_some() || self.details.is_some() }

    /// Pixels of what's shown for each pixel of the photo, while it's being changed.
    fn tried(&self) -> Option<f32> {
        let (full, small) = self.editing.as_ref()?.photo.as_ref()?;
        Some(small.width() as f32 / full.width() as f32)
    }

    /// Where the photo is in the window.
    fn picture_rect(&self, ctx: &Ctx<Self>) -> Option<(f32, f32, f32, f32)> {
        let (cw, ch) = self.content_size()?;
        let (vx, vy, vw, vh) = self.view_rect(ctx);
        Some((vx + vw / 2.0 - self.center.0 * self.zoom, vy + vh / 2.0 - self.center.1 * self.zoom, cw * self.zoom, ch * self.zoom))
    }

    fn status(&self) -> String {
        match &self.doc {
            Doc::Pdf { page, pages, .. } => format!("Page {page} of {pages}"),
            _ if self.files.len() > 1 => format!("{} of {}", self.index + 1, self.files.len()),
            _ => String::new(),
        }
    }

    fn asks(&self) -> bool { self.editing.as_ref().is_some_and(|e| e.leaving.is_some()) }

    fn buttons(&self, ctx: &Ctx<Self>) -> Vec<Button> {
        let w = ctx.width;
        let mut all = Vec::new();
        if self.show.is_some() { return all; }
        let wide = |label: &str| Canvas::text_width(&self.fonts, label, 13.0, Weight::Medium) + 26.0;
        let button = |x: f32, y: f32, w: f32, hit: Hit, label: &'static str| Button { x, y, w, h: 32.0, hit, label, on: false, can: true, primary: false };
        if self.asks() {
            let mut x = w - 12.0;
            for (hit, label, primary) in [(Hit::Stay, "Cancel", false), (Hit::ThrowAway, "Throw them away", false), (Hit::SaveCopy, "Save a copy", !self.path().is_some_and(|p| writes(p))), (Hit::Save, "Save", true)] {
                if hit == Hit::Save && !self.path().is_some_and(|p| writes(p)) { continue; }
                x -= wide(label);
                all.push(Button { primary, ..button(x, 10.0, wide(label), hit, label) });
                x -= 6.0;
            }
            self.panel_buttons(w, false, &mut all);
            return all;
        }
        let photo = matches!(self.doc, Doc::Image(..));
        let shown = photo || matches!(self.doc, Doc::Pdf { .. });
        let several = self.files.len() > 1 || matches!(self.doc, Doc::Pdf { pages, .. } if pages > 1);
        let mut x = 14.0;
        for hit in [Hit::Prev, Hit::Next] {
            all.push(Button { can: several, ..button(x, 10.0, 36.0, hit, "") });
            x += 42.0;
        }
        x += Canvas::text_width(&self.fonts, &self.status(), 13.0, Weight::Regular) + 22.0;
        for hit in [Hit::ZoomOut, Hit::Fit, Hit::ZoomIn] {
            let w = if hit == Hit::Fit { 54.0 } else { 34.0 };
            all.push(Button { can: shown && self.editing.is_none(), ..button(x, 10.0, w, hit, "") });
            x += w;
        }
        if self.trashed.is_some() && let Some((message, _)) = &self.message {
            all.push(button(x + 24.0 + Canvas::text_width(&self.fonts, message, 13.0, Weight::Regular), 10.0, wide("Undo"), Hit::Undo, "Undo"));
        }
        let items = [(Hit::Edit, "Edit", self.editing.is_some(), photo), (Hit::Show, "Slideshow", false, photo && self.files.len() > 1), (Hit::Copy, "Copy", false, photo),
            (Hit::Background, "Set as background", false, photo), (Hit::Details, "Details", self.details.is_some(), shown), (Hit::Delete, "Delete", false, self.path().is_some())];
        let two = w < 860.0;
        let mut x = if two { 14.0 } else { w - 14.0 - items.iter().map(|(_, l, ..)| wide(l) + 4.0).sum::<f32>() + 4.0 };
        for (hit, label, on, can) in items {
            all.push(Button { on, can, ..button(x, if two { BAR_H } else { 10.0 }, wide(label), hit, label) });
            x += wide(label) + 4.0;
        }
        self.panel_buttons(w, true, &mut all);
        all
    }

    /// What's in the panel at the right while a photo is changed.
    fn panel_buttons(&self, w: f32, answers: bool, all: &mut Vec<Button>) {
        let wide = |label: &str| Canvas::text_width(&self.fonts, label, 13.0, Weight::Medium) + 26.0;
        let button = |x: f32, y: f32, w: f32, hit: Hit, label: &'static str| Button { x, y, w, h: 32.0, hit, label, on: false, can: true, primary: false };
        if let Some(e) = &self.editing {
            let (left, top) = (w - PANEL + 23.0, self.bar_h(w) - e.scroll);
            let ready = answers && e.photo.is_some() && !e.busy;
            let each = 285.0 / 4.0;
            for (i, (label, _)) in SHAPES.iter().enumerate() { all.push(Button { h: 37.0, on: e.shape == i, can: ready, ..button(left + i as f32 * each, top + 52.0, each, Hit::Shape(i), label) }); }
            let mut x = left;
            for (hit, label) in [(Hit::Turn, "Turn"), (Hit::Mirror, "Mirror")] {
                let w = wide(label) + 34.0;
                all.push(Button { h: 37.0, can: ready, ..button(x, top + 104.0, w, hit, label) });
                x += w + 8.0;
            }
            for i in 0..SLIDERS.len() { all.push(Button { h: 28.0, can: ready, ..button(left - 8.0, top + 182.0 + i as f32 * 55.0, 301.0, Hit::Slider(i), "") }); }
            let y = top + 440.0;
            let w1 = wide("Save a copy") + 12.0;
            all.push(Button { h: 37.0, can: ready, ..button(left, y, w1, Hit::SaveCopy, "Save a copy") });
            all.push(Button { h: 37.0, can: ready && self.changed() && self.path().is_some_and(|p| writes(p)), primary: true, ..button(left + w1 + 8.0, y, wide("Save") + 12.0, Hit::Save, "Save") });
            all.push(Button { h: 37.0, can: ready && self.changed(), ..button(left, y + 45.0, wide("Start over") + 12.0, Hit::StartOver, "Start over") });
        }
    }

    fn hit(&self, x: f32, y: f32, ctx: &Ctx<Self>) -> Option<Hit> {
        let top = self.bar_h(ctx.width);
        self.buttons(ctx).into_iter().find(|b| b.can && x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + b.h && ((y < top) == (b.y < top) || y >= top)).map(|b| b.hit)
    }

    // Changing the photo.

    fn changed(&self) -> bool { self.editing.as_ref().is_some_and(|e| e.edits != Edits::default()) }

    fn slider(&self, i: usize) -> (f32, f32) {
        let e = self.editing.as_ref().map(|e| e.edits).unwrap_or_default();
        match i { 0 => (e.tilt, edit::TILT), 1 => (e.light, edit::MOST), 2 => (e.contrast, edit::MOST), 3 => (e.color, edit::MOST), _ => (e.warmth, edit::MOST) }
    }

    fn set_slider(&mut self, i: usize, value: f32, ctx: &mut Ctx<Self>) {
        let most = self.slider(i).1;
        let v = value.clamp(-most, most);
        let v = if i == 0 { (v * 10.0).round() / 10.0 } else { v.round() };
        let Some(e) = &mut self.editing else { return };
        *(match i { 0 => &mut e.edits.tilt, 1 => &mut e.edits.light, 2 => &mut e.edits.contrast, 3 => &mut e.edits.color, _ => &mut e.edits.warmth }) = v;
        self.try_on(ctx);
    }

    fn start_edit(&mut self, ctx: &mut Ctx<Self>) {
        let (Doc::Image(..), Some(path)) = (&self.doc, self.path().cloned()) else { return };
        self.message = None;
        self.trashed = None;
        self.rotation = 0;
        self.editing = Some(Editing { photo: None, exif: None, edits: Edits::default(), shape: 0, drag: None, scroll: 0.0, busy: false, leaving: None });
        self.reset_view(ctx);
        let (generation, sender) = (self.generation, ctx.sender());
        std::thread::spawn(move || {
            let photo = if ext(&path).starts_with("svg") {
                load_image(&path).and_then(|p| { let (w, h) = (p.width(), p.height()); RgbaImage::from_raw(w, h, p.take_demultiplied()).map(|i| (i, None)).ok_or_else(|| "empty image".to_string()) })
            } else { read_photo(&path) };
            let photo = photo.map(|(full, exif)| { let small = edit::smaller(&full, 1800); (Arc::new(full), Arc::new(small), exif) });
            let _ = sender.send(Box::new(move |v: &mut Viewer, ctx: &mut Ctx<Viewer>| {
                if v.generation != generation { return; }
                let Some(e) = &mut v.editing else { return };
                match photo {
                    Ok((full, small, exif)) => { e.photo = Some((full, small)); e.exif = exif; v.try_on(ctx); }
                    Err(why) => { v.editing = None; v.message = Some((format!("Couldn't change it: {why}"), true)); }
                }
                ctx.redraw();
            }));
        });
    }

    /// Shows the photo with what's been chosen so far.
    fn try_on(&mut self, ctx: &mut Ctx<Self>) {
        let Some(e) = &self.editing else { return };
        let Some((full, small)) = &e.photo else { return };
        let out = e.edits.show(small);
        self.doc = if e.edits.turns % 2 == 1 { Doc::Image(full.height(), full.width()) } else { Doc::Image(full.width(), full.height()) };
        let (w, h) = out.dimensions();
        if let Some(p) = to_pixmap(out) { ctx.set_picture(p.take(), w, h); }
        self.reset_view(ctx);
        self.sync_picture(ctx);
        ctx.redraw();
    }

    /// Back to only looking, at the photo as it is in its file.
    fn stop_edit(&mut self, ctx: &mut Ctx<Self>) {
        self.editing = None;
        self.open(self.index, ctx);
    }

    fn leave(&mut self, how: Leave, ctx: &mut Ctx<Self>) {
        if self.changed() && let Some(e) = &mut self.editing { e.leaving = Some(how); return ctx.redraw(); }
        self.go(how, ctx);
    }

    fn go(&mut self, how: Leave, ctx: &mut Ctx<Self>) {
        match how {
            Leave::Stop => self.stop_edit(ctx),
            Leave::Close => ctx.close(),
            Leave::Step(by) => { self.editing = None; self.step(by, ctx); }
        }
    }

    fn save(&mut self, copy: bool, ctx: &mut Ctx<Self>) {
        let Some(path) = self.path().cloned() else { return };
        let Some(e) = &mut self.editing else { return };
        let Some((full, _)) = e.photo.clone() else { return };
        if e.busy { return; }
        e.busy = true;
        let (edits, exif, leaving, generation, sender) = (e.edits, e.exif.clone(), e.leaving.take(), self.generation, ctx.sender());
        self.message = Some(("Saving…".into(), false));
        ctx.redraw();
        std::thread::spawn(move || {
            let to = if copy { copy_name(&path) } else { path.clone() };
            // The one from before goes to the Trash as well, so it can be had back.
            let done = (|| { if !copy { brackhorn_app::trash::put_copy(&path).map_err(|e| e.to_string())?; } write_photo(&edits.finish(&full), exif, &to) })();
            let _ = sender.send(Box::new(move |v: &mut Viewer, ctx: &mut Ctx<Viewer>| {
                if v.generation != generation { return; }
                if let Some(e) = &mut v.editing { e.busy = false; }
                match done {
                    Ok(()) => {
                        let said = if copy { format!("Saved as {}", to.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()) } else { "Saved. The one from before is in the Trash".into() };
                        if copy && !v.files.contains(&to) { v.files.insert(v.index + 1, to); if leaving.is_none() { v.index += 1; } }
                        if let Some(e) = &mut v.editing { e.edits = Edits::default(); }
                        v.go(leaving.unwrap_or(Leave::Stop), ctx);
                        v.message = Some((said, false));
                    }
                    Err(why) => v.message = Some((format!("Not saved: {why}"), true)),
                }
                ctx.redraw();
            }));
        });
    }

    // The rest of the toolbar.

    fn copy(&mut self, ctx: &mut Ctx<Self>) {
        let Some(path) = self.path().cloned() else { return };
        let tried = self.editing.as_ref().and_then(|e| Some((e.photo.as_ref()?.0.clone(), e.edits)));
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let png = (|| -> Result<Vec<u8>, String> {
                let img = match tried { Some((full, edits)) => edits.finish(&full), None => { let p = load_image(&path)?; let (w, h) = (p.width(), p.height()); RgbaImage::from_raw(w, h, p.take_demultiplied()).ok_or("empty image")? } };
                let mut out = Vec::new();
                img.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).map_err(|e| e.to_string())?;
                Ok(out)
            })();
            let _ = sender.send(Box::new(move |v: &mut Viewer, ctx: &mut Ctx<Viewer>| {
                v.trashed = None;
                match png {
                    Ok(png) => { ctx.copy_data(vec![("image/png".into(), Arc::new(png))]); v.message = Some(("Copied".into(), false)); }
                    Err(why) => v.message = Some((format!("Couldn't copy it: {why}"), true)),
                }
                ctx.redraw();
            }));
        });
    }

    fn background(&mut self, ctx: &mut Ctx<Self>) {
        let Some(path) = self.path().cloned() else { return };
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let done = brackhorn_app::desk::set("wallpaper", &std::path::absolute(&path).unwrap_or(path).to_string_lossy());
            let _ = sender.send(Box::new(move |v: &mut Viewer, ctx: &mut Ctx<Viewer>| {
                v.trashed = None;
                v.message = Some(match done { Ok(()) => ("It's the background now".into(), false), Err(why) => (why, true) });
                ctx.redraw();
            }));
        });
    }

    fn delete(&mut self, ctx: &mut Ctx<Self>) {
        let Some(path) = self.path().cloned() else { return };
        match brackhorn_app::trash::put(&path) {
            Ok(t) => {
                self.files.remove(self.index);
                self.editing = None;
                if self.files.is_empty() {
                    self.generation += 1;
                    self.doc = Doc::Empty;
                    self.details = None;
                    ctx.place_picture(None);
                } else { self.open(self.index.min(self.files.len() - 1), ctx); }
                self.trashed = Some(t);
                self.message = Some(("In the Trash".into(), false));
            }
            Err(why) => self.message = Some((format!("Couldn't delete it: {why}"), true)),
        }
        ctx.redraw();
    }

    fn undelete(&mut self, ctx: &mut Ctx<Self>) {
        let Some(t) = self.trashed.take() else { return };
        match t.back() {
            Ok(()) => { let at = self.index.min(self.files.len()); self.files.insert(at, t.from.clone()); self.open(at, ctx); }
            Err(why) => self.message = Some((format!("Couldn't get it back: {why}"), true)),
        }
        ctx.redraw();
    }

    // The slideshow: the whole screen, a new one every five seconds.

    fn start_show(&mut self, ctx: &mut Ctx<Self>) {
        self.details = None;
        self.message = None;
        self.paused = false;
        ctx.set_fullscreen(true);
        ctx.keep_awake(true);
        self.next_in_show(ctx);
        self.reset_view(ctx);
        self.sync_picture(ctx);
    }

    fn next_in_show(&mut self, ctx: &mut Ctx<Self>) {
        let turn = self.show.unwrap_or(0) + 1;
        self.show = Some(turn);
        ctx.after(Duration::from_secs(5), move |v: &mut Viewer, ctx: &mut Ctx<Viewer>| {
            if v.show != Some(turn) || v.paused { return; }
            // (one that's still being read has its time too)
            if !matches!(v.doc, Doc::Loading) { v.step(1, ctx); }
            v.next_in_show(ctx);
        });
    }

    fn stop_show(&mut self, ctx: &mut Ctx<Self>) {
        self.show = None;
        ctx.set_fullscreen(false);
        ctx.keep_awake(false);
        self.reset_view(ctx);
        self.sync_picture(ctx);
        ctx.redraw();
    }

    fn act(&mut self, hit: Hit, x: f32, ctx: &mut Ctx<Self>) {
        let (vx, vy, vw, vh) = self.view_rect(ctx);
        let (cx, cy) = (vx + vw / 2.0, vy + vh / 2.0);
        match hit {
            Hit::Prev => self.leave(Leave::Step(-1), ctx),
            Hit::Next => self.leave(Leave::Step(1), ctx),
            Hit::ZoomIn => self.zoom_at(1.25, cx, cy, ctx),
            Hit::ZoomOut => self.zoom_at(0.8, cx, cy, ctx),
            Hit::Fit => { self.reset_view(ctx); self.ensure_pdf_render(ctx); }
            Hit::Edit => if self.editing.is_some() { self.leave(Leave::Stop, ctx) } else { self.start_edit(ctx) },
            Hit::Show => { self.editing = None; self.start_show(ctx); }
            Hit::Copy => self.copy(ctx),
            Hit::Background => self.background(ctx),
            Hit::Details => self.details = if self.details.is_some() { None } else { self.path().map(|p| details(p)) },
            Hit::Delete => self.delete(ctx),
            Hit::Undo => self.undelete(ctx),
            Hit::Shape(i) => {
                let size = self.content_size().unwrap_or((1.0, 1.0));
                if let Some(e) = &mut self.editing { e.shape = i; if SHAPES[i].1 > 0.0 { e.edits.shape(SHAPES[i].1, size); } }
            }
            Hit::Turn => { if let Some(e) = &mut self.editing { e.edits.turn(); if e.shape > 1 { e.shape = 0; } } self.try_on(ctx); }
            Hit::Mirror => { if let Some(e) = &mut self.editing { e.edits.flip(); } self.try_on(ctx); }
            Hit::Slider(i) => { if let Some(e) = &mut self.editing { e.drag = Some(Pull::Slider(i)); } self.pull_slider(i, x, ctx); }
            Hit::SaveCopy => self.save(true, ctx),
            Hit::Save => self.save(false, ctx),
            Hit::StartOver => { if let Some(e) = &mut self.editing { e.edits = Edits::default(); e.shape = 0; } self.try_on(ctx); }
            Hit::ThrowAway => if let Some(how) = self.editing.as_mut().and_then(|e| { e.edits = Edits::default(); e.leaving.take() }) { self.go(how, ctx) },
            Hit::Stay => if let Some(e) = &mut self.editing { e.leaving = None },
        }
        self.sync_picture(ctx);
        ctx.redraw();
    }

    fn pull_slider(&mut self, i: usize, x: f32, ctx: &mut Ctx<Self>) {
        let (at, most) = ((x - (ctx.width - PANEL + 23.0)) / 285.0, self.slider(i).1);
        // (the middle is easy to find again)
        let v = (at.clamp(0.0, 1.0) * 2.0 - 1.0) * most;
        self.set_slider(i, if (at - 0.5).abs() < 0.012 { 0.0 } else { v }, ctx);
    }

    /// The corner, side or inside of what's kept that's under the pointer.
    fn grip(&self, x: f32, y: f32, ctx: &Ctx<Self>) -> Option<Grip> {
        let e = self.editing.as_ref().filter(|e| e.photo.is_some() && !e.busy)?;
        let (px, py, pw, ph) = self.picture_rect(ctx)?;
        let [l, t, r, b] = e.edits.cut;
        let (l, t, r, b) = (px + l * pw, py + t * ph, px + r * pw, py + b * ph);
        const NEAR: f32 = 14.0;
        if x < l - NEAR || x > r + NEAR || y < t - NEAR || y > b + NEAR { return None; }
        let side = |v: f32, a: f32, b: f32| if (v - a).abs() <= NEAR && (v - a).abs() <= (v - b).abs() { -1 } else if (v - b).abs() <= NEAR { 1 } else { 0 };
        Some(Grip { x: side(x, l, r), y: side(y, t, b) })
    }

    fn draw_edit(&self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (Some(e), Some((px, py, pw, ph))) = (&self.editing, self.picture_rect(ctx)) else { return };
        let (f, p) = (&*self.fonts, &self.palette);
        if e.photo.is_some() {
            let [l, t, r, b] = e.edits.cut;
            let (x, y, x2, y2) = (px + l * pw, py + t * ph, px + r * pw, py + b * ph);
            let dim = brackhorn_app::Color::rgba(0.02, 0.01, 0.03, 0.62);
            c.rounded_rect(px, py, pw, y - py, 0.0, dim);
            c.rounded_rect(px, y2, pw, py + ph - y2, 0.0, dim);
            c.rounded_rect(px, y, x - px, y2 - y, 0.0, dim);
            c.rounded_rect(x2, y, px + pw - x2, y2 - y, 0.0, dim);
            let white = |a: f32| brackhorn_app::Color::rgba(1.0, 1.0, 1.0, a);
            for i in 1..3 {
                let k = i as f32 / 3.0;
                c.line(x + (x2 - x) * k, y, x + (x2 - x) * k, y2, 1.0, white(0.4));
                c.line(x, y + (y2 - y) * k, x2, y + (y2 - y) * k, 1.0, white(0.4));
            }
            c.rounded_rect_outline(x, y, x2 - x, y2 - y, 0.0, 2.0, white(1.0));
            let (orange, long) = (p.primary_container, 25.0_f32.min((x2 - x) / 2.0).min((y2 - y) / 2.0));
            for (cx, cy, dx, dy) in [(x, y, 1.0, 1.0), (x2, y, -1.0, 1.0), (x, y2, 1.0, -1.0), (x2, y2, -1.0, -1.0)] {
                let (ox, oy) = (cx - dx * 3.5, cy - dy * 3.5);
                c.rounded_rect(ox.min(ox + dx * long), oy.min(oy + dy * 5.0), long, 5.0, 0.0, orange);
                c.rounded_rect(ox.min(ox + dx * 5.0), oy.min(oy + dy * long), 5.0, long, 0.0, orange);
            }
        }
        let (w, h, bar) = (ctx.width, ctx.height, self.bar_h(ctx.width));
        let left = w - PANEL;
        c.rounded_rect(left, bar, PANEL, h - bar, 0.0, p.surface_container);
        c.rounded_rect(left, bar, 1.0, h - bar, 0.0, p.outline_variant);
        let (x, top) = (left + 23.0, bar - e.scroll);
        c.text(f, "Cut to", x, top + 31.0, 15.0, Weight::Medium, Align::Start, p.on_surface);
        c.rounded_rect(x, top + 52.0, 285.0, 37.0, 9.0, p.surface_container_highest);
        for (i, name) in SLIDERS.iter().enumerate() {
            let y = top + 172.0 + i as f32 * 55.0;
            let (v, most) = self.slider(i);
            c.text(f, name, x, y, 14.0, Weight::Medium, Align::Start, p.on_surface);
            let said = if i == 0 { format!("{}{:.1}°", if v > 0.0 { "+" } else if v < 0.0 { "−" } else { "" }, v.abs()) } else { format!("{}{}", if v > 0.0 { "+" } else if v < 0.0 { "−" } else { "" }, v.abs()) };
            c.text(f, &said, x + 285.0, y, 13.5, Weight::Regular, Align::End, p.on_surface_variant);
            c.slider(x, y + 24.0, 285.0, (v / most + 1.0) / 2.0, p.primary_container, p.surface_container_highest, p.primary_container);
        }
    }

    fn draw_button(&self, c: &mut Canvas, b: &Button) {
        let (f, p) = (&*self.fonts, &self.palette);
        if matches!(b.hit, Hit::Slider(_)) { return; }
        let hovered = self.hover == Some(b.hit) && b.can;
        let panel = b.h > 32.0;
        let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
        if let Hit::Shape(i) = b.hit {
            let ends = [if i == 0 { 9.0 } else { 0.0 }, if i == 3 { 9.0 } else { 0.0 }];
            if b.on { c.corners_rect(b.x, b.y, b.w, b.h, [ends[0], ends[1], ends[1], ends[0]], p.primary_container); } else if hovered { c.corners_rect(b.x, b.y, b.w, b.h, [ends[0], ends[1], ends[1], ends[0]], p.on_surface.with_alpha(0.08)); }
            c.text(f, b.label, cx, cy, 13.5, Weight::Medium, Align::Center, if b.on { p.on_primary_container } else { p.on_surface }.with_alpha(if b.can { 1.0 } else { 0.4 }));
            return;
        }
        let (bg, fg) = if b.primary { p.accent_fill() } else if b.on { (p.secondary_container, p.on_secondary_container) } else if panel { (p.surface_container_highest, p.on_surface) } else { (p.surface_container_highest.with_alpha(if hovered { 1.0 } else { 0.0 }), p.on_surface) };
        let bg = if hovered && (b.primary || panel) { bg.layer(fg, 0.1) } else { bg };
        let fade = if b.can { 1.0 } else { 0.4 };
        c.rounded_rect(b.x, b.y, b.w, b.h, b.h / 2.0, if b.primary || panel { bg.with_alpha(fade) } else { bg });
        let fg = fg.with_alpha(fade);
        match b.hit {
            Hit::Prev | Hit::Next | Hit::ZoomIn | Hit::ZoomOut => toolbar_icon(c, b.hit, cx, cy, fg),
            Hit::Fit => { c.text(f, &format!("{}%", (self.zoom * c.scale * 100.0).round()), cx, cy, 13.0, Weight::Regular, Align::Center, p.on_surface_variant); }
            Hit::Turn => { c.symbol(Symbol::Restart, b.x + 23.0, cy, 14.0, fg); c.text(f, b.label, b.x + 36.0, cy, 14.0, Weight::Medium, Align::Start, fg); }
            Hit::Mirror => {
                let x = b.x + 23.0;
                for (dy, d) in [(-3.0, 1.0), (3.0, -1.0)] {
                    c.line(x - 6.0, cy + dy, x + 6.0, cy + dy, 1.5, fg);
                    c.line(x + 6.0 * d, cy + dy, x + 3.0 * d, cy + dy - 3.0 * d, 1.5, fg);
                }
                c.text(f, b.label, b.x + 36.0, cy, 14.0, Weight::Medium, Align::Start, fg);
            }
            _ => { c.text(f, b.label, cx, cy, if panel { 14.0 } else { 13.0 }, Weight::Medium, Align::Center, fg); }
        }
    }
}

/// What there's to know about a file, as its card shows it.
fn details(path: &Path) -> Vec<(&'static str, String)> {
    let mut all = Vec::new();
    let photo = !is_pdf(path) && !ext(path).starts_with("svg");
    let exif = || image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.into_decoder().ok()?.exif_metadata().ok()?;
    let facts = if photo { exif().map(|e| facts::read(&e)).unwrap_or_default() } else { Default::default() };
    match facts.taken { Some(t) => all.push(("Taken", t)), None => if let Some(t) = facts::changed(path) { all.push(("Changed", t)); } }
    let weight = std::fs::metadata(path).map(|m| facts::weight(m.len())).unwrap_or_default();
    all.push(("Size", if is_pdf(path) { weight } else { match image_size(path) { Some((w, h)) if photo => format!("{w} × {h}, {weight}"), _ => weight } }));
    if let Some(c) = facts.camera { all.push(("Camera", c)); if let Some(h) = facts.how { all.push(("", h)); } } else if let Some(h) = facts.how { all.push(("Camera", h)); }
    let folder = std::path::absolute(path).ok().and_then(|p| p.parent().map(Path::to_path_buf));
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if let Some(d) = folder { all.push(("Folder", match home.and_then(|h| d.strip_prefix(h).ok().map(|p| p.display().to_string())) { Some(p) if p.is_empty() => "Home".into(), Some(p) => p, None => d.display().to_string() })); }
    all
}

impl App for Viewer {
    fn palette_changed(&mut self, palette: AppPalette) {
        self.palette = palette;
    }

    fn app_id(&self) -> &'static str {
        "brackhorn-viewer"
    }

    fn title(&self) -> String {
        "Photos".into()
    }

    fn initial_size(&self) -> (u32, u32) {
        (1100, 760)
    }

    fn min_size(&self) -> (u32, u32) { (560, 420) }

    fn close_requested(&mut self, ctx: &mut Ctx<Self>) -> bool {
        self.leave(Leave::Close, ctx);
        false
    }

    fn initial_size_within(&self, bounds: Option<(u32, u32)>, scale: f32) -> (u32, u32) {
        match self.opened_size {
            Some(image) => window_around(image, bounds, scale, self.min_size()),
            None => self.initial_size(),
        }
    }

    fn started(&mut self, ctx: &mut Ctx<Self>) {
        if !self.files.is_empty() {
            self.open(self.index, ctx);
        }
    }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let p = &self.palette;
        let f = &self.fonts;
        let (w, h) = (ctx.width, ctx.height);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, if self.show.is_some() { brackhorn_app::Color::rgba(0.0, 0.0, 0.0, 1.0) } else { p.surface });
        let (vx, vy, vw, vh) = self.view_rect(ctx);
        let (cx, cy) = (vx + vw / 2.0, vy + vh / 2.0);

        match &self.doc {
            Doc::Empty => {
                c.text(f, "Open an image or PDF from Files", cx, cy, 15.0, Weight::Regular, Align::Center, p.on_surface_variant);
            }
            Doc::Loading if self.show.is_none() => {
                c.text(f, "Loading…", cx, cy, 15.0, Weight::Regular, Align::Center, p.on_surface_variant);
            }
            Doc::Failed(e) => {
                c.text(f, "Couldn't open this file", cx, cy - 12.0, 16.0, Weight::Medium, Align::Center, p.on_surface);
                c.text(f, e, cx, cy + 14.0, 13.0, Weight::Regular, Align::Center, p.on_surface_variant);
            }
            // The picture itself is a GPU layer placed by `sync_picture`: with something over it, it shows through this page.
            Doc::Image(..) | Doc::Pdf { rendered: Some(_), .. } if self.over() => {
                if let Some((x, y, pw, ph)) = self.picture_rect(ctx) {
                    let (x0, y0) = (x.max(vx).round(), y.max(vy).round());
                    let (x1, y1) = ((x + pw).min(vx + vw).round(), (y + ph).min(vy + vh).round());
                    if x1 > x0 && y1 > y0 { c.replace_rect(x0, y0, x1 - x0, y1 - y0, brackhorn_app::Color::rgba(0.0, 0.0, 0.0, 0.0)); }
                }
            }
            _ => {}
        }
        if self.show.is_some() { return; }
        self.draw_edit(c, ctx);

        if let Some(facts) = &self.details {
            let (cw, ch) = (341.0_f32.min(vw - 24.0), 46.0 + facts.len() as f32 * 38.0 + 8.0);
            let (x, y) = (vx + vw - cw - 16.0, vy + 16.0);
            c.shadow(x, y, cw, ch, 14.0, 8.0, brackhorn_app::Color::rgba(0.0, 0.0, 0.0, 1.0));
            c.rounded_rect(x, y, cw, ch, 14.0, p.surface);
            c.rounded_rect_outline(x, y, cw, ch, 14.0, 1.0, p.outline_variant);
            c.text(f, "Details", x + 20.0, y + 27.0, 16.0, Weight::Medium, Align::Start, p.on_surface);
            for (i, (what, is)) in facts.iter().enumerate() {
                let ly = y + 46.0 + i as f32 * 38.0;
                if !what.is_empty() { c.rounded_rect(x + 20.0, ly, cw - 40.0, 1.0, 0.0, p.outline_variant); }
                c.text(f, what, x + 20.0, ly + 19.0, 13.5, Weight::Regular, Align::Start, p.on_surface_variant);
                c.text(f, &Canvas::ellipsize(f, is, 13.5, Weight::Medium, cw - 132.0), x + 112.0, ly + 19.0, 13.5, Weight::Medium, Align::Start, p.on_surface);
            }
        }

        // Toolbar.
        let bar = self.bar_h(w);
        let buttons = self.buttons(ctx);
        for b in buttons.iter().filter(|b| b.y >= bar || b.h > 32.0) { self.draw_button(c, b); }
        c.rounded_rect(0.0, 0.0, w, bar, 0.0, p.surface_container);
        c.rounded_rect(0.0, bar - 1.0, w, 1.0, 0.0, p.outline_variant);
        for b in buttons.iter().filter(|b| b.y < bar && b.h <= 32.0) { self.draw_button(c, b); }
        if self.asks() {
            let room = buttons.iter().map(|b| b.x).fold(w, f32::min) - 36.0;
            c.text(f, &Canvas::ellipsize(f, "Keep your changes?", 13.0, Weight::Medium, room), 18.0, BAR_H / 2.0, 13.0, Weight::Medium, Align::Start, p.on_surface);
            return;
        }
        c.text(f, &self.status(), 104.0, BAR_H / 2.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
        if let Some((message, error)) = &self.message {
            let from = buttons.iter().find(|b| b.hit == Hit::ZoomIn).map_or(0.0, |b| b.x + b.w) + 16.0;
            let to = buttons.iter().filter(|b| b.y < 20.0 && b.x > from).map(|b| b.x).fold(w - 12.0, f32::min);
            c.text(f, &Canvas::ellipsize(f, message, 13.0, Weight::Regular, (to - from - 6.0).max(0.0)), from, BAR_H / 2.0, 13.0, Weight::Regular, Align::Start, if *error { p.error } else { p.on_surface_variant });
        }
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let (vx, vy, vw, vh) = self.view_rect(ctx);
        let (cx, cy) = (vx + vw / 2.0, vy + vh / 2.0);
        let ctrl = ctx.modifiers.ctrl;
        if self.show.is_some() {
            match e.keysym {
                Keysym::Escape | Keysym::q | Keysym::F5 | Keysym::F11 => self.stop_show(ctx),
                Keysym::space => { self.paused = !self.paused; if !self.paused { self.next_in_show(ctx); } }
                Keysym::Right | Keysym::Page_Down => { self.step(1, ctx); self.next_in_show(ctx); }
                Keysym::Left | Keysym::Page_Up => { self.step(-1, ctx); self.next_in_show(ctx); }
                _ => {}
            }
            return;
        }
        if self.asks() {
            match e.keysym { Keysym::Escape => self.act(Hit::Stay, 0.0, ctx), Keysym::Return | Keysym::KP_Enter => self.act(Hit::SaveCopy, 0.0, ctx), _ => {} }
            return;
        }
        match e.keysym {
            Keysym::c | Keysym::C if ctrl => return if matches!(self.doc, Doc::Image(..)) { self.copy(ctx) },
            Keysym::z | Keysym::Z if ctrl => return self.undelete(ctx),
            Keysym::s | Keysym::S if ctrl => return if self.editing.is_some() { self.save(!self.path().is_some_and(|p| writes(p)), ctx) },
            Keysym::e | Keysym::E => return self.act(Hit::Edit, 0.0, ctx),
            Keysym::i | Keysym::I => return self.act(Hit::Details, 0.0, ctx),
            Keysym::F5 if self.editing.is_none() && matches!(self.doc, Doc::Image(..)) && self.files.len() > 1 => return self.act(Hit::Show, 0.0, ctx),
            Keysym::Delete if self.editing.is_none() => return self.delete(ctx),
            _ if self.editing.is_some() => {
                match e.keysym {
                    Keysym::Escape => self.leave(Leave::Stop, ctx),
                    Keysym::r | Keysym::R => self.act(Hit::Turn, 0.0, ctx),
                    Keysym::m | Keysym::M => self.act(Hit::Mirror, 0.0, ctx),
                    _ => {}
                }
                return;
            }
            Keysym::Escape if self.details.is_some() => { self.details = None; self.sync_picture(ctx); return ctx.redraw(); }
            _ => {}
        }
        match e.keysym {
            Keysym::Right | Keysym::space | Keysym::Page_Down => self.step(1, ctx),
            Keysym::Left | Keysym::BackSpace | Keysym::Page_Up => self.step(-1, ctx),
            Keysym::plus | Keysym::equal | Keysym::KP_Add => self.zoom_at(1.25, cx, cy, ctx),
            Keysym::minus | Keysym::KP_Subtract => self.zoom_at(0.8, cx, cy, ctx),
            Keysym::_0 => {
                self.reset_view(ctx);
                self.ensure_pdf_render(ctx);
            }
            Keysym::_1 => {
                let target = 1.0 / ctx.scale;
                self.zoom_at(target / self.zoom, cx, cy, ctx);
            }
            Keysym::r => {
                self.rotation = (self.rotation + 1) % 4;
                self.reset_view(ctx);
            }
            Keysym::Escape | Keysym::q => ctx.close(),
            Keysym::Up => self.center.1 -= 60.0 / self.zoom,
            Keysym::Down => self.center.1 += 60.0 / self.zoom,
            _ => {}
        }
        self.sync_picture(ctx);
        ctx.redraw();
    }

    fn resized(&mut self, ctx: &mut Ctx<Self>) {
        self.sync_picture(ctx);
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        match ev {
            Pointer::Motion { x, y } => {
                if let Some((sx, sy, start)) = self.drag {
                    self.center = (start.0 - (x - sx) / self.zoom, start.1 - (y - sy) / self.zoom);
                    self.fit = false;
                    // Panning only moves the GPU layer: no redraw, unless it shows through the page.
                    self.sync_picture(ctx);
                    if self.over() { ctx.redraw(); }
                }
                match self.editing.as_ref().and_then(|e| e.drag) {
                    Some(Pull::Slider(i)) => return self.pull_slider(i, x, ctx),
                    Some(Pull::Cut(grip, sx, sy, from)) => {
                        let (Some((_, _, pw, ph)), Some((cw, ch))) = (self.picture_rect(ctx), self.content_size()) else { return };
                        if let Some(e) = &mut self.editing {
                            let shape = SHAPES[e.shape].1;
                            e.edits.cut = edit::dragged(from, grip, (x - sx) / pw, (y - sy) / ph, (shape > 0.0).then_some(shape * ch / cw));
                        }
                        return ctx.redraw();
                    }
                    None => {}
                }
                let hover = self.hit(x, y, ctx);
                if hover != self.hover {
                    self.hover = hover;
                    ctx.redraw();
                }
            }
            Pointer::Press { x, y, button: BTN_LEFT } => {
                if self.show.is_some() { self.step(1, ctx); return self.next_in_show(ctx); }
                if let Some(hit) = self.hit(x, y, ctx) { return self.act(hit, x, ctx); }
                if self.asks() || y < self.bar_h(ctx.width) { return; }
                if self.editing.is_some() {
                    let grip = self.grip(x, y, ctx).filter(|_| x < ctx.width - PANEL);
                    if let (Some(grip), Some(e)) = (grip, &mut self.editing) { e.drag = Some(Pull::Cut(grip, x, y, e.edits.cut)); }
                    return;
                }
                let now = Instant::now();
                if self.last_click.is_some_and(|t| now.duration_since(t).as_millis() < 400) {
                    // Double click: toggle between fit and 100%.
                    self.last_click = None;
                    if self.fit {
                        let target = 1.0 / ctx.scale;
                        self.zoom_at(target / self.zoom, x, y, ctx);
                    } else {
                        self.reset_view(ctx);
                        self.ensure_pdf_render(ctx);
                        self.sync_picture(ctx);
                    }
                } else {
                    self.last_click = Some(now);
                    self.drag = Some((x, y, self.center));
                }
                ctx.redraw();
            }
            Pointer::Press { button: BTN_RIGHT, .. } => {}
            Pointer::Release { .. } => {
                self.drag = None;
                if let Some(Pull::Slider(_)) = self.editing.as_mut().and_then(|e| e.drag.take()) { self.try_on(ctx); }
                self.ensure_pdf_render(ctx);
            }
            Pointer::Scroll { x, y, dy, discrete, .. } => {
                if self.show.is_some() { return; }
                if self.editing.is_some() {
                    let room = (PANEL_H - (ctx.height - self.bar_h(ctx.width))).max(0.0);
                    let over = x >= ctx.width - PANEL;
                    if let Some(e) = self.editing.as_mut().filter(|_| over) {
                        e.scroll = (e.scroll + if discrete != 0 { discrete as f32 * 40.0 } else { dy }).clamp(0.0, room);
                        ctx.redraw();
                    }
                    return;
                }
                let pdf = matches!(self.doc, Doc::Pdf { .. });
                if pdf && !ctx.modifiers.ctrl {
                    // Scroll the page; past the ends, turn the page.
                    let before = self.center.1;
                    self.center.1 += dy / self.zoom;
                    if let Some((_, ch)) = self.content_size() {
                        let (_, _, _, vh) = self.view_rect(ctx);
                        let half = vh / 2.0 / self.zoom;
                        let (lo, hi) = (half.min(ch / 2.0), (ch - half).max(ch / 2.0));
                        self.center.1 = self.center.1.clamp(lo, hi);
                        if self.center.1 == before && dy.abs() > 0.0 {
                            self.step(if dy > 0.0 { 1 } else { -1 }, ctx);
                        }
                    }
                    self.sync_picture(ctx);
                    if self.over() { ctx.redraw(); }
                    return;
                }
                let notches = if discrete != 0 { discrete as f32 } else { dy / 15.0 };
                if notches != 0.0 {
                    self.zoom_at(1.15f32.powf(-notches), x, y, ctx);
                }
            }
            _ => {}
        }
    }
}

/// Draws a toolbar icon. Every icon shares one stroke width rounded to whole
/// device pixels, and straight strokes sit on the pixel grid, so none of
/// them reads thinner or blurrier than the others at fractional scales.
fn toolbar_icon(c: &mut Canvas, hit: Hit, cx: f32, cy: f32, color: brackhorn_app::Color) {
    use tiny_skia::PathBuilder;
    let s = c.scale;
    let px = (1.75 * s).round().max(1.0);
    let w = px / s;
    // Centre a stroke of width `w` on the pixel grid.
    let snap = |v: f32| ((v * s - px / 2.0).round() + px / 2.0) / s;
    let (cx, cy) = (snap(cx), snap(cy));
    let r = 6.0; // half-extent of every glyph
    let seg = |c: &mut Canvas, pts: &[(f32, f32)]| {
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for &(x, y) in &pts[1..] {
            pb.line_to(x, y);
        }
        if let Some(path) = pb.finish() {
            c.stroke_path(&path, w, color);
        }
    };
    match hit {
        Hit::Prev | Hit::Next => {
            let d = if hit == Hit::Prev { -1.0 } else { 1.0 };
            let tip = cx + d * r;
            seg(c, &[(cx - d * r, cy), (tip, cy)]);
            seg(c, &[(tip - d * 5.0, cy - 5.0), (tip, cy), (tip - d * 5.0, cy + 5.0)]);
        }
        Hit::ZoomOut => seg(c, &[(cx - r, cy), (cx + r, cy)]),
        Hit::ZoomIn => {
            seg(c, &[(cx - r, cy), (cx + r, cy)]);
            seg(c, &[(cx, cy - r), (cx, cy + r)]);
        }
        _ => {
            let (x0, y0) = (snap(cx - r + 1.0), snap(cy - r + 1.0));
            let (x1, y1) = (snap(cx + r - 1.0), snap(cy + r - 1.0));
            if let Some(path) = brackhorn_app::canvas::rounded_rect_path(x0, y0, x1 - x0, y1 - y0, 1.75) {
                c.stroke_path(&path, w, color);
            }
        }
    }
}

fn main() {
    let arg = std::env::args().nth(1).map(|a| PathBuf::from(a.strip_prefix("file://").unwrap_or(&a).to_string()));
    let (files, index) = match &arg {
        Some(path) if is_pdf(path) => (vec![path.clone()], 0),
        Some(path) => {
            // Browse the other images in the same folder.
            let dir = path.parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
            let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map(|r| r.flatten().map(|e| e.path()).filter(|p| IMAGE_EXTS.contains(&ext(p).as_str())).collect())
                .unwrap_or_default();
            files.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
            let index = files.iter().position(|p| p == path).unwrap_or_else(|| {
                files.insert(0, path.clone());
                0
            });
            (files, index)
        }
        None => (Vec::new(), 0),
    };
    let opened_size = files.get(index).filter(|p| !is_pdf(p)).and_then(|p| image_size(p));
    brackhorn_app::run(Viewer {
        opened_size,
        palette: AppPalette::load(),
        fonts: brackhorn_app::fonts(),
        doc: if files.is_empty() { Doc::Empty } else { Doc::Loading },
        files,
        index,
        zoom: 1.0,
        fit: true,
        center: (0.0, 0.0),
        rotation: 0,
        drag: None,
        last_click: None,
        hover: None,
        generation: 0,
        details: None,
        editing: None,
        show: None,
        paused: false,
        message: None,
        trashed: None,
    });
}
