//! A row of choices joined to one, where one of them is taken.

use crate::{Align, AppPalette, Canvas, Fonts, Weight};

const TEXT: f32 = 15.0;

/// How wide each is.
pub fn widths(f: &Fonts, names: &[&str]) -> Vec<f32> { names.iter().map(|n| (Canvas::text_width(f, n, TEXT, Weight::Medium) + 34.0).round()).collect() }

pub fn width(f: &Fonts, names: &[&str]) -> f32 { widths(f, names).iter().sum() }

/// Which one is at `x` of a row that begins at `left`.
pub fn at(f: &Fonts, names: &[&str], left: f32, x: f32) -> Option<usize> {
    let mut from = left;
    widths(f, names).into_iter().position(|w| { let here = x >= from && x < from + w; from += w; here })
}

/// `can` is false for a row that can't be changed now, which looks so.
#[allow(clippy::too_many_arguments)]
pub fn draw(c: &mut Canvas, f: &Fonts, p: &AppPalette, x: f32, y: f32, h: f32, names: &[&str], on: usize, hover: Option<usize>, can: bool) {
    let all = widths(f, names);
    let fade = if can { 1.0 } else { 0.45 };
    c.rounded_rect(x, y, all.iter().sum(), h, 10.0, p.surface_container_highest.with_alpha(fade));
    let mut left = x;
    for (i, (w, name)) in all.iter().zip(names).enumerate() {
        let (a, b) = (if i == 0 { 10.0 } else { 0.0 }, if i + 1 == all.len() { 10.0 } else { 0.0 });
        if i == on { c.corners_rect(left, y, *w, h, [a, b, b, a], p.primary_container.with_alpha(fade)); } else if hover == Some(i) && can { c.corners_rect(left, y, *w, h, [a, b, b, a], p.on_surface.with_alpha(0.08)); }
        c.text(f, name, left + w / 2.0, y + h / 2.0, TEXT, Weight::Medium, Align::Center, if i == on { p.on_primary_container } else { p.on_surface }.with_alpha(fade));
        left += w;
    }
}
