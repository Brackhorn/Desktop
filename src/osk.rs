//! The on-screen keyboard: for fingers, and for the mouse. Its keys are the ones of the layout that's chosen, pressed as if a real keyboard's
//! were, so everything that takes keys takes these. It remembers nothing of what's typed: only the word being typed now, for the suggestions.

use std::time::{Duration, Instant};

use brackhorn_ui::{Color, canvas::{Align, Canvas, Fonts, Symbol, Weight, emoji_picture}};
use smithay::{
    backend::{allocator::Fourcc, input::TouchSlot, renderer::element::{Kind, memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement}}},
    desktop::Window,
    input::keyboard::xkb,
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, Rectangle, Transform},
};

use crate::{render::BrackhornElement, state::Brackhorn, theme::Palette};

const TOP: [u32; 10] = [24, 25, 26, 27, 28, 29, 30, 31, 32, 33];
const MIDDLE: [u32; 9] = [38, 39, 40, 41, 42, 43, 44, 45, 46];
const LOW: [u32; 7] = [52, 53, 54, 55, 56, 57, 58];
const SIGNS: [&str; 3] = ["1234567890", "@#$%&-+()", "*\"':;/_"];
const HELD: Duration = Duration::from_millis(450);
const AGAIN: Duration = Duration::from_millis(55);

#[derive(Debug, Clone, Copy, PartialEq)]
enum Key { Letter(u32, char), Sign(char, char), Back, Enter, Shift, Page, Ctrl, Emoji, Space, Left, Right, Hide, Word(usize), Settings }

#[derive(Debug, Clone, Copy, PartialEq)]
struct At { x: f32, y: f32, w: f32, h: f32 }

struct Down { by: Option<TouchSlot>, key: Key, since: Instant, done: bool, last: Instant }

#[derive(Default)]
pub struct Osk {
    on: bool,
    /// It came up because a finger tapped where text goes, and goes when that's left.
    itself: bool,
    output: String,
    /// 0 no, 1 for the next letter, 2 until it's pressed again.
    shift: u8,
    ctrl: bool,
    signs: bool,
    word: String,
    down: Vec<Down>,
    /// What each letter key types with this layout, small and big, and what the layout is called.
    letters: Vec<(u32, String, String)>,
    layout: String,
    pub pressing: bool,
    /// A window that was under it, and where it goes back to.
    raised: Option<(Window, Point<i32, Logical>, Point<i32, Logical>)>,
    shown: Option<(String, MemoryRenderBuffer)>,
}

fn height(w: f32, h: f32) -> f32 { let one = one(w, h); (44.0 * one / 66.0).max(34.0) + (one + 7.0) * 4.0 + 18.0 }

/// How high a key is: as on the board on a big screen, never more than half of a small one altogether.
fn one(w: f32, h: f32) -> f32 { (66.0 * ((w - 24.0) / 1520.0).clamp(0.6, 1.0)).min((h * 0.5 - 80.0) / 4.0).max(36.0) }

/// Every key and where it is, for a screen this wide.
fn plan(w: f32, h: f32, signs: bool) -> Vec<(Key, At)> {
    const G: f32 = 7.0;
    let kh = one(w, h);
    let wide = (w - 24.0).min(1520.0);
    let left = (w - wide) / 2.0;
    let word_h = (44.0 * kh / 66.0).max(34.0);
    let mut out = Vec::new();
    let third = (wide - 110.0) / 3.0;
    for i in 0..3 { out.push((Key::Word(i), At { x: left + third * i as f32, y: 9.0, w: third - G, h: word_h })); }
    for (i, k) in [Key::Settings, Key::Hide].into_iter().enumerate() { out.push((k, At { x: left + wide - 104.0 + i as f32 * 52.0, y: 9.0, w: 52.0, h: word_h })); }
    // (parts of 1520, as on the board)
    let mut row = |n: usize, indent: f32, keys: &[(Key, f32)]| {
        let u = wide / 1520.0;
        let total: f32 = keys.iter().map(|k| k.1).sum::<f32>() + indent;
        let room = 1520.0 - (keys.len() as f32 - 1.0) * G / u;
        let k = room / total * u;
        let mut x = left + indent * k;
        for (key, kw) in keys { out.push((*key, At { x, y: 9.0 + word_h + G + n as f32 * (kh + G), w: kw * k, h: kh })); x += kw * k + G; }
    };
    let sign = |r: usize| SIGNS[r].chars().map(|c| Key::Sign(c, c)).collect::<Vec<_>>();
    let letters = |codes: &[u32], other: &str| codes.iter().zip(other.chars().chain(std::iter::repeat(' '))).map(|(c, o)| Key::Letter(*c, o)).collect::<Vec<_>>();
    let mut a: Vec<(Key, f32)> = if signs { sign(0) } else { letters(&TOP, "1234567890") }.into_iter().map(|k| (k, 126.5)).collect();
    a.push((Key::Back, 189.0));
    row(0, 0.0, &a);
    let mut b: Vec<(Key, f32)> = if signs { sign(1) } else { letters(&MIDDLE, "") }.into_iter().map(|k| (k, 129.5)).collect();
    b.push((Key::Enter, 233.0));
    row(1, 59.0, &b);
    let mut c = vec![(Key::Shift, 172.0)];
    c.extend(if signs { sign(2) } else { letters(&LOW, "") }.into_iter().map(|k| (k, 122.5)));
    c.extend([(Key::Sign(',', '!'), 122.5), (Key::Sign('.', '?'), 122.5), (Key::Shift, 172.0)]);
    row(2, 0.0, &c);
    row(3, 0.0, &[(Key::Page, 160.0), (Key::Ctrl, 126.0), (Key::Emoji, 115.0), (Key::Space, 687.0), (Key::Left, 115.0), (Key::Right, 115.0), (Key::Hide, 160.0)]);
    out
}

/// The most used words of a layout's language, most used first. FrequencyWords by Hermit Dave, CC BY-SA 4.0 (CREDITS.md).
fn words(layout: &str) -> &'static [&'static str] {
    static ALL: std::sync::Mutex<Vec<(&'static str, &'static [&'static str])>> = std::sync::Mutex::new(Vec::new());
    let (lang, text) = match layout.split(['(', ',', '-']).next().unwrap_or("").trim() {
        "us" | "gb" | "ca" | "au" | "nz" | "ie" | "" => ("en", include_str!("../assets/words/en.txt")),
        "de" | "at" | "ch" => ("de", include_str!("../assets/words/de.txt")),
        "es" | "latam" => ("es", include_str!("../assets/words/es.txt")),
        "fr" | "be" => ("fr", include_str!("../assets/words/fr.txt")),
        "it" => ("it", include_str!("../assets/words/it.txt")),
        "pt" | "br" => ("pt", include_str!("../assets/words/pt.txt")),
        "se" => ("sv", include_str!("../assets/words/sv.txt")),
        "no" => ("nb", include_str!("../assets/words/nb.txt")),
        "dk" => ("da", include_str!("../assets/words/da.txt")),
        "fi" => ("fi", include_str!("../assets/words/fi.txt")),
        _ => return &[],
    };
    let mut all = ALL.lock().unwrap();
    if let Some(w) = all.iter().find(|x| x.0 == lang) { return w.1 }
    let w: &'static [&'static str] = Box::leak(text.split_whitespace().collect::<Vec<_>>().into_boxed_slice());
    all.push((lang, w));
    w
}

/// What's typed so far, the likeliest word, and the next one.
fn suggest(all: &[&str], typed: &str) -> [String; 3] {
    let same = |w: &str| {
        let mut c = typed.chars();
        let first = c.next().is_some_and(char::is_uppercase);
        if first && c.next().is_some_and(char::is_uppercase) { w.to_uppercase() } else if first { let mut w = w.chars(); w.next().map(|x| x.to_uppercase().collect::<String>() + w.as_str()).unwrap_or_default() } else { w.to_string() }
    };
    if typed.is_empty() { return std::array::from_fn(|i| all.get(i).map(|w| w.to_string()).unwrap_or_default()) }
    let low = typed.to_lowercase();
    let mut found = all.iter().filter(|w| w.len() > low.len() && w.to_lowercase().starts_with(&low)).map(|w| same(w));
    [typed.to_string(), found.next().unwrap_or_default(), found.next().unwrap_or_default()]
}

impl Brackhorn {
    pub fn osk_on(&self) -> bool { self.osk.on }
    pub fn osk_by_itself(&self) -> bool { self.osk.on && self.osk.itself }
    pub fn osk_came_by_itself(&mut self) { self.osk.itself = true; }

    pub fn osk_toggle(&mut self) { if self.osk.on { self.osk_hide() } else { self.osk_show() } }

    pub fn osk_show(&mut self) {
        let front = self.focused_window();
        let output = front.as_ref().and_then(|w| self.output_for_window(w)).or_else(|| self.output_under(self.pointer.current_location())).or_else(|| self.outputs.first().cloned());
        let Some(output) = output else { return };
        self.osk = Osk { on: true, output: output.name(), ..Default::default() };
        self.osk_letters();
        self.relayout_output(&output);
        // A window that would be under it goes up while it's there.
        if let Some(w) = front.filter(|w| crate::state::wstate(w).mode.get() == crate::state::WindowMode::Floating) {
            let area = self.work_area(&output);
            if let (Some(f), Some(loc)) = (self.frame_rect(&w), self.space().element_location(&w)) {
                let over = f.loc.y + f.size.h - (area.loc.y + area.size.h);
                let by = over.min(f.loc.y - area.loc.y);
                if by > 0 {
                    let to = loc - Point::from((0, by));
                    self.space_mut().map_element(w.clone(), to, false);
                    self.osk.raised = Some((w, loc, to));
                }
            }
        }
        self.queue_redraw_all();
    }

    pub fn osk_hide(&mut self) {
        if !self.osk.on { return }
        let output = self.osk_output();
        // (one that was moved in the meantime stays where it was put)
        if let Some((w, from, to)) = self.osk.raised.take() && let Some(ws) = self.workspace_of(&w) && self.workspaces[ws].element_location(&w) == Some(to) { self.workspaces[ws].map_element(w, from, false); }
        self.osk = Osk::default();
        if let Some(o) = output { self.relayout_output(&o); }
        self.queue_redraw_all();
    }

    fn osk_output(&self) -> Option<Output> { self.outputs.iter().find(|o| o.name() == self.osk.output).or(self.outputs.first()).filter(|_| self.osk.on).cloned() }

    fn osk_letters(&mut self) {
        let keyboard = self.keyboard.clone();
        let (letters, layout) = keyboard.with_xkb_state(self, |ctx| {
            let x = ctx.xkb().lock().unwrap();
            let at = x.active_layout().0;
            // SAFETY: the keymap is only read here, while its lock is held.
            let map = unsafe { x.keymap() };
            let of = |code: u32, level: u32| {
                let n = map.num_layouts_for_key(code.into());
                if n == 0 { return String::new() }
                map.key_get_syms_by_level(code.into(), at.min(n - 1), level).first().and_then(|s| xkb::keysym_to_utf32(*s).try_into().ok()).filter(|c: &char| !c.is_control()).map(String::from).unwrap_or_default()
            };
            let v = TOP.iter().chain(&MIDDLE).chain(&LOW).map(|c| (*c, of(*c, 0), of(*c, 1))).collect::<Vec<_>>();
            let name = map.layout_get_name(at).to_string();
            (v, name.split(" (").next().unwrap_or("").to_string())
        });
        self.osk.letters = letters;
        self.osk.layout = layout;
    }

    /// How much of a screen's lower end it takes, for the windows to make room.
    pub fn osk_room(&self, output: &Output) -> i32 {
        if !self.osk.on || self.osk_output().as_ref() != Some(output) { return 0 }
        self.output_geometry(output).map_or(0, |g| height(g.size.w as f32, g.size.h as f32).ceil() as i32)
    }

    /// Where it is, among all the screens.
    pub fn osk_rect(&self) -> Option<Rectangle<f64, Logical>> {
        let output = self.osk_output()?;
        let geo = self.output_geometry(&output)?;
        let h = self.osk_room(&output);
        let low = if self.locked || self.greeter.is_some() || self.fullscreen_window(&output).is_some() { geo.loc.y + geo.size.h } else { let a = self.work_area(&output); a.loc.y + a.size.h + h };
        Some(Rectangle::new((geo.loc.x, low - h).into(), (geo.size.w, h).into()).to_f64())
    }

    fn osk_at(&self, pos: Point<f64, Logical>) -> Option<Option<Key>> {
        let r = self.osk_rect().filter(|r| r.contains(pos))?;
        let (x, y) = ((pos.x - r.loc.x) as f32, (pos.y - r.loc.y) as f32);
        let high = self.output_geometry(&self.osk_output()?)?.size.h as f32;
        // (between two keys is the nearer one)
        Some(plan(r.size.w as f32, high, self.osk.signs).into_iter().map(|(k, a)| {
            let far = |v: f32, from: f32, size: f32| (from - v).max(v - from - size).max(0.0);
            (k, far(x, a.x, a.w).max(far(y, a.y, a.h)))
        }).filter(|k| k.1 < 6.0).min_by(|a, b| a.1.total_cmp(&b.1)).map(|k| k.0))
    }

    /// A finger, or the mouse (no slot), came down. True when it was on the keyboard.
    pub fn osk_down(&mut self, by: Option<TouchSlot>, pos: Point<f64, Logical>) -> bool {
        if self.screenshot_active() { return false }
        let Some(key) = self.osk_at(pos) else { return false };
        let Some(key) = key else { return true };
        // A letter that still waits to be held long enough comes before this one.
        for d in self.osk.down.iter().filter(|d| !d.done).map(|d| d.key).collect::<Vec<_>>() { self.osk_types(d, false); }
        for d in &mut self.osk.down { d.done = true; }
        let waits = matches!(key, Key::Letter(_, o) if o != ' ') || matches!(key, Key::Sign(a, b) if a != b);
        let now = Instant::now();
        self.osk.down.push(Down { by, key, since: now, done: !waits, last: now });
        if !waits { self.osk_types(key, false); }
        if self.osk.down.len() == 1 {
            let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_millis(25)), |_, _, state| {
                if state.osk.down.is_empty() { return TimeoutAction::Drop }
                state.osk_held();
                TimeoutAction::ToDuration(Duration::from_millis(25))
            });
        }
        self.queue_redraw_all();
        true
    }

    pub fn osk_up(&mut self, by: Option<TouchSlot>) -> bool {
        let Some(i) = self.osk.down.iter().position(|d| d.by == by) else { return false };
        let d = self.osk.down.remove(i);
        if !d.done { self.osk_types(d.key, false); }
        self.queue_redraw_all();
        true
    }

    fn osk_held(&mut self) {
        let now = Instant::now();
        let mut press = Vec::new();
        for d in &mut self.osk.down {
            if now.duration_since(d.since) < HELD { continue }
            if !d.done { d.done = true; press.push((d.key, true)); }
            else if matches!(d.key, Key::Back | Key::Left | Key::Right | Key::Space) && now.duration_since(d.last) >= AGAIN { d.last = now; press.push((d.key, false)); }
        }
        for (k, other) in press { self.osk_types(k, other); self.queue_redraw_all(); }
    }

    fn osk_taps(&mut self, code: u32, shift: bool) {
        let held: &[u32] = if std::mem::take(&mut self.osk.ctrl) { &[29] } else { &[] };
        self.ai_tap(held, (code, shift, false));
    }

    pub fn osk_text(&mut self, text: &str) {
        if self.ai_types(text).is_ok() { return }
        // This layout has no key for it.
        self.paste_text(text);
    }

    fn osk_types(&mut self, key: Key, other: bool) {
        self.osk.pressing = true;
        match key {
            Key::Letter(_, o) if other && o != ' ' => { self.osk.word.clear(); self.osk_text(&o.to_string()); }
            Key::Letter(code, _) => {
                let big = self.osk.shift > 0;
                let plain = !self.osk.ctrl;
                let is = self.osk.letters.iter().find(|l| l.0 == code).map(|l| if big { l.2.clone() } else { l.1.clone() }).unwrap_or_default();
                self.osk_taps(code, big);
                if plain && is.chars().all(char::is_alphabetic) { self.osk.word.push_str(&is); } else { self.osk.word.clear(); }
                if self.osk.shift == 1 { self.osk.shift = 0; }
            }
            Key::Sign(a, b) => {
                let c = if other || (self.osk.shift > 0 && a != b) { b } else { a };
                if c == '\'' && !self.osk.word.is_empty() { self.osk.word.push(c); } else { self.osk.word.clear(); }
                self.osk_text(&c.to_string());
                if self.osk.shift == 1 { self.osk.shift = 0; }
            }
            Key::Back => { self.osk.word.pop(); self.osk_taps(22, false); }
            Key::Enter => { self.osk.word.clear(); self.osk_taps(36, self.osk.shift > 0); }
            Key::Space => { self.osk.word.clear(); self.osk_taps(65, false); }
            Key::Left => { self.osk.word.clear(); self.osk_taps(113, self.osk.shift > 0); }
            Key::Right => { self.osk.word.clear(); self.osk_taps(114, self.osk.shift > 0); }
            Key::Shift => self.osk.shift = (self.osk.shift + 1) % 3,
            Key::Page => self.osk.signs = !self.osk.signs,
            Key::Ctrl => self.osk.ctrl = !self.osk.ctrl,
            Key::Emoji => self.fly_toggle(crate::flyouts::Fly::Emoji { find: String::new(), group: 0, at: 0, scroll: 0 }),
            Key::Settings => { self.osk_hide(); if !self.locked && self.greeter.is_none() { crate::session::spawn("brackhorn-settings input"); } }
            Key::Hide => self.osk_hide(),
            Key::Word(i) => {
                let is = self.osk_words()[i].clone();
                if !is.is_empty() {
                    let typed = std::mem::take(&mut self.osk.word);
                    match is.strip_prefix(&typed) {
                        Some(rest) => { let rest = format!("{rest} "); self.osk_text(&rest); }
                        None => {
                            for _ in typed.chars() { self.ai_tap(&[], (22, false, false)); }
                            self.osk_text(&format!("{is} "));
                        }
                    }
                }
            }
        }
        self.osk.pressing = false;
    }

    /// Nothing is suggested where a password may be typed.
    fn osk_words(&self) -> [String; 3] {
        if self.locked || self.greeter.is_some() || self.auth.is_some() { return Default::default() }
        suggest(words(&self.config.input.keyboard_layout), &self.osk.word)
    }

    pub fn osk_elements(&mut self, output: &Output) -> Vec<BrackhornElement> {
        if self.osk_output().as_ref() != Some(output) { return Vec::new() }
        let (Some(r), Some(geo)) = (self.osk_rect(), self.output_geometry(output)) else { return Vec::new() };
        let scale = output.current_scale().fractional_scale();
        let words = self.osk_words();
        let down: Vec<Key> = self.osk.down.iter().map(|d| d.key).collect();
        let key = format!("{scale} {:?} {words:?} {down:?} {} {} {} {} {}", r.size, self.osk.shift, self.osk.ctrl, self.osk.signs, self.osk.layout, self.ui.palette.primary.hex());
        if self.osk.shown.as_ref().is_none_or(|s| s.0 != key) {
            let c = draw(&self.ui.fonts, &self.ui.palette, &self.osk, &words, &down, (r.size.w as f32, r.size.h as f32, geo.size.h as f32), scale as f32);
            self.osk.shown = Some((key, MemoryRenderBuffer::from_slice(c.pixmap.data(), Fourcc::Abgr8888, c.physical_size(), 1, Transform::Normal, None)));
        }
        let Some((_, b)) = &self.osk.shown else { return Vec::new() };
        MemoryRenderBufferRenderElement::from_buffer(self.backend.renderer(), (r.loc - geo.loc.to_f64()).to_physical(scale), b, None, None, Some(r.size.to_i32_round()), Kind::Unspecified)
            .map(|e| vec![BrackhornElement::Memory(e)]).unwrap_or_default()
    }
}

fn draw(f: &Fonts, p: &Palette, o: &Osk, words: &[String; 3], down: &[Key], (w, h, high): (f32, f32, f32), scale: f32) -> Canvas {
    let mut c = Canvas::new(w, h, scale);
    c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
    c.rounded_rect(0.0, 0.0, w, 1.0, 0.0, p.outline_variant);
    let (light, dark) = (p.surface.layer(p.on_surface, 0.14), p.surface.layer(p.on_surface, 0.055));
    for (k, a) in plan(w, high, o.signs) {
        let (cx, cy) = (a.x + a.w / 2.0, a.y + a.h / 2.0);
        let lit = down.contains(&k);
        let on = match k { Key::Shift => o.shift > 0, Key::Ctrl => o.ctrl, _ => false };
        let word = matches!(k, Key::Word(_) | Key::Settings) || (k == Key::Hide && a.y < 20.0);
        let bg = match k {
            Key::Enter => p.primary,
            _ if on => p.primary,
            Key::Letter(..) | Key::Sign(..) | Key::Space => light,
            _ => dark,
        };
        let fg = if k == Key::Enter || on { p.on_primary } else { p.on_surface };
        if !word { c.rounded_rect(a.x, a.y, a.w, a.h, 8.0, bg); }
        if lit { c.rounded_rect(a.x, a.y, a.w, a.h, 8.0, fg.with_alpha(0.22)); }
        let big = (a.h * 0.33).clamp(14.0, 21.0);
        let mut text = |c: &mut Canvas, t: &str, size: f32, col: Color| { c.text(f, t, cx, cy, size, Weight::Medium, Align::Center, col); };
        match k {
            Key::Letter(code, other) => {
                let l = o.letters.iter().find(|l| l.0 == code);
                text(&mut c, l.map_or("", |l| if o.shift > 0 { &l.2 } else { &l.1 }), big, fg);
                if other != ' ' { c.text(f, &other.to_string(), a.x + a.w - 9.0, a.y + 13.0, 12.0, Weight::Regular, Align::End, p.on_surface_variant); }
            }
            Key::Sign(s, other) => {
                text(&mut c, &s.to_string(), big, fg);
                if other != s { c.text(f, &other.to_string(), a.x + a.w - 9.0, a.y + 13.0, 12.0, Weight::Regular, Align::End, p.on_surface_variant); }
            }
            Key::Word(i) => { let t = Canvas::ellipsize(f, &words[i], 16.0, Weight::Medium, a.w - 16.0); text(&mut c, &t, 16.0, if i == 1 && !o.word.is_empty() { p.primary } else { fg }); }
            Key::Enter => text(&mut c, "Enter", big * 0.95, fg),
            Key::Page => text(&mut c, if o.signs { "abc" } else { "123" }, big * 0.95, fg),
            Key::Ctrl => text(&mut c, "Ctrl", big * 0.95, fg),
            Key::Space => text(&mut c, &o.layout, big * 0.9, fg),
            Key::Left => c.symbol(Symbol::ArrowLeft, cx, cy, big, fg),
            Key::Right => c.symbol(Symbol::ArrowRight, cx, cy, big, fg),
            Key::Settings => c.symbol(Symbol::Settings, cx, cy, 18.0, fg),
            Key::Hide => c.symbol(if word { Symbol::Close } else { Symbol::ChevronDown }, cx, cy, if word { 16.0 } else { big }, fg),
            Key::Emoji => if let Some(e) = emoji_picture('😊') { let s = big * 1.25; c.image_cover(&e, cx - s / 2.0, cy - s / 2.0, s, s * e.height() as f32 / e.width() as f32, 0.0); } else { text(&mut c, ":)", big, fg) },
            Key::Back => {
                let u = big / 20.0;
                c.polygon(&[(cx - 12.0 * u, cy), (cx - 5.0 * u, cy - 7.0 * u), (cx + 11.0 * u, cy - 7.0 * u), (cx + 11.0 * u, cy + 7.0 * u), (cx - 5.0 * u, cy + 7.0 * u)], Color::rgba(0.0, 0.0, 0.0, 0.0), 1.7 * u, fg);
                c.symbol(Symbol::Close, cx + 3.0 * u, cy, 8.5 * u, fg);
            }
            Key::Shift => {
                let u = big / 20.0;
                let v = |x: f32, y: f32| (cx + x * u, cy + y * u);
                c.polygon(&[v(0.0, -10.0), v(9.0, -0.5), v(4.0, -0.5), v(4.0, 8.0), v(-4.0, 8.0), v(-4.0, -0.5), v(-9.0, -0.5)], if o.shift == 2 { fg } else { Color::rgba(0.0, 0.0, 0.0, 0.0) }, 1.7 * u, fg);
            }
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_is_on_the_keyboard_and_none_on_another() {
        for (w, high) in [(1920.0, 1080.0), (1280.0, 800.0), (2560.0, 1440.0), (800.0, 1280.0), (1024.0, 600.0)] {
            for signs in [false, true] {
                let h = height(w, high);
                assert!(h <= high * 0.56, "{w} {h}");
                let v = plan(w, high, signs);
                for (i, (k, a)) in v.iter().enumerate() {
                    assert!(a.x >= 0.0 && a.x + a.w <= w + 0.5 && a.y >= 0.0 && a.y + a.h <= h + 0.5, "{w} {k:?} {a:?} {h}");
                    assert!(a.w > 34.0 && a.h > 33.0, "{w} {k:?} is too small for a finger");
                    for (_, b) in &v[i + 1..] { assert!(a.x + a.w <= b.x + 0.5 || b.x + b.w <= a.x + 0.5 || a.y + a.h <= b.y + 0.5 || b.y + b.h <= a.y + 0.5, "{w} {k:?}"); }
                }
            }
        }
    }

    #[test]
    fn words_are_suggested_as_they_were_begun() {
        let w = words("us");
        assert!(w.len() > 5000);
        assert_eq!(suggest(w, "peop"), ["peop", "people", &suggest(w, "peop")[2]].map(String::from));
        assert_eq!(suggest(w, "Peop")[1], "People");
        assert_eq!(suggest(w, "PEOP")[1], "PEOPLE");
        assert_eq!(suggest(w, "qzx"), ["qzx".to_string(), String::new(), String::new()]);
        assert!(!suggest(w, "")[0].is_empty());
        assert!(words("de").contains(&"nicht") && words("xx").is_empty());
    }
}
