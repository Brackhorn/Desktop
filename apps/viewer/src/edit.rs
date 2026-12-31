//! Changing a photo: cutting, turning, straightening and its light and color. Everything is worked out from the photo as it was, so nothing gets worse by trying.
use image::RgbaImage;

/// How far each slider goes.
pub const MOST: f32 = 50.0;
pub const TILT: f32 = 15.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Edits {
    /// Quarter turns to the right.
    pub turns: u32,
    pub mirror: bool,
    /// Degrees to the right.
    pub tilt: f32,
    pub light: f32,
    pub contrast: f32,
    pub color: f32,
    pub warmth: f32,
    /// What stays, as parts of the turned photo: left, top, right, bottom.
    pub cut: [f32; 4],
}

impl Default for Edits { fn default() -> Edits { Edits { turns: 0, mirror: false, tilt: 0.0, light: 0.0, contrast: 0.0, color: 0.0, warmth: 0.0, cut: [0.0, 0.0, 1.0, 1.0] } } }

/// A smaller one that looks the same on the screen, to try things on.
pub fn smaller(img: &RgbaImage, most: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let k = most as f32 / w.max(h) as f32;
    if k >= 1.0 { return img.clone(); }
    image::imageops::thumbnail(img, ((w as f32 * k) as u32).max(1), ((h as f32 * k) as u32).max(1))
}

impl Edits {
    pub fn turn(&mut self) {
        // (turning what's mirrored is turning the photo itself the other way)
        self.turns = (self.turns + if self.mirror { 3 } else { 1 }) % 4;
        let [l, t, r, b] = self.cut;
        self.cut = [1.0 - b, l, 1.0 - t, r];
    }

    pub fn flip(&mut self) {
        self.mirror = !self.mirror;
        self.tilt = -self.tilt;
        let [l, t, r, b] = self.cut;
        self.cut = [1.0 - r, t, 1.0 - l, b];
    }

    /// The biggest part of this shape (width to height, in pixels of the turned photo) in the middle of what's kept now.
    pub fn shape(&mut self, ratio: f32, size: (f32, f32)) {
        let [l, t, r, b] = self.cut;
        let (w, h) = ((r - l) * size.0, (b - t) * size.1);
        let (nw, nh) = if w / h > ratio { (h * ratio, h) } else { (w, w / ratio) };
        let (cx, cy, hw, hh) = ((l + r) / 2.0, (t + b) / 2.0, nw / size.0 / 2.0, nh / size.1 / 2.0);
        self.cut = [cx - hw, cy - hh, cx + hw, cy + hh];
    }

    /// Everything but the cutting.
    pub fn show(&self, img: &RgbaImage) -> RgbaImage {
        let mut out = match self.turns % 4 {
            1 => image::imageops::rotate90(img),
            2 => image::imageops::rotate180(img),
            3 => image::imageops::rotate270(img),
            _ => img.clone(),
        };
        if self.mirror { image::imageops::flip_horizontal_in_place(&mut out); }
        if self.tilt.abs() > 0.01 { out = tilted(&out, self.tilt); }
        self.tint(&mut out);
        out
    }

    pub fn finish(&self, img: &RgbaImage) -> RgbaImage {
        let mut out = self.show(img);
        let (w, h) = (out.width() as f32, out.height() as f32);
        let [l, t, r, b] = self.cut;
        let (x, y) = ((l * w).round().clamp(0.0, w - 1.0) as u32, (t * h).round().clamp(0.0, h - 1.0) as u32);
        let (x2, y2) = (((r * w).round() as u32).clamp(x + 1, w as u32), ((b * h).round() as u32).clamp(y + 1, h as u32));
        if (x, y, x2, y2) == (0, 0, w as u32, h as u32) { return out; }
        image::imageops::crop(&mut out, x, y, x2 - x, y2 - y).to_image()
    }

    fn tint(&self, img: &mut RgbaImage) {
        if [self.light, self.contrast, self.color, self.warmth].iter().all(|v| v.abs() < 0.5) { return; }
        let (light, contrast, warm, color) = (2f32.powf(-self.light / MOST), 1.0 + self.contrast / MOST * 0.8, self.warmth / MOST * 0.25, 1.0 + self.color / MOST);
        let curve = |gain: f32| -> [f32; 256] { std::array::from_fn(|i| ((i as f32 / 255.0 * gain).clamp(0.0, 1.0).powf(light) - 0.5) * contrast + 0.5) };
        let (red, green, blue) = (curve(1.0 + warm), curve(1.0), curve(1.0 - warm));
        for p in img.pixels_mut() {
            let [r, g, b, a] = p.0;
            let (r, g, b) = (red[r as usize], green[g as usize], blue[b as usize]);
            let gray = r * 0.299 + g * 0.587 + b * 0.114;
            let to = |v: f32| ((gray + (v - gray) * color) * 255.0).round().clamp(0.0, 255.0) as u8;
            p.0 = [to(r), to(g), to(b), a];
        }
    }
}

/// Tilted around its middle, and as much bigger as it takes to leave no empty corners.
fn tilted(img: &RgbaImage, degrees: f32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let (fw, fh) = (w as f32, h as f32);
    let (sin, cos) = degrees.to_radians().sin_cos();
    let grow = cos + sin.abs() * (fw / fh).max(fh / fw);
    let mut out = RgbaImage::new(w, h);
    let raw = img.as_raw();
    let at = |x: u32, y: u32, k: usize| raw[((y * w + x) * 4) as usize + k] as f32;
    for (x, y, p) in out.enumerate_pixels_mut() {
        let (dx, dy) = ((x as f32 + 0.5 - fw / 2.0) / grow, (y as f32 + 0.5 - fh / 2.0) / grow);
        let sx = (dx * cos + dy * sin + fw / 2.0 - 0.5).clamp(0.0, fw - 1.0);
        let sy = (dy * cos - dx * sin + fh / 2.0 - 0.5).clamp(0.0, fh - 1.0);
        let (x0, y0) = (sx as u32, sy as u32);
        let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
        let (tx, ty) = (sx - x0 as f32, sy - y0 as f32);
        for k in 0..4 {
            let top = at(x0, y0, k) * (1.0 - tx) + at(x1, y0, k) * tx;
            let bottom = at(x0, y1, k) * (1.0 - tx) + at(x1, y1, k) * tx;
            p.0[k] = (top * (1.0 - ty) + bottom * ty).round() as u8;
        }
    }
    out
}

/// Which side or corner of what's kept is dragged; all of it moves when none is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grip { pub x: i8, pub y: i8 }

/// `cut` after dragging a grip by this much (in parts of the photo). `ratio` keeps its shape: width to height, as parts.
pub fn dragged(cut: [f32; 4], grip: Grip, dx: f32, dy: f32, ratio: Option<f32>) -> [f32; 4] {
    const LEAST: f32 = 0.04;
    let [mut l, mut t, mut r, mut b] = cut;
    if grip.x == 0 && grip.y == 0 {
        let (dx, dy) = (dx.clamp(-l, 1.0 - r), dy.clamp(-t, 1.0 - b));
        return [l + dx, t + dy, r + dx, b + dy];
    }
    if grip.x < 0 { l = (l + dx).clamp(0.0, r - LEAST); }
    if grip.x > 0 { r = (r + dx).clamp(l + LEAST, 1.0); }
    if grip.y < 0 { t = (t + dy).clamp(0.0, b - LEAST); }
    if grip.y > 0 { b = (b + dy).clamp(t + LEAST, 1.0); }
    let Some(ratio) = ratio else { return [l, t, r, b] };
    // The side that isn't dragged stays; the shape decides the rest, as far as the photo goes.
    let (mut w, mut h) = (r - l, b - t);
    if grip.x == 0 { w = h * ratio; } else if grip.y == 0 { h = w / ratio; } else if w / h > ratio { w = h * ratio; } else { h = w / ratio; }
    let room_w = match grip.x { -1 => r, 1 => 1.0 - l, _ => 2.0 * ((l + r) / 2.0).min(1.0 - (l + r) / 2.0) };
    let room_h = match grip.y { -1 => b, 1 => 1.0 - t, _ => 2.0 * ((t + b) / 2.0).min(1.0 - (t + b) / 2.0) };
    let k = (room_w / w).min(room_h / h).min(1.0);
    (w, h) = (w * k, h * k);
    match grip.x { -1 => l = r - w, 1 => r = l + w, _ => { let c = (l + r) / 2.0; (l, r) = (c - w / 2.0, c + w / 2.0); } }
    match grip.y { -1 => t = b - h, 1 => b = t + h, _ => { let c = (t + b) / 2.0; (t, b) = (c - h / 2.0, c + h / 2.0); } }
    [l, t, r, b]
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    fn photo() -> RgbaImage {
        // red at the top left, green at the top right, blue below
        RgbaImage::from_fn(40, 20, |x, y| if y >= 10 { Rgba([0, 0, 200, 255]) } else if x < 20 { Rgba([200, 0, 0, 255]) } else { Rgba([0, 200, 0, 255]) })
    }

    #[test]
    fn turning_and_cutting_go_together() {
        let mut e = Edits { cut: [0.0, 0.0, 0.5, 0.5], ..Edits::default() };
        assert_eq!(e.finish(&photo()).dimensions(), (20, 10));
        assert!(e.finish(&photo()).pixels().all(|p| p.0[0] == 200));
        // what was kept is still what's kept after a turn and a mirror
        e.turn();
        e.flip();
        let out = e.finish(&photo());
        assert_eq!(out.dimensions(), (10, 20));
        assert!(out.pixels().all(|p| p.0[0] == 200));
        let before = e;
        e.turn();
        assert_eq!(e.finish(&photo()), image::imageops::rotate90(&out));
        for _ in 0..3 { e.turn(); }
        assert_eq!((e.turns, e.mirror), (before.turns, before.mirror));
        assert_eq!(Edits::default().finish(&photo()), photo());
    }

    #[test]
    fn tilting_leaves_no_empty_corners() {
        let out = Edits { tilt: 15.0, ..Edits::default() }.finish(&photo());
        assert_eq!(out.dimensions(), (40, 20));
        assert!(out.pixels().all(|p| p.0[3] == 255));
        // to the right: the left side comes up, so blue shows higher at the left... and red lower at the right
        let clear = RgbaImage::from_pixel(9, 9, Rgba([10, 20, 30, 255]));
        assert_eq!(Edits { tilt: -7.0, ..Edits::default() }.finish(&clear), clear);
    }

    #[test]
    fn light_and_color() {
        let gray = RgbaImage::from_pixel(1, 1, Rgba([120, 120, 120, 255]));
        let see = |e: Edits| e.finish(&gray).get_pixel(0, 0).0;
        assert!(see(Edits { light: 20.0, ..Edits::default() })[0] > 120 && see(Edits { light: -20.0, ..Edits::default() })[0] < 120);
        let warm = see(Edits { warmth: 30.0, ..Edits::default() });
        assert!(warm[0] > warm[2]);
        let red = RgbaImage::from_pixel(1, 1, Rgba([200, 100, 100, 77]));
        let none = Edits { color: -50.0, ..Edits::default() }.finish(&red).get_pixel(0, 0).0;
        assert!(none[0] == none[1] && none[1] == none[2] && none[3] == 77);
    }

    #[test]
    fn shapes_and_dragging() {
        let mut e = Edits::default();
        e.shape(1.0, (400.0, 200.0));
        assert_eq!(e.cut, [0.25, 0.0, 0.75, 1.0]);
        let c = dragged([0.2, 0.2, 0.8, 0.8], Grip { x: 1, y: 1 }, 0.5, 0.0, None);
        assert_eq!(c, [0.2, 0.2, 1.0, 0.8]);
        let c = dragged([0.2, 0.2, 0.8, 0.8], Grip { x: 0, y: 0 }, 0.5, -0.5, None);
        assert!((c[2] - 1.0).abs() < 1e-5 && c[1].abs() < 1e-5 && (c[2] - c[0] - 0.6).abs() < 1e-5);
        // a square stays one, and in the photo
        for grip in [Grip { x: 1, y: 1 }, Grip { x: -1, y: 0 }, Grip { x: 0, y: 1 }, Grip { x: -1, y: -1 }] {
            for d in [-0.5, -0.1, 0.1, 0.5] {
                let [l, t, r, b] = dragged([0.3, 0.3, 0.6, 0.6], grip, d, d, Some(1.0));
                assert!(((r - l) - (b - t)).abs() < 1e-4 && l >= -1e-4 && t >= -1e-4 && r <= 1.0001 && b <= 1.0001, "{grip:?} {d}: {l} {t} {r} {b}");
            }
        }
        // no less than a little of it
        assert!(dragged([0.2, 0.2, 0.8, 0.8], Grip { x: -1, y: 0 }, 5.0, 0.0, None)[0] < 0.8);
    }
}
