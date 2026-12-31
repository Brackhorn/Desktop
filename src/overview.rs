//! Every open window at once, live and side by side, with the desktops above them. Press one to go to it, drag one onto a desktop to put it
//! there. The apps know nothing of it: their windows are only drawn smaller.

use std::{collections::HashMap, time::{Duration, Instant}};

use brackhorn_ui::{Color, canvas::{Align, Canvas, Symbol, Weight}};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::element::{Element, Id, Kind, memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement}, solid::SolidColorRenderElement,
            utils::{Relocate, RelocateRenderElement, RescaleRenderElement}},
    },
    desktop::{Space, Window},
    input::keyboard::Keysym,
    output::Output,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
};

use crate::{handlers::xdg::{window_app_id, window_title}, render::{BrackhornElement, strip_id, window_clip, window_elements}, shell::is_managed, state::Brackhorn};

pub type Small = RelocateRenderElement<RescaleRenderElement<crate::anim::AnimInner>>;

type Rect = Rectangle<f64, Logical>;

const TIME: Duration = Duration::from_millis(220);
const CARD: (f64, f64) = (178.0, 100.0);
const NEW: f64 = 100.0;
const TOP: f64 = 22.0;
/// Where the windows begin, under the desktops and their names.
const BELOW: f64 = 168.0;
const NAME: f64 = 34.0;
const MOST: usize = 9;
const WHITE: Color = Color::rgba(1.0, 1.0, 1.0, 0.95);

#[derive(Debug, Clone, PartialEq)]
enum Spot { Desktop(usize), New, Close(Window), Window(Window), Nothing }

struct Drag { spot: Spot, from: Point<f64, Logical>, moved: bool }

#[derive(Default)]
pub struct Overview {
    on: bool,
    /// Since when it's been opening, or closing.
    since: Option<Instant>,
    hover: Option<Spot>,
    at: Option<Window>,
    drag: Option<Drag>,
    pictures: HashMap<String, MemoryRenderBuffer>,
    dim: Option<(Id, usize, f32)>,
}

/// Where windows of these sizes go so that they're as big as they can be, all smaller by the same.
fn arrange(sizes: &[(f64, f64)], area: Rect) -> Vec<Rect> {
    const GAP: f64 = 40.0;
    let n = sizes.len();
    let row_of = |rows: usize| -> Vec<std::ops::Range<usize>> { (0..rows).map(|r| r * n / rows..(r + 1) * n / rows).collect() };
    let fits = |rows: &[std::ops::Range<usize>]| -> f64 {
        let tall: f64 = rows.iter().map(|r| sizes[r.clone()].iter().map(|s| s.1).fold(1.0, f64::max)).sum();
        let mut s = (area.size.h - rows.len() as f64 * (NAME + GAP / 2.0)) / tall;
        for r in rows { s = s.min((area.size.w - (r.len() as f64 - 1.0) * GAP) / sizes[r.clone()].iter().map(|s| s.0).sum::<f64>().max(1.0)); }
        s.clamp(0.02, 0.9)
    };
    let mut best = row_of(1);
    for rows in 2..=n { let r = row_of(rows); if fits(&r) > fits(&best) { best = r; } }
    let s = fits(&best);
    let high = |r: &std::ops::Range<usize>| sizes[r.clone()].iter().map(|x| x.1 * s).fold(0.0, f64::max);
    let all: f64 = best.iter().map(|r| high(r) + NAME + GAP / 2.0).sum();
    let mut y = area.loc.y + (area.size.h - all).max(0.0) / 2.0;
    let mut out = Vec::with_capacity(n);
    for r in &best {
        let wide: f64 = sizes[r.clone()].iter().map(|x| x.0 * s).sum::<f64>() + (r.len() as f64 - 1.0) * GAP;
        let mut x = area.loc.x + (area.size.w - wide) / 2.0;
        for size in &sizes[r.clone()] {
            out.push(Rectangle::new((x, y + NAME).into(), (size.0 * s, size.1 * s).into()));
            x += size.0 * s + GAP;
        }
        y += high(r) + NAME + GAP / 2.0;
    }
    out
}

/// The desktops in the middle at the top, and the one for a new one.
fn cards(n: usize, wide: f64) -> (Vec<Rect>, Option<Rect>) {
    let more = n < MOST;
    let w = (CARD.0).min((wide - 60.0) / (n as f64 + 0.6) - 18.0).max(40.0);
    let h = w * CARD.1 / CARD.0;
    let all = n as f64 * (w + 18.0) + if more { NEW } else { -18.0 };
    let x = (wide - all) / 2.0;
    let v = (0..n).map(|i| Rectangle::new((x + i as f64 * (w + 18.0), TOP).into(), (w, h).into())).collect();
    (v, more.then(|| Rectangle::new((x + n as f64 * (w + 18.0), TOP).into(), (NEW, h).into())))
}

fn between(a: Rect, b: Rect, t: f64) -> Rect {
    Rectangle::new((a.loc.x + (b.loc.x - a.loc.x) * t, a.loc.y + (b.loc.y - a.loc.y) * t).into(), (a.size.w + (b.size.w - a.size.w) * t, a.size.h + (b.size.h - a.size.h) * t).into())
}

fn cross(r: Rect) -> Rect { Rectangle::new((r.loc.x + r.size.w - 28.0, r.loc.y - NAME + 2.0).into(), (28.0, 28.0).into()) }

impl Brackhorn {
    pub fn overview_on(&self) -> bool { self.overview.on }

    pub fn overview_moving(&self) -> bool { self.overview.since.is_some() }

    /// 0 is the desktop as it is, 1 is every window in its place. None when there's nothing of it to draw.
    pub fn overview_at(&mut self) -> Option<f64> {
        let o = &mut self.overview;
        if !o.on && o.since.is_none() { return None }
        let t = o.since.map_or(1.0, |s| crate::ui::anim_t(s, TIME));
        if t >= 1.0 { o.since = None; if !o.on { o.pictures.clear(); return None } }
        let t = crate::ui::Curve::STANDARD.at(t);
        Some(if o.on { t } else { 1.0 - t })
    }

    pub fn overview_toggle(&mut self) {
        if self.overview.on { return self.overview_close() }
        if self.locked || self.greeter.is_some() || self.auth.is_some() { return }
        self.fly_close();
        self.ui.close_all();
        self.overview = Overview { on: true, since: Some(Instant::now()), at: self.focused_window(), ..Default::default() };
        self.ui.overview = true;
        self.ui.mark_dirty();
        self.queue_redraw_all();
    }

    pub fn overview_close(&mut self) {
        if !self.overview.on { return }
        self.overview.on = false;
        self.overview.since = Some(Instant::now());
        self.overview.drag = None;
        self.overview.hover = None;
        self.ui.overview = false;
        self.ui.mark_dirty();
        self.queue_redraw_all();
    }

    /// The windows of this desktop on one screen, where each is now and where it goes.
    fn overview_windows(&self, output: &Output) -> Vec<(Window, Rect, Rect)> {
        let Some(geo) = self.output_geometry(output) else { return Vec::new() };
        let mut v: Vec<(Window, Rect)> = self.space().elements().filter(|w| is_managed(w) && !crate::screenshot::is_tool(w) && self.output_for_window(w).as_ref() == Some(output))
            .filter_map(|w| Some((w.clone(), Rectangle::new(self.space().element_location(w)?, w.geometry().size).to_f64()))).collect();
        for (ws, w) in &self.minimized {
            let at = crate::state::wstate(w).minimized_loc.get().unwrap_or(geo.loc);
            let here = self.outputs.iter().find(|o| self.output_geometry(o).is_some_and(|g| g.contains(at))).or(self.outputs.first());
            if *ws == self.active_ws && here == Some(output) { v.push((w.clone(), Rectangle::new(at, w.geometry().size).to_f64())); }
        }
        v.retain(|(_, r)| r.size.w > 0.0 && r.size.h > 0.0);
        // Left ones left, so each goes about where it's looked for.
        v.sort_by(|a, b| (a.1.loc.x + a.1.size.w / 2.0).total_cmp(&(b.1.loc.x + b.1.size.w / 2.0)));
        let area = self.work_area(output).to_f64();
        let top = geo.loc.y as f64 + BELOW - NAME;
        let area = Rectangle::new((area.loc.x + 50.0, top).into(), Size::from(((area.size.w - 100.0).max(100.0), (area.loc.y + area.size.h - top - 16.0).max(100.0))));
        let to = arrange(&v.iter().map(|(_, r)| (r.size.w, r.size.h)).collect::<Vec<_>>(), area);
        v.into_iter().zip(to).map(|((w, r), t)| (w, r, t)).collect()
    }

    fn overview_spot(&self, pos: Point<f64, Logical>) -> Spot {
        let Some(output) = self.output_under(pos) else { return Spot::Nothing };
        let Some(geo) = self.output_geometry(&output) else { return Spot::Nothing };
        let (v, new) = cards(self.workspaces.len(), geo.size.w as f64);
        let p = pos - geo.loc.to_f64();
        if let Some(i) = v.iter().position(|r| r.contains(p)) { return Spot::Desktop(i) }
        if new.is_some_and(|r| r.contains(p)) { return Spot::New }
        for (w, _, r) in self.overview_windows(&output) {
            if cross(r).contains(pos) { return Spot::Close(w) }
            if Rectangle::new((r.loc.x, r.loc.y - NAME).into(), (r.size.w, r.size.h + NAME).into()).contains(pos) { return Spot::Window(w) }
        }
        Spot::Nothing
    }

    pub fn overview_moved(&mut self, pos: Point<f64, Logical>) {
        if !self.overview.on { return }
        if let Some(d) = &mut self.overview.drag && matches!(d.spot, Spot::Window(_)) && (pos - d.from).x.hypot((pos - d.from).y) > 8.0 { d.moved = true; }
        let hover = Some(self.overview_spot(pos));
        let moving = self.overview.drag.as_ref().is_some_and(|d| d.moved);
        if hover == self.overview.hover && !moving { return }
        if let Some(Spot::Window(w) | Spot::Close(w)) = &hover && !moving { self.overview.at = Some(w.clone()); }
        self.overview.hover = hover;
        self.queue_redraw_all();
    }

    pub fn overview_pressed(&mut self) {
        let pos = self.pointer.current_location();
        self.overview.drag = Some(Drag { spot: self.overview_spot(pos), from: pos, moved: false });
    }

    pub fn overview_released(&mut self) {
        let Some(d) = self.overview.drag.take() else { return };
        let now = self.overview_spot(self.pointer.current_location());
        self.queue_redraw_all();
        if d.moved {
            let Spot::Window(w) = d.spot else { return };
            let to = match now { Spot::Desktop(i) => i, Spot::New => self.add_desktop(), _ => return };
            // (one that was put away comes out again on the desktop it's put on)
            if self.minimized.iter().any(|(_, m)| *m == w) { self.unminimize_window(&w); }
            self.move_window_to_workspace(&w, to);
            self.overview.at = None;
            return;
        }
        if now != d.spot { return }
        match now {
            Spot::Window(w) => { self.overview_close(); self.activate_window(&w); }
            Spot::Close(w) => self.close_window(&w),
            Spot::Desktop(i) => {
                self.overview_close();
                // (the desktops slide: the windows needn't go back first)
                if i != self.active_ws { self.overview.since = None; self.overview.pictures.clear(); self.switch_workspace(i); }
            }
            Spot::New => { self.add_desktop(); }
            Spot::Nothing => self.overview_close(),
        }
    }

    fn add_desktop(&mut self) -> usize {
        if self.workspaces.len() < MOST {
            let mut space = Space::default();
            for o in self.outputs.clone() { if let Some(g) = self.output_geometry(&o) { space.map_output(&o, g.loc); } }
            self.workspaces.push(space);
        }
        self.ui.mark_dirty();
        self.queue_redraw_all();
        self.workspaces.len() - 1
    }

    /// A key while it's open. True when it was meant for it.
    pub fn overview_key(&mut self, sym: Keysym, plain: bool, down: bool) -> bool {
        if !self.overview.on || self.locked || self.auth.is_some() || !down || !plain { return false }
        let output = self.overview.at.as_ref().and_then(|w| self.output_for_window(w)).or_else(|| self.output_under(self.pointer.current_location()));
        let all = output.map(|o| self.overview_windows(&o)).unwrap_or_default();
        let at = self.overview.at.as_ref().and_then(|w| all.iter().position(|x| x.0 == *w));
        let to = match sym {
            Keysym::Escape => { self.overview_close(); return true }
            Keysym::Return | Keysym::KP_Enter => { if let Some(w) = at.map(|i| all[i].0.clone()) { self.overview_close(); self.activate_window(&w); } return true }
            Keysym::Delete => { if let Some(i) = at { self.close_window(&all[i].0); } return true }
            Keysym::Left => at.map_or(0, |i| i.saturating_sub(1)),
            Keysym::Right | Keysym::Tab => at.map_or(0, |i| if i + 1 < all.len() { i + 1 } else if sym == Keysym::Tab { 0 } else { i }),
            Keysym::Up | Keysym::Down => {
                let Some(i) = at else { return true };
                let (r, down) = (all[i].2, sym == Keysym::Down);
                let mid = |r: Rect| (r.loc.x + r.size.w / 2.0, r.loc.y);
                all.iter().enumerate().filter(|(_, x)| if down { x.2.loc.y > r.loc.y + 1.0 } else { x.2.loc.y < r.loc.y - 1.0 })
                    .min_by(|(_, a), (_, b)| { let far = |x: Rect| (mid(x).1 - mid(r).1).abs() * 10.0 + (mid(x).0 - mid(r).0).abs(); far(a.2).total_cmp(&far(b.2)) }).map_or(i, |x| x.0)
            }
            _ => return false,
        };
        self.overview.at = all.get(to).map(|x| x.0.clone());
        self.queue_redraw_all();
        true
    }

    /// All of it on one screen, front to back; the wallpaper goes behind.
    pub fn overview_elements(&mut self, output: &Output, t: f64, hdr: Option<&crate::color::OutputColor>, out: &mut Vec<BrackhornElement>) {
        let Some(geo) = self.output_geometry(output) else { return };
        let scale = Scale::from(output.current_scale().fractional_scale());
        let s = scale.x as f32;
        let (origin, p) = (geo.loc.to_f64(), self.ui.palette.clone());
        let windows = self.overview_windows(output);
        if self.overview.at.as_ref().is_some_and(|w| !w.alive_here(self)) { self.overview.at = None; }
        let drag = self.overview.drag.as_ref().filter(|d| d.moved).and_then(|d| Some((match &d.spot { Spot::Window(w) => w.clone(), _ => return None }, self.pointer.current_location() - d.from)));
        let radius = self.theme.radius;
        let high = geo.size.to_f64().to_physical(scale).to_i32_round::<i32>().h;
        let mut put: Vec<(String, Rect, f32)> = Vec::new();

        // The desktops, with where each one's windows are.
        let (desks, new) = cards(self.workspaces.len(), geo.size.w as f64);
        for (i, r) in desks.iter().enumerate() {
            let boxes: Vec<(f32, f32, f32, f32)> = self.workspaces[i].elements().filter(|w| is_managed(w)).filter_map(|w| {
                let (l, z) = (self.workspaces[i].element_location(w)?, w.geometry().size);
                let k = |v: i32, of: i32, to: f64| (v as f64 / of.max(1) as f64 * to) as f32;
                let (x, y) = (k(l.x - geo.loc.x, geo.size.w, r.size.w), k(l.y - geo.loc.y, geo.size.h, r.size.h));
                let (w, h) = (k(z.w, geo.size.w, r.size.w), k(z.h, geo.size.h, r.size.h));
                (x + w > 0.0 && y + h > 0.0 && x < r.size.w as f32 && y < r.size.h as f32).then(|| { let (x, y) = (x.max(5.0), y.max(5.0)); (x, y, w.min(r.size.w as f32 - 5.0 - x).max(4.0), h.min(r.size.h as f32 - 5.0 - y).max(4.0)) })
            }).collect();
            let lit = self.overview.hover == Some(Spot::Desktop(i));
            let on = i == self.active_ws || (lit && drag.is_some());
            let key = format!("desk {i} {on} {lit} {s} {boxes:?} {} {}", r.size.w, p.primary.hex());
            if !self.overview.pictures.contains_key(&key) {
                let (w, h) = (r.size.w as f32, r.size.h as f32);
                let mut c = Canvas::new(w + 8.0, h + 34.0, s);
                c.rounded_rect(4.0, 4.0, w, h, 10.0, p.surface_container.layer(p.primary, 0.22));
                if lit { c.rounded_rect(4.0, 4.0, w, h, 10.0, p.on_surface.with_alpha(0.08)); }
                for b in &boxes { c.rounded_rect(4.0 + b.0, 4.0 + b.1, b.2, b.3, 3.0, p.on_surface.with_alpha(0.32)); }
                if on { c.rounded_rect_outline(2.5, 2.5, w + 3.0, h + 3.0, 11.0, 2.5, p.primary); } else { c.rounded_rect_outline(4.0, 4.0, w, h, 10.0, 1.0, p.on_surface.with_alpha(0.25)); }
                c.text(&self.ui.fonts, &format!("Desktop {}", i + 1), 4.0 + w / 2.0, h + 20.0, 13.0, Weight::Medium, Align::Center, WHITE);
                self.overview.keep(&format!("desk {i} "), &key, &c);
            }
            put.push((key, Rectangle::new((r.loc.x - 4.0, r.loc.y - 4.0).into(), (r.size.w + 8.0, r.size.h + 34.0).into()), 1.0));
        }
        if let Some(r) = new {
            let lit = self.overview.hover == Some(Spot::New);
            let key = format!("new {lit} {s} {} {}", r.size.h, p.surface.hex());
            if !self.overview.pictures.contains_key(&key) {
                let (w, h) = (r.size.w as f32, r.size.h as f32);
                let mut c = Canvas::new(w, h + 30.0, s);
                c.rounded_rect(0.0, 0.0, w, h, 10.0, p.surface_container.with_alpha(if lit { 0.95 } else { 0.7 }));
                c.symbol(Symbol::Plus, w / 2.0, h / 2.0, 22.0, p.on_surface);
                c.text(&self.ui.fonts, "New", w / 2.0, h + 16.0, 13.0, Weight::Medium, Align::Center, WHITE);
                self.overview.keep("new ", &key, &c);
            }
            put.push((key, Rectangle::new(r.loc, (r.size.w, r.size.h + 30.0).into()), 1.0));
        }

        // Each window's name, and the ring on the one that's chosen.
        for (n, (w, _, r)) in windows.iter().enumerate() {
            if drag.as_ref().is_some_and(|d| d.0 == *w) { continue }
            let chosen = self.overview.at.as_ref() == Some(w);
            let on_cross = self.overview.hover == Some(Spot::Close(w.clone()));
            let title = window_title(w);
            let key = format!("name {n} {title} {chosen} {on_cross} {s} {}", r.size.w);
            if !self.overview.pictures.contains_key(&key) {
                let wide = (r.size.w as f32).max(60.0);
                let icon = self.ui.icon_for_app_id(&window_app_id(w)).and_then(|n| self.ui.icons.get(&n, (18.0 * s).round() as u32).cloned());
                let mut c = Canvas::new(wide, NAME as f32, s);
                if let Some(i) = &icon { c.image(i, 3.0, 7.0, 18.0, 18.0, 1.0); }
                let x = if icon.is_some() { 30.0 } else { 3.0 };
                let words = Canvas::ellipsize(&self.ui.fonts, &title, 13.5, Weight::Medium, (wide - x - 34.0).max(10.0));
                c.text(&self.ui.fonts, &words, x, 16.0, 13.5, Weight::Medium, Align::Start, WHITE);
                if chosen {
                    if on_cross { c.circle(wide - 14.0, 16.0, 13.0, Color::rgba(0.82, 0.2, 0.22, 1.0)); }
                    c.symbol(Symbol::Close, wide - 14.0, 16.0, 13.0, WHITE);
                }
                self.overview.keep(&format!("name {n} "), &key, &c);
            }
            put.push((key, Rectangle::new((r.loc.x - origin.x, r.loc.y - NAME - origin.y).into(), (r.size.w.max(60.0), NAME).into()), 1.0));
            if chosen {
                let key = format!("ring {s} {:?} {}", r.size.to_i32_round::<i32>(), p.primary.hex());
                if !self.overview.pictures.contains_key(&key) {
                    let mut c = Canvas::new(r.size.w as f32 + 8.0, r.size.h as f32 + 8.0, s);
                    c.rounded_rect_outline(1.5, 1.5, r.size.w as f32 + 5.0, r.size.h as f32 + 5.0, 9.0, 3.0, p.primary);
                    self.overview.keep("ring ", &key, &c);
                }
                put.push((key, Rectangle::new((r.loc.x - 4.0 - origin.x, r.loc.y - 4.0 - origin.y).into(), (r.size.w + 8.0, r.size.h + 8.0).into()), 1.0));
            }
        }

        let mut small: Vec<BrackhornElement> = Vec::new();
        let focused = self.focused_window();
        let renderer = self.backend.renderer();
        // The one being dragged in front of all, then the one in use, so nothing jumps as they come and go.
        let mut order: Vec<&(Window, Rect, Rect)> = windows.iter().collect();
        order.sort_by_key(|(w, ..)| (drag.as_ref().is_none_or(|d| d.0 != *w), focused.as_ref() != Some(w)));
        for (w, from, to) in order {
            let mut shown = between(*from, *to, t);
            let mut alpha = if self.minimized.iter().any(|(_, m)| m == w) { t as f32 } else { 1.0 };
            if let Some((_, by)) = drag.as_ref().filter(|d| d.0 == *w) { shown.loc += *by; alpha = 0.85; }
            let at: Point<i32, Physical> = (from.loc - origin).to_physical(scale).to_i32_round();
            let content = Rectangle::new(at, from.size.to_physical(scale).to_i32_round());
            let loc: Point<i32, Physical> = (from.loc - w.geometry().loc.to_f64() - origin).to_physical(scale).to_i32_round();
            let mut v = Vec::new();
            window_elements(renderer, w, loc, scale, alpha, hdr, window_clip(w, content, radius, scale, high), &mut v);
            let strip = strip_id(w);
            let by: Point<i32, Physical> = (shown.loc - from.loc).to_physical(scale).to_i32_round();
            let k = Scale::from((shown.size.w / from.size.w, shown.size.h / from.size.h));
            small.extend(v.into_iter().filter(|e| strip.as_ref() != Some(e.id())).filter_map(crate::anim::to_inner)
                .map(|e| BrackhornElement::Small(RelocateRenderElement::from_element(RescaleRenderElement::from_element(e, at, k), by, Relocate::Relative))));
        }
        let mut over: Vec<BrackhornElement> = Vec::new();
        for (key, r, a) in put {
            let Some(b) = self.overview.pictures.get(&key) else { continue };
            if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(renderer, r.loc.to_physical(scale), b, Some(a * t as f32), None, Some(r.size.to_i32_round()), Kind::Unspecified) { over.push(BrackhornElement::Memory(e)); }
        }
        // What's dragged is over the desktops it can be put on.
        if drag.is_some() { out.append(&mut small); out.append(&mut over); } else { out.append(&mut over); out.append(&mut small); }
        let dim = self.overview.dim.get_or_insert_with(|| (Id::new(), 0, 0.0));
        let want = 0.62 * t as f32;
        if dim.2 != want { dim.1 += 1; dim.2 = want; }
        out.push(BrackhornElement::Solid(SolidColorRenderElement::new(dim.0.clone(), Rectangle::from_size(geo.size.to_f64().to_physical(scale).to_i32_round()), dim.1, [0.0, 0.0, 0.0, want], Kind::Unspecified)));
    }
}

impl Overview {
    /// One picture for each thing: the one from before goes.
    fn keep(&mut self, what: &str, key: &str, c: &Canvas) {
        self.pictures.retain(|k, _| !k.starts_with(what));
        self.pictures.insert(key.into(), MemoryRenderBuffer::from_slice(c.pixmap.data(), Fourcc::Abgr8888, c.physical_size(), 1, Transform::Normal, None));
    }
}

trait Here { fn alive_here(&self, state: &Brackhorn) -> bool; }

impl Here for Window {
    fn alive_here(&self, state: &Brackhorn) -> bool { state.workspace_of(self).is_some() || state.minimized.iter().any(|(_, w)| w == self) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_window_has_its_own_place_on_every_screen() {
        for (w, h) in [(1280.0, 600.0), (1920.0, 850.0), (800.0, 420.0), (3440.0, 1200.0), (1080.0, 1700.0)] {
            let area = Rectangle::new((50.0, 134.0).into(), (w, h).into());
            for n in 1..15usize {
                let sizes: Vec<_> = (0..n).map(|i| [(760.0, 560.0), (1280.0, 720.0), (420.0, 640.0), (1920.0, 1000.0)][i % 4]).collect();
                let v = arrange(&sizes, area);
                assert_eq!(v.len(), n);
                for (i, a) in v.iter().enumerate() {
                    assert!(a.loc.x >= area.loc.x - 0.5 && a.loc.x + a.size.w <= area.loc.x + w + 0.5 && a.loc.y - NAME >= area.loc.y - 0.5 && a.loc.y + a.size.h <= area.loc.y + h + 0.5, "{w} {n} {a:?}");
                    assert!((a.size.w / a.size.h - sizes[i].0 / sizes[i].1).abs() < 0.01);
                    for b in &v[i + 1..] { assert!(!a.overlaps(*b), "{w} {n}"); }
                }
            }
        }
        assert!(arrange(&[], Rectangle::from_size((100.0, 100.0).into())).is_empty());
    }

    #[test]
    fn the_desktops_fit_and_there_are_never_more_than_nine() {
        for wide in [800.0, 1280.0, 3840.0] {
            for n in 1..=MOST {
                let (v, new) = cards(n, wide);
                let last = new.unwrap_or(v[n - 1]);
                assert!(v[0].loc.x >= 0.0 && last.loc.x + last.size.w <= wide, "{wide} {n}");
                assert_eq!(new.is_some(), n < MOST);
            }
        }
    }
}
