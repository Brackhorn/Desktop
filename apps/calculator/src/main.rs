//! Brackhorn Calculator.
//!
//! A Rust port of GNOME Calculator's design (GPL-3.0-or-later): Basic and
//! Advanced modes, free-form expressions with a live preview, and a history
//! list you can click to reuse earlier results. Brackhorn's own: units, and between two dates.

mod dates;
mod eval;
mod units;

use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, Canvas, Color, Ctx, Fonts, KeyEvent, Keysym, Pointer, Weight, kept, seg};
use std::sync::Arc;

use crate::eval::{Angle, evaluate, format, group_numbers};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Basic,
    Advanced,
    Units,
    Dates,
}

const MODES: [Mode; 4] = [Mode::Basic, Mode::Advanced, Mode::Units, Mode::Dates];
const NAMES: [&str; 4] = ["Basic", "Advanced", "Units", "Dates"];

/// Taking back what was typed last.
fn erase(c: &mut Canvas, x: f32, y: f32, k: Color) {
    for l in [[-4.0, -6.0, 8.0, -6.0], [8.0, -6.0, 8.0, 6.0], [8.0, 6.0, -4.0, 6.0], [-4.0, 6.0, -10.0, 0.0], [-10.0, 0.0, -4.0, -6.0], [-1.0, -2.5, 4.0, 2.5], [4.0, -2.5, -1.0, 2.5]] { c.line(x + l[0], y + l[1], x + l[2], y + l[3], 1.6, k); }
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Digit,
    Op,
    Func,
    Equals,
    Clear,
}

#[derive(Clone)]
struct Key {
    label: &'static str,
    /// Text inserted into the expression, or a command.
    action: Act,
    style: Style,
    span: usize,
}

#[derive(Clone, PartialEq)]
enum Act {
    Insert(&'static str),
    /// Text typed on the keyboard.
    Typed(String),
    Backspace,
    Clear,
    Equals,
}

const fn k(label: &'static str, insert: &'static str, style: Style) -> Key {
    Key { label, action: Act::Insert(insert), style, span: 1 }
}

fn basic_keys() -> Vec<Vec<Key>> {
    use Style::*;
    vec![
        vec![k("7", "7", Digit), k("8", "8", Digit), k("9", "9", Digit), k("÷", "÷", Op), Key { label: "⌫", action: Act::Backspace, style: Op, span: 1 }, Key { label: "C", action: Act::Clear, style: Clear, span: 1 }],
        vec![k("4", "4", Digit), k("5", "5", Digit), k("6", "6", Digit), k("×", "×", Op), k("(", "(", Op), k(")", ")", Op)],
        vec![k("1", "1", Digit), k("2", "2", Digit), k("3", "3", Digit), k("−", "−", Op), k("x²", "²", Op), k("√", "√", Op)],
        vec![k("0", "0", Digit), k(".", ".", Digit), k("%", "%", Op), k("+", "+", Op), k("Ans", "Ans", Op), Key { label: "=", action: Act::Equals, style: Equals, span: 1 }],
    ]
}

fn advanced_keys() -> Vec<Vec<Key>> {
    use Style::*;
    vec![
        vec![k("sin", "sin ", Func), k("cos", "cos ", Func), k("tan", "tan ", Func), k("π", "π", Func)],
        vec![k("ln", "ln ", Func), k("log", "log ", Func), k("xʸ", "^", Func), k("e", "e", Func)],
        vec![k("sin⁻¹", "asin ", Func), k("cos⁻¹", "acos ", Func), k("tan⁻¹", "atan ", Func), k("Ans", "Ans", Func)],
        vec![k("n!", "!", Func), k("|x|", "abs ", Func), k("∛", "∛", Func), k("1/x", "⁻¹", Func)],
    ]
}

struct Calc {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    mode: Mode,
    angle: Angle,
    expr: String,
    /// (expression, result) newest last.
    history: Vec<(String, f64)>,
    ans: f64,
    error: Option<String>,
    /// The result just shown after "=", so typing an operator continues from it.
    just_evaluated: bool,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    units: units::Units,
    dates: dates::Dates,
}

#[derive(Clone, Copy, PartialEq)]
enum Hit {
    Mode(Mode),
    Angle,
    Key(bool, usize, usize),
    History(usize),
    Unit(units::Hit),
    Date(dates::Hit),
}

const TOP_H: f32 = 62.0;
const GAP: f32 = 8.0;
const PAD: f32 = 16.0;

impl Calc {
    fn display_h(h: f32) -> f32 {
        (h * 0.36).max(170.0)
    }

    fn preview(&self) -> Option<String> {
        if self.expr.is_empty() || self.just_evaluated {
            return None;
        }
        evaluate(&self.expr, self.angle, self.ans).ok().map(format)
    }

    fn press(&mut self, act: Act) {
        self.error = None;
        match act {
            Act::Insert(_) | Act::Typed(_) => {
                let s = match &act {
                    Act::Insert(s) => s.to_string(),
                    Act::Typed(s) => s.clone(),
                    _ => unreachable!(),
                };
                let continues = s.starts_with(['+', '−', '×', '÷', '^', '%', '!', '²', '⁻']);
                if self.just_evaluated && !continues {
                    self.expr.clear();
                }
                self.just_evaluated = false;
                // A new operator replaces a dangling one ("9÷" then "×" → "9×"),
                // except a minus after × ÷ ^, which starts a negative number.
                let binary = |c: char| matches!(c, '+' | '−' | '×' | '÷' | '^');
                if let (Some(new), Some(last)) = (s.chars().next(), self.expr.chars().last())
                    && s.chars().count() == 1
                    && binary(new)
                    && binary(last)
                    && !(new == '−' && matches!(last, '×' | '÷' | '^'))
                {
                    self.expr.pop();
                    // "5×−" followed by "+" replaces both.
                    if self.expr.chars().last().is_some_and(binary) {
                        self.expr.pop();
                    }
                }
                self.expr.push_str(&s);
            }
            Act::Backspace => {
                self.just_evaluated = false;
                // Remove a whole function name at once ("sin ").
                let trimmed = self.expr.trim_end_matches(' ');
                let cut = ["asin", "acos", "atan", "sin", "cos", "tan", "abs", "ln", "log", "Ans"]
                    .iter()
                    .find(|f| trimmed.ends_with(*f))
                    .map(|f| trimmed.len() - f.len());
                match cut {
                    Some(at) if self.expr.ends_with(' ') || self.expr.ends_with("Ans") => self.expr.truncate(at),
                    _ => {
                        self.expr.pop();
                    }
                }
            }
            Act::Clear => {
                self.expr.clear();
                self.just_evaluated = false;
            }
            Act::Equals => {
                if self.expr.is_empty() {
                    return;
                }
                match evaluate(&self.expr, self.angle, self.ans) {
                    Ok(v) => {
                        self.history.push((self.expr.clone(), v));
                        if self.history.len() > 200 {
                            self.history.remove(0);
                        }
                        self.ans = v;
                        self.expr = plain(v);
                        self.just_evaluated = true;
                    }
                    Err(e) => self.error = Some(e),
                }
            }
        }
    }

    fn layout(&self, w: f32, h: f32) -> Vec<(f32, f32, f32, f32, Hit, Key)> {
        let mut out = Vec::new();
        let top = TOP_H + Self::display_h(h) + GAP;
        let rows = 4.0;
        let row_h = (h - top - PAD - GAP * (rows - 1.0)) / rows;
        let adv_cols = if self.mode == Mode::Advanced { 4.0 } else { 0.0 };
        let total_cols = 6.0 + adv_cols;
        let gaps = total_cols - 1.0 + if adv_cols > 0.0 { 1.0 } else { 0.0 };
        let col_w = (w - PAD * 2.0 - GAP * gaps) / total_cols;
        let mut x0 = PAD;
        if self.mode == Mode::Advanced {
            for (r, row) in advanced_keys().into_iter().enumerate() {
                for (c, key) in row.into_iter().enumerate() {
                    let x = x0 + c as f32 * (col_w + GAP);
                    let y = top + r as f32 * (row_h + GAP);
                    out.push((x, y, col_w, row_h, Hit::Key(true, r, c), key));
                }
            }
            x0 += 4.0 * (col_w + GAP) + GAP;
        }
        for (r, row) in basic_keys().into_iter().enumerate() {
            let mut c = 0;
            for (i, key) in row.into_iter().enumerate() {
                let x = x0 + c as f32 * (col_w + GAP);
                let y = top + r as f32 * (row_h + GAP);
                let kw = col_w * key.span as f32 + GAP * (key.span as f32 - 1.0);
                c += key.span;
                out.push((x, y, kw, row_h, Hit::Key(false, r, i), key));
            }
        }
        out
    }

    fn change_mode(&mut self, mode: Mode, w: f32, h: f32, ctx: &mut Ctx<Self>) {
        let wide = |m: Mode| m == Mode::Advanced;
        let was = std::mem::replace(&mut self.mode, mode);
        if wide(was) != wide(mode) {
            let (mw, mh) = self.min_size();
            ctx.request_size((if wide(mode) { w + 300.0 } else { w - 300.0 }).max(mw as f32) as u32, (h as u32).max(mh));
        }
        self.keep();
    }

    fn keep(&self) { kept::save("calculator", serde_json::json!({ "page": MODES.iter().position(|m| *m == self.mode), "units": self.units.kept() })); }

    fn history_rows(&self, h: f32) -> Vec<(f32, usize)> {
        // Newest at the bottom, just above the expression.
        let bottom = TOP_H + Self::display_h(h) - 96.0;
        let mut out = Vec::new();
        for (n, i) in (0..self.history.len()).rev().enumerate() {
            let y = bottom - (n as f32 + 1.0) * 30.0;
            if y < TOP_H + 4.0 {
                break;
            }
            out.push((y, i));
        }
        out
    }

    fn hit(&self, x: f32, y: f32, w: f32, h: f32) -> Option<Hit> {
        if y < TOP_H {
            if (14.0..51.0).contains(&y) && let Some(i) = seg::at(&self.fonts, &NAMES, PAD, x) {
                return Some(Hit::Mode(MODES[i]));
            }
            if self.mode == Mode::Advanced && x > w - 84.0 && x < w - PAD {
                return Some(Hit::Angle);
            }
            return None;
        }
        match self.mode {
            Mode::Units => return self.units.over(x, y, w, h, TOP_H + 4.0, &self.fonts).map(Hit::Unit),
            Mode::Dates => return self.dates.hit(x, y, w, h, TOP_H + 4.0).map(Hit::Date),
            _ => {}
        }
        for (hy, i) in self.history_rows(h) {
            if y >= hy && y < hy + 30.0 && x > PAD {
                return Some(Hit::History(i));
            }
        }
        self.layout(w, h)
            .into_iter()
            .find(|(kx, ky, kw, kh, _, _)| x >= *kx && x < kx + kw && y >= *ky && y < ky + kh)
            .map(|(_, _, _, _, hit, _)| hit)
    }

    fn key_for(&self, hit: Hit, w: f32, h: f32) -> Option<Key> {
        self.layout(w, h).into_iter().find(|l| l.4 == hit).map(|l| l.5)
    }
}

/// A number as typed text (no grouping separators), for further editing.
fn plain(v: f64) -> String {
    format(v).replace(',', "")
}

impl App for Calc {
    fn palette_changed(&mut self, palette: AppPalette) {
        self.palette = palette;
    }

    fn app_id(&self) -> &'static str {
        "brackhorn-calculator"
    }

    fn title(&self) -> String {
        "Calculator".into()
    }

    fn initial_size(&self) -> (u32, u32) {
        if self.mode == Mode::Advanced { (740, 640) } else { (440, 640) }
    }

    fn min_size(&self) -> (u32, u32) {
        if self.mode == Mode::Advanced { (680, 560) } else { (360, 520) }
    }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let p = &self.palette;
        let f = &self.fonts;
        let (w, h) = (ctx.width, ctx.height);
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);

        // Which page.
        let over = MODES.iter().position(|m| self.hover == Some(Hit::Mode(*m)));
        seg::draw(c, f, p, PAD, 14.0, 37.0, &NAMES, MODES.iter().position(|m| *m == self.mode).unwrap_or(0), over, true);
        if self.mode == Mode::Advanced {
            let label = if self.angle == Angle::Degrees { "DEG" } else { "RAD" };
            let bg = if self.hover == Some(Hit::Angle) { p.tertiary_container.layer(p.on_tertiary_container, 0.1) } else { p.tertiary_container };
            c.rounded_rect(w - 84.0, 18.0, 68.0, 28.0, 14.0, bg);
            c.text(f, label, w - 50.0, 32.0, 12.0, Weight::Medium, Align::Center, p.on_tertiary_container);
        }

        match self.mode {
            Mode::Units => return self.units.draw(c, f, p, w, h, TOP_H + 4.0, if let Some(Hit::Unit(h)) = self.hover { Some(h) } else { None }),
            Mode::Dates => return self.dates.draw(c, f, p, w, h, TOP_H + 4.0, if let Some(Hit::Date(h)) = self.hover { Some(h) } else { None }),
            _ => {}
        }

        // Display: history, expression, preview.
        let dh = Self::display_h(h);
        { c.rounded_rect(PAD, TOP_H, w - PAD * 2.0, dh, 12.0, p.surface_container) };
        for (y, i) in self.history_rows(h) {
            let (expr, result) = &self.history[i];
            if self.hover == Some(Hit::History(i)) {
                c.rounded_rect(PAD + 6.0, y, w - PAD * 2.0 - 12.0, 28.0, 8.0, p.secondary_container.with_alpha(0.3));
            }
            let res = format!("= {}", format(*result));
            let rw = Canvas::text_width(f, &res, 14.0, Weight::Medium);
            let e = Canvas::ellipsize(f, &group_numbers(expr), 14.0, Weight::Regular, w - PAD * 2.0 - rw - 48.0);
            c.text(f, &e, PAD + 18.0, y + 14.0, 14.0, Weight::Regular, Align::Start, p.on_surface_variant);
            c.text(f, &res, w - PAD - 18.0, y + 14.0, 14.0, Weight::Medium, Align::End, p.on_surface);
        }
        let shown = if self.just_evaluated {
            format(self.ans)
        } else if self.expr.is_empty() {
            "0".to_string()
        } else {
            group_numbers(&self.expr)
        };
        let mut size = 40.0;
        while size > 18.0 && Canvas::text_width(f, &shown, size, Weight::Regular) > w - PAD * 2.0 - 40.0 {
            size -= 2.0;
        }
        let ey = TOP_H + dh - 58.0;
        c.text(f, &shown, w - PAD - 20.0, ey, size, Weight::Regular, Align::End, p.on_surface);
        if !self.just_evaluated {
            c.rounded_rect(w - PAD - 18.0, ey - size * 0.6, 2.0, size * 1.2, 1.0, p.primary);
        }
        let sub = match (&self.error, self.preview()) {
            (Some(e), _) => Some((e.clone(), p.error)),
            (None, Some(pv)) => Some((format!("= {pv}"), p.on_surface_variant)),
            _ => None,
        };
        if let Some((text, color)) = sub {
            let t = Canvas::ellipsize(f, &text, 15.0, Weight::Regular, w - PAD * 2.0 - 40.0);
            c.text(f, &t, w - PAD - 20.0, TOP_H + dh - 22.0, 15.0, Weight::Regular, Align::End, color);
        }

        // Keypad.
        for (x, y, kw, kh, hit, key) in self.layout(w, h) {
            let (bg, fg) = match key.style {
                Style::Digit => (p.surface_container_high, p.on_surface),
                Style::Op => (p.secondary_container, p.on_secondary_container),
                Style::Func => (p.surface_container_highest, p.on_surface),
                Style::Equals => p.accent_fill(),
                Style::Clear => (p.tertiary_container, p.on_tertiary_container),
            };
            let bg = if self.pressed == Some(hit) {
                bg.layer(fg, 0.16)
            } else if self.hover == Some(hit) {
                bg.layer(fg, 0.08)
            } else {
                bg
            };
            c.rounded_rect(x, y, kw, kh, 12.0, bg);
            let size = if key.style == Style::Func || key.label.len() > 2 { 15.0 } else { 22.0 };
            match key.action {
                Act::Backspace => erase(c, x + kw / 2.0, y + kh / 2.0, fg),
                _ => {
                    c.text(f, key.label, x + kw / 2.0, y + kh / 2.0, size, Weight::Medium, Align::Center, fg);
                }
            }
        }
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let m = ctx.modifiers;
        if m.ctrl {
            let page = [Keysym::_1, Keysym::_2, Keysym::_3, Keysym::_4].iter().position(|k| *k == e.keysym);
            if let Some(i) = page { self.change_mode(MODES[i], ctx.width, ctx.height, ctx); return ctx.redraw(); }
            match e.keysym {
                Keysym::c if self.mode == Mode::Units => ctx.copy_text(self.units.shown(1)),
                Keysym::c if self.mode == Mode::Dates => ctx.copy_text(self.dates.said()),
                Keysym::c => {
                    let v = if self.just_evaluated { Some(self.ans) } else { evaluate(&self.expr, self.angle, self.ans).ok() };
                    if let Some(v) = v {
                        ctx.copy_text(plain(v));
                    }
                }
                Keysym::v => ctx.request_paste(),
                _ => {}
            }
            return;
        }
        match self.mode {
            Mode::Units => { if self.units.key(e.keysym, e.utf8.as_deref()) { ctx.redraw(); } return; }
            Mode::Dates => { if self.dates.key(e.keysym) { ctx.redraw(); } return; }
            _ => {}
        }
        let act = match e.keysym {
            Keysym::Return | Keysym::KP_Enter | Keysym::equal | Keysym::KP_Equal => Some(Act::Equals),
            Keysym::BackSpace => Some(Act::Backspace),
            Keysym::Escape | Keysym::Delete => Some(Act::Clear),
            _ => None,
        };
        if let Some(act) = act {
            self.press(act);
        } else if let Some(text) = e.utf8.as_deref() {
            let mapped: Option<&'static str> = match text {
                "*" => Some("×"),
                "/" => Some("÷"),
                "-" => Some("−"),
                "^" => Some("^"),
                _ => None,
            };
            match mapped {
                Some(s) => self.press(Act::Insert(s)),
                // Typed text goes in as-is (digits, letters for functions…).
                None if !text.is_empty() && !text.chars().any(char::is_control) => self.press(Act::Typed(text.to_string())),
                None => {}
            }
        }
        ctx.redraw();
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        let (w, h) = (ctx.width, ctx.height);
        match ev {
            Pointer::Motion { x, y } => {
                let hover = self.hit(x, y, w, h);
                if hover != self.hover {
                    self.hover = hover;
                    ctx.redraw();
                }
            }
            Pointer::Leave => {
                self.hover = None;
                self.pressed = None;
                ctx.redraw();
            }
            Pointer::Press { x, y, button: BTN_LEFT } => {
                let hit = self.hit(x, y, w, h);
                self.pressed = hit;
                match hit {
                    Some(Hit::Mode(mode)) if mode != self.mode => self.change_mode(mode, w, h, ctx),
                    _ if self.mode == Mode::Units && y >= TOP_H => { self.units.click(x, y, w, h, TOP_H + 4.0, &self.fonts); self.keep(); self.hover = self.hit(x, y, w, h); }
                    Some(Hit::Date(d)) => self.dates.click(d),
                    Some(Hit::Angle) => {
                        self.angle = if self.angle == Angle::Degrees { Angle::Radians } else { Angle::Degrees };
                    }
                    Some(Hit::History(i)) => {
                        // Clicking history inserts that result, like GNOME.
                        let v = self.history[i].1;
                        if self.just_evaluated {
                            self.expr.clear();
                            self.just_evaluated = false;
                        }
                        self.expr.push_str(&plain(v));
                    }
                    Some(hit @ Hit::Key(..)) => {
                        if let Some(key) = self.key_for(hit, w, h) {
                            self.press(key.action);
                        }
                    }
                    _ => {}
                }
                ctx.redraw();
            }
            Pointer::Scroll { dy, .. } if self.mode == Mode::Units => { self.units.scroll(dy, w, h, TOP_H + 4.0); ctx.redraw(); }
            Pointer::Scroll { discrete, .. } if self.mode == Mode::Dates && discrete != 0 => { self.dates.turn(discrete.signum()); ctx.redraw(); }
            Pointer::Release { .. } => {
                self.pressed = None;
                ctx.redraw();
            }
            _ => {}
        }
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) {
        match self.mode { Mode::Units => { self.units.paste(&text); return ctx.redraw(); } Mode::Dates => return, _ => {} }
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        if self.just_evaluated {
            self.expr.clear();
            self.just_evaluated = false;
        }
        self.expr.push_str(&eval::normalize(&clean));
        ctx.redraw();
    }
}

fn main() {
    let k = kept::load("calculator");
    let unit = |i: usize| k["units"][i].as_u64().unwrap_or(99) as usize;
    brackhorn_app::run(Calc {
        palette: AppPalette::load(),
        fonts: brackhorn_app::fonts(),
        mode: MODES[kept::choice(&k, "page", 4, 0)],
        angle: Angle::Degrees,
        expr: String::new(),
        history: Vec::new(),
        ans: 0.0,
        error: None,
        just_evaluated: false,
        hover: None,
        pressed: None,
        units: units::Units::new(unit(0), unit(1), unit(2)),
        dates: dates::Dates::new(),
    });
}
