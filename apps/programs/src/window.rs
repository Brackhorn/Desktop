//! The small windows, all made the same way: a picture and a name, words, lines with an icon and a button, and the buttons below.

use std::sync::{Arc, Mutex};

use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, Canvas, Color, Ctx, Fonts, KeyEvent, Keysym, Pointer, Weight};
use image::RgbaImage;
use tiny_skia::Pixmap;

use crate::icon;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act { Close, Install, Once, Fix, Another, Send, Look, All, Documents, Nothing }

/// `can`: whether its button can be used now.
#[derive(Clone)]
pub struct Line { pub icon: &'static str, pub title: String, pub sub: String, pub button: Option<(Act, &'static str, bool)>, pub can: bool }

pub fn line(icon: &'static str, title: &str, sub: &str) -> Line { Line { icon, title: title.into(), sub: sub.into(), button: None, can: true } }
impl Line { pub fn button(mut self, act: Act, text: &'static str, main: bool) -> Line { self.button = Some((act, text, main)); self } }

#[derive(Clone, Default)]
pub struct View {
    pub title: String,
    pub width: f32,
    /// Its picture, its name and the words under it.
    pub head: Option<(Option<Pixmap>, String, String)>,
    /// Words; the ones marked are heavier.
    pub text: Vec<(String, bool)>,
    pub lines: Vec<Line>,
    /// From left to right; the last one is what Enter does.
    pub buttons: Vec<(Act, &'static str, bool)>,
    /// The buttons that have to wait for something.
    pub wait: bool,
}

pub type Does = Box<dyn FnMut(Act, &mut Window, &mut Ctx<Window>)>;

pub struct Window { pub view: View, pub out: Arc<Mutex<Act>>, does: Option<Does>, begins: Option<Box<dyn FnOnce(&mut Window, &mut Ctx<Window>)>>, f: Arc<Fonts>, p: AppPalette, mouse: (f32, f32), focus: Option<usize>, tall: u32 }

pub type Rect = (f32, f32, f32, f32);
fn has((x, y, w, h): Rect, px: f32, py: f32) -> bool { px >= x && px < x + w && py >= y && py < y + h }

const PAD: f32 = 26.0;
const BUTTON: f32 = 37.0;
const ROW: f32 = 54.0;

pub fn pixmap(i: &RgbaImage) -> Option<Pixmap> {
    let mut p = Pixmap::new(i.width(), i.height())?;
    for (to, from) in p.data_mut().chunks_exact_mut(4).zip(i.pixels()) {
        let a = from.0[3] as u32;
        for k in 0..3 { to[k] = ((from.0[k] as u32 * a + 127) / 255) as u8; }
        to[3] = a as u8;
    }
    Some(p)
}

/// Shows a window until it's closed, and says what was pressed. `begins` runs once it's there; `does` on every press, or else the window closes.
pub fn show(view: View, begins: Option<Box<dyn FnOnce(&mut Window, &mut Ctx<Window>)>>, does: Option<Does>) -> Act {
    let out = Arc::new(Mutex::new(Act::Close));
    let mut w = Window::new(view);
    (w.out, w.begins, w.does) = (out.clone(), begins, does);
    brackhorn_app::run(w);
    let a = *out.lock().unwrap_or_else(|e| e.into_inner());
    a
}

/// A word of the text, how wide it is, and where it stands.
struct Word { text: String, bold: bool, x: f32, line: usize }

impl Window {
    pub fn new(view: View) -> Window {
        let mut w = Window { view, out: Arc::new(Mutex::new(Act::Close)), does: None, begins: None, f: brackhorn_app::fonts(), p: AppPalette::load(), mouse: (-1.0, -1.0), focus: None, tall: 0 };
        w.tall = w.height(w.view.width);
        w
    }
    #[cfg(test)]
    pub fn colors(&mut self, p: AppPalette) { self.p = p; }
    #[cfg(test)]
    pub fn places_for_tests(&self, w: f32) -> Vec<Rect> { self.buttons(w).into_iter().map(|b| b.0).collect() }
    pub fn end(&self, a: Act, ctx: &mut Ctx<Window>) { *self.out.lock().unwrap_or_else(|e| e.into_inner()) = a; ctx.close(); }

    fn bw(&self, t: &str) -> f32 { (Canvas::text_width(&self.f, t, 15.0, Weight::Medium) + 40.0).ceil() }

    fn words(&self, w: f32) -> (Vec<Word>, usize) {
        let (mut v, mut x, mut line) = (Vec::new(), 0.0f32, 0);
        let room = w - PAD * 2.0;
        for (t, bold) in &self.view.text {
            let weight = if *bold { Weight::Medium } else { Weight::Regular };
            // (a piece that goes on right after the one before has no blank in front)
            for (i, word) in t.split(' ').enumerate() {
                if i > 0 { x += Canvas::text_width(&self.f, " ", 15.0, Weight::Regular); }
                if word.is_empty() { continue }
                let wide = Canvas::text_width(&self.f, word, 15.0, weight);
                if x + wide > room && x > 0.0 { x = 0.0; line += 1; }
                v.push(Word { text: word.into(), bold: *bold, x, line });
                x += wide;
            }
        }
        (v, if self.view.text.is_empty() { 0 } else { line + 1 })
    }

    fn sub(&self, l: &Line, w: f32) -> Vec<String> {
        let room = w - PAD * 2.0 - 36.0 - l.button.map_or(0.0, |b| self.bw(b.1) + 16.0);
        if l.sub.is_empty() { Vec::new() } else { Canvas::wrap(&self.f, &l.sub, 13.0, Weight::Regular, room, 3) }
    }
    fn head_sub(&self, w: f32) -> Vec<String> { self.view.head.as_ref().map_or(Vec::new(), |h| Canvas::wrap(&self.f, &h.2, 14.0, Weight::Regular, w - PAD * 2.0 - 84.0, 2)) }

    /// Where the words, each line and the buttons begin.
    fn places(&self, w: f32) -> (f32, Vec<(f32, f32)>, f32) {
        let mut y = 20.0;
        if self.view.head.is_some() { y += 66.0 + 16.0; }
        let text = y;
        let n = self.words(w).1;
        if n > 0 { y += n as f32 * 22.5 + 14.0; }
        let rows: Vec<(f32, f32)> = self.view.lines.iter().map(|l| { let h = ROW + (self.sub(l, w).len().max(1) - 1) as f32 * 18.0; let at = y; y += h; (at, h) }).collect();
        (text, rows, y + if self.view.lines.is_empty() { 4.0 } else { 16.0 })
    }

    pub fn height(&self, w: f32) -> u32 { (self.places(w).2 + if self.view.buttons.is_empty() { 0.0 } else { BUTTON } + 22.0).ceil() as u32 }

    /// Every button: where it is, what it does, its words, whether it's the main one and whether it can be used.
    fn buttons(&self, w: f32) -> Vec<(Rect, Act, &'static str, bool, bool)> {
        let (_, rows, end) = self.places(w);
        let mut v: Vec<_> = self.view.lines.iter().zip(&rows).filter_map(|(l, (y, h))| { let (a, t, main) = l.button?; let bw = self.bw(t); Some(((w - PAD - bw, y + (h - BUTTON) / 2.0, bw, BUTTON), a, t, main, l.can)) }).collect();
        let mut x = w - PAD;
        let mut low = Vec::new();
        for (a, t, main) in self.view.buttons.iter().rev() { let bw = self.bw(t); x -= bw; low.push(((x, end, bw, BUTTON), *a, *t, *main, *a == Act::Close || !self.view.wait)); x -= 10.0; }
        v.extend(low.into_iter().rev());
        v
    }

    fn press(&mut self, a: Act, ctx: &mut Ctx<Window>) {
        if a == Act::Close { return self.end(a, ctx) }
        match self.does.take() { Some(mut d) => { d(a, self, ctx); if self.does.is_none() { self.does = Some(d); } } None => self.end(a, ctx) }
        self.changed(ctx);
    }

    /// The window is as high as what's in it.
    pub fn changed(&mut self, ctx: &mut Ctx<Window>) {
        let h = self.height(ctx.width);
        if h != self.tall { self.tall = h; ctx.request_size(ctx.width as u32, h); }
        ctx.redraw();
    }

    pub fn picture(&self, c: &mut Canvas, w: f32, h: f32) {
        let (f, p) = (&*self.f, &self.p);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        let soft = p.on_surface_variant;
        if let Some((pic, name, _)) = &self.view.head {
            match pic {
                Some(i) => c.image(i, PAD, 20.0, 66.0, 66.0, 1.0),
                None => {
                    c.rounded_rect(PAD, 20.0, 66.0, 66.0, 16.0, Color::from_u8(0x2f, 0x6f, 0xa8));
                    c.text(f, &name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?').to_uppercase().to_string(), PAD + 33.0, 53.0, 34.0, Weight::Medium, Align::Center, Color::from_u8(255, 255, 255));
                }
            }
            let subs = self.head_sub(w);
            let y = 53.0 - subs.len() as f32 * 10.0;
            c.text(f, &Canvas::ellipsize(f, name, 20.0, Weight::Medium, w - PAD * 2.0 - 84.0), PAD + 84.0, y, 20.0, Weight::Medium, Align::Start, p.on_surface);
            for (i, s) in subs.iter().enumerate() { c.text(f, s, PAD + 84.0, y + 23.0 + i as f32 * 19.0, 14.0, Weight::Regular, Align::Start, soft); }
        }
        let (text, rows, _) = self.places(w);
        for o in self.words(w).0 { c.text(f, &o.text, PAD + o.x, text + 11.0 + o.line as f32 * 22.5, 15.0, if o.bold { Weight::Medium } else { Weight::Regular }, Align::Start, p.on_surface); }
        for (l, (y, h)) in self.view.lines.iter().zip(rows) {
            c.rounded_rect(PAD, y, w - PAD * 2.0, 1.0, 0.0, p.on_surface.with_alpha(0.09));
            icon::draw(c, l.icon, PAD + 11.0, y + h / 2.0, 22.0, p.on_surface.with_alpha(0.85));
            let subs = self.sub(l, w);
            let top = y + h / 2.0 - subs.len() as f32 * 9.25;
            let room = w - PAD * 2.0 - 36.0 - l.button.map_or(0.0, |b| self.bw(b.1) + 16.0);
            c.text(f, &Canvas::ellipsize(f, &l.title, 14.5, Weight::Medium, room), PAD + 36.0, top, 14.5, Weight::Medium, Align::Start, p.on_surface);
            for (i, s) in subs.iter().enumerate() { c.text(f, s, PAD + 36.0, top + 19.0 + i as f32 * 18.0, 13.0, Weight::Regular, Align::Start, soft); }
        }
        for (i, (r, _, t, main, can)) in self.buttons(w).into_iter().enumerate() {
            let (bg, fg) = if main { p.accent_fill() } else { (p.surface.layer(p.on_surface, 0.16), p.on_surface) };
            let (mut bg, fg) = if can { (bg, fg) } else { (p.surface.layer(p.on_surface, 0.08), fg_off(p)) };
            if can && has(r, self.mouse.0, self.mouse.1) { bg = bg.layer(fg, 0.1); }
            c.rounded_rect(r.0, r.1, r.2, r.3, r.3 / 2.0, bg);
            if self.focus == Some(i) { c.rounded_rect_outline(r.0 - 3.0, r.1 - 3.0, r.2 + 6.0, r.3 + 6.0, r.3 / 2.0 + 3.0, 2.0, p.on_surface); }
            c.text(f, t, r.0 + r.2 / 2.0, r.1 + r.3 / 2.0, 15.0, Weight::Medium, Align::Center, fg);
        }
    }
}

fn fg_off(p: &AppPalette) -> Color { p.on_surface.with_alpha(0.4) }

impl App for Window {
    fn app_id(&self) -> &'static str { "brackhorn-programs" }
    fn title(&self) -> String { self.view.title.clone() }
    fn initial_size(&self) -> (u32, u32) { (self.view.width as u32, self.height(self.view.width)) }
    fn initial_size_within(&self, bounds: Option<(u32, u32)>, _: f32) -> (u32, u32) {
        let w = bounds.filter(|b| b.0 > 300).map_or(self.view.width, |b| self.view.width.min(b.0 as f32 - 16.0));
        (w as u32, self.height(w))
    }
    fn min_size(&self) -> (u32, u32) { (380, 160) }
    fn palette_changed(&mut self, p: AppPalette) { self.p = p; }
    fn started(&mut self, ctx: &mut Ctx<Self>) { if let Some(b) = self.begins.take() { b(self, ctx); } }
    fn resized(&mut self, ctx: &mut Ctx<Self>) { self.changed(ctx); }
    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) { self.picture(c, ctx.width, ctx.height); }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let all = self.buttons(ctx.width);
        let can: Vec<usize> = (0..all.len()).filter(|i| all[*i].4).collect();
        let step = |by: isize| { let at = self.focus.and_then(|f| can.iter().position(|i| *i == f)).map_or(if by > 0 { -1 } else { 0 }, |a| a as isize); (!can.is_empty()).then(|| can[(at + by).rem_euclid(can.len() as isize) as usize]) };
        match e.keysym {
            Keysym::Escape => self.press(Act::Close, ctx),
            Keysym::ISO_Left_Tab | Keysym::Up | Keysym::Left => self.focus = step(-1),
            Keysym::Tab if ctx.modifiers.shift => self.focus = step(-1),
            Keysym::Tab | Keysym::Down | Keysym::Right => self.focus = step(1),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                // (without one chosen: the main one that can be used)
                let i = self.focus.filter(|i| can.contains(i)).or_else(|| if e.keysym == Keysym::space { None } else { can.iter().copied().find(|i| all[*i].3).or(can.last().copied()) });
                if let Some(i) = i { self.press(all[i].1, ctx); }
            }
            _ => {}
        }
        ctx.redraw();
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        match ev {
            Pointer::Motion { x, y } => self.mouse = (x, y),
            Pointer::Leave => self.mouse = (-1.0, -1.0),
            Pointer::Press { x, y, button: BTN_LEFT } => { self.focus = None; if let Some(b) = self.buttons(ctx.width).into_iter().find(|b| b.4 && has(b.0, x, y)) { self.press(b.1, ctx); } }
            _ => return,
        }
        ctx.redraw();
    }
}
