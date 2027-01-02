//! The line icons beside the sections and rows: drawn from the same path words an SVG has, on a 32 by 32 field.

use brackhorn_app::{Canvas, Color};
use tiny_skia::{Path, PathBuilder};

/// A picture is one or more paths; `o x y r` is a circle.
pub fn words(name: &str) -> &'static str {
    match name {
        "pc" => "M5 7h22v15H5zM12 27h8M16 22v5",
        "sun" => "o16 16 5M16 5v3M16 24v3M5 16h3M24 16h3M8 8l2 2M22 22l2 2M24 8l-2 2M8 24l2-2",
        "bar" => "M5 7h22v18H5zM5 20h22M8.500 22.500v.1M12 22.500v.1M15.500 22.500v.1",
        "bell" => "M9 22v-7a7 7 0 0 1 14 0v7l2 2H7zM14 27h4",
        "moon" => "M20 6a10 10 0 1 0 6 15A9 9 0 0 1 20 6z",
        "sound" => "M6 13v6h4l7 5V8l-7 5zM21 12c2 2 2 6 0 8",
        "net" => "M12 5h8v6h-8zM5 21h8v6H5zM19 21h8v6h-8zM16 11v5M9 21v-5h14v5",
        "bt" => "M10 11l12 10-6 5V6l6 5-12 10",
        "print" => "M9 13V6h14v7M7 13h18v9h-4M11 22H7v-9M11 19h10v8H11z",
        "mouse" => "M10 12a6 6 0 0 1 12 0v8a6 6 0 0 1-12 0zM16 10v4",
        "brush" => "M25 6L14 17M14 17c-4-1-6 2-6 5 0 2-2 3-3 3 5 3 12 1 12-5z",
        "apps" => "M6 6h8v8H6zM18 6h8v8h-8zM6 18h8v8H6zM18 18h8v8h-8z",
        "down" => "M16 6v14M10 15l6 6 6-6M7 26h18",
        "user" => "o16 11 5M6 27c0-12 20-12 20 0",
        "time" => "o16 16 10M16 10v6l4 3",
        "access" => "o16 7 2.5M6 12l7 1.5h6L26 12M13 13.5V19l-3 8M19 13.5V19l3 8M13 19h6",
        "lock" => "M8 14h16v12H8zM11 14v-3a5 5 0 0 1 10 0v3",
        "up" => "M25 13a10 10 0 1 0 1 6M26 6v7h-7",
        "game" => "M9 11h14c4 0 5 12 2 12-2 0-3-3-5-3h-8c-2 0-3 3-5 3-3 0-2-12 2-12zM11 14v4M9 16h4M20.5 15v.1M22.5 17v.1",
        "cast" => "M5 12V7h22v17H17M5 17a8 8 0 0 1 8 8M5 21a4 4 0 0 1 4 4M5 25v.1",
        "flag" => "M8 28V5M8 6c6-3 10 3 17 0v12c-7 3-11-3-17 0",
        "server" => "M6 6h20v8H6zM6 18h20v8H6zM10 10v.1M10 22v.1",
        "fan" => "o16 16 3M16 13c-3-7 4-9 5-5s-2 5-5 5M19 16c7-3 9 4 5 5s-5-2-5-5M16 19c3 7-4 9-5 5s2-5 5-5M13 16c-7 3-9-4-5-5s5 2 5 5",
        "ai" => "M20 6a10 10 0 1 0 6 15A9 9 0 0 1 20 6z",
        "help" => "o16 16 10M13 13c0-4 6-4 6 0 0 2-3 2-3 5M16 22v.1",
        "find" => "o14 14 8M20 20l7 7",
        "movie" => "M5 7h22v15H5zM12 27h8M14 11.500v6l5-3z",
        "music" => "o9.500 23 3.500o22.500 21 3.500M13 23V9l13-3v15",
        "folder" => "M5 8h8l2 3h12v14H5z",
        "picture" => "M5 7h22v18H5zM5 21l7-7 6 6 3-3 6 6o20 12 2",
        "doc" => "M8 5h11l5 5v17H8zM19 5v5h5M12 16h8M12 21h8",
        "battery" => "M4 11h21v10H4zM28 14v4M8 15v2",
        "wifi" => "M4 13c7-7 17-7 24 0M8 17c5-5 11-5 16 0M12 21c3-3 5-3 8 0M16 25v.1",
        "keyboard" => "M4 9h24v14H4zM8 13v.1M12 13v.1M16 13v.1M20 13v.1M24 13v.1M10 18h12",
        "phone" => "M10 4h12v24H10zM15 24h2",
        "mic" => "M12 8a4 4 0 0 1 8 0v7a4 4 0 0 1-8 0zM8 15a8 8 0 0 0 16 0M16 23v5",
        "cube" => "M16 5l10 5.500v11L16 27 6 21.500v-11zM6 10.500l10 5.500 10-5.500M16 16v11",
        "ok" => "M6 17l7 7L26 9",
        "open" => "M13 7H7v18h18v-6M18 6h8v8M26 6L15 17",
        _ => "o16 16 10",
    }
}

struct Pen<'a> {
    rest: &'a str,
}

impl Pen<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', ',', '\n']);
    }
    fn letter(&mut self) -> Option<char> {
        self.skip();
        let c = self.rest.chars().next().filter(|c| c.is_ascii_alphabetic())?;
        self.rest = &self.rest[1..];
        Some(c)
    }
    fn number(&mut self) -> Option<f32> {
        self.skip();
        let (mut end, mut dot) = (0, false);
        for (i, c) in self.rest.char_indices() {
            match c {
                '-' if i == 0 => {}
                '.' if !dot => dot = true,
                '0'..='9' => {}
                _ => break,
            }
            end = i + 1;
        }
        let n = self.rest[..end].parse().ok()?;
        self.rest = &self.rest[end..];
        Some(n)
    }
}

/// `words` as a path, `size` across with its middle at (cx, cy).
pub fn path(words: &str, cx: f32, cy: f32, size: f32) -> Option<Path> {
    let u = size / 32.0;
    let to = |x: f32, y: f32| (cx - size / 2.0 + x * u, cy - size / 2.0 + y * u);
    let mut pen = Pen { rest: words };
    let mut b = PathBuilder::new();
    let (mut x, mut y, mut sx, mut sy) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let mut bend = None; // (the last curve's second handle, for S)
    let mut letter = pen.letter()?;
    loop {
        let rel = letter.is_ascii_lowercase();
        let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
        let mut handle = None;
        match letter.to_ascii_lowercase() {
            'o' if rel => {
                let (cx, cy, r) = (pen.number()?, pen.number()?, pen.number()?);
                let k = r * 0.552_284_7;
                let p = |x: f32, y: f32| to(x, y);
                let (a, c, d, e) = (p(cx + r, cy), p(cx, cy + r), p(cx - r, cy), p(cx, cy - r));
                b.move_to(a.0, a.1);
                for (h1, h2, end) in [
                    (p(cx + r, cy + k), p(cx + k, cy + r), c), (p(cx - k, cy + r), p(cx - r, cy + k), d),
                    (p(cx - r, cy - k), p(cx - k, cy - r), e), (p(cx + k, cy - r), p(cx + r, cy - k), a),
                ] {
                    b.cubic_to(h1.0, h1.1, h2.0, h2.1, end.0, end.1);
                }
                b.close();
            }
            'm' => {
                (x, y) = (ox + pen.number()?, oy + pen.number()?);
                (sx, sy) = (x, y);
                let p = to(x, y);
                b.move_to(p.0, p.1);
                letter = if rel { 'l' } else { 'L' };
            }
            'l' => { (x, y) = (ox + pen.number()?, oy + pen.number()?); let p = to(x, y); b.line_to(p.0, p.1); }
            'h' => { x = ox + pen.number()?; let p = to(x, y); b.line_to(p.0, p.1); }
            'v' => { y = oy + pen.number()?; let p = to(x, y); b.line_to(p.0, p.1); }
            c @ ('c' | 's') => {
                let (h1x, h1y) = if c == 'c' { (ox + pen.number()?, oy + pen.number()?) } else { bend.map_or((x, y), |(bx, by): (f32, f32)| (2.0 * x - bx, 2.0 * y - by)) };
                let (h2x, h2y) = (ox + pen.number()?, oy + pen.number()?);
                (x, y) = (ox + pen.number()?, oy + pen.number()?);
                let (p, q, r) = (to(h1x, h1y), to(h2x, h2y), to(x, y));
                b.cubic_to(p.0, p.1, q.0, q.1, r.0, r.1);
                handle = Some((h2x, h2y));
            }
            'a' => {
                let (r, _, _) = (pen.number()?, pen.number()?, pen.number()?);
                let (large, sweep) = (pen.number()? != 0.0, pen.number()? != 0.0);
                let end = (ox + pen.number()?, oy + pen.number()?);
                for [h1, h2, e] in arc((x, y), end, r, large, sweep) {
                    let (p, q, s) = (to(h1.0, h1.1), to(h2.0, h2.1), to(e.0, e.1));
                    b.cubic_to(p.0, p.1, q.0, q.1, s.0, s.1);
                }
                (x, y) = end;
            }
            'z' => { b.close(); (x, y) = (sx, sy); }
            _ => return None,
        }
        bend = handle;
        pen.skip();
        if pen.rest.is_empty() { break; }
        if let Some(next) = pen.letter() { letter = next; }
    }
    b.finish()
}

/// A round arc from `a` to `b` as curves of at most a quarter turn.
fn arc(a: (f32, f32), b: (f32, f32), r: f32, large: bool, sweep: bool) -> Vec<[(f32, f32); 3]> {
    let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let half = (dx * dx + dy * dy).sqrt() / 2.0;
    if half == 0.0 { return Vec::new(); }
    let r = r.max(half);
    let off = (r * r - half * half).max(0.0).sqrt() / (2.0 * half) * if large == sweep { -1.0 } else { 1.0 };
    let (cx, cy) = (mx - dy * off, my + dx * off);
    let start = (a.1 - cy).atan2(a.0 - cx);
    let mut turn = (b.1 - cy).atan2(b.0 - cx) - start;
    let full = std::f32::consts::TAU;
    if sweep && turn < 0.0 { turn += full; }
    if !sweep && turn > 0.0 { turn -= full; }
    let n = (turn.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.0);
    let step = turn / n;
    let k = 4.0 / 3.0 * (step / 4.0).tan() * r;
    (0..n as usize).map(|i| {
        let (t0, t1) = (start + step * i as f32, start + step * (i + 1) as f32);
        let (p, q) = ((cx + r * t0.cos(), cy + r * t0.sin()), (cx + r * t1.cos(), cy + r * t1.sin()));
        [(p.0 - k * t0.sin(), p.1 + k * t0.cos()), (q.0 + k * t1.sin(), q.1 - k * t1.cos()), q]
    }).collect()
}

pub fn draw(c: &mut Canvas, name: &str, cx: f32, cy: f32, size: f32, color: Color) {
    if let Some(p) = path(words(name), cx, cy, size) {
        c.stroke_path(&p, size / 16.0, color);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn every_icon_draws_inside_its_field() {
        for name in ["ok", "find", "open", "pc", "doc", "movie", "music", "folder", "picture", "down"] {
            inside(name);
        }
    }

    pub fn inside(name: &str) {
        let b = path(words(name), 16.0, 16.0, 32.0).unwrap_or_else(|| panic!("{name} can't be read")).bounds();
        assert!(b.left() >= 2.0 && b.top() >= 2.0 && b.right() <= 30.0 && b.bottom() <= 30.0, "{name}: {b:?}");
        assert!(b.width() > 9.0 && b.height() > 9.0, "{name} is too small: {b:?}");
    }

    #[test]
    fn an_arc_ends_where_it_should_and_bulges_the_right_way() {
        let up = arc((8.0, 16.0), (24.0, 16.0), 8.0, false, true);
        let last = up.last().unwrap()[2];
        assert!((last.0 - 24.0).abs() < 0.01 && (last.1 - 16.0).abs() < 0.01);
        assert!((up[0][2].1 - 8.0).abs() < 0.05, "clockwise on a screen goes over the top");
    }
}
