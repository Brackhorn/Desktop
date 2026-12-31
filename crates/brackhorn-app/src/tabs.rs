//! Tabs in the title bar. The app draws them on a surface of its own that begins exactly a title bar's height above its window; the desktop
//! shows it on the title bar and sends it only the clicks on the tabs themselves, so the rest still moves the window.

use crate::{AppPalette, Canvas, Fonts, SurfaceScale, Weight};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabHit { Tab(usize), Close(usize), New }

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

pub struct Tabs<'a> {
    pub names: &'a [String],
    pub on: usize,
    pub hover: Option<TabHit>,
    /// Draws what's in front of each name: the middle, how big, and the color of the name.
    pub icon: Option<fn(&mut Canvas, f32, f32, f32, crate::Color)>,
}

impl Tabs<'_> {
    pub fn draw(&self, c: &mut Canvas, f: &Fonts, p: &AppPalette, strip: f32) {
        c.rounded_rect(0.0, 0.0, strip, HEIGHT, 0.0, p.surface);
        let w = tab_width(strip, self.names.len());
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
    }
}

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
    pub fn draw(&mut self, tabs: &Tabs, f: &Fonts, p: &AppPalette, window: f32, factor: f64, use_abgr: bool, compositor: &CompositorState) {
        let width = strip_width(window).floor();
        self.scale.set_preferred(factor);
        let mut c = Canvas::new(width, HEIGHT, factor as f32);
        tabs.draw(&mut c, f, p, width);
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
            let n = tabs.names.len();
            region.add(0, 4, (tab_width(width, n) * n as f32 + PLUS).min(width) as i32, HEIGHT as i32 - 4);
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
}
