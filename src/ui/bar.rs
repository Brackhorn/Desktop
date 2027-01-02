//! A Windows 10 style taskbar: start, search, task view, app buttons, tray and clock.

use smithay::{
    backend::renderer::gles::GlesRenderer,
    utils::{Logical, Point, Rectangle},
};

use super::{
    Hit, Layer, Ui, UiInfo,
    canvas::{Align, Canvas, Symbol, Weight},
    hash_of,
};
use crate::{config::{Edge, Names, Size}, render::BrackhornElement, tray::NetworkLink};
use resvg::tiny_skia::Pixmap;

const SEARCH_W: f32 = 300.0;
/// One with its name beside it is this wide where there's room, and only its icon where it would be narrower than the second.
const NAMED: (f32, f32) = (172.0, 104.0);
/// The bar's end that shows the desktop.
const END: f32 = 8.0;
const TRAY_ICON: f32 = 20.0;
/// Width of every tray button (status icons and apps alike) so they share one grid.
/// KDE Plasma spacing: a 20px icon with about 5px of air on each side.
const TRAY_SLOT: f32 = 30.0;

pub(super) fn volume_symbol(volume: Option<(f32, bool)>) -> Symbol {
    match volume {
        Some((value, muted)) if muted || value <= 0.0 => Symbol::VolumeMute,
        Some((value, _)) => Symbol::VolumeLevel((value * 3.0).round().clamp(1.0, 3.0) as u8),
        None => Symbol::VolumeLevel(3),
    }
}

/// The app's own icon redrawn as a single-colour glyph in the taskbar's text colour, the
/// way Steam's tray icon looks. A flat silhouette would turn full-colour icons (VLC's
/// cone, a sticky note) into blobs, so the picture is kept as shading in that one colour:
/// the parts of the icon that are closest to the text colour (its light parts on a dark
/// bar, its dark parts on a light bar) are drawn solid, and the rest fade towards
/// transparent, never below `FLOOR` so the outline survives. An icon that is already one
/// colour (a symbolic glyph, Steam's white logo) is drawn solid.
fn symbolic_icon(icon: &Pixmap, color: brackhorn_ui::Color) -> Pixmap {
    const FLOOR: f32 = 0.3;
    let mut out = icon.clone();
    let luma = |p: &[u8]| {
        let unpremultiply = 255.0 / f32::from(p[3].max(1));
        ((0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])) * unpremultiply / 255.0)
            .min(1.0)
    };
    let visible = || icon.data().chunks_exact(4).filter(|p| p[3] > 128).map(luma);
    let (low, high) = visible().fold((1.0f32, 0.0f32), |(low, high), b| (low.min(b), high.max(b)));
    let one_colour = high - low < 0.12;
    let light_ink = 0.2126 * color.r + 0.7152 * color.g + 0.0722 * color.b > 0.5;
    for pixel in out.data_mut().chunks_exact_mut(4) {
        let alpha = f32::from(pixel[3]) / 255.0;
        let weight = if one_colour {
            1.0
        } else {
            let t = ((luma(pixel) - low) / (high - low)).clamp(0.0, 1.0);
            FLOOR + (1.0 - FLOOR) * if light_ink { t } else { 1.0 - t }
        };
        let a = alpha * weight * color.a;
        pixel[0] = (color.r * a * 255.0).round() as u8;
        pixel[1] = (color.g * a * 255.0).round() as u8;
        pixel[2] = (color.b * a * 255.0).round() as u8;
        pixel[3] = (a * 255.0).round() as u8;
    }
    out
}

/// Share of the tray icon square a glyph's visible shape fills, whatever padding the app
/// drew around it, so every tray icon has the same size and sits centred in its slot.
const GLYPH_FILL: f32 = 0.8;

/// `icon` with its transparent padding trimmed, scaled so its longer side is
/// `GLYPH_FILL` of `px`, and centred in a `px`×`px` square. The padding is measured on
/// `shape`, the same picture before any fading: [`symbolic_icon`] can leave only a small
/// part of an icon solid, and framing that part would zoom in on it.
fn fit(icon: &Pixmap, shape: &Pixmap, px: u32) -> Pixmap {
    use resvg::tiny_skia::{FilterQuality, PixmapPaint, Transform};
    let (w, h) = (icon.width(), icon.height());
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for (i, p) in shape.data().chunks_exact(4).enumerate() {
        // Measure the solid shape only: a faint drop shadow or glow (Steam's tray PNG
        // has one) must not make an icon look smaller than the others.
        if p[3] > 128 {
            let (x, y) = (i as u32 % w, i as u32 / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
        }
    }
    let mut out = Pixmap::new(px, px).expect("tray icon size is non-zero");
    if x1 <= x0 || y1 <= y0 {
        return out;
    }
    let (bw, bh) = ((x1 - x0) as f32, (y1 - y0) as f32);
    let s = px as f32 * GLYPH_FILL / bw.max(bh);
    let (dx, dy) = ((px as f32 - bw * s) / 2.0 - x0 as f32 * s, (px as f32 - bh * s) / 2.0 - y0 as f32 * s);
    // Drawn at SUPER× the size and box-averaged down, so edges get real coverage-based
    // antialiasing instead of the stair steps a single resample leaves when shrinking.
    const SUPER: u32 = 4;
    let k = SUPER as f32;
    let mut big = Pixmap::new(px * SUPER, px * SUPER).expect("tray icon size is non-zero");
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    big.draw_pixmap(0, 0, icon.as_ref(), &paint, Transform::from_row(s * k, 0.0, 0.0, s * k, dx * k, dy * k), None);
    let (src, bw) = (big.data(), (px * SUPER) as usize);
    for (i, pixel) in out.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = ((i as u32 % px * SUPER) as usize, (i as u32 / px * SUPER) as usize);
        let mut sum = [0u32; 4];
        for sy in 0..SUPER as usize { for sx in 0..SUPER as usize {
            let j = ((y + sy) * bw + x + sx) * 4;
            for c in 0..4 { sum[c] += u32::from(src[j + c]); }
        }}
        let n = SUPER * SUPER;
        for c in 0..4 { pixel[c] = ((sum[c] + n / 2) / n) as u8; }
    }
    out
}

/// Alpha at or below this is a shadow or glow baked into the icon, not part of the glyph.
const HALO_ALPHA: f32 = 64.0;

/// Whether `icon` has a baked-in shadow or glow: faint pixels two or more pixels away
/// from the solid shape. A clean vector glyph's faint pixels are only its one-pixel
/// antialiased edge, which must be kept or the glyph looks jagged.
fn has_halo(icon: &Pixmap) -> bool {
    let (w, h) = (icon.width() as i32, icon.height() as i32);
    let alpha = |x: i32, y: i32| icon.data()[((y * w + x) * 4 + 3) as usize];
    (0..h).any(|y| (0..w).any(|x| {
        let a = alpha(x, y);
        a > 0 && f32::from(a) <= HALO_ALPHA && !(-1..=1).any(|oy| (-1..=1).any(|ox| {
            let (nx, ny) = (x + ox, y + oy);
            (0..w).contains(&nx) && (0..h).contains(&ny) && alpha(nx, ny) > 128
        }))
    }))
}

/// A symbolic icon redrawn in `color`, keeping only its shape and transparency. A faint
/// halo around the shape is dropped so every glyph has the same crisp edge.
fn tint(icon: &Pixmap, color: brackhorn_ui::Color) -> Pixmap {
    let mut out = icon.clone();
    let cut = if has_halo(icon) { HALO_ALPHA } else { 0.0 };
    for pixel in out.data_mut().chunks_exact_mut(4) {
        let a = ((f32::from(pixel[3]) - cut) / (255.0 - cut)).clamp(0.0, 1.0) * color.a;
        pixel[0] = (color.r * a * 255.0).round() as u8;
        pixel[1] = (color.g * a * 255.0).round() as u8;
        pixel[2] = (color.b * a * 255.0).round() as u8;
        pixel[3] = (a * 255.0).round() as u8;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbolic_tray_icons_take_the_text_colour() {
        let light = brackhorn_ui::Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        let glyph = pixmap(&[[36, 31, 49, 255], [18, 15, 24, 128], [0, 0, 0, 0], [8, 8, 8, 40]]);
        let out = tint(&glyph, light);
        assert_eq!(&out.data()[..4], [255, 255, 255, 255]);
        assert!(out.data()[7] > 64 && out.data()[7] < 128);
        // A faint shadow pixel is dropped.
        assert_eq!(&out.data()[8..], [0; 8]);
    }

    #[test]
    fn tray_icon_names_prefer_monochrome_variants() {
        let names = super::super::icons::symbolic_names("telegram");
        assert_eq!(names[0], "telegram-tray-symbolic");
        assert!(names.contains(&"telegram-panel".to_string()) && names.contains(&"telegram_tray_mono".to_string()));
        assert_eq!(super::super::icons::symbolic_names("nm-signal-75-symbolic"), ["nm-signal-75-symbolic"]);
        assert!(super::super::icons::symbolic_names("").is_empty());
    }

    fn pixmap(pixels: &[[u8; 4]]) -> Pixmap {
        let mut out = Pixmap::new(pixels.len() as u32, 1).unwrap();
        out.data_mut().copy_from_slice(&pixels.concat());
        out
    }

    #[test]
    fn tray_icons_lose_their_colour_but_keep_the_picture() {
        let dark = brackhorn_ui::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
        let light = brackhorn_ui::Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        // Steam's white glyph on transparency must show on a light taskbar too.
        let glyph = pixmap(&[[255, 255, 255, 255], [0, 0, 0, 0], [0, 0, 0, 0], [0, 0, 0, 0]]);
        assert_eq!(symbolic_icon(&glyph, dark).data(), [0, 0, 0, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(symbolic_icon(&glyph, light).data()[..4], [255, 255, 255, 255]);
        // A coloured icon (orange cone, white stripe, transparent corner, dark base) becomes
        // a white glyph on a dark bar: the stripe solid, the cone shaded, the base faint.
        let cone = pixmap(&[[255, 136, 0, 255], [255, 255, 255, 255], [0, 0, 0, 0], [20, 10, 0, 255]]);
        let out = symbolic_icon(&cone, light);
        for p in out.data().chunks_exact(4) {
            assert!(p[0] == p[1] && p[1] == p[2] && p[2] == p[3]);
        }
        assert_eq!(&out.data()[4..12], [255, 255, 255, 255, 0, 0, 0, 0]);
        assert!(out.data()[0] > out.data()[12] && out.data()[0] < 255 && out.data()[12] >= 76);
        // On a light bar the same icon is drawn in black, its dark base now the solid part.
        let out = symbolic_icon(&cone, dark);
        assert!(out.data().chunks_exact(4).all(|p| p[0] == 0 && p[1] == 0 && p[2] == 0));
        assert!(out.data()[15] == 255 && out.data()[7] >= 76 && out.data()[7] < out.data()[3]);
    }

    #[test]
    fn tray_icons_are_trimmed_to_one_size_and_centred() {
        // A small glyph in one corner of a big canvas and one filling its canvas end up alike.
        let mut small = Pixmap::new(40, 40).unwrap();
        let mut full = Pixmap::new(40, 40).unwrap();
        for y in 0..40 { for x in 0..40 {
            let i = ((y * 40 + x) * 4) as usize;
            if x < 10 && y < 10 { small.data_mut()[i..i + 4].copy_from_slice(&[255; 4]); }
            full.data_mut()[i..i + 4].copy_from_slice(&[255; 4]);
        }}
        // The same glyph with a faint 2px shadow ring around it is not shrunk by the ring.
        let mut halo = Pixmap::new(40, 40).unwrap();
        for y in 0..40 { for x in 0..40 {
            let i = ((y * 40 + x) * 4) as usize;
            let a = if (2..12).contains(&x) && (2..12).contains(&y) { 255 } else if x < 14 && y < 14 { 40 } else { 0 };
            halo.data_mut()[i..i + 4].copy_from_slice(&[a; 4]);
        }}
        let white = brackhorn_ui::Color { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };
        for icon in [small, full, tint(&halo, white)] {
            let out = fit(&icon, &icon, 20);
            let rows: Vec<u32> = (0..20).filter(|&y| out.pixel(10, y).unwrap().alpha() > 128).collect();
            assert_eq!((rows.len(), rows[0]), (16, 2));
            assert_eq!(out.pixel(0, 10).unwrap().alpha(), 0);
        }
    }

    #[test]
    fn a_faded_icon_is_framed_by_its_whole_shape() {
        // A big white disc with a small red badge: on a light bar only the badge stays
        // solid, but the icon must keep the frame of the whole picture.
        let mut icon = Pixmap::new(40, 40).unwrap();
        for y in 0..40 { for x in 0..40 {
            let px = if x >= 30 && y < 10 { [200, 0, 0, 255] } else { [255; 4] };
            icon.data_mut()[((y * 40 + x) * 4) as usize..][..4].copy_from_slice(&px);
        }}
        let dark = brackhorn_ui::Color { r: 0.0, g: 0.0, b: 0.0, a: 1.0 };
        let out = fit(&symbolic_icon(&icon, dark), &icon, 20);
        // Drawn at its normal size, the badge covers only the top right corner.
        assert_eq!(out.pixel(16, 3).unwrap().alpha(), 255);
        assert!(out.pixel(4, 16).unwrap().alpha() < 128);
        assert!(out.pixel(4, 16).unwrap().alpha() > 0);
    }

    #[test]
    fn the_bar_and_the_rest_make_a_whole_screen_on_every_side() {
        let screen = Rectangle::new((1920, 0).into(), (1280, 800).into());
        for edge in [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right] {
            let (bar, rest) = (bar_rect(screen, edge), beside(screen, edge));
            assert!(!bar.overlaps(rest), "{edge:?}");
            assert_eq!(bar.merge(rest), Rectangle::from_size(screen.size), "{edge:?}");
            assert_eq!(bar.size.w * bar.size.h + rest.size.w * rest.size.h, 1280 * 800, "{edge:?}");
            assert!(bar.contains_rect(edge_strip(screen, edge)), "{edge:?}: called from where it comes out");
        }
    }

    #[test]
    fn an_icon_goes_where_its_put_and_the_others_keep_their_order() {
        let keys = || ["a", "b", "c", "d"].map(String::from).to_vec();
        assert_eq!(placed(keys(), "a", "c"), ["b", "c", "a", "d"]);
        assert_eq!(placed(keys(), "d", "b"), ["a", "d", "b", "c"]);
        assert_eq!(placed(keys(), "x", "b"), keys());
    }

    #[test]
    fn names_are_shown_only_where_they_fit() {
        assert_eq!(widths(&[true, true, false], 48.0, 800.0), [172.0, 172.0, 48.0]);
        assert_eq!(widths(&[true, true, false], 48.0, 300.0), [126.0, 126.0, 48.0]);
        assert_eq!(widths(&[true, true, false], 48.0, 200.0), [48.0; 3]);
        assert!(widths(&[], 48.0, 200.0).is_empty());
    }

    #[test]
    fn volume_icon_tracks_zero_mute_and_wave_levels() {
        assert!(matches!(volume_symbol(Some((0.0, false))), Symbol::VolumeMute));
        assert!(matches!(volume_symbol(Some((1.0, true))), Symbol::VolumeMute));
        for (value, expected) in [(0.01, 1), (0.5, 2), (1.0, 3), (1.5, 3)] {
            assert!(matches!(volume_symbol(Some((value, false))), Symbol::VolumeLevel(level) if level == expected));
        }
        assert!(matches!(volume_symbol(None), Symbol::VolumeLevel(3)));
    }
}

/// The taskbar's rect relative to its output.
pub fn bar_rect(output: Rectangle<i32, Logical>, edge: Edge) -> Rectangle<i32, Logical> {
    let (w, h) = (output.size.w, output.size.h);
    match edge {
        Edge::Bottom => Rectangle::new((0, h - super::bar_height()).into(), (w, super::bar_height()).into()),
        Edge::Top => Rectangle::new((0, 0).into(), (w, super::bar_height()).into()),
        Edge::Left => Rectangle::new((0, 0).into(), (super::bar_width(), h).into()),
        Edge::Right => Rectangle::new((w - super::bar_width(), 0).into(), (super::bar_width(), h).into()),
    }
}

/// How much of a screen the bar takes on its side.
pub fn thickness(edge: Edge) -> i32 { if upright(edge) { super::bar_width() } else { super::bar_height() } }
/// Down a side instead of along the top or bottom.
pub fn upright(edge: Edge) -> bool { matches!(edge, Edge::Left | Edge::Right) }

/// `area` without `by` on that side.
pub fn without(mut area: Rectangle<i32, Logical>, edge: Edge, by: i32) -> Rectangle<i32, Logical> {
    match edge {
        Edge::Bottom => area.size.h -= by,
        Edge::Top => { area.loc.y += by; area.size.h -= by; }
        Edge::Left => { area.loc.x += by; area.size.w -= by; }
        Edge::Right => area.size.w -= by,
    }
    area
}

/// The rest of the screen, relative to its output: where menus and notices open.
pub fn beside(output: Rectangle<i32, Logical>, edge: Edge) -> Rectangle<i32, Logical> {
    without(Rectangle::from_size(output.size), edge, thickness(edge))
}

/// The screen's very edge, where a hidden bar is called.
pub fn edge_strip(output: Rectangle<i32, Logical>, edge: Edge) -> Rectangle<i32, Logical> {
    let (w, h) = (output.size.w, output.size.h);
    match edge {
        Edge::Bottom => Rectangle::new((0, h - 2).into(), (w, 2).into()),
        Edge::Top => Rectangle::new((0, 0).into(), (w, 2).into()),
        Edge::Left => Rectangle::new((0, 0).into(), (2, h).into()),
        Edge::Right => Rectangle::new((w - 2, 0).into(), (2, h).into()),
    }
}

/// One taskbar button: a pinned app and/or a group of windows of the same app.
#[derive(Debug, Clone)]
pub struct BarItem {
    pub hit: Hit,
    pub app: Option<usize>,
    pub app_id: String,
    /// Window ids, most recently used first.
    pub windows: Vec<usize>,
    pub focused: bool,
    pub all_minimized: bool,
    pub pinned: bool,
}

/// An icon that's being held, maybe to put it in another place.
#[derive(Debug, Clone)]
pub struct Slide {
    pub hit: Hit,
    key: String,
    /// Along the bar: where it was taken, and where it is.
    from: f64,
    at: f64,
    pub moved: bool,
    /// The screen whose bar it's on.
    screen: Rectangle<i32, Logical>,
}

/// `keys` with `key` where `to` is now.
fn placed(mut keys: Vec<String>, key: &str, to: &str) -> Vec<String> {
    keys.dedup();
    let (Some(a), Some(b)) = (keys.iter().position(|k| k == key), keys.iter().position(|k| k == to)) else { return keys };
    let k = keys.remove(a);
    keys.insert(b, k);
    keys
}

/// How wide each button of the apps is, in `room`, for these that want their name shown or not.
fn widths(wants: &[bool], icon: f32, room: f32) -> Vec<f32> {
    let named = wants.iter().filter(|w| **w).count() as f32;
    let each = if named > 0.0 { ((room - icon * (wants.len() as f32 - named)) / named).floor().min(NAMED.0) } else { 0.0 };
    wants.iter().map(|w| if *w && each >= NAMED.1 { each } else { icon }).collect()
}

impl Ui {
    /// How much of the bar one button takes, and how big its picture is.
    fn cell(&self) -> f32 { match self.bar_is.size { Size::Small => 40.0, Size::Normal => 48.0, Size::Big => 58.0 } }
    fn picture(&self) -> f32 { match self.bar_is.size { Size::Small => 20.0, Size::Normal => 24.0, Size::Big => 32.0 } }

    pub fn bar_items(&self, info: &UiInfo) -> Vec<BarItem> {
        // Each screen's bar has what's on that screen.
        let info = &UiInfo { tasks: info.tasks.iter().filter(|t| t.here || !self.bar_is.every_screen).cloned().collect(), occupied: Vec::new(), settings: None, ..*info };
        let mut items: Vec<BarItem> = Vec::new();
        let mut used = vec![false; info.tasks.len()];
        let app_of: Vec<Option<usize>> = info.tasks.iter().map(|t| self.app_for_app_id(&t.app_id)).collect();
        for pin in &self.taskbar_pins {
            let Some(app) = self.app_by_id(pin) else { continue };
            let idx: Vec<usize> = (0..info.tasks.len()).filter(|&i| app_of[i] == Some(app)).collect();
            for &i in &idx {
                used[i] = true;
            }
            if self.bar_is.together || idx.len() < 2 { items.push(self.make_item(info, &idx, Some(app), true)); } else { for &i in &idx { items.push(self.make_item(info, &[i], Some(app), true)); } }
        }
        for i in 0..info.tasks.len() {
            if used[i] {
                continue;
            }
            // Group the remaining windows by app (or raw app id when unknown).
            let idx: Vec<usize> = (i..info.tasks.len())
                .filter(|&j| {
                    !used[j]
                        && match (app_of[i], app_of[j]) {
                            (Some(a), Some(b)) => a == b,
                            (None, None) => info.tasks[i].app_id == info.tasks[j].app_id,
                            _ => false,
                        }
                })
                .collect();
            for &j in &idx {
                used[j] = true;
            }
            if self.bar_is.together { items.push(self.make_item(info, &idx, app_of[i], false)); } else { for &j in &idx { items.push(self.make_item(info, &[j], app_of[j], false)); } }
        }
        // Where they were put by hand; what came later stands at the end.
        if !self.order.is_empty() { items.sort_by_key(|i| { let k = self.key_of(i); self.order.iter().position(|o| *o == k).unwrap_or(usize::MAX) }); }
        items
    }

    fn key_of(&self, item: &BarItem) -> String { item.app.map_or_else(|| item.app_id.clone(), |a| self.apps[a].id.clone()) }

    /// An icon is pressed; what that means shows when it's let go.
    pub fn slide_begin(&mut self, hit: Hit, screen: Rectangle<i32, Logical>, at: Point<f64, Logical>, info: &UiInfo) {
        let Some(item) = self.bar_items(info).into_iter().find(|i| i.hit == hit) else { return };
        let along = if upright(self.edge) { at.y - screen.loc.y as f64 } else { at.x - screen.loc.x as f64 };
        self.slide = Some(Slide { hit, key: self.key_of(&item), from: along, at: along, moved: false, screen });
    }

    /// The pointer moved while an icon is held: the others make room for it. True when something changed.
    pub fn slide_to(&mut self, at: Point<f64, Logical>, info: &UiInfo) -> bool {
        let up = upright(self.edge);
        let Some(s) = self.slide.as_mut() else { return false };
        s.at = if up { at.y - s.screen.loc.y as f64 } else { at.x - s.screen.loc.x as f64 };
        if !s.moved && (s.at - s.from).abs() < 9.0 { return false; }
        s.moved = true;
        let (key, along, bar) = (s.key.clone(), s.at as i32, bar_rect(s.screen, self.edge));
        let items = self.bar_items(info);
        let over = self.bar_hits((bar.size.w, bar.size.h), info).into_iter().find(|(r, h)| matches!(h, Hit::Task(_) | Hit::Pinned(_)) && if up { (r.loc.y..r.loc.y + r.size.h).contains(&along) } else { (r.loc.x..r.loc.x + r.size.w).contains(&along) });
        if let Some(to) = over.and_then(|(_, h)| items.iter().find(|i| i.hit == h)).map(|i| self.key_of(i)).filter(|k| *k != key) {
            self.order = placed(items.iter().map(|i| self.key_of(i)).collect(), &key, &to);
        }
        self.dirty = true;
        true
    }

    /// It's let go. The pinned ones stand as they do now from here on.
    pub fn slide_end(&mut self) -> Option<Slide> {
        let s = self.slide.take()?;
        if s.moved {
            let order = self.order.clone();
            self.taskbar_pins.sort_by_key(|p| order.iter().position(|o| o == p).unwrap_or(usize::MAX));
        }
        self.dirty = true;
        Some(s)
    }

    /// The little icons as they're drawn, each with its place among the programs; only once they've been looked for (`tray_icons`).
    pub fn tray_seen(&self, px: u32) -> Vec<(usize, Pixmap)> {
        self.tray_icon_cache.iter().find(|(k, _)| k.0 == self.tray_generation && k.1 == px).map(|(_, v)| v.iter().enumerate().filter_map(|(i, p)| Some((i, p.clone()?))).collect()).unwrap_or_default()
    }

    /// What's on an app's icon: a number, how far it is, or that it wants to be looked at.
    pub(super) fn badge(&self, item: &BarItem, info: &UiInfo) -> (Option<String>, Option<f32>) {
        if !self.bar_is.numbers { return (None, None); }
        let key = self.key_of(item);
        let ids = [item.app_id.to_lowercase(), key.to_lowercase()];
        let b = self.badges.of(&ids);
        let name = item.app.map(|a| self.apps[a].name.as_str()).unwrap_or_default();
        let since = self.looked.get(&key);
        let unread = if self.notes_seen || item.focused { 0 } else { self.notes.iter().filter(|n| !n.app_name.is_empty() && (n.app_name.eq_ignore_ascii_case(name) || ids.contains(&n.app_name.to_lowercase())) && since.is_none_or(|t| n.at > *t)).count() as i64 };
        let n = b.and_then(|b| b.count).unwrap_or(unread);
        let urgent = !item.focused && (b.is_some_and(|b| b.urgent) || info.tasks.iter().any(|t| t.urgent && item.windows.contains(&t.id)));
        (if n > 0 { Some(if n > 99 { "99+".into() } else { n.to_string() }) } else if urgent { Some("!".into()) } else { None }, b.and_then(|b| b.progress).filter(|_| !item.windows.is_empty()))
    }

    fn make_item(&self, info: &UiInfo, idx: &[usize], app: Option<usize>, pinned: bool) -> BarItem {
        let tasks: Vec<&super::TaskInfo> = idx.iter().map(|&i| &info.tasks[i]).collect();
        let focused = tasks.iter().any(|t| t.focused);
        let lead = tasks.iter().find(|t| t.focused).or(tasks.first()).map(|t| t.id);
        BarItem {
            hit: match lead {
                Some(id) => Hit::Task(id),
                None => Hit::Pinned(app.unwrap_or(0)),
            },
            app,
            app_id: tasks
                .first()
                .map(|t| t.app_id.clone())
                .or_else(|| app.map(|a| self.apps[a].id.clone()))
                .unwrap_or_default(),
            windows: tasks.iter().map(|t| t.id).collect(),
            focused,
            all_minimized: !tasks.is_empty() && tasks.iter().all(|t| t.minimized),
            pinned,
        }
    }

    fn bar_key(&self, info: &UiInfo, size: (i32, i32), scale: f64) -> u64 {
        let tasks: Vec<_> = info
            .tasks
            .iter()
            .map(|t| (t.id, t.app_id.clone(), t.focused, t.minimized, (t.here, t.urgent), (self.bar_is.names != Names::Never).then(|| t.title.clone())))
            .collect();
        hash_of(&(
            (size, self.edge, (scale * 1000.0) as i64, &self.taskbar_pins),
            (tasks, &self.clock_text, self.battery, format!("{:?}", self.hover)),
            (self.launcher.is_open(), &self.launcher.query, self.eleven(), self.sky.as_ref().map(|s| (&s.temp, &s.said, s.code))),
            (self.volume.map(|(v, m)| ((v * 100.0) as i32, m)), self.switcher.is_some() || self.overview || self.touched),
            (&self.bar_is, &self.meters, &self.order, self.slide.as_ref().filter(|s| s.moved).map(|s| (&s.key, s.at as i64))),
            self.bar_items(info).iter().map(|i| { let b = self.badge(i, info); (b.0, b.1.map(|p| (p * 200.0) as i32)) }).collect::<Vec<_>>(),
            (self.network, self.tray_generation, self.notes.is_empty(), self.notes_seen),
        ))
    }

    pub fn bar_element(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output_geo: Rectangle<i32, Logical>,
        scale: f64,
        info: &UiInfo,
    ) -> Option<BrackhornElement> {
        if !info.bar { return None; }
        let rect = bar_rect(output_geo, self.edge);
        let out = if !self.bar_hide { 1.0 } else if self.bar_out == Some(output_geo) { self.bar_slide.value() } else { 0.0 };
        if out <= 0.001 { return None; }
        let key = self.bar_key(info, (rect.size.w, rect.size.h), scale);
        if self.bar.get(output_name).is_none_or(|l| l.key != key) {
            let t = std::time::Instant::now();
            let size = (rect.size.w, rect.size.h);
            let canvas = if self.eleven() { self.draw_eleven_bar(size, output_geo.size, scale as f32, info) } else { self.draw_bar(size, scale as f32, info) };
            tracing::debug!(elapsed = ?t.elapsed(), "drew taskbar");
            self.bar.insert(output_name.to_string(), Layer::from_canvas(&canvas, rect, key));
        }
        let away = (1.0 - out) * thickness(self.edge) as f64;
        let offset = match self.edge { Edge::Bottom => (0.0, away), Edge::Top => (0.0, -away), Edge::Left => (-away, 0.0), Edge::Right => (away, 0.0) };
        self.bar.get(output_name)?.element(renderer, output_geo.loc, scale, 1.0, offset.into())
    }

    /// Hit regions relative to the taskbar's top-left corner.
    pub fn bar_hits(&mut self, size: (i32, i32), info: &UiInfo) -> Vec<(Rectangle<i32, Logical>, Hit)> {
        if self.eleven() { return self.eleven_hits(size, info); }
        let up = upright(self.edge);
        // Everything stands one after the other along the bar: `at` is how far along, `n` how much of it.
        let long = if up { size.1 } else { size.0 } as f32;
        let r = |at: f32, n: f32| -> Rectangle<i32, Logical> {
            let (at, n) = (at as i32, n.max(1.0) as i32);
            if up { Rectangle::new((0, at).into(), (super::bar_width(), n).into()) } else { Rectangle::new((at, 0).into(), (n, super::bar_height()).into()) }
        };
        let mut hits = Vec::new();
        let (icon, is) = (self.cell(), self.bar_is.clone());

        // Tray from the far end inwards.
        let mut rx = long;
        if is.end { rx -= END; hits.push((r(rx, END), Hit::DeskEnd)); }
        let clock_w = if up { 44.0 } else {
            // Whole pixels, so every slot left of the clock starts on a pixel edge. (Every digit counts as the same width: nothing moves each second.)
            let wide = |t: &str| Canvas::text_width(&self.fonts, &t.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect::<String>(), 12.0, Weight::Regular);
            wide(&self.clock_date()).max(wide(&self.clock_time())).ceil() + 20.0
        };
        if is.bell { rx -= TRAY_SLOT; hits.push((r(rx, TRAY_SLOT), Hit::Bell)); }
        rx -= clock_w;
        hits.push((r(rx, clock_w), Hit::Clock));
        for hit in [Hit::Volume, Hit::Network, Hit::Bluetooth].into_iter().chain((self.touched || is.keyboard).then_some(Hit::Keyboard)) {
            rx -= TRAY_SLOT;
            hits.push((r(rx, TRAY_SLOT), hit));
        }
        // An app with no usable icon would only be an empty button.
        let shown: Vec<usize> = self.tray_icons((TRAY_ICON * 2.0) as u32).iter().enumerate()
            .filter_map(|(index, icon)| icon.is_some().then_some(index)).collect();
        if shown.len() > 2 { rx -= TRAY_SLOT; hits.push((r(rx, TRAY_SLOT), Hit::TrayMore)); } else {
            for index in shown {
                rx -= TRAY_SLOT;
                hits.push((r(rx, TRAY_SLOT), Hit::Tray(index)));
            }
        }
        if self.battery.is_some() {
            // A little breathing room between the battery and the tray icons.
            let n = if up { 40.0 } else { 56.0 };
            rx -= 8.0 + n;
            hits.push((r(rx, n), Hit::Status));
        }
        // (on a small screen the apps need the room more)
        if is.meters && (up || long >= 900.0) {
            let n = if up { 66.0 } else { 108.0 };
            rx -= 4.0 + n;
            hits.push((r(rx, n), Hit::Meters));
        }

        let items = self.bar_items(info);
        let wants: Vec<bool> = items.iter().map(|i| !up && match is.names { Names::Never => false, Names::Open => !i.windows.is_empty(), Names::Always => true }).collect();
        let search_w = if !is.search { 0.0 } else if up { icon } else { SEARCH_W.min((long * 0.22).floor()) };
        let front = icon + search_w + if is.windows { icon } else { 0.0 };
        let each = widths(&wants, icon, rx - 8.0 - front);
        let mut x = 0.0;
        if is.middle {
            // In the middle of the screen, or as near it as the far end lets them.
            let all = front + each.iter().sum::<f32>();
            x = ((long - all) / 2.0).min(rx - 8.0 - all).max(0.0).floor();
        }
        hits.push((r(x, icon), Hit::LauncherButton));
        x += icon;
        if is.search { hits.push((r(x, search_w), Hit::Search)); x += search_w; }
        if is.windows { hits.push((r(x, icon), Hit::TaskView)); x += icon; }
        for (item, w) in items.into_iter().zip(each) {
            if x + w > rx - 8.0 {
                break;
            }
            hits.push((r(x, w), item.hit));
            x += w;
        }
        hits
    }

    /// Where a menu of something on the bar opens, for a click at `local`, and whether it grows upwards from there.
    pub fn bar_menu_anchor(&self, output: Rectangle<i32, Logical>, local: Point<i32, Logical>) -> (Point<i32, Logical>, bool) {
        let free = beside(output, self.edge);
        match self.edge {
            Edge::Bottom => ((local.x - 24, free.size.h - 4).into(), true),
            Edge::Top => ((local.x - 24, free.loc.y + 4).into(), false),
            Edge::Left => ((free.loc.x + 4, local.y - 24).into(), false),
            Edge::Right => ((free.size.w - 264, local.y - 24).into(), false),
        }
    }

    /// Each tray app's icon as a symbolic glyph in the taskbar's text colour, as KDE
    /// and GNOME trays show them: the monochrome (`-symbolic`, `-panel`, `_tray_mono`)
    /// version the app or icon theme provides. Apps without one fall back to their own
    /// icon (the image it sent, its themed icon, or one named after it) redrawn as a
    /// glyph in the same colour, so every tray icon matches Steam's.
    pub(crate) fn tray_icons(&mut self, px: u32) -> Vec<Option<Pixmap>> {
        // Icons are loaded at twice the size so trimming their padding and scaling them to
        // a common size stays sharp.
        let color = self.palette.on_surface;
        let key = (self.tray_generation, px, [color.r, color.g, color.b, color.a].map(f32::to_bits));
        if let Some((_, icons)) = self.tray_icon_cache.iter().find(|(k, _)| *k == key) {
            return icons.clone();
        }
        let icons = self.build_tray_icons(px, color);
        // Keep only the current generation (one entry per size: hit-testing and drawing
        // use different sizes).
        self.tray_icon_cache.retain(|(k, _)| k.0 == key.0 && k.2 == key.2);
        self.tray_icon_cache.push((key, icons.clone()));
        icons
    }

    fn build_tray_icons(&mut self, px: u32, color: brackhorn_ui::Color) -> Vec<Option<Pixmap>> {
        let (out_px, px) = (px, px * 2);
        let wanted: Vec<_> = self.tray_items.iter()
            .map(|item| (item.icon_name.clone(), item.id.to_ascii_lowercase(), item.icon.clone()))
            .collect();
        wanted.into_iter().map(|(name, id, sent)| {
            let named = |icons: &mut super::icons::IconLoader, name: &str| {
                (!name.is_empty()).then(|| icons.get(name, px).cloned()).flatten()
            };
            let mut symbolic = if name.starts_with('/') { vec![name.clone()] } else { super::icons::symbolic_names(&name) };
            symbolic.extend(super::icons::symbolic_names(&id));
            let glyph = self.icons.get_symbolic(&symbolic, px)
                .or_else(|| super::tray_glyphs::glyph(&name, px))
                .or_else(|| super::tray_glyphs::glyph(&id, px))
                .or_else(|| sent.as_deref().filter(|_| super::tray_glyphs::draws_own_shape(&id)).cloned());
            Some(match glyph {
                Some(glyph) => {
                    let icon = tint(&glyph, color);
                    fit(&icon, &icon, out_px)
                }
                None => {
                    let source = sent.map(|icon| (*icon).clone())
                        .or_else(|| named(&mut self.icons, &name))
                        .or_else(|| named(&mut self.icons, &id))?;
                    fit(&symbolic_icon(&source, color), &source, out_px)
                }
            })
        }).collect()
    }

    /// What an app said is read once its window is used.
    pub(super) fn looked_at(&mut self, items: &[BarItem]) {
        let Some(i) = items.iter().find(|i| i.focused) else { return };
        let key = self.key_of(i);
        self.badges.looked(&[i.app_id.to_lowercase(), key.to_lowercase()]);
        self.looked.insert(key, chrono::Local::now());
    }

    /// The icon that's being dragged, and where it is.
    pub(super) fn held_at(&self, items: &[BarItem]) -> Option<(Hit, f32)> {
        let s = self.slide.as_ref().filter(|s| s.moved)?;
        Some((items.iter().find(|i| self.key_of(i) == s.key)?.hit.clone(), s.at as f32))
    }

    fn draw_bar(&mut self, size: (i32, i32), scale: f32, info: &UiInfo) -> Canvas {
        let up = upright(self.edge);
        let mut hits = self.bar_hits(size, info);
        let items = self.bar_items(info);
        self.looked_at(&items);
        // The one that's held goes over the others.
        let held = self.held_at(&items);
        if let Some((h, _)) = &held && let Some(i) = hits.iter().position(|x| x.1 == *h) { let it = hits.remove(i); hits.push(it); }
        let tray_icons = self.tray_icons((TRAY_ICON * scale).ceil() as u32);
        let p = self.palette.clone();
        let fonts = self.fonts.clone();
        let (all_w, all_h) = (size.0 as f32, size.1 as f32);
        let mut c = Canvas::new(all_w, all_h, scale);
        c.rounded_rect(0.0, 0.0, all_w, all_h, 0.0, p.surface_container_lowest.with_alpha(self.solid));
        let hover_bg = p.secondary_container.with_alpha(0.3);
        let hovered = |hit: &Hit| self.hover.as_ref() == Some(hit);
        let (cell, pic) = (self.cell(), self.picture());

        for (rect, hit) in &hits {
            let (mut x, w) = (rect.loc.x as f32, rect.size.w as f32);
            let (mut y, h) = (rect.loc.y as f32, rect.size.h as f32);
            let lifted = held.as_ref().filter(|a| a.0 == *hit).map(|a| a.1);
            if let Some(at) = lifted { if up { y = (at - h / 2.0).clamp(0.0, all_h - h); } else { x = (at - w / 2.0).clamp(0.0, all_w - w); } }
            let cy = y + h / 2.0;
            match hit {
                Hit::LauncherButton => {
                    let open = self.launcher.is_open();
                    if open {
                        c.rounded_rect(x, y, w, h, 0.0, p.on_surface.with_alpha(0.14));
                    } else if hovered(hit) {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    let color = if hovered(hit) || open { p.primary } else { p.on_surface };
                    c.symbol(Symbol::Start, x + w / 2.0, cy, 28.0, color);
                }
                Hit::Search => {
                    // Flush with the bar: no fill and no outline (outlines are for windows).
                    if hovered(hit) || self.launcher.is_open() {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    c.symbol(Symbol::Search, if up { x + w / 2.0 } else { x + 22.0 }, cy, 18.0, p.on_surface_variant);
                    if up {
                        // (what's typed is shown in the menu itself)
                    } else if self.launcher.is_open() && !self.launcher.query.is_empty() {
                        let q = Canvas::ellipsize(&fonts, &self.launcher.query, 14.0, Weight::Regular, w - 60.0);
                        let tw = c.text(&fonts, &q, x + 44.0, cy, 14.0, Weight::Regular, Align::Start, p.on_surface);
                        c.rounded_rect(x + 46.0 + tw, cy - 9.0, 1.5, 18.0, 0.0, p.primary);
                    } else {
                        let label = Canvas::ellipsize(&fonts, "Type here to search", 14.0, Weight::Regular, w - 60.0);
                        c.text(&fonts, &label, x + 44.0, cy, 14.0, Weight::Regular, Align::Start, p.on_surface_variant);
                    }
                }
                Hit::TaskView => {
                    if hovered(hit) || self.switcher.is_some() || self.overview {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    c.symbol(Symbol::TaskView, x + w / 2.0, cy, 20.0, p.on_surface);
                }
                Hit::Task(_) | Hit::Pinned(_) => {
                    let Some(item) = items.iter().find(|i| &i.hit == hit) else {
                        continue;
                    };
                    let (number, far) = self.badge(item, info);
                    let running = !item.windows.is_empty() && lifted.is_none();
                    if lifted.is_some() {
                        c.rounded_rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, 9.0, p.surface_container_highest);
                    } else if item.focused {
                        c.rounded_rect(x, y, w, h, 0.0, p.on_surface.with_alpha(if hovered(hit) { 0.18 } else { 0.13 }));
                    } else if hovered(hit) {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    if running {
                        // Accent line on the screen's side: all of it when focused, inset when merely running.
                        let ucolor = if item.all_minimized { p.outline } else { p.primary };
                        let inset = if item.focused { 0.0 } else { 6.0 };
                        match self.edge {
                            Edge::Left => c.rounded_rect(x, y + inset, 2.5, h - inset * 2.0, 0.0, ucolor),
                            Edge::Right => c.rounded_rect(x + w - 2.5, y + inset, 2.5, h - inset * 2.0, 0.0, ucolor),
                            _ => c.rounded_rect(x + inset, y + h - 2.5, w - inset * 2.0, 2.5, 0.0, ucolor),
                        }
                        if item.windows.len() > 1 {
                            // A second, offset edge hints that several windows are grouped.
                            if up { c.rounded_rect(x + 10.0, y + h - 3.0, w - 20.0, 1.5, 0.0, ucolor); } else { c.rounded_rect(x + w - 3.0, y + 4.0, 1.5, h - 10.0, 0.0, ucolor); }
                        }
                    }
                    let named = !up && w > cell + 1.0;
                    let (ix, iy) = (if named { x + 12.0 } else { x + (w - pic) / 2.0 }, cy - pic / 2.0 - 1.0);
                    let px = (pic * scale).round() as u32;
                    let icon_name = self.icon_for_app_id(&item.app_id)
                        .or_else(|| item.app.and_then(|a| self.apps[a].icon.clone()));
                    let icon = icon_name
                        .and_then(|name| self.icons.get(&name, px).cloned())
                        .or_else(|| self.icons.get("application-x-executable", px).cloned());
                    let alpha = if item.all_minimized { 0.55 } else { 1.0 };
                    match icon {
                        Some(icon) => c.image(&icon, ix, iy, pic, pic, alpha),
                        None => {
                            let letter: String = item.app_id.chars().next().unwrap_or('?').to_uppercase().collect();
                            c.rounded_rect(ix, iy, pic, pic, 6.0, p.tertiary_container);
                            c.text(&fonts, &letter, ix + pic / 2.0, cy - 1.0, 12.0, Weight::Medium, Align::Center, p.on_tertiary_container);
                        }
                    }
                    if let Some(at) = far {
                        let (bx, by, bw) = (x + 5.0, y + h - 5.0, w - 10.0);
                        c.rounded_rect(bx, by, bw, 4.0, 2.0, p.surface_container_highest.layer(p.on_surface, 0.2));
                        c.rounded_rect(bx, by, (bw * at).max(4.0), 4.0, 2.0, brackhorn_ui::Color::from_u8(0x6f, 0xd4, 0x9a));
                    }
                    if let Some(n) = &number {
                        let bw = (Canvas::text_width(&fonts, n, 10.5, Weight::Medium) + 8.0).max(16.0);
                        let (bx, by) = ((ix + pic - 6.0).min(x + w - bw), (iy - 4.0).max(y + 1.0));
                        c.rounded_rect(bx, by, bw, 16.0, 8.0, p.primary_container);
                        c.text(&fonts, n, bx + bw / 2.0, by + 8.0, 10.5, Weight::Medium, Align::Center, p.on_primary_container);
                    }
                    if named {
                        // (one window says what it's about, more of them which app they are)
                        let title = if let [id] = item.windows[..] { info.tasks.iter().find(|t| t.id == id).map(|t| t.title.clone()).filter(|t| !t.trim().is_empty()) } else { None };
                        let words = title.or_else(|| item.app.map(|a| self.apps[a].name.clone())).or_else(|| super::apps::hidden_name(&item.app_id)).unwrap_or_else(|| item.app_id.clone());
                        let words = Canvas::ellipsize(&fonts, &words, 13.0, Weight::Regular, w - pic - 30.0);
                        c.text(&fonts, &words, ix + pic + 9.0, cy - 1.0, 13.0, Weight::Regular, Align::Start, p.on_surface.with_alpha(if item.all_minimized { 0.7 } else { 1.0 }));
                    }
                }
                Hit::Status => {
                    if hovered(hit) { c.rounded_rect(x, y, w, h, 0.0, hover_bg); }
                    if let Some((level, charging)) = self.battery {
                        // Icon and percentage centred as one group in the slot.
                        let label = format!("{level}%");
                        let (icon, gap) = (22.0, 2.0);
                        let group = icon + gap + Canvas::text_width(&fonts, &label, 11.0, Weight::Regular);
                        let left = (x + (w - group) / 2.0).round();
                        if up {
                            c.symbol(Symbol::Battery(level, charging), x + w / 2.0, cy - 8.0, icon, p.on_surface);
                            c.text(&fonts, &label, x + w / 2.0, cy + 10.0, 11.0, Weight::Regular, Align::Center, p.on_surface);
                        } else {
                            c.symbol(Symbol::Battery(level, charging), left + icon / 2.0, cy, icon, p.on_surface);
                            c.text(&fonts, &label, left + icon + gap, cy, 11.0, Weight::Regular, Align::Start, p.on_surface);
                        }
                    }
                }
                Hit::Volume => {
                    if hovered(hit) {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    let symbol = volume_symbol(self.volume);
                    c.symbol(symbol, x + w / 2.0, cy, 18.0, p.on_surface);
                }
                Hit::Network => {
                    if hovered(hit) {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    let (symbol, color) = match self.network {
                        NetworkLink::Wifi => (Symbol::Wifi, p.on_surface),
                        NetworkLink::Ethernet => (Symbol::Ethernet, p.on_surface),
                        NetworkLink::None => (Symbol::Wifi, p.on_surface.with_alpha(0.4)),
                    };
                    c.symbol(symbol, x + w / 2.0, cy, 18.0, color);
                }
                Hit::Bluetooth => {
                    if hovered(hit) {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    c.symbol(Symbol::Bluetooth, x + w / 2.0, cy, 18.0, p.on_surface);
                }
                Hit::Bell => {
                    if hovered(hit) { c.rounded_rect(x, y, w, h, 0.0, hover_bg); }
                    c.symbol(Symbol::Bell, x + w / 2.0, cy, 18.0, p.on_surface);
                    if !self.notes.is_empty() && !self.notes_seen { c.circle(x + w / 2.0 + 6.0, cy - 6.0, 4.0, p.primary); }
                }
                Hit::Keyboard => {
                    if hovered(hit) { c.rounded_rect(x, y, w, h, 0.0, hover_bg); }
                    let (kx, ky) = (x + w / 2.0 - 10.0, cy - 7.0);
                    c.rounded_rect_outline(kx, ky, 20.0, 14.0, 3.0, 1.5, p.on_surface);
                    for i in 0..4 { c.rounded_rect(kx + 3.5 + i as f32 * 3.7, ky + 4.0, 1.9, 1.9, 0.0, p.on_surface); }
                    c.rounded_rect(kx + 5.5, ky + 8.6, 9.0, 1.7, 0.0, p.on_surface);
                }
                Hit::Tray(index) => {
                    if hovered(hit) {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    if let Some(icon) = tray_icons.get(*index).and_then(Option::as_ref) {
                        c.image(icon, x + (w - TRAY_ICON) / 2.0, cy - TRAY_ICON / 2.0, TRAY_ICON, TRAY_ICON, 1.0);
                    }
                }
                Hit::TrayMore => {
                    if hovered(hit) { c.rounded_rect(x, y, w, h, 0.0, hover_bg); }
                    let (mx, d) = (x + w / 2.0, 4.5);
                    c.line(mx - d, cy + d / 2.0, mx, cy - d / 2.0, 1.7, p.on_surface);
                    c.line(mx, cy - d / 2.0, mx + d, cy + d / 2.0, 1.7, p.on_surface);
                }
                Hit::DeskEnd => {
                    if hovered(hit) { c.rounded_rect(x, y, w, h, 0.0, p.on_surface.with_alpha(0.25)); }
                    if up { c.rounded_rect(x + 8.0, y, w - 16.0, 1.0, 0.0, p.outline); } else { c.rounded_rect(x, y + 8.0, 1.0, h - 16.0, 0.0, p.outline); }
                }
                Hit::Meters => {
                    if hovered(hit) { c.rounded_rect(x, y, w, h, 0.0, hover_bg); }
                    let soft = p.on_surface_variant;
                    for (i, (name, now)) in [("CPU", &self.meters.0), ("Mem", &self.meters.1)].into_iter().enumerate() {
                        let (mx, my) = if up { (x + w / 2.0, y + 16.0 + i as f32 * 33.0) } else { (x + if i == 0 { 10.0 } else { 50.0 }, cy) };
                        let align = if up { Align::Center } else { Align::Start };
                        c.text(&fonts, name, mx, my - 8.0, 11.5, Weight::Regular, align, soft);
                        c.text(&fonts, now, mx, my + if up { 6.0 } else { 9.0 }, 11.5, Weight::Medium, align, p.on_surface);
                    }
                }
                Hit::Clock => {
                    if hovered(hit) {
                        c.rounded_rect(x, y, w, h, 0.0, hover_bg);
                    }
                    c.text(&fonts, &self.clock_time(), x + w / 2.0, cy - 8.0, 12.0, Weight::Regular, Align::Center, p.on_surface);
                    c.text(&fonts, &self.clock_date(), x + w / 2.0, cy + 9.0, 12.0, Weight::Regular, Align::Center, p.on_surface);
                }
                _ => {}
            }
        }
        // No top edge: the taskbar has no outline, only windows do.
        c
    }

    pub(super) fn clock_time(&self) -> String {
        self.clock_text.split('|').next().unwrap_or("").to_string()
    }

    pub(super) fn clock_date(&self) -> String {
        self.clock_text.split('|').nth(1).unwrap_or("").to_string()
    }
}
