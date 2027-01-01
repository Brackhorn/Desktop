//! Tabs in the title bar. The app draws them on a surface of its own that begins exactly a title bar's height above its window; the desktop
//! shows it on the title bar and sends it only the clicks on the tabs themselves, so the rest still moves the window.

use crate::{AppPalette, Canvas, Color, Editor, Fonts, SurfaceScale, Weight};
use brackhorn_ui::canvas::{Align, Symbol};
use smithay_client_toolkit::{
    compositor::{CompositorState, Region},
    reexports::client::protocol::{wl_shm, wl_subsurface::WlSubsurface, wl_surface::WlSurface},
    shm::slot::SlotPool,
};

/// The title bar's height, which the desktop knows too.
pub const HEIGHT: f32 = 38.0;
/// The room for the rounded corner at the left, and for the three buttons at the right.
const LEFT: f32 = 12.0;
const BUTTONS: f32 = 3.0 * 46.0;
const WIDEST: f32 = 230.0;
const PLUS: f32 = 36.0;
/// The little arrow beside the plus.
const MORE: f32 = 24.0;
/// One of the app's own buttons at the right of its tabs.
const TOOL: f32 = 36.0;
/// What's left of the title bar to hold the window by.
const HOLD: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabHit { Tab(usize), Close(usize), New, More, Tool(usize) }

pub fn strip_width(window: f32) -> f32 { (window - LEFT - BUTTONS - 24.0).max(1.0) }

pub fn tab_width(strip: f32, tabs: usize) -> f32 {
    ((strip - PLUS) / tabs.max(1) as f32).floor().clamp(1.0, WIDEST)
}

pub fn hit(strip: f32, tabs: usize, x: f32, y: f32) -> Option<TabHit> {
    if !(4.0..HEIGHT).contains(&y) || x < 0.0 { return None; }
    let w = tab_width(strip, tabs);
    let i = (x / w).floor() as usize;
    if i < tabs {
        // (narrow tabs have no room for a cross: the middle button or Ctrl W closes them)
        return Some(if w >= 70.0 && x - i as f32 * w >= w - 32.0 { TabHit::Close(i) } else { TabHit::Tab(i) });
    }
    (x < w * tabs as f32 + PLUS).then_some(TabHit::New)
}

/// How many of an app's buttons there's room for: the last ones stay in a narrow window.
fn tools_shown(strip: f32, tools: usize) -> usize { (((strip - 150.0) / TOOL).floor().max(0.0) as usize).min(tools) }

/// The strip without the app's buttons: what the tabs share.
fn for_tabs(strip: f32, arrow: bool, tools: usize) -> f32 {
    let n = tools_shown(strip, tools);
    (strip - n as f32 * TOOL - if n > 0 { HOLD } else { 0.0 } - if arrow { MORE } else { 0.0 }).max(1.0)
}

/// [`hit`] for a strip with the arrow or the app's own buttons.
pub fn hit_all(strip: f32, tabs: usize, arrow: bool, tools: usize, x: f32, y: f32) -> Option<TabHit> {
    if !(4.0..HEIGHT).contains(&y) || x < 0.0 { return None; }
    let n = tools_shown(strip, tools);
    let first = strip.floor() - n as f32 * TOOL;
    if n > 0 && x >= first { return Some(TabHit::Tool((tools - n + ((x - first) / TOOL) as usize).min(tools - 1))); }
    let room = for_tabs(strip, arrow, tools);
    let after = tab_width(room, tabs) * tabs as f32 + PLUS;
    if arrow && x >= after && x < after + MORE { return Some(TabHit::More); }
    hit(room, tabs, x, y)
}

/// Where the arrow is, for what it opens under it.
pub fn more_at(strip: f32, tabs: usize, tools: usize) -> f32 { LEFT + tab_width(for_tabs(strip, true, tools), tabs) * tabs as f32 + PLUS }

/// An app's own button on the title bar: what it looks like, and whether what it opens is open.
pub type Tool = (fn(&mut Canvas, f32, f32, Color), bool);

pub struct Tabs<'a> {
    pub names: &'a [String],
    pub on: usize,
    pub hover: Option<TabHit>,
    /// Draws what's in front of each name: the middle, how big, and the color of the name.
    pub icon: Option<fn(&mut Canvas, f32, f32, f32, crate::Color)>,
    /// An arrow beside the plus; `Some(true)` while what it opens is open.
    pub arrow: Option<bool>,
    pub tools: &'a [Tool],
}

impl Tabs<'_> {
    pub fn draw(&self, c: &mut Canvas, f: &Fonts, p: &AppPalette, strip: f32) {
        c.rounded_rect(0.0, 0.0, strip, HEIGHT, 0.0, p.surface);
        let room = for_tabs(strip, self.arrow.is_some(), self.tools.len());
        let w = tab_width(room, self.names.len());
        for (i, name) in self.names.iter().enumerate() {
            let x = i as f32 * w;
            let on = i == self.on;
            let hovered = matches!(self.hover, Some(TabHit::Tab(h) | TabHit::Close(h)) if h == i);
            if on {
                c.corners_rect(x, 4.0, w - 4.0, HEIGHT - 4.0, [10.0, 10.0, 0.0, 0.0], p.surface_container);
            } else if hovered {
                c.corners_rect(x, 4.0, w - 4.0, HEIGHT - 4.0, [10.0, 10.0, 0.0, 0.0], p.secondary_container.with_alpha(0.3));
            }
            let fg = if on { p.on_surface } else { p.on_surface_variant };
            let mut tx = x + 12.0;
            if let Some(icon) = self.icon.filter(|_| w >= 40.0) {
                icon(c, x + 20.0, 21.0, 18.0, fg);
                tx += 24.0;
            }
            let end = x + w - if w >= 70.0 { 34.0 } else { 8.0 };
            if end - tx > 14.0 {
                let label = Canvas::ellipsize(f, name, 13.0, if on { Weight::Medium } else { Weight::Regular }, end - tx);
                c.text(f, &label, tx, 21.0, 13.0, if on { Weight::Medium } else { Weight::Regular }, Align::Start, fg);
            }
            if w >= 70.0 {
                if self.hover == Some(TabHit::Close(i)) { c.circle(x + w - 20.0, 21.0, 10.0, p.on_surface.with_alpha(0.14)); }
                c.symbol(Symbol::Close, x + w - 20.0, 21.0, 12.0, fg.with_alpha(if hovered || on { 1.0 } else { 0.7 }));
            }
        }
        let x = w * self.names.len() as f32;
        if self.hover == Some(TabHit::New) { c.circle(x + 16.0, 21.0, 14.0, p.secondary_container.with_alpha(0.3)); }
        c.symbol(Symbol::Plus, x + 16.0, 21.0, 16.0, p.on_surface_variant);
        if let Some(open) = self.arrow {
            let x = x + PLUS;
            if open || self.hover == Some(TabHit::More) { c.corners_rect(x, 6.0, MORE, HEIGHT - 6.0, [7.0, 7.0, 0.0, 0.0], if open { p.surface_container_highest } else { p.secondary_container.with_alpha(0.3) }); }
            c.symbol(Symbol::ChevronDown, x + MORE / 2.0, 21.0, 11.0, if open { p.on_surface } else { p.on_surface_variant });
        }
        let n = tools_shown(strip, self.tools.len());
        let skipped = self.tools.len() - n;
        for (i, (draw, open)) in self.tools.iter().enumerate().skip(skipped) {
            let x = strip - (self.tools.len() - i) as f32 * TOOL;
            if *open { c.rounded_rect(x, 4.0, TOOL - 2.0, HEIGHT - 8.0, 8.0, p.secondary_container); }
            else if self.hover == Some(TabHit::Tool(i)) { c.rounded_rect(x, 4.0, TOOL - 2.0, HEIGHT - 8.0, 8.0, p.secondary_container.with_alpha(0.3)); }
            draw(c, x + TOOL / 2.0 - 1.0, HEIGHT / 2.0, if *open { p.on_secondary_container } else { p.on_surface });
        }
    }
}

/// A place to write in, in the middle of the title bar, instead of tabs: for searching everything an app has.
pub struct Field<'a> { pub text: &'a Editor, pub hint: &'a str, pub writing: bool }

/// Where it is on the strip: left, and how wide.
pub fn field_place(window: f32) -> (f32, f32) {
    let w = (window - 2.0 * 190.0).clamp(120.0, 540.0);
    (((window - w) / 2.0 - LEFT).max(0.0), w)
}

impl Field<'_> {
    fn draw(&self, c: &mut Canvas, f: &Fonts, p: &AppPalette, window: f32, hover: bool) {
        let (x, w) = field_place(window);
        let (y, h) = (4.0, HEIGHT - 8.0);
        c.rounded_rect(x, y, w, h, h / 2.0, if hover || self.writing { p.surface_container_highest } else { p.surface_container_high });
        c.rounded_rect_outline(x, y, w, h, h / 2.0, if self.writing { 2.0 } else { 1.0 }, if self.writing { p.primary_container } else { p.outline_variant });
        c.symbol(Symbol::Search, x + 21.0, HEIGHT / 2.0, 14.0, p.on_surface_variant);
        let (tx, room, mid) = (x + 38.0, w - 38.0 - 30.0, HEIGHT / 2.0);
        let text = &self.text.text;
        if text.is_empty() { c.text(f, &Canvas::ellipsize(f, self.hint, 13.5, Weight::Regular, room), tx, mid, 13.5, Weight::Regular, Align::Start, p.on_surface_variant); }
        let width = |s: &str| Canvas::text_width(f, s, 13.5, Weight::Regular);
        // The end that's written at stays in sight.
        let mut from = 0;
        while width(&text[from..self.text.cursor().max(from)]) > room { from += text[from..].chars().next().map_or(1, char::len_utf8); }
        let mut to = from;
        for (i, ch) in text[from..].char_indices() { if width(&text[from..from + i + ch.len_utf8()]) > room { break; } to = from + i + ch.len_utf8(); }
        let sel = self.text.selection();
        let (a, b) = (sel.start.clamp(from, to), sel.end.clamp(from, to));
        if self.writing && a < b { c.rounded_rect(tx + width(&text[from..a]), mid - 10.0, width(&text[a..b]), 20.0, 2.0, p.secondary_container); }
        c.text(f, &text[from..to], tx, mid, 13.5, Weight::Regular, Align::Start, p.on_surface);
        if self.writing { c.rounded_rect(tx + width(&text[from..self.text.cursor()]), mid - 9.0, 1.5, 18.0, 0.0, p.primary); }
        if !text.is_empty() { c.symbol(Symbol::Close, x + w - 18.0, mid, 11.0, p.on_surface_variant); }
    }
}

/// What's on the strip.
pub enum Shown<'a> { Tabs(Tabs<'a>), Field(Field<'a>, bool) }

/// The surface the tabs are on.
pub struct TitleStrip {
    pub surface: WlSurface,
    _place: WlSubsurface,
    scale: SurfaceScale,
    pool: SlotPool,
}

impl TitleStrip {
    /// `place` is `surface` as a part of the window's own surface; `scale` is bound to `surface`.
    pub fn new(place: WlSubsurface, surface: WlSurface, scale: SurfaceScale, pool: SlotPool) -> TitleStrip {
        place.set_position(LEFT as i32, -(HEIGHT as i32));
        TitleStrip { surface, _place: place, scale, pool }
    }

    /// Draws the tabs for a window this wide. They show with the window's own next commit.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(&mut self, shown: &Shown, f: &Fonts, p: &AppPalette, window: f32, factor: f64, use_abgr: bool, compositor: &CompositorState) {
        let width = strip_width(window).floor();
        self.scale.set_preferred(factor);
        let mut c = Canvas::new(width, HEIGHT, factor as f32);
        match shown { Shown::Tabs(t) => t.draw(&mut c, f, p, width), Shown::Field(field, hover) => { c.clear(Color::TRANSPARENT); field.draw(&mut c, f, p, window, *hover); } }
        let (pw, ph) = c.physical_size();
        let format = if use_abgr { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };
        let Ok((buffer, out)) = self.pool.create_buffer(pw, ph, pw * 4, format) else { return };
        let src = c.pixmap.data();
        if use_abgr {
            out[..src.len()].copy_from_slice(src);
        } else {
            for (d, s) in out.chunks_exact_mut(4).zip(src.chunks_exact(4)) { d.copy_from_slice(&[s[2], s[1], s[0], s[3]]); }
        }
        // Only the tabs and the plus take clicks: what's beside them is still the title bar.
        if let Ok(region) = Region::new(compositor) {
            match shown {
                Shown::Tabs(t) => {
                    let (n, tools, more) = (t.names.len(), tools_shown(width, t.tools.len()), t.arrow.is_some());
                    let end = tab_width(for_tabs(width, more, t.tools.len()), n) * n as f32 + PLUS + if more { MORE } else { 0.0 };
                    region.add(0, 4, end.min(width) as i32, HEIGHT as i32 - 4);
                    if tools > 0 { let w = tools as f32 * TOOL; region.add((width - w) as i32, 4, w as i32, HEIGHT as i32 - 4); }
                }
                Shown::Field(..) => { let (x, w) = field_place(window); region.add(x as i32, 4, w as i32, HEIGHT as i32 - 8); }
            }
            self.surface.set_input_region(Some(region.wl_region()));
        }
        self.scale.apply(&self.surface, width as u32, HEIGHT as u32);
        self.surface.damage_buffer(0, 0, pw, ph);
        let _ = buffer.attach_to(&self.surface);
        self.surface.commit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_share_the_room_and_say_what_is_under_the_pointer() {
        let strip = strip_width(1100.0);
        assert_eq!(tab_width(strip, 2), WIDEST);
        assert_eq!(hit(strip, 2, 20.0, 20.0), Some(TabHit::Tab(0)));
        assert_eq!(hit(strip, 2, WIDEST + 210.0, 20.0), Some(TabHit::Close(1)));
        assert_eq!(hit(strip, 2, WIDEST * 2.0 + 10.0, 20.0), Some(TabHit::New));
        assert_eq!(hit(strip, 2, WIDEST * 2.0 + 60.0, 20.0), None);
        // twenty tabs still all fit, each with its place
        let w = tab_width(strip, 20);
        assert!(w * 20.0 + PLUS <= strip + 1.0);
        assert_eq!(hit(strip, 20, w * 19.5, 20.0), Some(TabHit::Tab(19)));
    }

    #[test]
    fn an_arrow_and_buttons_of_the_apps_own() {
        let strip = strip_width(1100.0);
        let end = strip.floor();
        assert_eq!(hit_all(strip, 2, true, 5, WIDEST * 2.0 + 10.0, 20.0), Some(TabHit::New));
        assert_eq!(hit_all(strip, 2, true, 5, WIDEST * 2.0 + PLUS + 5.0, 20.0), Some(TabHit::More));
        assert_eq!(hit_all(strip, 2, true, 5, end - 5.0, 20.0), Some(TabHit::Tool(4)));
        assert_eq!(hit_all(strip, 2, true, 5, end - 5.0 * TOOL + 2.0, 20.0), Some(TabHit::Tool(0)));
        assert_eq!(hit_all(strip, 2, true, 5, end - 5.0 * TOOL - 6.0, 20.0), None, "a place to hold the window by");
        // a narrow window keeps the last button, and nothing lies over anything else
        let strip = strip_width(360.0);
        assert_eq!(hit_all(strip, 1, true, 5, strip.floor() - 4.0, 20.0), Some(TabHit::Tool(4)));
        for tabs in 1..12 { assert!(tab_width(for_tabs(strip, true, 5), tabs) * tabs as f32 + PLUS + MORE <= strip - TOOL + 1.0); }
        assert_eq!(hit_all(strip_width(1100.0), 2, false, 0, 20.0, 20.0), hit(strip_width(1100.0), 2, 20.0, 20.0));
    }
}
