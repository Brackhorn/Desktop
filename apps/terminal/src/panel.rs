//! What's drawn over the text: the right-click menu and the find box.

use brackhorn_app::{Align, AppPalette, Canvas, Editor, Fonts, Weight};
use brackhorn_ui::{Color, canvas::Symbol};

use crate::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do { Copy, Paste, OpenLink, NewTab, SplitRight, SplitDown, Find, Close }

pub const ITEMS: [(Do, &str, &str); 8] = [
    (Do::Copy, "Copy", "Ctrl Shift C"),
    (Do::Paste, "Paste", "Ctrl Shift V"),
    (Do::OpenLink, "Open the link", "Ctrl click"),
    (Do::NewTab, "New tab", "Ctrl Shift T"),
    (Do::SplitRight, "Split to the right", "Ctrl Shift D"),
    (Do::SplitDown, "Split downwards", "Ctrl Shift E"),
    (Do::Find, "Find", "Ctrl Shift F"),
    (Do::Close, "Close this part", "Ctrl Shift W"),
];
const ROW: f32 = 36.0;
const EDGE: f32 = 6.0;
/// Room around a panel for its shadow.
pub const AROUND: f32 = 20.0;

pub struct Menu {
    pub place: Rect,
    pub hover: Option<usize>,
    /// What can't be done here is dim and takes no click.
    pub can: [bool; ITEMS.len()],
    pub link: Option<String>,
}

impl Menu {
    /// At the pointer, moved so all of it is in the window.
    pub fn at(x: f32, y: f32, room: (f32, f32), can: [bool; ITEMS.len()], link: Option<String>) -> Menu {
        let (w, h) = (292.0, ROW * ITEMS.len() as f32 + EDGE * 2.0);
        let place = Rect { x: x.min(room.0 - w - 4.0).max(0.0), y: y.min(room.1 - h - 4.0).max(0.0), w, h };
        Menu { place, hover: None, can, link }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let i = ((y - self.place.y - EDGE) / ROW).floor();
        (self.place.contains(x, y) && i >= 0.0 && (i as usize) < ITEMS.len() && self.can[i as usize]).then_some(i as usize)
    }

    pub fn step(&mut self, by: isize) {
        let n = ITEMS.len() as isize;
        let mut i = self.hover.map_or(if by > 0 { -1 } else { n }, |h| h as isize);
        for _ in 0..n {
            i = (i + by).rem_euclid(n);
            if self.can[i as usize] { self.hover = Some(i as usize); return; }
        }
    }

    pub fn draw(&self, f: &Fonts, p: &AppPalette, scale: f32) -> Canvas {
        let (w, h) = (self.place.w, self.place.h);
        let mut c = Canvas::new(w + AROUND * 2.0, h + AROUND * 2.0, scale);
        let (x, y) = (AROUND, AROUND);
        c.shadow(x, y, w, h, 10.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        c.rounded_rect(x, y, w, h, 10.0, p.surface_container);
        c.rounded_rect_outline(x, y, w, h, 10.0, 1.0, p.outline_variant.with_alpha(0.6));
        for (i, (_, text, keys)) in ITEMS.iter().enumerate() {
            let iy = y + EDGE + i as f32 * ROW;
            if self.hover == Some(i) { c.rounded_rect(x + EDGE, iy, w - EDGE * 2.0, ROW, 7.0, p.surface_container_highest); }
            let dim = if self.can[i] { 1.0 } else { 0.4 };
            c.text(f, text, x + 20.0, iy + ROW / 2.0, 14.0, Weight::Regular, Align::Start, p.on_surface.with_alpha(dim));
            c.text(f, keys, x + w - 20.0, iy + ROW / 2.0, 13.0, Weight::Regular, Align::End, p.on_surface_variant.with_alpha(dim));
        }
        c
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindHit { Text, Up, Down, Close }

/// The find box is at the top right.
pub fn find_place(room: f32) -> Rect {
    let w = 330.0_f32.min(room - 16.0);
    Rect { x: room - w - if room > 380.0 { 18.0 } else { 8.0 }, y: 14.0, w, h: 36.0 }
}

pub fn find_hit(place: Rect, x: f32, y: f32) -> Option<FindHit> {
    if !place.contains(x, y) { return None; }
    Some(match place.x + place.w - x {
        d if d < 31.0 => FindHit::Close,
        d if d < 53.0 => FindHit::Down,
        d if d < 76.0 => FindHit::Up,
        _ => FindHit::Text,
    })
}

pub fn count(what: &str, at: usize, all: usize) -> String {
    match (what.is_empty(), all) {
        (true, _) => String::new(),
        (_, 0) => "Not found".into(),
        (_, n) if n >= crate::text::MOST => format!("{} of {n}+", at + 1),
        (_, n) => format!("{} of {n}", at + 1),
    }
}

/// The box with its words, how many there are, and up, down and close.
pub fn draw_find(place: Rect, words: &Editor, said: &str, typing: bool, hover: Option<FindHit>, f: &Fonts, p: &AppPalette, scale: f32) -> Canvas {
    let mut c = Canvas::new(place.w + AROUND * 2.0, place.h + AROUND * 2.0, scale);
    let (x, y, w, h) = (AROUND, AROUND, place.w, place.h);
    let mid = y + h / 2.0;
    c.rounded_rect(x, y, w, h, h / 2.0, p.surface_container);
    if typing { c.rounded_rect_outline(x, y, w, h, h / 2.0, 2.0, p.primary_container); } else { c.rounded_rect_outline(x, y, w, h, h / 2.0, 1.0, p.outline_variant); }
    c.symbol(Symbol::Search, x + 22.0, mid, 15.0, p.on_surface_variant);
    for (at, from_end, symbol, size) in [(FindHit::Up, 64.0, Symbol::ArrowUp, 15.0), (FindHit::Down, 42.0, Symbol::ArrowDown, 15.0), (FindHit::Close, 20.0, Symbol::Close, 12.0)] {
        if hover == Some(at) { c.circle(x + w - from_end, mid, 11.0, p.surface_container_highest); }
        c.symbol(symbol, x + w - from_end, mid, size, p.on_surface);
    }
    c.text(f, said, x + w - 82.0, mid, 13.0, Weight::Regular, Align::End, p.on_surface_variant);
    let left = x + 40.0;
    let room = (w - 40.0 - 82.0 - Canvas::text_width(f, said, 13.0, Weight::Regular) - 10.0).max(20.0);
    let wide = |s: &str| Canvas::text_width(f, s, 14.0, Weight::Regular);
    let (text, caret) = (&words.text, words.cursor());
    let mut start = 0;
    while start < caret && wide(&text[start..caret]) > room - 2.0 { start += text[start..].chars().next().map_or(1, char::len_utf8); }
    let mut end = text.len();
    while end > caret && wide(&text[start..end]) > room { end = text[..end].char_indices().next_back().map_or(0, |(i, _)| i); }
    let chosen = words.selection();
    let (a, b) = (chosen.start.clamp(start, end), chosen.end.clamp(start, end));
    if typing && a < b { c.rounded_rect(left + wide(&text[start..a]), mid - 10.0, wide(&text[a..b]), 20.0, 2.0, p.secondary_container); }
    c.text(f, &text[start..end], left, mid, 14.0, Weight::Regular, Align::Start, p.on_surface);
    if typing { c.rounded_rect(left + wide(&text[start..caret]), mid - 9.0, 1.5, 18.0, 0.0, p.primary); }
    c
}

/// Lays a drawn panel over the window's own picture; `x`, `y` in its pixels.
pub fn lay(out: &mut [u8], pw: i32, ph: i32, c: &Canvas, x: i32, y: i32) {
    let (cw, ch) = c.physical_size();
    let src = c.pixmap.data();
    for sy in 0..ch {
        let dy = y + sy;
        if dy < 0 || dy >= ph { continue; }
        for sx in 0..cw {
            let dx = x + sx;
            if dx < 0 || dx >= pw { continue; }
            let s = ((sy * cw + sx) * 4) as usize;
            let a = src[s + 3] as u32;
            if a == 0 { continue; }
            let d = ((dy * pw + dx) * 4) as usize;
            for (to, from) in [(0, 2), (1, 1), (2, 0)] {
                out[d + to] = (src[s + from] as u32 + out[d + to] as u32 * (255 - a) / 255).min(255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_stays_in_the_window_and_skips_what_cant_be_done() {
        let mut can = [true; ITEMS.len()];
        can[0] = false;
        can[2] = false;
        let mut m = Menu::at(990.0, 690.0, (1000.0, 700.0), can, None);
        assert!(m.place.x + m.place.w <= 1000.0 && m.place.y + m.place.h <= 700.0);
        assert_eq!(m.hit(m.place.x + 20.0, m.place.y + 10.0), None, "copy with nothing chosen");
        assert_eq!(m.hit(m.place.x + 20.0, m.place.y + EDGE + ROW + 5.0), Some(1));
        m.step(1);
        assert_eq!(m.hover, Some(1));
        m.step(1);
        assert_eq!(m.hover, Some(3));
        m.step(-1);
        m.step(-1);
        assert_eq!(m.hover, Some(7));
    }

    #[test]
    fn the_find_box() {
        let r = find_place(1000.0);
        assert_eq!(find_hit(r, r.x + 60.0, 30.0), Some(FindHit::Text));
        assert_eq!(find_hit(r, r.x + r.w - 64.0, 30.0), Some(FindHit::Up));
        assert_eq!(find_hit(r, r.x + r.w - 42.0, 30.0), Some(FindHit::Down));
        assert_eq!(find_hit(r, r.x + r.w - 20.0, 30.0), Some(FindHit::Close));
        assert_eq!(find_hit(r, 10.0, 30.0), None);
        assert_eq!((count("a", 2, 4), count("a", 0, 0), count("", 0, 0)), ("3 of 4".into(), "Not found".into(), String::new()));
    }
}
