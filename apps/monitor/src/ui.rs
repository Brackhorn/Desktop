//! A page is drawn from top to bottom, and everything that can be pressed is noted while it is: where it is, and what it does.

use brackhorn_app::{Align, AppPalette, Canvas, Color, Fonts, Symbol, Weight, seg};

use crate::Do;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Rect { Rect { x, y, w, h } }
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    pub fn right(&self) -> f32 { self.x + self.w }
    pub fn middle(&self) -> f32 { self.y + self.h / 2.0 }
}

pub const fn rgb(hex: u32) -> Color { Color::rgba(((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, 1.0) }

/// The colors of what's measured, on dark pages and on light ones.
#[derive(Clone, Copy)]
pub struct Paint { pub memory: Color, pub disk: Color, pub net: Color, pub gpu: Color, pub battery: Color, pub packed: Color, pub ready: Color, pub good: Color, pub warn: Color, pub bad: Color }

pub fn paint(p: &AppPalette) -> Paint {
    let dark = p.surface.r + p.surface.g + p.surface.b < 1.5;
    if dark { Paint { memory: rgb(0xb8a3f0), disk: rgb(0x8fd07a), net: rgb(0xe8c458), gpu: rgb(0x74adee), battery: rgb(0x63cf97), packed: rgb(0x5fd3da), ready: rgb(0xd9d2e8), good: rgb(0x63cf97), warn: rgb(0xf0a548), bad: rgb(0xe5484d) } }
    else { Paint { memory: rgb(0x7a5fd0), disk: rgb(0x3f8f2c), net: rgb(0xa87a00), gpu: rgb(0x2b6cb8), battery: rgb(0x1e8a55), packed: rgb(0x178b94), ready: rgb(0xbfb4d8), good: rgb(0x1e8a55), warn: rgb(0xb86a00), bad: rgb(0xd13438) } }
}

/// A line in a card: what it's about at the left, what it's set to or does at the right.
#[derive(Clone)]
pub struct Line { pub title: String, pub sub: String, pub ctl: Ctl }

#[derive(Clone)]
pub enum Ctl {
    None,
    Value(String, Option<Color>),
    /// Some choices side by side: what it sets, (value, name) and the one that's on.
    Seg(String, Vec<(String, String)>, String),
    /// Choices in a list that opens.
    Drop(String, Vec<(String, String)>, String),
    Switch(String, bool, bool),
    /// From, to, in steps of, now, and how that's said.
    Slide(String, f32, f32, f32, f32, String),
    /// A value, then buttons: what each does and whether it can.
    Buttons(String, Vec<(String, Do, bool)>),
    /// On or off each, and a way to add one.
    Chips(Vec<(String, bool, Do)>),
}

#[derive(Clone)]
pub enum Cell { T(String), M(String), Tag(String, String), Drop(String, Vec<(String, String)>, String), Color(String, Color) }

#[derive(Clone)]
pub enum Block {
    Line(Line),
    Text(String, Option<Color>),
    /// Names of columns (how wide: more than 0 is a width, less a share of what's left; at the right), and rows.
    Table(Vec<(&'static str, f32, bool)>, Vec<Vec<Cell>>),
    /// How much of something is used.
    Meter(String, String, f32, Color),
    /// A minute as little bars, 0 to 100.
    Bars(Vec<f32>),
    Fan(Vec<(f32, f32)>, bool),
    /// Something to know, with what can be done about it.
    Note(String, Vec<(String, Do)>, bool),
}

#[derive(Clone, Default)]
pub struct Card { pub title: String, pub sub: String, pub blocks: Vec<Block> }

pub struct Ui<'a> {
    pub c: &'a mut Canvas,
    pub f: &'a Fonts,
    pub p: &'a AppPalette,
    pub at: Option<(f32, f32)>,
    pub hits: Vec<(Rect, Do)>,
    /// What Tab is at.
    pub focus: Option<Do>,
    /// Only what's between these can be pressed: the rest is under the page's top.
    pub clip: (f32, f32),
}

pub const PAD: f32 = 20.0;
pub const LINE: f32 = 54.0;
const ROW: f32 = 34.0;
pub const FAN: f32 = 170.0;

/// Where a point of the fan's curve is in its field: from 30 to 90 degrees Celsius, from 0 to 100 percent.
pub fn fan_spot(field: Rect, t: f32, s: f32) -> (f32, f32) { (field.x + 36.0 + (field.w - 44.0) * (t - 30.0) / 60.0, field.y + 14.0 + (FAN - 44.0) * (1.0 - s / 100.0)) }
pub fn fan_speed(field: Rect, y: f32) -> f32 { (100.0 * (1.0 - (y - field.y - 14.0) / (FAN - 44.0))).round().clamp(0.0, 100.0) }

impl Ui<'_> {
    pub fn text(&mut self, s: &str, x: f32, y: f32, size: f32, w: Weight, a: Align, color: Color) -> f32 { self.c.text(self.f, s, x, y, size, w, a, color) }
    pub fn plain(&mut self, s: &str, x: f32, y: f32, size: f32, color: Color) -> f32 { self.text(s, x, y, size, Weight::Regular, Align::Start, color) }
    pub fn bold(&mut self, s: &str, x: f32, y: f32, size: f32, color: Color) -> f32 { self.text(s, x, y, size, Weight::Medium, Align::Start, color) }
    pub fn width(&self, s: &str, size: f32, w: Weight) -> f32 { Canvas::text_width(self.f, s, size, w) }
    pub fn fit(&self, s: &str, size: f32, w: Weight, room: f32) -> String { Canvas::ellipsize(self.f, s, size, w, room.max(8.0)) }
    pub fn rule(&mut self, x: f32, y: f32, w: f32) { let k = self.p.outline_variant.with_alpha(0.6); self.c.rounded_rect(x, y, w, 1.0, 0.0, k); }

    pub fn hot(&self, r: Rect) -> bool { self.at.is_some_and(|(x, y)| r.has(x, y) && y >= self.clip.0 && y < self.clip.1) }

    pub fn hit(&mut self, r: Rect, d: Do) {
        let (y, end) = (r.y.max(self.clip.0), (r.y + r.h).min(self.clip.1));
        if end <= y { return; }
        if self.focus.as_ref() == Some(&d) { let k = self.p.on_surface; self.c.rounded_rect_outline(r.x - 2.0, r.y - 2.0, r.w + 4.0, r.h + 4.0, 11.0, 2.0, k); }
        self.hits.push((Rect { y, h: end - y, ..r }, d));
    }

    /// A round button that begins (or with `end`, ends) at x. It says how wide it is.
    #[allow(clippy::too_many_arguments)]
    pub fn button(&mut self, x: f32, y: f32, end: bool, name: &str, look: Look, can: bool, d: Do) -> f32 {
        let w = self.button_w(name);
        let r = Rect::new(if end { x - w } else { x }, y, w, 36.0);
        let p = self.p;
        let (bg, fg) = match look { Look::First => p.accent_fill(), Look::Bad => (paint(p).bad, rgb(0xffffff)), Look::Plain => (p.surface_container_highest, p.on_surface), Look::On => (p.secondary_container, p.on_secondary_container), Look::Off => (Color::TRANSPARENT, p.on_surface_variant) };
        let hot = can && self.hot(r);
        let bg = if look == Look::Off { if hot { p.on_surface.with_alpha(0.07) } else { bg } } else if hot { bg.layer(fg, 0.1) } else { bg };
        let fade = if can { 1.0 } else { 0.4 };
        self.c.rounded_rect(r.x, r.y, r.w, r.h, 18.0, if look == Look::Off { bg } else { bg.with_alpha(fade) });
        self.text(name, r.x + r.w / 2.0, r.middle(), 14.5, Weight::Medium, Align::Center, fg.with_alpha(fade));
        if can { self.hit(r, d); }
        w
    }
    pub fn button_w(&self, name: &str) -> f32 { (self.width(name, 14.5, Weight::Medium) + 38.0).round() }

    /// Tabs beside a page's name.
    pub fn tabs(&mut self, mut x: f32, y: f32, names: &[(&str, bool, Do)]) -> f32 {
        for (n, on, d) in names { x += self.button(x, y, false, n, if *on { Look::On } else { Look::Off }, true, d.clone()) + 4.0; }
        x
    }

    pub fn switch(&mut self, x: f32, y: f32, on: bool, can: bool, d: Do) {
        let r = Rect::new(x, y, 52.0, 32.0);
        let hot = self.hot(r);
        self.c.toggle(x, y, on, can, hot && can, self.p.controls());
        if can { self.hit(r, d); }
    }

    /// The line of something over time, 0 to `most`, the newest at the right. `count` is how many fill it.
    pub fn graph(&mut self, r: Rect, values: &[f32], most: f32, count: usize, color: Color, fill: bool) {
        if values.len() < 2 { return; }
        let step = r.w / (count.max(2) - 1) as f32;
        let begin = r.right() - step * (values.len() - 1) as f32;
        let spot = |(i, v): (usize, &f32)| (begin + i as f32 * step, r.y + r.h - 1.0 - (r.h - 3.0) * (v / most.max(0.0001)).clamp(0.0, 1.0));
        let pts: Vec<(f32, f32)> = values.iter().enumerate().map(spot).filter(|p| p.0 >= r.x - 0.5).collect();
        let mut line = tiny_skia::PathBuilder::new();
        for (i, (x, y)) in pts.iter().enumerate() { if i == 0 { line.move_to(*x, *y); } else { line.line_to(*x, *y); } }
        if fill && let (Some(a), Some(b)) = (pts.first(), pts.last()) {
            let mut area = line.clone();
            area.line_to(b.0, r.y + r.h);
            area.line_to(a.0, r.y + r.h);
            area.close();
            if let Some(path) = area.finish() { self.c.fill_path(&path, color.with_alpha(0.28)); }
        }
        if let Some(path) = line.finish() { self.c.stroke_path(&path, if r.h > 90.0 { 2.0 } else { 1.5 }, color); }
    }

    pub fn dashes(&mut self, r: Rect, values: &[f32], most: f32, count: usize, color: Color) {
        let step = r.w / (count.max(2) - 1) as f32;
        let begin = r.right() - step * (values.len().max(1) - 1) as f32;
        let y = |v: f32| r.y + r.h - 1.0 - (r.h - 3.0) * (v / most.max(0.0001)).clamp(0.0, 1.0);
        for (i, w) in values.windows(2).enumerate() {
            let (a, b) = ((begin + i as f32 * step, y(w[0])), (begin + (i + 1) as f32 * step, y(w[1])));
            // two short ones for each step
            for k in [0.0, 0.5] { let at = |t: f32| (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t); let (m, n) = (at(k), at(k + 0.28)); self.c.line(m.0, m.1, n.0, n.1, 1.6, color); }
        }
    }

    // Cards.

    fn ctl_w(&self, ctl: &Ctl, room: f32) -> f32 {
        match ctl {
            Ctl::None => 0.0,
            Ctl::Value(v, _) => self.width(v, 14.5, Weight::Medium),
            Ctl::Seg(_, all, _) => { let n: Vec<&str> = all.iter().map(|x| x.1.as_str()).collect(); seg::width(self.f, &n) }
            Ctl::Drop(_, all, cur) => self.drop_w(all, cur),
            Ctl::Switch(..) => 52.0,
            Ctl::Slide(..) => (room * 0.52).clamp(150.0, 300.0),
            Ctl::Buttons(v, all) => all.iter().map(|b| self.button_w(&b.0) + 8.0).sum::<f32>() + if v.is_empty() { 0.0 } else { self.width(v, 14.5, Weight::Medium) + 10.0 },
            Ctl::Chips(_) => room * 0.55,
        }
    }

    fn drop_w(&self, all: &[(String, String)], cur: &str) -> f32 { let name = all.iter().find(|x| x.0 == cur).map_or("Choose", |x| x.1.as_str()); self.width(name, 14.5, Weight::Medium) + 56.0 }

    /// Choices that don't fit beside each other open as a list instead.
    fn shape(&self, ctl: &Ctl, room: f32) -> Ctl { match ctl { Ctl::Seg(k, all, cur) if self.ctl_w(ctl, room) > room * 0.68 => Ctl::Drop(k.clone(), all.clone(), cur.clone()), c => c.clone() } }

    /// How a line's text is broken, and how tall that makes it.
    fn line_of(&self, l: &Line, w: f32) -> (Vec<String>, f32) {
        let ctl = self.shape(&l.ctl, w);
        let room = w - self.ctl_w(&ctl, w) - 16.0;
        let sub = if l.sub.is_empty() { Vec::new() } else { Canvas::wrap(self.f, &l.sub, 13.0, Weight::Regular, room.max(60.0), 4) };
        let mut h = LINE.max(28.0 + sub.len() as f32 * 17.0 + 8.0);
        if let Ctl::Chips(all) = &ctl { h = h.max(16.0 + self.chip_rows(all, self.ctl_w(&ctl, w)).len() as f32 * 34.0); }
        (sub, h)
    }

    fn chip_rows(&self, all: &[(String, bool, Do)], w: f32) -> Vec<Vec<usize>> {
        let (mut rows, mut x) = (vec![Vec::new()], 0.0);
        for (i, c) in all.iter().enumerate() {
            let cw = self.width(&c.0, 13.0, Weight::Medium) + 24.0;
            if x > 0.0 && x + cw > w { rows.push(Vec::new()); x = 0.0; }
            rows.last_mut().unwrap().push(i);
            x += cw + 6.0;
        }
        rows
    }

    fn block_h(&self, b: &Block, w: f32) -> f32 {
        match b {
            Block::Line(l) => self.line_of(l, w).1,
            Block::Text(s, _) => Canvas::wrap(self.f, s, 13.0, Weight::Regular, w, 6).len() as f32 * 17.0 + 9.0,
            Block::Table(_, rows) => 26.0 + rows.len() as f32 * ROW + 4.0,
            Block::Meter(..) => 42.0,
            Block::Bars(_) => 42.0,
            Block::Fan(..) => FAN + 6.0,
            Block::Note(s, all, _) => { let bw: f32 = all.iter().map(|b| self.button_w(&b.0) + 8.0).sum(); (Canvas::wrap(self.f, s, 13.0, Weight::Regular, w - 28.0 - bw, 8).len() as f32 * 17.0 + 22.0).max(if all.is_empty() { 0.0 } else { 54.0 }) + 8.0 }
        }
    }

    fn head_h(&self, c: &Card, w: f32) -> f32 { (if c.title.is_empty() { 14.0 } else { 38.0 }) + if c.sub.is_empty() { 0.0 } else { Canvas::wrap(self.f, &c.sub, 13.0, Weight::Regular, w - PAD * 2.0, 3).len() as f32 * 17.0 + 4.0 } }

    pub fn card_h(&self, c: &Card, w: f32) -> f32 { self.head_h(c, w) + c.blocks.iter().map(|b| self.block_h(b, w - PAD * 2.0)).sum::<f32>() + 14.0 }

    pub fn card(&mut self, c: &Card, x: f32, y: f32, w: f32, h: f32) {
        let p = self.p;
        self.c.rounded_rect(x, y, w, h, 14.0, p.surface_container);
        let (ix, iw) = (x + PAD, w - PAD * 2.0);
        if !c.title.is_empty() { let t = self.fit(&c.title, 15.5, Weight::Medium, iw); self.bold(&t, ix, y + 25.0, 15.5, p.on_surface); }
        for (i, l) in if c.sub.is_empty() { Vec::new() } else { Canvas::wrap(self.f, &c.sub, 13.0, Weight::Regular, iw, 3) }.iter().enumerate() { self.plain(l, ix, y + 45.0 + i as f32 * 17.0, 13.0, p.on_surface_variant); }
        let mut at = y + self.head_h(c, w);
        for (i, b) in c.blocks.iter().enumerate() { let bh = self.block_h(b, iw); self.block(b, ix, at, iw, bh); if i == 0 && c.title.is_empty() { self.c.rounded_rect(ix, at, iw, 1.0, 0.0, p.surface_container); } at += bh; }
    }

    /// One line without a card round it.
    pub fn bare(&mut self, b: &Block, x: f32, y: f32, w: f32) { let h = self.block_h(b, w); self.block(b, x, y, w, h); }

    fn block(&mut self, b: &Block, x: f32, y: f32, w: f32, h: f32) {
        let p = self.p;
        let k = paint(p);
        match b {
            Block::Line(l) => {
                self.rule(x, y, w);
                let (sub, _) = self.line_of(l, w);
                let ctl = self.shape(&l.ctl, w);
                let room = w - self.ctl_w(&ctl, w) - 12.0;
                let title = self.fit(&l.title, 14.5, Weight::Medium, room);
                let top = if sub.is_empty() { y + h / 2.0 } else { y + (h - sub.len() as f32 * 17.0 - 17.0) / 2.0 + 8.0 };
                self.bold(&title, x, top, 14.5, p.on_surface);
                for (i, s) in sub.iter().enumerate() { self.plain(s, x, top + 18.0 + i as f32 * 17.0, 13.0, p.on_surface_variant); }
                self.control(&ctl, x + w, y, w, h);
            }
            Block::Text(s, color) => for (i, l) in Canvas::wrap(self.f, s, 13.0, Weight::Regular, w, 6).iter().enumerate() { self.plain(l, x, y + 11.0 + i as f32 * 17.0, 13.0, color.unwrap_or(p.on_surface_variant)); },
            Block::Table(cols, rows) => {
                let fixed: f32 = cols.iter().filter(|c| c.1 > 0.0).map(|c| c.1).sum();
                let shares: f32 = cols.iter().filter(|c| c.1 <= 0.0).map(|c| if c.1 == 0.0 { 1.0 } else { -c.1 }).sum::<f32>().max(1.0);
                // (in a narrow one, the widths give way to the name)
                let squeeze = ((w - 110.0).max(40.0) / fixed.max(1.0)).min(1.0);
                let ws: Vec<f32> = cols.iter().map(|c| if c.1 > 0.0 { c.1 * squeeze } else { (w - fixed * squeeze).max(60.0) * (if c.1 == 0.0 { 1.0 } else { -c.1 }) / shares }).collect();
                // What's written from the left after numbers has some air before it.
                let air: Vec<f32> = (0..cols.len()).map(|i| if i > 0 && !cols[i].2 && cols[i - 1].2 { 14.0 } else { 0.0 }).collect();
                let mut cx = x;
                for ((c, cw), air) in cols.iter().zip(&ws).zip(&air) { let t = self.fit(c.0, 13.0, Weight::Regular, cw - 10.0 - air); self.text(&t, if c.2 { cx + cw } else { cx + air }, y + 12.0, 13.0, Weight::Regular, if c.2 { Align::End } else { Align::Start }, p.on_surface_variant); cx += cw; }
                for (i, r) in rows.iter().enumerate() {
                    let ry = y + 26.0 + i as f32 * ROW;
                    self.rule(x, ry, w);
                    let mut cx = x;
                    for (((cell, c), cw), air) in r.iter().zip(cols).zip(&ws).zip(&air) {
                        let (cy, end) = (ry + ROW / 2.0, cx + cw);
                        match cell {
                            Cell::T(s) | Cell::M(s) | Cell::Color(s, _) => {
                                let color = match cell { Cell::T(_) => p.on_surface, Cell::Color(_, k) => *k, _ => p.on_surface_variant };
                                let t = self.fit(s, 14.0, Weight::Regular, cw - 10.0 - air);
                                self.text(&t, if c.2 { end } else { cx + air }, cy, 14.0, Weight::Regular, if c.2 { Align::End } else { Align::Start }, color);
                            }
                            Cell::Tag(s, tag) => { let tw = if tag.is_empty() { 0.0 } else { self.width(tag, 12.0, Weight::Medium) + 24.0 }; let t = self.fit(s, 14.0, Weight::Regular, cw - 10.0 - tw); let n = self.plain(&t, cx, cy, 14.0, p.on_surface); if !tag.is_empty() { self.tag(tag, cx + n + 9.0, cy, k.gpu); } }
                            Cell::Drop(key, all, cur) => {
                                let name = all.iter().find(|x| x.0 == *cur).map_or("Choose", |x| x.1.as_str());
                                let name = self.fit(name, 13.5, Weight::Medium, cw - 38.0);
                                let r = Rect::new(cx, ry + 4.0, self.width(&name, 13.5, Weight::Medium) + 34.0, 26.0);
                                let bg = if self.hot(r) { p.surface_container_highest.layer(p.on_surface, 0.1) } else { p.surface_container_highest };
                                self.c.rounded_rect(r.x, r.y, r.w, r.h, 13.0, bg);
                                self.bold(&name, r.x + 11.0, cy, 13.5, p.on_surface);
                                self.c.symbol(Symbol::ChevronDown, r.right() - 14.0, cy, 11.0, p.on_surface_variant);
                                self.hit(r, Do::Open(key.clone(), all.clone(), cur.clone()));
                            }
                        }
                        cx += cw;
                    }
                }
            }
            Block::Meter(name, value, part, color) => {
                self.plain(name, x, y + 11.0, 14.0, p.on_surface);
                self.text(value, x + w, y + 11.0, 14.0, Weight::Medium, Align::End, p.on_surface);
                self.c.rounded_rect(x, y + 26.0, w, 7.0, 3.5, p.surface_container_highest);
                if *part > 0.0 { self.c.rounded_rect(x, y + 26.0, (w * part.min(1.0)).max(7.0), 7.0, 3.5, *color); }
            }
            Block::Bars(all) => {
                let bw = w / 60.0;
                for (i, v) in all.iter().rev().take(60).enumerate() {
                    let bh = (3.0 + v * 0.9).min(30.0);
                    self.c.rounded_rect(x + w - (i + 1) as f32 * bw, y + 34.0 - bh, (bw - 2.0).max(1.0), bh, 0.0, if *v < 1.0 { k.good } else if *v < 30.0 { k.warn } else { k.bad });
                }
            }
            Block::Fan(points, can) => self.fan(points, *can, Rect::new(x, y, w, FAN)),
            Block::Note(s, all, warn) => {
                self.c.rounded_rect_outline(x, y + 2.0, w, h - 8.0, 10.0, 1.0, if *warn { k.warn } else { p.outline_variant });
                let mut bx = x + w - 10.0;
                for (n, d) in all.iter().rev() { bx -= self.button(bx, y + (h - 6.0) / 2.0 - 17.0, true, n, Look::Plain, true, d.clone()) + 8.0; }
                let lines = Canvas::wrap(self.f, s, 13.0, Weight::Regular, w - 28.0 - (x + w - 10.0 - bx), 8);
                let top = y + (h - 6.0 - lines.len() as f32 * 17.0) / 2.0 + 9.0;
                for (i, l) in lines.iter().enumerate() { self.plain(l, x + 14.0, top + i as f32 * 17.0, 13.0, if *warn { k.warn } else { p.on_surface_variant }); }
            }
        }
    }

    pub fn tag(&mut self, name: &str, x: f32, y: f32, color: Color) -> f32 {
        let w = self.width(name, 12.0, Weight::Medium) + 15.0;
        self.c.rounded_rect_outline(x, y - 9.5, w, 19.0, 5.0, 1.0, color);
        self.text(name, x + w / 2.0, y, 12.0, Weight::Medium, Align::Center, color);
        w
    }

    pub fn drop(&mut self, end: f32, y: f32, key: &str, all: &[(String, String)], cur: &str, can: bool) -> f32 {
        let p = self.p;
        let name = all.iter().find(|x| x.0 == cur).map_or("Choose", |x| x.1.as_str());
        let w = self.drop_w(all, cur);
        let r = Rect::new(end - w, y, w, 36.0);
        let bg = if can && self.hot(r) { p.surface_container_highest.layer(p.on_surface, 0.1) } else { p.surface_container_highest };
        let fg = p.on_surface.with_alpha(if can { 1.0 } else { 0.4 });
        self.c.rounded_rect(r.x, r.y, r.w, r.h, 18.0, bg);
        self.bold(name, r.x + 19.0, r.middle(), 14.5, fg);
        self.c.symbol(Symbol::ChevronDown, r.right() - 20.0, r.middle(), 12.0, fg);
        if can { self.hit(r, Do::Open(key.into(), all.to_vec(), cur.into())); }
        w
    }

    fn control(&mut self, ctl: &Ctl, end: f32, y: f32, room: f32, h: f32) {
        let p = self.p;
        let mid = y + h / 2.0;
        match ctl {
            Ctl::None => {}
            Ctl::Value(v, color) => { self.text(v, end, mid, 14.5, Weight::Medium, Align::End, color.unwrap_or(p.on_surface)); }
            Ctl::Seg(key, all, cur) => {
                let names: Vec<&str> = all.iter().map(|x| x.1.as_str()).collect();
                let x = end - seg::width(self.f, &names);
                let over = self.at.filter(|a| a.1 >= mid - 18.0 && a.1 < mid + 18.0 && a.1 >= self.clip.0 && a.1 < self.clip.1).and_then(|a| seg::at(self.f, &names, x, a.0));
                seg::draw(self.c, self.f, p, x, mid - 18.0, 36.0, &names, all.iter().position(|a| a.0 == *cur).unwrap_or(usize::MAX), over, true);
                let mut left = x;
                for (w, a) in seg::widths(self.f, &names).into_iter().zip(all) { self.hit(Rect::new(left, mid - 18.0, w, 36.0), Do::Pick(key.clone(), a.0.clone())); left += w; }
            }
            Ctl::Drop(key, all, cur) => { self.drop(end, mid - 18.0, key, all, cur, true); }
            Ctl::Switch(key, on, can) => self.switch(end - 52.0, mid - 16.0, *on, *can, Do::Pick(key.clone(), if *on { "off".into() } else { "on".into() })),
            Ctl::Slide(key, from, to, step, v, name) => {
                let w = self.ctl_w(ctl, room);
                let (nw, x) = (76.0, end - w);
                let sw = w - nw;
                let orange = p.primary_container;
                self.c.slider(x, mid, sw, ((v - from) / (to - from).max(0.001)).clamp(0.0, 1.0), orange, p.surface_container_highest, orange);
                self.text(name, end, mid, 14.5, Weight::Medium, Align::End, p.on_surface);
                self.hit(Rect::new(x - 8.0, mid - 16.0, sw + 16.0, 32.0), Do::Slide { key: key.clone(), x, w: sw, from: *from, to: *to, step: *step });
            }
            Ctl::Buttons(v, all) => {
                let mut x = end;
                for (n, d, can) in all.iter().rev() { x -= self.button(x, mid - 18.0, true, n, Look::Plain, *can, d.clone()) + 8.0; }
                self.text(v, x - 2.0, mid, 14.5, Weight::Medium, Align::End, p.on_surface);
            }
            Ctl::Chips(all) => {
                let w = self.ctl_w(ctl, room);
                let rows = self.chip_rows(all, w);
                let mut cy = mid - rows.len() as f32 * 17.0 + 3.0;
                for r in rows {
                    let rw: f32 = r.iter().map(|i| self.width(&all[*i].0, 13.0, Weight::Medium) + 30.0).sum::<f32>() - 6.0;
                    let mut x = end - rw;
                    for i in r {
                        let (n, on, d) = &all[i];
                        let b = Rect::new(x, cy, self.width(n, 13.0, Weight::Medium) + 24.0, 28.0);
                        let color = if *on { paint(p).good } else { p.on_surface_variant };
                        if self.hot(b) { self.c.rounded_rect(b.x, b.y, b.w, b.h, 8.0, color.with_alpha(0.14)); }
                        self.c.rounded_rect_outline(b.x, b.y, b.w, b.h, 8.0, 1.0, color);
                        self.text(n, b.x + b.w / 2.0, b.middle(), 13.0, Weight::Medium, Align::Center, color);
                        self.hit(b, d.clone());
                        x += b.w + 6.0;
                    }
                    cy += 34.0;
                }
            }
        }
    }

    fn fan(&mut self, points: &[(f32, f32)], can: bool, r: Rect) {
        let p = self.p;
        let orange = p.primary_container.with_alpha(if can { 1.0 } else { 0.4 });
        for s in [0.0, 33.3, 66.6, 100.0] { let a = fan_spot(r, 30.0, s); self.rule(a.0, a.1, r.w - 44.0); }
        for (t, n) in [(30.0, "86 °F"), (45.0, "113"), (60.0, "140"), (75.0, "167"), (90.0, "194 °F")] { let a = fan_spot(r, t, 0.0); self.text(n, a.0, a.1 + 26.0, 13.0, Weight::Regular, if t == 90.0 { Align::End } else if t == 30.0 { Align::Start } else { Align::Center }, p.on_surface_variant); }
        if points.len() < 2 { return; }
        let mut line = tiny_skia::PathBuilder::new();
        let all: Vec<(f32, f32)> = std::iter::once((30.0, points[0].1)).chain(points.iter().copied().filter(|q| q.0 > 30.0)).chain([(90.0, points[points.len() - 1].1)]).collect();
        for (i, (t, s)) in all.iter().enumerate() { let a = fan_spot(r, t.min(90.0), *s); if i == 0 { line.move_to(a.0, a.1); } else { line.line_to(a.0, a.1); } }
        if let Some(path) = line.finish() { self.c.stroke_path(&path, 2.5, orange); }
        for (i, (t, s)) in points.iter().enumerate().filter(|(i, q)| *i > 0 && i + 1 < points.len() && q.0 < 90.0) {
            let a = fan_spot(r, *t, *s);
            let b = Rect::new(a.0 - 14.0, a.1 - 14.0, 28.0, 28.0);
            self.c.circle(a.0, a.1, 8.0, if can && self.hot(b) { orange } else { p.surface_container });
            self.c.rounded_rect_outline(a.0 - 8.0, a.1 - 8.0, 16.0, 16.0, 8.0, 2.5, orange);
            if can { self.hit(b, Do::FanPoint(i, r)); }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look { First, Plain, Bad, On, Off }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn the_fans_points_go_there_and_back() {
        let r = Rect::new(20.0, 100.0, 500.0, FAN);
        for s in [0.0, 25.0, 60.0, 100.0] { assert_eq!(fan_speed(r, fan_spot(r, 50.0, s).1), s); }
        assert!(fan_spot(r, 90.0, 0.0).0 <= 520.0);
    }
}
