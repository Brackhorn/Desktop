//! The look like Windows 11's: the frosted backing it shares with Glass, and its bar. (Its start menu is in `launcher`, its quick panel in
//! `flyouts`.)

use std::sync::Arc;

use image::RgbaImage;
use resvg::tiny_skia::{ColorU8, Pixmap};
use smithay::utils::{Logical, Rectangle, Size};

use super::{Hit, Ui, UiInfo, bar::{upright, volume_symbol}, canvas::{Align, Canvas, Symbol, Weight}};
use crate::{config::{self, Edge}, start::Look, theme::Color, tray::NetworkLink};

/// The wallpaper, tiny and blurred: what shows through frosted glass. Kept with the wallpaper it was made from.
#[derive(Default)]
pub struct Frost { of: usize, small: Option<RgbaImage> }

fn frost_of(wallpaper: &RgbaImage) -> RgbaImage {
    let (w, h) = (96, (96 * wallpaper.height() / wallpaper.width().max(1)).clamp(16, 200));
    image::imageops::blur(&image::imageops::thumbnail(wallpaper, w, h), 2.4)
}

/// The part of it that's behind `r` of a screen that the wallpaper covers, one dot for every eight.
fn behind(small: &RgbaImage, r: (f32, f32, f32, f32), screen: (f32, f32)) -> Option<Pixmap> {
    let (iw, ih) = (small.width() as f32, small.height() as f32);
    let s = (screen.0 / iw).max(screen.1 / ih);
    let (left, top) = ((iw - screen.0 / s) / 2.0, (ih - screen.1 / s) / 2.0);
    let (w, h) = (((r.2 / 8.0).ceil() as u32).max(2), ((r.3 / 8.0).ceil() as u32).max(2));
    let mut out = Pixmap::new(w, h)?;
    for (i, to) in out.pixels_mut().iter_mut().enumerate() {
        let (px, py) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        let x = (left + (r.0 + px / w as f32 * r.2) / s - 0.5).clamp(0.0, iw - 1.001);
        let y = (top + (r.1 + py / h as f32 * r.3) / s - 0.5).clamp(0.0, ih - 1.001);
        let (x0, y0, fx, fy) = (x as u32, y as u32, x.fract(), y.fract());
        let at = |dx: u32, dy: u32| small.get_pixel((x0 + dx).min(small.width() - 1), (y0 + dy).min(small.height() - 1)).0;
        let (a, b, c, d) = (at(0, 0), at(1, 0), at(0, 1), at(1, 1));
        let mix = |n: usize| ((a[n] as f32 * (1.0 - fx) + b[n] as f32 * fx) * (1.0 - fy) + (c[n] as f32 * (1.0 - fx) + d[n] as f32 * fx) * fy).round() as u8;
        *to = ColorU8::from_rgba(mix(0), mix(1), mix(2), 255).premultiply();
    }
    Some(out)
}

const SEARCH: f32 = 200.0;
const GAP: f32 = 5.0;
const SLOT: f32 = 32.0;

impl Ui {
    /// The bar along the top or bottom in the look like Windows 11's. (Down a side it's Lumen's own.)
    pub fn eleven(&self) -> bool { self.start.look == Look::Eleven && !upright(self.edge) }

    pub fn set_frost(&mut self, wallpaper: Option<&Arc<RgbaImage>>) {
        let of = wallpaper.map_or(0, |w| Arc::as_ptr(w) as usize);
        if of == self.frost.of && (of == 0 || self.frost.small.is_some()) { return; }
        self.wallpaper = wallpaper.cloned();
        self.frost = Frost { of, small: None };
    }

    /// Frosted glass: the wallpaper behind it, blurred, under `tint`. What windows are there doesn't show, so they don't shine through the words.
    pub(super) fn frosted(&mut self, c: &mut Canvas, r: (f32, f32, f32, f32), round: f32, at: (f32, f32), screen: Size<i32, Logical>, tint: Color) {
        if self.frost.small.is_none() && let Some(w) = self.wallpaper.take() { self.frost.small = Some(frost_of(&w)); }
        let on = (r.0 + at.0, r.1 + at.1, r.2, r.3);
        match self.frost.small.as_ref().and_then(|s| behind(s, on, (screen.w as f32, screen.h as f32))) {
            Some(p) => { c.image_cover(&p, r.0, r.1, r.2, r.3, round); c.rounded_rect(r.0, r.1, r.2, r.3, round, tint); }
            None => c.rounded_rect(r.0, r.1, r.2, r.3, round, tint.with_alpha(1.0)),
        }
    }

    /// How much room one app has on it, and how big its button and its picture are.
    fn one(&self) -> (f32, f32, f32) { match self.bar_is.size { config::Size::Small => (42.0, 38.0, 24.0), config::Size::Normal => (51.0, 46.0, 30.0), config::Size::Big => (59.0, 54.0, 36.0) } }

    pub(super) fn eleven_hits(&mut self, size: (i32, i32), info: &UiInfo) -> Vec<(Rectangle<i32, Logical>, Hit)> {
        let long = size.0 as f32;
        let r = |x: f32, w: f32| Rectangle::new((x.round() as i32, 0).into(), (w.round().max(1.0) as i32, size.1).into());
        let wide = |t: &str| Canvas::text_width(&self.fonts, &t.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect::<String>(), 13.0, Weight::Regular);
        let mut hits = Vec::new();
        // From the far end inwards.
        let mut right = long - 8.0;
        if self.bar_is.bell { right -= 34.0; hits.push((r(right, 34.0), Hit::Bell)); }
        let clock = wide(&self.clock_date()).max(wide(&self.clock_time())).ceil() + 18.0;
        right -= clock;
        hits.push((r(right, clock), Hit::Clock));
        let quick = SLOT * if self.battery.is_some() { 3.0 } else { 2.0 } + 12.0;
        right -= quick + 2.0;
        hits.push((r(right, quick), Hit::Quick));
        if self.touched || self.bar_is.keyboard { right -= SLOT; hits.push((r(right, SLOT), Hit::Keyboard)); }
        if self.tray_icons(40).iter().any(Option::is_some) { right -= SLOT; hits.push((r(right, SLOT), Hit::TrayMore)); }
        // The middle: as near the middle of the screen as what's beside it lets it.
        let (each, ..) = self.one();
        let items = self.bar_items(info);
        let search = if !self.bar_is.search { 0.0 } else if long < 1000.0 { each } else { SEARCH + GAP };
        let sky = if self.sky.is_some() && long >= 1100.0 { 190.0 } else { 0.0 };
        let fits = (((right - 10.0 - sky - each - search) / each).floor().max(0.0) as usize).min(items.len());
        let all = each + search + each * fits as f32;
        let mut x = ((long - all) / 2.0).min(right - 10.0 - all).max(sky).floor();
        if sky > 0.0 { hits.push((r(8.0, sky - 16.0), Hit::Sky)); }
        hits.push((r(x, each), Hit::LauncherButton));
        x += each;
        if search > 0.0 { hits.push((r(x, search), Hit::Search)); x += search; }
        for item in items.into_iter().take(fits) { hits.push((r(x, each), item.hit)); x += each; }
        hits
    }

    pub(super) fn draw_eleven_bar(&mut self, size: (i32, i32), screen: Size<i32, Logical>, scale: f32, info: &UiInfo) -> Canvas {
        let (w, h) = (size.0 as f32, size.1 as f32);
        let mut hits = self.eleven_hits(size, info);
        let items = self.bar_items(info);
        self.looked_at(&items);
        let held = self.held_at(&items);
        if let Some((held, _)) = &held && let Some(i) = hits.iter().position(|x| x.1 == *held) { let it = hits.remove(i); hits.push(it); }
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        let mut c = Canvas::new(w, h, scale);
        let top = if self.edge == Edge::Top { 0.0 } else { screen.h as f32 - h };
        self.frosted(&mut c, (0.0, 0.0, w, h), 0.0, (0.0, top), screen, p.surface_container_lowest.with_alpha(0.86));
        c.rounded_rect(0.0, if self.edge == Edge::Top { h - 1.0 } else { 0.0 }, w, 1.0, 0.0, p.on_surface.with_alpha(0.1));
        let (_, button, pic) = self.one();
        let cy = h / 2.0;
        for (rect, hit) in &hits {
            let (mut x, rw) = (rect.loc.x as f32, rect.size.w as f32);
            let lifted = held.as_ref().filter(|a| a.0 == *hit).map(|a| a.1);
            if let Some(at) = lifted { x = (at - rw / 2.0).clamp(0.0, w - rw); }
            let over = self.hover.as_ref() == Some(hit);
            let mid = x + rw / 2.0;
            let lit = |c: &mut Canvas, x: f32, w: f32, tall: f32, on: bool| {
                let alpha = match (on, over) { (true, true) => 0.15, (true, false) => 0.11, (false, true) => 0.08, _ => return };
                c.rounded_rect(x, cy - tall / 2.0, w, tall, 8.0, p.on_surface.with_alpha(alpha));
                if on { c.rounded_rect_outline(x, cy - tall / 2.0, w, tall, 8.0, 1.0, p.on_surface.with_alpha(0.07)); }
            };
            match hit {
                Hit::Sky => if let Some(sky) = self.sky.clone() {
                    lit(&mut c, x, rw, h - 10.0, false);
                    super::launcher::draw_sky(&mut c, x + 25.0, cy, 15.0, &sky, &p);
                    c.text(&fonts, &sky.temp, x + 51.0, cy - 8.5, 13.0, Weight::Regular, Align::Start, p.on_surface);
                    c.text(&fonts, &Canvas::ellipsize(&fonts, &sky.said, 13.0, Weight::Regular, rw - 58.0), x + 51.0, cy + 9.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
                },
                Hit::LauncherButton => {
                    lit(&mut c, mid - button / 2.0, button, button, self.launcher.is_open());
                    c.symbol(Symbol::Start, mid, cy, pic + 2.0, p.primary_container);
                }
                Hit::Search if rw < 100.0 => { lit(&mut c, mid - button / 2.0, button, button, false); c.symbol(Symbol::Search, mid, cy, 19.0, p.on_surface); }
                Hit::Search => {
                    let (sw, tall) = (rw - GAP, 38.0_f32.min(h - 8.0));
                    c.rounded_rect(x, cy - tall / 2.0, sw, tall, tall / 2.0, p.surface_container_high.layer(p.on_surface, if over { 0.06 } else { 0.0 }));
                    c.rounded_rect_outline(x, cy - tall / 2.0, sw, tall, tall / 2.0, 1.0, p.on_surface.with_alpha(0.1));
                    c.symbol(Symbol::Search, x + 23.0, cy, 16.0, p.on_surface_variant);
                    let typed = self.launcher.is_open() && !self.launcher.query.is_empty();
                    let words = Canvas::ellipsize(&fonts, if typed { &self.launcher.query } else { "Search" }, 14.0, Weight::Regular, sw - 54.0);
                    c.text(&fonts, &words, x + 41.0, cy, 14.0, Weight::Regular, Align::Start, if typed { p.on_surface } else { p.on_surface_variant });
                }
                Hit::Task(_) | Hit::Pinned(_) => {
                    let Some(item) = items.iter().find(|i| &i.hit == hit) else { continue };
                    let (number, far) = self.badge(item, info);
                    lit(&mut c, mid - button / 2.0, button, button, item.focused || lifted.is_some());
                    let px = (pic * scale).round() as u32;
                    let name = self.icon_for_app_id(&item.app_id).or_else(|| item.app.and_then(|a| self.apps[a].icon.clone()));
                    let icon = name.and_then(|n| self.icons.get(&n, px).cloned()).or_else(|| self.icons.get("application-x-executable", px).cloned());
                    let (ix, iy) = (mid - pic / 2.0, cy - pic / 2.0 - 1.0);
                    match icon { Some(i) => c.image(&i, ix, iy, pic, pic, if item.all_minimized { 0.6 } else { 1.0 }), None => c.rounded_rect(ix, iy, pic, pic, 7.0, p.tertiary_container) }
                    let foot = cy + button / 2.0 - 4.0;
                    if let Some(at) = far {
                        let bw = button - 12.0;
                        c.rounded_rect(mid - bw / 2.0, foot, bw, 3.0, 1.5, p.on_surface.with_alpha(0.25));
                        c.rounded_rect(mid - bw / 2.0, foot, (bw * at).max(3.0), 3.0, 1.5, Color::from_u8(0x6f, 0xd4, 0x9a));
                    } else if !item.windows.is_empty() && lifted.is_none() {
                        // A short line when it's the one in front, a dot when it only runs.
                        let long = if item.focused { 18.0 } else { 7.0 };
                        c.rounded_rect(mid - long / 2.0, foot, long, 3.0, 1.5, if item.focused { p.primary } else { p.on_surface.with_alpha(0.6) });
                    }
                    if let Some(n) = &number {
                        let bw = (Canvas::text_width(&fonts, n, 10.5, Weight::Medium) + 8.0).max(16.0);
                        let (bx, by) = ((ix + pic - 7.0).min(x + rw - bw), (iy - 5.0).max(1.0));
                        c.rounded_rect(bx, by, bw, 16.0, 8.0, p.primary_container);
                        c.text(&fonts, n, bx + bw / 2.0, by + 8.0, 10.5, Weight::Medium, Align::Center, p.on_primary_container);
                    }
                }
                Hit::TrayMore => {
                    lit(&mut c, x, rw, 38.0, false);
                    let d = 4.5;
                    c.line(mid - d, cy + d / 2.0, mid, cy - d / 2.0, 1.7, p.on_surface);
                    c.line(mid, cy - d / 2.0, mid + d, cy + d / 2.0, 1.7, p.on_surface);
                }
                Hit::Keyboard => { lit(&mut c, x, rw, 38.0, false); c.symbol(Symbol::Keyboard, mid, cy, 19.0, p.on_surface); }
                Hit::Quick => {
                    lit(&mut c, x, rw, 38.0, true);
                    let (net, ink) = match self.network { NetworkLink::Wifi => (Symbol::Wifi, 1.0), NetworkLink::Ethernet => (Symbol::Ethernet, 1.0), NetworkLink::None => (Symbol::Wifi, 0.4) };
                    c.symbol(net, x + 6.0 + SLOT / 2.0, cy, 18.0, p.on_surface.with_alpha(ink));
                    c.symbol(volume_symbol(self.volume), x + 6.0 + SLOT * 1.5, cy, 18.0, p.on_surface);
                    if let Some((level, charging)) = self.battery { c.symbol(Symbol::Battery(level, charging), x + 6.0 + SLOT * 2.5, cy, 21.0, p.on_surface); }
                }
                Hit::Clock => {
                    lit(&mut c, x, rw, h - 12.0, false);
                    c.text(&fonts, &self.clock_time(), x + rw - 9.0, cy - 8.5, 13.0, Weight::Regular, Align::End, p.on_surface);
                    c.text(&fonts, &self.clock_date(), x + rw - 9.0, cy + 9.0, 13.0, Weight::Regular, Align::End, p.on_surface);
                }
                Hit::Bell => {
                    lit(&mut c, x, rw, 38.0, false);
                    c.symbol(Symbol::Bell, mid, cy, 18.0, p.on_surface);
                    if !self.notes.is_empty() && !self.notes_seen { c.circle(mid + 6.0, cy - 6.0, 4.0, p.primary); }
                }
                _ => {}
            }
        }
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_shows_through_is_what_is_behind() {
        // Red at the left, blue at the right.
        let paper = RgbaImage::from_fn(1600, 900, |x, _| image::Rgba(if x < 800 { [255, 0, 0, 255] } else { [0, 0, 255, 255] }));
        let small = frost_of(&paper);
        let at = |x: f32| { let p = behind(&small, (x, 100.0, 160.0, 160.0), (1920.0, 1080.0)).unwrap(); p.pixel(p.width() / 2, p.height() / 2).unwrap() };
        assert!(at(100.0).red() > 230 && at(1600.0).blue() > 230);
        let middle = at(880.0);
        assert!(middle.red() > 80 && middle.blue() > 80, "blurred where they meet: {middle:?}");
    }

    #[test]
    fn the_bar_fits_every_screen() {
        let config = config::Config::default();
        let seed = Color::from_u8(0, 120, 215);
        let mut ui = Ui::new(&config, &crate::theme::Theme { palette: crate::theme::Palette::windows(seed, false), seed, dark: true, radius: 12.0, wallpaper: None });
        ui.start.look = Look::Eleven;
        assert!(ui.eleven());
        ui.sky = Some(crate::start::Weather { temp: "38°".into(), said: "Clear tonight".into(), code: 0, day: false });
        ui.taskbar_pins = ui.apps.iter().take(14).map(|a| a.id.clone()).collect();
        let info = UiInfo { workspaces: 1, active_ws: 0, occupied: vec![], tasks: vec![], hdr: None, vrr: None, fullscreen: false, bar: true, settings: None };
        for long in [640, 1280, 1920, 3840] {
            let mut all = ui.eleven_hits((long, 56), &info);
            all.sort_by_key(|h| h.0.loc.x);
            assert!(all.iter().any(|h| h.1 == Hit::LauncherButton) && all.iter().any(|h| h.1 == Hit::Quick));
            for pair in all.windows(2) { assert!(pair[0].0.loc.x + pair[0].0.size.w <= pair[1].0.loc.x + 1, "{:?} lies on {:?} at {long}", pair[0].1, pair[1].1); }
            assert!(all[0].0.loc.x >= 0 && all.last().is_some_and(|h| h.0.loc.x + h.0.size.w <= long), "{long}");
        }
        ui.edge = Edge::Left;
        assert!(!ui.eleven(), "down a side it's Lumen's");
    }
}
