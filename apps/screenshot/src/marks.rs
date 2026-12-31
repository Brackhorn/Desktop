//! What's drawn on a picture. Places are the picture's own pixels, as it was taken, so a later crop or undo moves nothing.

use brackhorn_app::{Align, Canvas, Color, Fonts, Weight};
use image::RgbaImage;
use tiny_skia::PathBuilder;

pub type Spot = (f32, f32);

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Pen(Vec<Spot>),
    /// From where it was begun to where it points, by the way it was drawn.
    Arrow(Vec<Spot>),
    Box(Spot, Spot),
    Text(Spot, String),
    Blur(Spot, Spot),
    Number(Spot, u32),
    Cut(Spot, Spot),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mark { pub kind: Kind, pub color: Color, /// How thick its lines are, in the picture's pixels.
    pub thick: f32 }

/// Left, top, right and bottom of a corner and the one across from it.
pub fn sides(a: Spot, b: Spot) -> [f32; 4] { [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)] }

/// Whole pixels inside the picture. None when there's hardly anything.
pub fn inside(a: Spot, b: Spot, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
    let [l, t, r, bt] = sides(a, b);
    let (l, t) = (l.floor().clamp(0.0, w as f32) as u32, t.floor().clamp(0.0, h as f32) as u32);
    let (r, bt) = (r.ceil().clamp(0.0, w as f32) as u32, bt.ceil().clamp(0.0, h as f32) as u32);
    (r >= l + 4 && bt >= t + 4).then_some((l, t, r - l, bt - t))
}

pub fn text_size(thick: f32) -> f32 { thick * 6.6 }

/// A way drawn by hand has a wobble: this keeps the bend and leaves that out.
fn bend(way: &[Spot]) -> (Spot, Spot, Spot) {
    let (a, b) = (way[0], *way.last().unwrap());
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let long = dx.hypot(dy).max(0.001);
    // How far it goes to the side at the most, which a curve reaches half of its middle point's.
    let off = way.iter().map(|p| ((p.0 - a.0) * dy - (p.1 - a.1) * dx) / long).fold(0.0f32, |m, v| if v.abs() > m.abs() { v } else { m });
    let off = if off.abs() < long * 0.03 { 0.0 } else { off * 2.0 };
    (a, ((a.0 + b.0) / 2.0 + dy / long * off, (a.1 + b.1) / 2.0 - dx / long * off), b)
}

/// Draws a mark with the picture's (x, y) at `to(x, y)`, `k` times as big.
pub fn draw(c: &mut Canvas, f: &Fonts, m: &Mark, k: f32, to: impl Fn(Spot) -> Spot) {
    let (thick, color) = (m.thick * k, m.color);
    let stroke = |c: &mut Canvas, build: &dyn Fn(&mut PathBuilder)| { let mut p = PathBuilder::new(); build(&mut p); if let Some(p) = p.finish() { c.stroke_path(&p, thick, color); } };
    match &m.kind {
        Kind::Pen(way) => {
            let way: Vec<Spot> = way.iter().map(|p| to(*p)).collect();
            if way.len() < 2 { if let Some(p) = way.first() { c.circle(p.0, p.1, thick / 2.0, color); } return; }
            stroke(c, &|p| {
                p.move_to(way[0].0, way[0].1);
                for w in way.windows(2) { let mid = ((w[0].0 + w[1].0) / 2.0, (w[0].1 + w[1].1) / 2.0); p.quad_to(w[0].0, w[0].1, mid.0, mid.1); }
                let end = way[way.len() - 1];
                p.line_to(end.0, end.1);
            });
        }
        Kind::Arrow(way) if way.len() > 1 => {
            let (a, mid, b) = bend(way);
            let (a, mid, b) = (to(a), to(mid), to(b));
            let turn = (b.1 - mid.1).atan2(b.0 - mid.0);
            let head = (thick * 6.5).min((b.0 - a.0).hypot(b.1 - a.1) * 0.6);
            stroke(c, &|p| {
                p.move_to(a.0, a.1);
                p.quad_to(mid.0, mid.1, b.0, b.1);
                let ends = [turn + 2.55, turn - 2.55].map(|t| (b.0 + head * t.cos(), b.1 + head * t.sin()));
                p.move_to(ends[0].0, ends[0].1);
                p.line_to(b.0, b.1);
                p.line_to(ends[1].0, ends[1].1);
            });
        }
        Kind::Box(a, b) => {
            let (a, b) = (to(*a), to(*b));
            let [l, t, r, bt] = sides(a, b);
            c.rounded_rect_outline(l, t, r - l, bt - t, (thick * 1.8).min((r - l) / 2.0).min((bt - t) / 2.0), thick, color);
        }
        Kind::Text(at, words) => {
            let (at, size) = (to(*at), text_size(m.thick) * k);
            for (i, line) in words.split('\n').enumerate() { c.text(f, line, at.0, at.1 + size * (0.5 + i as f32 * 1.25), size, Weight::Medium, Align::Start, color); }
        }
        Kind::Number(at, n) => {
            let (at, r) = (to(*at), thick * 4.4);
            c.circle(at.0, at.1, r, color);
            c.text(f, &n.to_string(), at.0, at.1, r * 1.2, Weight::Medium, Align::Center, color.contrasting_text());
        }
        Kind::Arrow(_) | Kind::Blur(..) | Kind::Cut(..) => {}
    }
}

/// A place that can't be read any more: big squares of one color each, softened. What was there isn't kept in it.
fn blur(img: &mut [u8], w: u32, area: (u32, u32, u32, u32)) {
    let (x, y, aw, ah) = area;
    let square = (ah / 3).clamp(8, 40).min(aw.max(8));
    let at = |x: u32, y: u32| (y as usize * w as usize + x as usize) * 4;
    let (nx, ny) = (aw.div_ceil(square), ah.div_ceil(square));
    let mut means = vec![[0f32; 3]; (nx * ny) as usize];
    for by in 0..ny { for bx in 0..nx {
        let (mut sum, mut n) = ([0u64; 3], 0u64);
        for py in y + by * square..(y + (by + 1) * square).min(y + ah) { for px in x + bx * square..(x + (bx + 1) * square).min(x + aw) {
            let i = at(px, py);
            for k in 0..3 { sum[k] += img[i + k] as u64; }
            n += 1;
        } }
        // (in few steps, so nothing can be worked out from the exact color)
        means[(by * nx + bx) as usize] = sum.map(|s| ((s / n.max(1)) as f32 / 24.0).round() * 24.0);
    } }
    let mean = |bx: i64, by: i64| means[(by.clamp(0, ny as i64 - 1) * nx as i64 + bx.clamp(0, nx as i64 - 1)) as usize];
    // Only near the edges between squares does one go over into the next.
    let soft = |v: f32| { let b = v.floor(); let d = v - b; (b as i64, ((d - 0.5) / 0.3 + 0.5).clamp(0.0, 1.0)) };
    for py in 0..ah { for px in 0..aw {
        let (bx, fx) = soft((px as f32 + 0.5) / square as f32 - 0.5);
        let (by, fy) = soft((py as f32 + 0.5) / square as f32 - 0.5);
        let (a, b, c, d) = (mean(bx, by), mean(bx + 1, by), mean(bx, by + 1), mean(bx + 1, by + 1));
        let i = at(x + px, y + py);
        for k in 0..3 { img[i + k] = ((a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy).clamp(0.0, 255.0) as u8; }
    } }
}

/// The picture with what's drawn on it, before it's cut.
pub struct Sheet { canvas: Canvas }

impl Sheet {
    pub fn new(photo: &RgbaImage) -> Sheet {
        let (w, h) = photo.dimensions();
        let mut canvas = Canvas::new(w as f32, h as f32, 1.0);
        let data = canvas.pixmap.data_mut();
        data.copy_from_slice(photo.as_raw());
        for px in data.chunks_exact_mut(4).filter(|p| p[3] < 255) { let a = px[3] as u16; for v in &mut px[..3] { *v = (*v as u16 * a / 255) as u8; } }
        Sheet { canvas }
    }

    pub fn put(&mut self, f: &Fonts, m: &Mark) {
        let (w, h) = (self.canvas.pixmap.width(), self.canvas.pixmap.height());
        match &m.kind {
            Kind::Blur(a, b) => if let Some(area) = inside(*a, *b, w, h) { blur(self.canvas.pixmap.data_mut(), w, area); },
            _ => draw(&mut self.canvas, f, m, 1.0, |p| p),
        }
    }

    pub fn pixels(&self) -> Vec<u8> { self.canvas.pixmap.data().to_vec() }

    /// What's kept of it, as a picture.
    pub fn picture(&self, cut: (u32, u32, u32, u32)) -> RgbaImage {
        let (w, h) = (self.canvas.pixmap.width(), self.canvas.pixmap.height());
        let mut data = self.pixels();
        for px in data.chunks_exact_mut(4).filter(|p| p[3] > 0 && p[3] < 255) { let a = px[3] as u16; for v in &mut px[..3] { *v = (*v as u16 * 255 / a).min(255) as u8; } }
        let all = RgbaImage::from_raw(w, h, data).unwrap();
        image::imageops::crop_imm(&all, cut.0, cut.1, cut.2, cut.3).to_image()
    }
}

/// The part that's left after every crop.
pub fn cut(marks: &[Mark], w: u32, h: u32) -> (u32, u32, u32, u32) {
    marks.iter().rev().find_map(|m| match m.kind { Kind::Cut(a, b) => inside(a, b, w, h), _ => None }).unwrap_or((0, 0, w, h))
}

pub fn next_number(marks: &[Mark]) -> u32 { marks.iter().filter(|m| matches!(m.kind, Kind::Number(..))).count() as u32 + 1 }

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    const RED: Color = Color::rgba(1.0, 0.0, 0.0, 1.0);
    fn mark(kind: Kind) -> Mark { Mark { kind, color: RED, thick: 4.0 } }
    fn page() -> RgbaImage { RgbaImage::from_fn(200, 100, |x, y| if x > 40 && x < 160 && y > 40 && y < 60 && x % 3 == 0 { Rgba([0, 0, 0, 255]) } else { Rgba([240, 240, 240, 255]) }) }

    #[test]
    fn a_box_is_where_it_was_drawn() {
        let mut s = Sheet::new(&page());
        s.put(&brackhorn_app::fonts(), &mark(Kind::Box((150.0, 80.0), (30.0, 20.0))));
        let p = s.picture((0, 0, 200, 100));
        assert_eq!((p.get_pixel(30, 50).0, p.get_pixel(90, 30).0), ([255, 0, 0, 255], [240, 240, 240, 255]));
    }

    #[test]
    fn what_is_blurred_is_gone() {
        let mut s = Sheet::new(&page());
        s.put(&brackhorn_app::fonts(), &mark(Kind::Blur((40.0, 38.0), (160.0, 62.0))));
        let p = s.picture((0, 0, 200, 100));
        // every column of the words was black or white before
        let row: Vec<u8> = (60..140).map(|x| p.get_pixel(x, 50).0[0]).collect();
        assert!(row.windows(2).all(|w| w[0].abs_diff(w[1]) < 30), "{row:?}");
        assert_eq!(p.get_pixel(39, 50).0[0], 240, "and nothing beside it");
    }

    #[test]
    fn the_last_crop_counts() {
        let all = [mark(Kind::Cut((10.0, 10.0), (150.0, 90.0))), mark(Kind::Number((20.0, 20.0), 1)), mark(Kind::Cut((100.0, 80.0), (20.0, 20.0)))];
        assert_eq!(cut(&all, 200, 100), (20, 20, 80, 60));
        assert_eq!(cut(&all[..2], 200, 100), (10, 10, 140, 80));
        assert_eq!(cut(&[], 200, 100), (0, 0, 200, 100));
        assert_eq!((next_number(&all), next_number(&[])), (2, 1));
        assert_eq!(Sheet::new(&page()).picture((20, 20, 80, 60)).dimensions(), (80, 60));
    }

    #[test]
    fn an_arrow_keeps_its_bend_and_not_its_wobble() {
        let straight: Vec<Spot> = (0..=20).map(|i| (i as f32 * 10.0, if i % 2 == 0 { 1.0 } else { -1.0 })).collect();
        let (a, mid, b) = bend(&straight);
        assert_eq!(mid, ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0));
        let bent: Vec<Spot> = (0..=20).map(|i| { let t = i as f32 / 20.0; (t * 200.0, -160.0 * t * (1.0 - t)) }).collect();
        let (_, mid, _) = bend(&bent);
        assert!((mid.0 - 100.0).abs() < 1.0 && (mid.1 + 80.0).abs() < 1.0, "{mid:?}");
    }
}
