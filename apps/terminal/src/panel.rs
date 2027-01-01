//! What's drawn over the text: the menus and the find box.

use brackhorn_app::{Align, AppPalette, Canvas, Editor, Fonts, Weight, find::{self, FindHit}};
use brackhorn_ui::Color;

use crate::layout::Rect;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Copy, Paste, SelectAll, Clear, OpenLink, NewTab, SplitRight, SplitDown, Find, Close,
    /// A new tab with the nth shell, or on the nth other PC.
    Shell(usize), Pc(usize),
    /// New tabs open the nth shell from now on.
    Always(usize),
}

pub const ITEMS: [(Do, &str, &str); 10] = [
    (Do::Copy, "Copy", "Ctrl C"),
    (Do::Paste, "Paste", "Ctrl V"),
    (Do::SelectAll, "Select all", "Ctrl Shift A"),
    (Do::Clear, "Clear", "Ctrl Shift K"),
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

/// What's dim can't be done here and takes no click.
#[derive(Debug, Clone)]
pub struct Row { pub what: Do, pub text: String, pub note: String, pub can: bool }

/// Who opened a menu: pressed again, it closes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum From { Text, Dots, Arrow, Setting }

pub struct Menu {
    pub place: Rect,
    pub hover: Option<usize>,
    pub rows: Vec<Row>,
    pub link: Option<String>,
    pub from: From,
}

impl Menu {
    /// At that place, moved so all of it is in the window.
    pub fn at(x: f32, y: f32, room: (f32, f32), rows: Vec<Row>, link: Option<String>, from: From) -> Menu {
        let (w, h) = (if from == From::Setting { 200.0 } else { 292.0 }, ROW * rows.len() as f32 + EDGE * 2.0);
        let place = Rect { x: x.min(room.0 - w - 4.0).max(0.0), y: y.min(room.1 - h - 4.0).max(0.0), w, h };
        Menu { place, hover: None, rows, link, from }
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<usize> {
        let i = ((y - self.place.y - EDGE) / ROW).floor();
        (self.place.contains(x, y) && i >= 0.0 && self.rows.get(i as usize).is_some_and(|r| r.can)).then_some(i as usize)
    }

    pub fn step(&mut self, by: isize) {
        let n = self.rows.len() as isize;
        let mut i = self.hover.map_or(if by > 0 { -1 } else { n }, |h| h as isize);
        for _ in 0..n {
            i = (i + by).rem_euclid(n);
            if self.rows[i as usize].can { self.hover = Some(i as usize); return; }
        }
    }

    pub fn draw(&self, f: &Fonts, p: &AppPalette, scale: f32) -> Canvas {
        let (w, h) = (self.place.w, self.place.h);
        let mut c = Canvas::new(w + AROUND * 2.0, h + AROUND * 2.0, scale);
        let (x, y) = (AROUND, AROUND);
        c.shadow(x, y, w, h, 10.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        c.rounded_rect(x, y, w, h, 10.0, p.surface_container);
        c.rounded_rect_outline(x, y, w, h, 10.0, 1.0, p.outline_variant.with_alpha(0.6));
        for (i, row) in self.rows.iter().enumerate() {
            let iy = y + EDGE + i as f32 * ROW;
            if self.hover == Some(i) { c.rounded_rect(x + EDGE, iy, w - EDGE * 2.0, ROW, 7.0, p.surface_container_highest); }
            let dim = if row.can { 1.0 } else { 0.4 };
            let note = Canvas::text_width(f, &row.note, 13.0, Weight::Regular);
            let text = Canvas::ellipsize(f, &row.text, 14.0, Weight::Regular, w - 52.0 - note);
            c.text(f, &text, x + 20.0, iy + ROW / 2.0, 14.0, Weight::Regular, Align::Start, p.on_surface.with_alpha(dim));
            c.text(f, &row.note, x + w - 20.0, iy + ROW / 2.0, 13.0, Weight::Regular, Align::End, p.on_surface_variant.with_alpha(dim));
        }
        c
    }
}

/// The find box is at the top right.
pub fn find_place(room: f32) -> Rect {
    let w = 330.0_f32.min(room - 16.0);
    Rect { x: room - w - if room > 380.0 { 18.0 } else { 8.0 }, y: 14.0, w, h: 36.0 }
}

pub fn find_hit(place: Rect, x: f32, y: f32) -> Option<FindHit> { find::hit((place.x, place.y, place.w, place.h), x, y) }

/// The box with its words, how many there are, and up, down and close.
pub fn draw_find(place: Rect, words: &Editor, said: &str, typing: bool, hover: Option<FindHit>, f: &Fonts, p: &AppPalette, scale: f32) -> Canvas {
    let mut c = Canvas::new(place.w + AROUND * 2.0, place.h + AROUND * 2.0, scale);
    find::draw(&mut c, f, p, (AROUND, AROUND, place.w, place.h), words, said, typing, hover);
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
            out[d + 3] = (a + out[d + 3] as u32 * (255 - a) / 255).min(255) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_menu_stays_in_the_window_and_skips_what_cant_be_done() {
        let rows = ITEMS.iter().enumerate().map(|(i, (what, text, note))| Row { what: *what, text: (*text).into(), note: (*note).into(), can: i != 0 && i != 4 }).collect();
        let mut m = Menu::at(990.0, 690.0, (1000.0, 700.0), rows, None, From::Text);
        assert!(m.place.x + m.place.w <= 1000.0 && m.place.y + m.place.h <= 700.0);
        assert_eq!(m.hit(m.place.x + 20.0, m.place.y + 10.0), None, "copy with nothing chosen");
        assert_eq!(m.hit(m.place.x + 20.0, m.place.y + EDGE + ROW + 5.0), Some(1));
        m.step(1);
        assert_eq!(m.hover, Some(1));
        m.step(1);
        m.step(1);
        m.step(1);
        assert_eq!(m.hover, Some(5));
        m.step(-1);
        m.step(-1);
        m.step(-1);
        m.step(-1);
        assert_eq!(m.hover, Some(9));
    }

    #[test]
    fn the_find_box() {
        let r = find_place(1000.0);
        assert_eq!(find_hit(r, r.x + 60.0, 30.0), Some(FindHit::Text));
        assert_eq!(find_hit(r, r.x + r.w - 64.0, 30.0), Some(FindHit::Up));
        assert_eq!(find_hit(r, r.x + r.w - 42.0, 30.0), Some(FindHit::Down));
        assert_eq!(find_hit(r, r.x + r.w - 20.0, 30.0), Some(FindHit::Close));
        assert_eq!(find_hit(r, 10.0, 30.0), None);
    }
}
