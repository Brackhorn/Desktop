//! The settings beside the text, the quick keys under it, and the place files are let go on.

use brackhorn_app::{Align, AppPalette, Canvas, Color, Fonts, Symbol, Weight, seg};
use smithay_client_toolkit::seat::keyboard::Keysym;

use crate::{colors::{LOOKS, Palette}, layout::Rect, prefs::{Prefs, SEE_THROUGH, SIZES}};

const WIDE: f32 = 440.0;
const PAD: f32 = 24.0;
const ROW: f32 = 64.0;
/// Where the rows under the colors begin.
const ROWS: f32 = 226.0;
const CURSORS: [&str; 3] = ["Line", "Block", "Under"];

/// Something in the settings that can be pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ctl { Shut, Back, Look(usize), Size(i32), See(i32), Cursor(usize), Blinks, Shell, Quick, Keys }

pub struct Panel {
    pub hover: Option<Ctl>,
    /// The one the keyboard is at; the keys go to the text when there's none.
    pub at: Option<Ctl>,
    /// The list of keys instead of the settings.
    pub keys: bool,
    pub scroll: f32,
}

/// The settings' place in a window; in a narrow one they cover the text.
pub fn place(w: f32, h: f32) -> Rect { let wide = WIDE.min(w); Rect { x: w - wide, y: 0.0, w: wide, h } }

/// How much of the window's width the text keeps beside them.
pub fn beside(w: f32) -> f32 { if w - WIDE >= 320.0 { w - WIDE } else { w } }

const KEYS: [(&str, &str); 24] = [
    ("Copy", "Ctrl C, when something is chosen"), ("Paste", "Ctrl V"), ("Stop a program", "Ctrl C"), ("Select all", "Ctrl Shift A"), ("Clear", "Ctrl Shift K"), ("Find", "Ctrl Shift F"),
    ("New tab in this folder", "Ctrl Shift T"), ("Next tab", "Ctrl Tab"), ("The tab before", "Ctrl Shift Tab"), ("Close this part", "Ctrl Shift W"),
    ("Split to the right", "Ctrl Shift D"), ("Split downwards", "Ctrl Shift E"), ("To the part beside it", "Ctrl Shift and an arrow"),
    ("Bigger text", "Ctrl +"), ("Smaller text", "Ctrl −"), ("Text as it was", "Ctrl 0"), ("A page up or down", "Shift PgUp, PgDn"),
    ("Open a link", "Ctrl click"), ("Choose a word", "Two clicks"), ("Choose a line", "Three clicks"), ("Paste what's chosen", "Middle click"), ("The menu", "Right click, or Shift F10"),
    ("These settings", "Ctrl ,"), ("What was typed before", "Up, or Ctrl R to look for it"),
];

impl Panel {
    pub fn new() -> Panel { Panel { hover: None, at: None, keys: false, scroll: 0.0 } }

    fn tall(&self) -> f32 { if self.keys { 70.0 + KEYS.len() as f32 * 38.0 + 16.0 } else { ROWS + ROW * 7.0 + 12.0 } }

    /// Everything that can be pressed, in the order the keyboard goes through it. Places are in the panel, not scrolled.
    fn controls(&self, w: f32, shell: &str, f: &Fonts) -> Vec<(Ctl, Rect)> {
        let r = |x: f32, y: f32, w: f32, h: f32| Rect { x, y, w, h };
        let mut all = vec![(Ctl::Shut, r(w - 52.0, 13.0, 36.0, 36.0))];
        if self.keys { all.insert(0, (Ctl::Back, r(14.0, 13.0, 36.0, 36.0))); return all; }
        let card = (w - PAD * 2.0 - 8.0) / 2.0;
        for i in 0..LOOKS.len() { all.push((Ctl::Look(i), r(PAD + (i % 2) as f32 * (card + 8.0), 83.0 + (i / 2) as f32 * 68.0, card, 60.0))); }
        let right = w - PAD;
        let y = |n: f32, h: f32| ROWS + ROW * n + (ROW - h) / 2.0;
        for (n, less, more) in [(0.0, Ctl::Size(-1), Ctl::Size(1)), (1.0, Ctl::See(-5), Ctl::See(5))] {
            all.push((less, r(right - 162.0, y(n, 37.0), 50.0, 37.0)));
            all.push((more, r(right - 50.0, y(n, 37.0), 50.0, 37.0)));
        }
        let widths = seg::widths(f, &CURSORS);
        let mut x = right - widths.iter().sum::<f32>();
        for (i, wide) in widths.iter().enumerate() { all.push((Ctl::Cursor(i), r(x, y(2.0, 37.0), *wide, 37.0))); x += wide; }
        all.push((Ctl::Blinks, r(right - 52.0, y(3.0, 32.0), 52.0, 32.0)));
        let wide = (Canvas::text_width(f, shell, 15.0, Weight::Medium) + 52.0).min(w / 2.0);
        all.push((Ctl::Shell, r(right - wide, y(4.0, 37.0), wide, 37.0)));
        all.push((Ctl::Quick, r(right - 52.0, y(5.0, 32.0), 52.0, 32.0)));
        let wide = Canvas::text_width(f, "See them all", 15.0, Weight::Medium) + 40.0;
        all.push((Ctl::Keys, r(right - wide, y(6.0, 37.0), wide, 37.0)));
        all
    }

    pub fn roll(&mut self, by: f32, h: f32) { self.scroll = (self.scroll + by).clamp(0.0, (self.tall() - h).max(0.0)); }

    /// What's at a place in the window.
    pub fn hit(&self, panel: Rect, x: f32, y: f32, shell: &str, f: &Fonts) -> Option<Ctl> {
        self.controls(panel.w, shell, f).into_iter().find(|(_, r)| r.contains(x - panel.x, y + self.scroll)).map(|(c, _)| c)
    }

    /// Where the list of shells opens, in the window.
    pub fn under(&self, panel: Rect, what: Ctl, shell: &str, f: &Fonts) -> (f32, f32) {
        self.controls(panel.w, shell, f).iter().find(|(c, _)| *c == what).map_or((panel.x, 0.0), |(_, r)| (panel.x + r.x + r.w - 200.0, r.y + r.h + 4.0 - self.scroll))
    }

    /// The keyboard goes to the next one, and it's brought into sight.
    pub fn step(&mut self, by: isize, panel: Rect, shell: &str, f: &Fonts) {
        let all = self.controls(panel.w, shell, f);
        let n = all.len() as isize;
        let now = self.at.and_then(|a| all.iter().position(|(c, _)| *c == a)).map_or(if by > 0 { -1 } else { n }, |i| i as isize);
        let (what, r) = all[(now + by).rem_euclid(n) as usize];
        self.at = Some(what);
        self.scroll = self.scroll.min((r.y - 20.0).max(0.0)).max(r.y + r.h + 20.0 - panel.h);
        self.roll(0.0, panel.h);
    }

    pub fn draw(&self, panel: Rect, prefs: &Prefs, shell: &str, f: &Fonts, p: &AppPalette, scale: f32) -> Canvas {
        let (w, h, up) = (panel.w, panel.h, self.scroll);
        let mut c = Canvas::new(w, h, scale);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface_container);
        c.rounded_rect(0.0, 0.0, 1.0, h, 0.0, p.outline_variant);
        let all = self.controls(w, shell, f);
        let of = |what: Ctl| all.iter().find(|(c, _)| *c == what).map_or(Rect { x: 0.0, y: -100.0, w: 0.0, h: 0.0 }, |(_, r)| Rect { y: r.y - up, ..*r });
        let warm = |what: Ctl| self.hover == Some(what);
        let round = |c: &mut Canvas, what: Ctl, symbol: Symbol| {
            let r = of(what);
            if warm(what) { c.circle(r.x + 18.0, r.y + 18.0, 17.0, p.on_surface.with_alpha(0.12)); }
            c.symbol(symbol, r.x + 18.0, r.y + 18.0, 14.0, p.on_surface);
        };
        c.text(f, if self.keys { "Keys" } else { "Terminal settings" }, if self.keys { 58.0 } else { PAD }, 31.0 - up, 20.0, Weight::Medium, Align::Start, p.on_surface);
        round(&mut c, Ctl::Shut, Symbol::Close);
        if self.keys {
            round(&mut c, Ctl::Back, Symbol::ArrowLeft);
            for (i, (what, keys)) in KEYS.iter().enumerate() {
                let y = 70.0 + i as f32 * 38.0 - up;
                if i > 0 { c.rounded_rect(PAD, y, w - PAD * 2.0, 1.0, 0.0, p.outline_variant.with_alpha(0.6)); }
                let wide = Canvas::text_width(f, keys, 13.0, Weight::Regular);
                c.text(f, &Canvas::ellipsize(f, what, 14.0, Weight::Regular, w - PAD * 2.0 - wide - 12.0), PAD, y + 19.0, 14.0, Weight::Regular, Align::Start, p.on_surface);
                c.text(f, keys, w - PAD, y + 19.0, 13.0, Weight::Regular, Align::End, p.on_surface_variant);
            }
        } else {
            c.text(f, "Colors", PAD, 65.0 - up, 15.0, Weight::Medium, Align::Start, p.on_surface);
            let col = |c: alacritty_terminal::vte::ansi::Rgb| Color::rgba(c.r as f32 / 255.0, c.g as f32 / 255.0, c.b as f32 / 255.0, 1.0);
            for (i, name) in LOOKS.iter().enumerate() {
                let (r, look) = (of(Ctl::Look(i)), Palette::look(i));
                c.rounded_rect(r.x, r.y, r.w, r.h, 10.0, col(look.background));
                c.rounded_rect_outline(r.x, r.y, r.w, r.h, 10.0, if prefs.colors == i { 2.0 } else { 1.0 }, if prefs.colors == i { p.primary_container } else if warm(Ctl::Look(i)) { p.outline } else { p.outline_variant });
                c.text(f, name, r.x + 13.0, r.y + 18.0, 14.0, Weight::Medium, Align::Start, col(look.foreground));
                for (n, of) in look.five(i).into_iter().enumerate() { c.rounded_rect(r.x + 13.0 + n as f32 * 19.0, r.y + 35.0, 14.0, 14.0, 4.0, col(of)); }
            }
            let rows = [("Text size", "Also Ctrl and +, − or 0"), ("See-through", ""), ("Cursor", ""), ("Cursor blinks", ""), ("New tabs open", ""), ("Quick keys bar", "For touch and controllers"), ("Keys", "")];
            for (i, (name, more)) in rows.iter().enumerate() {
                let y = ROWS + i as f32 * ROW - up;
                c.rounded_rect(PAD, y, w - PAD * 2.0, 1.0, 0.0, p.outline_variant);
                c.text(f, name, PAD, y + if more.is_empty() { 32.0 } else { 23.0 }, 15.0, Weight::Medium, Align::Start, p.on_surface);
                if !more.is_empty() { c.text(f, more, PAD, y + 41.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant); }
            }
            for (less, more, said, can_less, can_more) in [
                (Ctl::Size(-1), Ctl::Size(1), prefs.size.to_string(), prefs.size > *SIZES.start(), prefs.size < *SIZES.end()),
                (Ctl::See(-5), Ctl::See(5), format!("{}%", prefs.see_through), prefs.see_through > 0, prefs.see_through < SEE_THROUGH),
            ] {
                for (what, sign, can) in [(less, "−", can_less), (more, "+", can_more)] {
                    let r = of(what);
                    c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, p.surface_container_highest);
                    if warm(what) && can { c.rounded_rect(r.x, r.y, r.w, r.h, r.h / 2.0, p.on_surface.with_alpha(0.08)); }
                    c.text(f, sign, r.x + r.w / 2.0, r.y + r.h / 2.0, 16.0, Weight::Medium, Align::Center, p.on_surface.with_alpha(if can { 1.0 } else { 0.35 }));
                }
                let r = of(less);
                c.text(f, &said, r.x + 81.0, r.y + r.h / 2.0, 15.0, Weight::Medium, Align::Center, p.on_surface);
            }
            let first = of(Ctl::Cursor(0));
            let over = match self.hover { Some(Ctl::Cursor(i)) => Some(i), _ => None };
            seg::draw(&mut c, f, p, first.x, first.y, first.h, &CURSORS, prefs.cursor, over, true);
            for (what, on) in [(Ctl::Blinks, prefs.blinks), (Ctl::Quick, prefs.quick_keys)] {
                let r = of(what);
                c.toggle(r.x, r.y, on, true, false, p.controls());
            }
            for (what, text, arrow) in [(Ctl::Shell, shell, true), (Ctl::Keys, "See them all", false)] {
                let r = of(what);
                let round = if arrow { 9.0 } else { r.h / 2.0 };
                c.rounded_rect(r.x, r.y, r.w, r.h, round, p.surface_container_highest);
                if warm(what) { c.rounded_rect(r.x, r.y, r.w, r.h, round, p.on_surface.with_alpha(0.08)); }
                if arrow {
                    c.text(f, &Canvas::ellipsize(f, text, 15.0, Weight::Medium, r.w - 46.0), r.x + 14.0, r.y + r.h / 2.0, 15.0, Weight::Medium, Align::Start, p.on_surface);
                    c.symbol(Symbol::ChevronDown, r.x + r.w - 19.0, r.y + r.h / 2.0, 11.0, p.on_surface_variant);
                } else { c.text(f, text, r.x + r.w / 2.0, r.y + r.h / 2.0, 15.0, Weight::Medium, Align::Center, p.on_surface); }
            }
        }
        if let Some(at) = self.at { let r = of(at); c.rounded_rect_outline(r.x - 3.0, r.y - 3.0, r.w + 6.0, r.h + 6.0, 12.0, 2.0, p.primary); }
        if self.tall() > h {
            let (long, most) = (h * h / self.tall(), self.tall() - h);
            c.rounded_rect(w - 7.0, up / most * (h - long), 4.0, long, 2.0, p.on_surface.with_alpha(0.25));
        }
        c
    }
}

/// A key on the bar under the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quick { Key(Keysym), Text(&'static str), Ctrl, Alt, Paste }

pub const QUICK: [(Quick, &str); 13] = [
    (Quick::Key(Keysym::Escape), "Esc"), (Quick::Key(Keysym::Tab), "Tab"), (Quick::Ctrl, "Ctrl"), (Quick::Alt, "Alt"),
    (Quick::Key(Keysym::Left), "←"), (Quick::Key(Keysym::Down), "↓"), (Quick::Key(Keysym::Up), "↑"), (Quick::Key(Keysym::Right), "→"),
    (Quick::Text("|"), "|"), (Quick::Text("~"), "~"), (Quick::Text("/"), "/"), (Quick::Text("-"), "-"), (Quick::Paste, "Paste"),
];

/// Where each is on a bar this wide, and how high the bar is: in a narrow window they go on in another row.
pub fn quick_places(w: f32, f: &Fonts) -> (Vec<Rect>, f32) {
    let (mut x, mut y, mut all) = (14.0, 11.0, Vec::new());
    for (_, name) in QUICK {
        let wide = (Canvas::text_width(f, name, 15.0, Weight::Medium) + 30.0).max(38.0).round();
        if x + wide > w - 8.0 && x > 14.0 { x = 14.0; y += 46.0; }
        all.push(Rect { x, y, w: wide, h: 38.0 });
        x += wide + 8.0;
    }
    (all, y + 38.0 + 11.0)
}

pub fn draw_quick(w: f32, held: (bool, bool), hover: Option<usize>, f: &Fonts, p: &AppPalette, scale: f32) -> Canvas {
    let (places, h) = quick_places(w, f);
    let mut c = Canvas::new(w, h, scale);
    c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface_container);
    c.rounded_rect(0.0, 0.0, w, 1.0, 0.0, p.outline_variant);
    for (i, ((what, name), r)) in QUICK.iter().zip(places).enumerate() {
        let on = match what { Quick::Ctrl => held.0, Quick::Alt => held.1, _ => false };
        c.rounded_rect(r.x, r.y, r.w, r.h, 8.0, if on { p.primary_container } else { p.surface_container_highest });
        if hover == Some(i) && !on { c.rounded_rect(r.x, r.y, r.w, r.h, 8.0, p.on_surface.with_alpha(0.08)); }
        let (ink, x, y) = (if on { p.on_primary_container } else { p.on_surface }, r.x + r.w / 2.0, r.y + r.h / 2.0);
        match what {
            Quick::Key(Keysym::Left) => c.symbol(Symbol::ArrowLeft, x, y, 15.0, ink),
            Quick::Key(Keysym::Right) => c.symbol(Symbol::ArrowRight, x, y, 15.0, ink),
            Quick::Key(Keysym::Up) => c.symbol(Symbol::ArrowUp, x, y, 15.0, ink),
            Quick::Key(Keysym::Down) => c.symbol(Symbol::ArrowDown, x, y, 15.0, ink),
            _ => { c.text(f, name, x, y, 15.0, Weight::Medium, Align::Center, ink); }
        }
    }
    c
}

/// The box that says where what's dragged goes, in the part under it.
pub fn drop_place(part: Rect) -> Rect {
    let (w, h) = (520.0_f32.min(part.w - 24.0).max(40.0), 120.0_f32.min(part.h - 24.0).max(30.0));
    Rect { x: part.x + (part.w - w) / 2.0, y: part.y + part.h - h - 12.0_f32.max((part.h - h).min(36.0)), w, h }
}

pub fn draw_drop(r: Rect, f: &Fonts, p: &AppPalette, scale: f32) -> Canvas {
    let mut c = Canvas::new(r.w, r.h, scale);
    c.rounded_rect(1.0, 1.0, r.w - 2.0, r.h - 2.0, 14.0, p.surface_container);
    c.rounded_rect(1.0, 1.0, r.w - 2.0, r.h - 2.0, 14.0, p.primary_container.with_alpha(0.12));
    // Dashes along the straight edges, and the corners whole.
    let (edge, ink) = (14.0, p.primary_container);
    for (x0, y0, x1, y1) in [(edge, 1.0, r.w - edge, 1.0), (edge, r.h - 1.0, r.w - edge, r.h - 1.0), (1.0, edge, 1.0, r.h - edge), (r.w - 1.0, edge, r.w - 1.0, r.h - edge)] {
        let long = (x1 - x0) + (y1 - y0);
        let mut at = 0.0;
        while at < long {
            let to = (at + 7.0).min(long);
            if x1 > x0 { c.line(x0 + at, y0, x0 + to, y0, 2.0, ink); } else { c.line(x0, y0 + at, x0, y0 + to, 2.0, ink); }
            at += 12.0;
        }
    }
    let quarter = std::f32::consts::FRAC_PI_2;
    for (cx, cy, from) in [(15.0, 15.0, 2.0), (r.w - 15.0, 15.0, 3.0), (r.w - 15.0, r.h - 15.0, 0.0), (15.0, r.h - 15.0, 1.0)] {
        let on = |n: i32| { let a = from * quarter + n as f32 / 6.0 * quarter; (cx + 14.0 * a.cos(), cy + 14.0 * a.sin()) };
        for n in [0, 1, 2, 3, 4, 5] { let (a, b) = (on(n), on(n + 1)); c.line(a.0, a.1, b.0, b.1, 2.0, ink); }
    }
    let low = r.h < 60.0;
    c.text(f, &Canvas::ellipsize(f, "Let go to put its path here", 16.0, Weight::Medium, r.w - 24.0), r.w / 2.0, r.h / 2.0 - if low { 0.0 } else { 11.0 }, 16.0, Weight::Medium, Align::Center, p.on_surface);
    if !low { c.text(f, &Canvas::ellipsize(f, "Files dragged from anywhere", 13.0, Weight::Regular, r.w - 24.0), r.w / 2.0, r.h / 2.0 + 12.0, 13.0, Weight::Regular, Align::Center, p.on_surface_variant); }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_in_the_settings_is_reached_in_any_window() {
        let f = brackhorn_app::fonts();
        for (w, h) in [(1560.0, 900.0), (360.0, 310.0)] {
            let panel = place(w, h);
            assert!(panel.x >= 0.0 && beside(w) >= 320.0);
            for keys in [false, true] {
                let mut s = Panel { keys, ..Panel::new() };
                let all = s.controls(panel.w, "bash", &f);
                for (i, (a, ra)) in all.iter().enumerate() {
                    assert!(ra.x >= 0.0 && ra.x + ra.w <= panel.w, "{a:?} is in it at {w}");
                    for (b, rb) in &all[i + 1..] { assert!(ra.x + ra.w <= rb.x || rb.x + rb.w <= ra.x || ra.y + ra.h <= rb.y || rb.y + rb.h <= ra.y, "{a:?} lies on {b:?}"); }
                }
                for (what, r) in &all {
                    s.step(1, panel, "bash", &f);
                    assert_eq!(s.at, Some(*what));
                    assert!(r.y - s.scroll >= 0.0 && r.y + r.h - s.scroll <= h, "{what:?} is in sight");
                    assert_eq!(s.hit(panel, panel.x + r.x + 3.0, r.y + 3.0 - s.scroll, "bash", &f), Some(*what));
                }
                s.step(1, panel, "bash", &f);
                assert_eq!(s.at, Some(all[0].0), "round again");
            }
        }
    }

    #[test]
    fn the_quick_keys_all_fit() {
        let f = brackhorn_app::fonts();
        for w in [1100.0, 360.0] {
            let (all, h) = quick_places(w, &f);
            assert!(all.iter().all(|r| r.x + r.w <= w && r.y + r.h <= h));
            assert!(h <= if w > 1000.0 { 60.0 } else { 155.0 }, "{h}");
        }
    }
}
