//! What a page is made of, and where each piece goes at any window size. Pages say what they hold; this file measures,
//! draws and finds what's under the pointer, so every page looks and works the same.

use brackhorn_app::{Align, AppPalette, Canvas, Color, Fonts, Symbol, Weight};

use crate::icon;

/// What somebody did to a control.
#[derive(Debug, Clone, PartialEq)]
pub enum Did {
    Pressed,
    Switched(bool),
    Chose(usize),
    /// Where the slider is (0 to 1), and whether it was let go.
    Slid(f32, bool),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Button { text: String, main: bool },
    Switch(bool),
    /// A few choices side by side.
    Choice { names: Vec<String>, at: Option<usize> },
    /// A list that opens.
    List { names: Vec<String>, at: Option<usize> },
    Slider { at: f32, says: String },
    /// Colours to pick from, as `#rrggbb`.
    Colors { list: Vec<String>, at: Option<usize> },
    /// One of a row of pictures: which file, and whether it's the one in use.
    Picture { path: String, chosen: bool },
    /// How loud it is right now (0 to 1). Only looked at.
    Meter(f32),
    /// A few words at the end of a row. Only looked at.
    Note(String),
    /// A page behind this row.
    Go,
    /// Back to the page before (beside the page's own name).
    Back,
}

impl Kind {
    fn to_look_at(&self) -> bool { matches!(self, Kind::Meter(_) | Kind::Note(_)) }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Control {
    pub id: String,
    pub kind: Kind,
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Row {
    pub icon: Option<&'static str>,
    pub title: String,
    pub sub: String,
    pub controls: Vec<Control>,
    /// Instead of all that: pictures beside each other, and which one is in use.
    pub pictures: Option<(Vec<String>, Option<usize>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Heading(String),
    /// The name of a page behind another one, with the way back.
    Back(String),
    Card(Vec<Row>),
    /// The screens as they stand beside each other, to drag: name, x, y, width, height.
    Screens(Vec<(String, f32, f32, f32, f32)>),
}

pub fn row(title: &str, sub: &str) -> Row {
    Row { title: title.into(), sub: sub.into(), ..Row::default() }
}

impl Row {
    pub fn icon(mut self, name: &'static str) -> Row { self.icon = Some(name); self }
    fn with(mut self, id: &str, kind: Kind) -> Row { self.controls.push(Control { id: id.into(), kind, on: true }); self }
    pub fn button(self, id: &str, text: &str) -> Row { self.with(id, Kind::Button { text: text.into(), main: false }) }
    pub fn main_button(self, id: &str, text: &str) -> Row { self.with(id, Kind::Button { text: text.into(), main: true }) }
    pub fn switch(self, id: &str, on: bool) -> Row { self.with(id, Kind::Switch(on)) }
    pub fn choice(self, id: &str, names: Vec<String>, at: Option<usize>) -> Row { self.with(id, Kind::Choice { names, at }) }
    pub fn list(self, id: &str, names: Vec<String>, at: Option<usize>) -> Row { self.with(id, Kind::List { names, at }) }
    pub fn colors(self, id: &str, list: Vec<String>, at: Option<usize>) -> Row { self.with(id, Kind::Colors { list, at }) }
    pub fn pictures(mut self, paths: Vec<String>, at: Option<usize>) -> Row { self.pictures = Some((paths, at)); self }
    pub fn slider(self, id: &str, at: f32, says: String) -> Row { self.with(id, Kind::Slider { at, says }) }
    /// The row's last control can't be used right now, and why (said under the title).
    pub fn off_unless(mut self, can: bool, why: &str) -> Row {
        if !can {
            if let Some(c) = self.controls.last_mut() { c.on = false; }
            self.sub = why.into();
        }
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl Rect {
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
}

pub struct Placed { pub rect: Rect, pub control: Control }

/// A page laid out: from y = 0 at its top, before scrolling.
pub struct Layout {
    pub controls: Vec<Placed>,
    /// Meters and words at the end of a row: nothing to use.
    shows: Vec<Placed>,
    pub height: f32,
    parts: Vec<(Rect, Part)>,
    pub screens: Vec<(String, Rect)>,
    /// Desktop pixels for one of the arranging board's.
    pub board: f32,
}
enum Part { Heading(String), Page(String), Card, Line, Icon(&'static str), Title(String), Sub(String), Board }

const TITLE: f32 = 15.0;
const SUB: f32 = 13.0;
const ROW: f32 = 64.0;
const PAD: f32 = 20.0;
const GAP: f32 = 10.0;
pub const BUTTON_H: f32 = 36.0;
const LIST_ARROW: f32 = 18.0;
/// From one colour to the next.
const COLOR: f32 = 46.0;
/// A wallpaper's picture is this much as high as it's wide.
const PICTURE: f32 = 0.594;

fn control_width(f: &Fonts, k: &Kind) -> f32 {
    let t = |s: &str| Canvas::text_width(f, s, 14.0, Weight::Medium);
    match k {
        Kind::Button { text, .. } => t(text).ceil() + 36.0,
        Kind::Switch(_) => 52.0,
        Kind::Choice { names, .. } => names.iter().map(|n| segment_width(f, n)).sum(),
        Kind::List { .. } if crate::input::long_list(k) => 290.0,
        Kind::List { names, .. } => names.iter().map(|n| t(n)).fold(40.0, f32::max).ceil() + 36.0 + LIST_ARROW,
        Kind::Slider { .. } => 320.0,
        Kind::Colors { list, .. } => list.len() as f32 * COLOR - 12.0,
        Kind::Picture { .. } => 120.0,
        Kind::Meter(_) => 250.0,
        Kind::Note(t2) => t(t2).ceil(),
        Kind::Go | Kind::Back => BUTTON_H,
    }
}
fn segment_width(f: &Fonts, name: &str) -> f32 { Canvas::text_width(f, name, 14.0, Weight::Medium).ceil() + 30.0 }

/// Words over as many lines as they need.
pub fn wrap(f: &Fonts, text: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match lines.last_mut() {
            Some(l) if Canvas::text_width(f, &format!("{l} {word}"), size, Weight::Regular) <= width => { l.push(' '); l.push_str(word); }
            _ => lines.push(word.to_string()),
        }
    }
    lines.into_iter().map(|l| Canvas::ellipsize(f, &l, size, Weight::Regular, width)).collect()
}

pub fn lay_out(f: &Fonts, blocks: &[Block], x: f32, width: f32) -> Layout {
    let mut l = Layout { controls: Vec::new(), shows: Vec::new(), height: 0.0, parts: Vec::new(), screens: Vec::new(), board: 1.0 };
    let mut y = 0.0;
    for block in blocks {
        match block {
            Block::Heading(text) => {
                l.parts.push((Rect { x, y: y + 12.0, w: width, h: 24.0 }, Part::Heading(text.clone())));
                y += 46.0;
            }
            Block::Back(text) => {
                l.controls.push(Placed { rect: Rect { x, y, w: BUTTON_H, h: BUTTON_H }, control: Control { id: "back".into(), kind: Kind::Back, on: true } });
                l.parts.push((Rect { x: x + BUTTON_H + 12.0, y, w: width - BUTTON_H - 12.0, h: BUTTON_H }, Part::Page(text.clone())));
                y += BUTTON_H + 18.0;
            }
            Block::Screens(screens) => {
                let h = 260.0;
                l.parts.push((Rect { x, y, w: width, h }, Part::Board));
                let edge = |g: fn(&(String, f32, f32, f32, f32)) -> f32, most: bool| screens.iter().map(g).fold(if most { f32::MIN } else { f32::MAX }, if most { f32::max } else { f32::min });
                let (x0, y0) = (edge(|s| s.1, false), edge(|s| s.2, false));
                let (w0, h0) = (edge(|s| s.1 + s.3, true) - x0, edge(|s| s.2 + s.4, true) - y0);
                l.board = (w0 / (width - 120.0)).max(h0 / (h - 80.0)).max(1.0);
                let (ox, oy) = (x + (width - w0 / l.board) / 2.0, y + (h - h0 / l.board) / 2.0);
                for s in screens {
                    l.screens.push((s.0.clone(), Rect { x: ox + (s.1 - x0) / l.board, y: oy + (s.2 - y0) / l.board, w: s.3 / l.board, h: s.4 / l.board }));
                }
                y += h + GAP;
            }
            Block::Card(rows) => {
                let top = y;
                let card = l.parts.len();
                l.parts.push((Rect { x, y, w: width, h: 0.0 }, Part::Card));
                y += 4.0;
                for (i, r) in rows.iter().enumerate() {
                    if i > 0 { l.parts.push((Rect { x: x + PAD, y, w: width - PAD * 2.0, h: 1.0 }, Part::Line)); }
                    if let Some((paths, at)) = &r.pictures {
                        let n = paths.len().max(1) as f32;
                        let gap = if width > 520.0 { 14.0 } else { 8.0 };
                        let w = ((width - PAD * 2.0 - gap * (n - 1.0)) / n).min(260.0);
                        for (k, path) in paths.iter().enumerate() {
                            let rect = Rect { x: x + PAD + k as f32 * (w + gap), y: y + 14.0, w, h: w * PICTURE };
                            l.controls.push(Placed { rect, control: Control { id: format!("picture:{k}"), kind: Kind::Picture { path: path.clone(), chosen: *at == Some(k) }, on: true } });
                        }
                        y += w * PICTURE + 28.0 + if paths.iter().any(|p| p.starts_with("look:")) { 24.0 } else { 0.0 };
                        continue;
                    }
                    let left = x + PAD + if r.icon.is_some() { 42.0 } else { 0.0 };
                    let right = x + width - PAD;
                    let widths: Vec<f32> = r.controls.iter().map(|c| control_width(f, &c.kind).min(right - left)).collect();
                    let all: f32 = widths.iter().sum::<f32>() + GAP * widths.len().saturating_sub(1) as f32;
                    // The controls stand beside the words while there's room for both, else below them.
                    let beside = r.controls.is_empty() || right - left - all - 24.0 >= Canvas::text_width(f, &r.title, TITLE, Weight::Medium).max(170.0).min(260.0);
                    let words = if beside && !r.controls.is_empty() { right - left - all - 24.0 } else { right - left };
                    let subs = wrap(f, &r.sub, SUB, words);
                    let text_h = 20.0 + subs.len() as f32 * 18.0 + if subs.is_empty() { 0.0 } else { 2.0 };
                    let h = if beside { (text_h + 24.0).max(ROW) } else { text_h + 24.0 + BUTTON_H + 10.0 };
                    let words_top = if beside { y + (h - text_h) / 2.0 } else { y + 12.0 };
                    if let Some(name) = r.icon { l.parts.push((Rect { x: x + PAD, y: words_top + text_h / 2.0 - 13.0, w: 26.0, h: 26.0 }, Part::Icon(name))); }
                    l.parts.push((Rect { x: left, y: words_top, w: words, h: 20.0 }, Part::Title(r.title.clone())));
                    for (k, s) in subs.into_iter().enumerate() {
                        l.parts.push((Rect { x: left, y: words_top + 22.0 + k as f32 * 18.0, w: words, h: 18.0 }, Part::Sub(s)));
                    }
                    let mut cx = if beside { right - all } else { left };
                    let cy = if beside { y + h / 2.0 } else { y + h - 12.0 - BUTTON_H / 2.0 };
                    for (c, w) in r.controls.iter().zip(widths) {
                        let ch = if matches!(c.kind, Kind::Switch(_)) { 32.0 } else { BUTTON_H };
                        let placed = Placed { rect: Rect { x: cx, y: cy - ch / 2.0, w, h: ch }, control: c.clone() };
                        if c.kind.to_look_at() { l.shows.push(placed) } else { l.controls.push(placed) }
                        cx += w + GAP;
                    }
                    y += h;
                }
                y += 4.0;
                l.parts[card].0.h = y - top;
                y += GAP;
            }
        }
    }
    l.height = y;
    l
}

/// Colours the pages use, from the desktop's own.
pub struct Look { pub back: Color, pub side: Color, pub card: Color, pub button: Color, pub field: Color, pub chosen: Color, pub text: Color, pub soft: Color, pub line: Color, pub accent: Color, pub on_accent: Color }

impl Look {
    pub fn of(p: &AppPalette) -> Look {
        let (accent, on_accent) = p.accent_fill();
        Look {
            back: p.surface, side: p.surface.layer(p.on_surface, 0.035), card: p.surface.layer(p.on_surface, 0.065), button: p.surface.layer(p.on_surface, 0.16),
            field: p.surface.layer(Color::rgba(0.0, 0.0, 0.0, 1.0), 0.18), chosen: p.surface.layer(accent, 0.30), text: p.on_surface, soft: p.on_surface_variant,
            line: p.on_surface.with_alpha(0.09), accent, on_accent,
        }
    }
}

impl Layout {
    pub fn draw(&self, c: &mut Canvas, f: &Fonts, p: &AppPalette, look: &Look, dy: f32, seen: f32) {
        for (r, part) in &self.parts {
            let y = r.y + dy;
            if y > seen || y + r.h < 0.0 { continue; }
            match part {
                Part::Heading(t) => { c.text(f, t, r.x, y + r.h / 2.0, 16.0, Weight::Medium, Align::Start, look.text); }
                Part::Page(t) => { let t = Canvas::ellipsize(f, t, 20.0, Weight::Medium, r.w); c.text(f, &t, r.x, y + r.h / 2.0, 20.0, Weight::Medium, Align::Start, look.text); }
                Part::Card => c.rounded_rect(r.x, y, r.w, r.h, 12.0, look.card),
                Part::Board => { c.rounded_rect(r.x, y, r.w, r.h, 12.0, look.field); c.rounded_rect_outline(r.x, y, r.w, r.h, 12.0, 1.0, look.line); }
                Part::Line => c.rounded_rect(r.x, y, r.w, r.h, 0.0, look.line),
                Part::Icon(name) => icon::draw(c, name, r.x + r.w / 2.0, y + r.h / 2.0, r.w, look.soft),
                Part::Title(t) => { let t = Canvas::ellipsize(f, t, TITLE, Weight::Medium, r.w); c.text(f, &t, r.x, y + r.h / 2.0, TITLE, Weight::Medium, Align::Start, look.text); }
                Part::Sub(t) => { c.text(f, t, r.x, y + r.h / 2.0, SUB, Weight::Regular, Align::Start, look.soft); }
            }
        }
        for placed in &self.shows {
            if placed.rect.y + dy <= seen && placed.rect.y + placed.rect.h + dy >= 0.0 { draw_control(c, f, p, look, placed, dy, false, false); }
        }
    }

    /// Which colour is at `x`.
    pub fn color(many: usize, from: f32, x: f32) -> Option<usize> {
        let i = ((x - from + 6.0) / COLOR).floor();
        (i >= 0.0 && (i as usize) < many).then_some(i as usize)
    }

    /// Which segment of a row of choices is at `x`.
    pub fn segment(f: &Fonts, names: &[String], from: f32, x: f32) -> Option<usize> {
        let mut at = from;
        names.iter().position(|n| { at += segment_width(f, n); x < at })
    }
}

pub fn draw_control(c: &mut Canvas, f: &Fonts, p: &AppPalette, look: &Look, placed: &Placed, dy: f32, hover: bool, focus: bool) {
    let (r, on) = (placed.rect, placed.control.on);
    let (x, y) = (r.x, r.y + dy);
    let ink = |c: Color| if on { c } else { c.with_alpha(0.4) };
    match &placed.control.kind {
        Kind::Button { text, main } => {
            let (back, front) = if *main && on { (look.accent, look.on_accent) } else { (look.button, look.text) };
            c.rounded_rect(x, y, r.w, r.h, r.h / 2.0, ink(if hover && on { back.layer(front, 0.10) } else { back }));
            let t = Canvas::ellipsize(f, text, 14.0, Weight::Medium, r.w - 20.0);
            c.text(f, &t, x + r.w / 2.0, y + r.h / 2.0, 14.0, Weight::Medium, Align::Center, ink(front));
        }
        Kind::Switch(is) => c.toggle(x, y, *is, on, hover, p.controls()),
        Kind::Choice { names, at } => {
            c.rounded_rect(x, y, r.w, r.h, 10.0, ink(look.button));
            let mut sx = x;
            for (i, name) in names.iter().enumerate() {
                let w = segment_width(f, name).min(r.w - (sx - x));
                if *at == Some(i) { let (l, e) = (if i == 0 { 10.0 } else { 0.0 }, if i + 1 == names.len() { 10.0 } else { 0.0 }); c.corners_rect(sx, y, w, r.h, [l, e, e, l], ink(look.accent)); }
                c.text(f, name, sx + w / 2.0, y + r.h / 2.0, 14.0, Weight::Medium, Align::Center, ink(if *at == Some(i) { look.on_accent } else { look.text }));
                sx += w;
            }
        }
        Kind::List { names, at } => {
            c.rounded_rect(x, y, r.w, r.h, r.h / 2.0, ink(if hover && on { look.button.layer(look.text, 0.10) } else { look.button }));
            let name = at.and_then(|i| names.get(i)).map_or("Choose", String::as_str);
            let t = Canvas::ellipsize(f, name, 14.0, Weight::Medium, r.w - 36.0 - LIST_ARROW + 8.0);
            c.text(f, &t, x + 18.0, y + r.h / 2.0, 14.0, Weight::Medium, Align::Start, ink(look.text));
            c.symbol(Symbol::ChevronDown, x + r.w - 20.0, y + r.h / 2.0, 14.0, ink(look.text));
        }
        Kind::Slider { at, says } => {
            c.control_slider(x + 10.0, y + r.h / 2.0, r.w - 80.0, *at, p.controls(), on);
            c.text(f, says, x + r.w, y + r.h / 2.0, 14.0, Weight::Medium, Align::End, ink(look.text));
        }
        Kind::Colors { list, at } => {
            let mid = y + r.h / 2.0;
            for (i, hex) in list.iter().enumerate() {
                let Some(color) = Color::from_hex(hex) else { continue };
                let cx = x + 17.0 + i as f32 * COLOR;
                // (white gets a line so it's seen on a light window)
                if *at == Some(i) { c.circle(cx, mid, 21.0, ink(color)); c.circle(cx, mid, 18.0, look.card); }
                c.circle(cx, mid, 15.0, ink(color));
            }
        }
        Kind::Picture { path, chosen } => {
            let round = r.w * 0.062;
            if *chosen { c.rounded_rect(x - 3.0, y - 3.0, r.w + 6.0, r.h + 6.0, round + 3.0, look.accent); }
            if let Some(name) = path.strip_prefix("look:") {
                start_look(c, name, (x, y, r.w, r.h), round, look);
                let mut words = name.to_string();
                if let Some(first) = words.get_mut(0..1) { first.make_ascii_uppercase(); }
                c.text(f, &words, x + r.w / 2.0, y + r.h + 17.0, 14.0, Weight::Medium, Align::Center, look.text);
                if hover && !*chosen { c.rounded_rect_outline(x, y, r.w, r.h, round, 2.0, look.text.with_alpha(0.6)); }
                if focus { c.rounded_rect_outline(x - 3.0, y - 3.0, r.w + 6.0, r.h + 6.0, 13.0, 2.0, look.text); }
                return;
            }
            let there = THUMBS.with_borrow(|t| t.get(path).and_then(Option::as_ref).map(|p| c.image(p, x, y, r.w, r.h, 1.0)).is_some());
            if !there { c.rounded_rect(x, y, r.w, r.h, round, look.button); }
            if hover && !*chosen { c.rounded_rect_outline(x, y, r.w, r.h, round, 2.0, look.text.with_alpha(0.6)); }
        }
        Kind::Meter(v) => {
            let (n, gap) = (24, 4.0);
            let w = (r.w - gap * (n - 1) as f32) / n as f32;
            for i in 0..n { c.rounded_rect(x + i as f32 * (w + gap), y + r.h / 2.0 - 7.0, w, 14.0, 3.0, if (i as f32) < v * n as f32 { look.accent } else { look.button }); }
        }
        Kind::Go | Kind::Back => {
            let back = placed.control.kind == Kind::Back;
            if back || (hover && on) { c.circle(x + r.w / 2.0, y + r.h / 2.0, r.h / 2.0, ink(if hover { look.button.layer(look.text, 0.10) } else { look.button })); }
            c.symbol(if back { Symbol::ArrowLeft } else { Symbol::ChevronRight }, x + r.w / 2.0, y + r.h / 2.0, 18.0, ink(if back { look.text } else { look.soft }));
        }
        Kind::Note(t) => { c.text(f, t, x + r.w, y + r.h / 2.0, 14.0, Weight::Regular, Align::End, look.soft); }
    }
    if focus {
        let round = match placed.control.kind { Kind::Choice { .. } => 13.0, Kind::Picture { .. } => 13.0, _ => r.h / 2.0 + 3.0 };
        c.rounded_rect_outline(x - 3.0, y - 3.0, r.w + 6.0, r.h + 6.0, round, 2.0, look.text);
    }
}

/// A start menu and its bar, small: which of the looks it is can be seen at once.
fn start_look(c: &mut Canvas, name: &str, (x, y, w, h): (f32, f32, f32, f32), round: f32, look: &Look) {
    let of = |r, g, b| Color::from_u8(r, g, b);
    c.rounded_rect(x, y, w, h, round, of(0x3c, 0x18, 0x10));
    c.corners_rect(x, y, w, h * 0.5, [round, round, 0.0, 0.0], of(0x5c, 0x23, 0x14));
    // (drawn for 210 by 112, and as big as it's shown)
    let (sx, sy) = (w / 210.0, h / 112.0);
    let mut b = |l: f32, t: f32, bw: f32, bh: f32, col: Color| c.rounded_rect(x + l * sx, y + t * sy, bw * sx, bh * sy, 3.0, col);
    let (dark, soft) = (of(0x1f, 0x1f, 0x21), of(0x77, 0x77, 0x7f));
    match name {
        "eleven" => {
            b(0.0, 98.0, 210.0, 10.0, of(0x2a, 0x2a, 0x2f));
            b(56.0, 20.0, 96.0, 72.0, of(0x30, 0x30, 0x36));
            for i in 0..8 { b(66.0 + (i % 4) as f32 * 20.0, 36.0 + (i / 4) as f32 * 18.0, 12.0, 12.0, soft); }
            b(84.0, 100.0, 42.0, 6.0, look.accent);
        }
        "glass" => {
            b(0.0, 98.0, 210.0, 10.0, dark);
            b(5.0, 22.0, 54.0, 72.0, of(0xff, 0xfa, 0xf3));
            b(61.0, 22.0, 38.0, 72.0, of(255, 255, 255).with_alpha(0.25));
        }
        _ => {
            b(0.0, 98.0, 210.0, 10.0, dark);
            b(6.0, 28.0, 96.0, 66.0, of(0x2b, 0x2b, 0x2e));
            b(10.0, 32.0, 20.0, 58.0, of(0x19, 0x19, 0x1b));
            for (i, col) in [look.accent, soft, soft].into_iter().enumerate() { b(36.0 + i as f32 * 18.0, 34.0, 14.0, 14.0, col); }
        }
    }
}

thread_local! {
    /// The wallpapers' small pictures; None for a file that isn't one.
    static THUMBS: std::cell::RefCell<std::collections::HashMap<String, Option<tiny_skia::Pixmap>>> = Default::default();
}

pub fn has_thumb(path: &str) -> bool { THUMBS.with_borrow(|t| t.contains_key(path)) }
pub fn keep_thumb(path: String, picture: Option<tiny_skia::Pixmap>) { THUMBS.with_borrow_mut(|t| { t.insert(path, picture); }); }

/// A picture file as a small one with round corners, as wide as it's shown on a sharp screen.
pub fn thumb(path: &str) -> Option<tiny_skia::Pixmap> {
    const W: u32 = 400;
    let h = (W as f32 * PICTURE) as u32;
    let small = image::ImageReader::open(path).ok()?.with_guessed_format().ok()?.decode().ok()?.resize_to_fill(W, h, image::imageops::FilterType::Triangle).to_rgba8();
    let mut out = tiny_skia::Pixmap::new(W, h)?;
    let r = W as f32 * 0.062;
    for (i, (to, from)) in out.data_mut().chunks_exact_mut(4).zip(small.pixels()).enumerate() {
        let (x, y) = ((i as u32 % W) as f32 + 0.5, (i as u32 / W) as f32 + 0.5);
        let (dx, dy) = ((r - x).max(x - (W as f32 - r)).max(0.0), (r - y).max(y - (h as f32 - r)).max(0.0));
        let a = (r + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0) * from[3] as f32 / 255.0;
        for k in 0..3 { to[k] = (from[k] as f32 * a).round() as u8; }
        to[3] = (a * 255.0).round() as u8;
    }
    Some(out)
}

/// How far along a slider `x` is.
pub fn along(r: &Rect, x: f32) -> f32 { ((x - r.x - 10.0) / (r.w - 80.0)).clamp(0.0, 1.0) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_overlaps_or_leaves_the_page_at_any_width() {
        let f = brackhorn_app::fonts();
        let many: Vec<String> = ["100%", "125%", "150%", "175%", "200%"].map(String::from).to_vec();
        let blocks = [
            Block::Card(vec![
                row("Main screen", "27-inch, 2560 × 1440 at 180 Hz").icon("pc").button("a", "Move screens around"),
                row("Size of everything", "Bigger text, windows and buttons").choice("b", many.clone(), Some(1)),
                row("Normal brightness while HDR is on", "").slider("c", 0.4, "203".into()),
                row("Jellyfin", "214 movies").button("d", "Open").switch("e", true),
            ]),
            Block::Card(vec![row("", "").pictures(vec!["1".into(), "2".into(), "3".into(), "4".into(), "5".into()], Some(1)), row("Color", "").colors("g", vec!["#ffffff".into(); 7], Some(2)), row("Say something", "It moves").with("h", Kind::Meter(0.4))]),
            Block::Heading("From Brackhorn".into()),
            Block::Card(vec![row("Refresh rate", "").list("f", many, Some(0)).off_unless(false, "This screen has one refresh rate, and this is a long reason why nothing can be chosen here at all")]),
        ];
        for width in [260.0, 340.0, 520.0, 900.0, 1400.0] {
            let l = lay_out(&f, &blocks, 30.0, width);
            assert_eq!((l.controls.len(), l.shows.len()), (12, 1));
            for (i, a) in l.controls.iter().enumerate() {
                assert!(a.rect.x >= 30.0 && a.rect.x + a.rect.w <= 30.0 + width + 0.5, "{width}: {:?}", a.rect);
                for b in &l.controls[i + 1..] {
                    let apart = a.rect.x + a.rect.w <= b.rect.x || b.rect.x + b.rect.w <= a.rect.x || a.rect.y + a.rect.h <= b.rect.y || b.rect.y + b.rect.h <= a.rect.y;
                    assert!(apart, "{width}: {} lies on {}", a.control.id, b.control.id);
                }
                for (r, part) in &l.parts {
                    if matches!(part, Part::Title(_) | Part::Sub(_)) {
                        let apart = r.x + r.w <= a.rect.x + 0.5 || r.y + r.h <= a.rect.y || a.rect.y + a.rect.h <= r.y;
                        assert!(apart, "{width}: words under {}", a.control.id);
                    }
                }
            }
        }
    }
}
