//! The magnifier: what's around the pointer, bigger, on a sheet of its own or over the whole screen. The scene is drawn once as always, and
//! that picture of it is what's shown bigger, so everything on the screen can be looked at, moving things too.

use brackhorn_ui::canvas::{Align, Canvas, Symbol, Weight};
use smithay::{
    backend::{
        allocator::Fourcc,
        input::ButtonState,
        renderer::{Bind, Offscreen, Renderer, damage::OutputDamageTracker,
            element::{Id, Kind, memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement}, texture::TextureRenderElement}, gles::GlesTexture},
    },
    output::Output,
    utils::{Logical, Physical, Point, Rectangle, Scale, Size, Transform},
};

use crate::{render::{BrackhornElement, SceneResult}, state::Brackhorn};

const STEPS: [f64; 8] = [1.5, 2.0, 2.5, 3.0, 4.0, 5.0, 6.0, 8.0];
const LENS: (f64, f64) = (522.0, 342.0);
const BAR: (f64, f64) = (522.0, 62.0);
const GAP: f64 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq)]
enum On { Less, More, Whole, Off, Bar }

pub struct Magnifier {
    on: bool,
    step: usize,
    whole: bool,
    hover: Option<On>,
    /// Moved from its first place by this much; and where it's held.
    moved: Point<f64, Logical>,
    held: Option<Point<f64, Logical>>,
    picture: Option<GlesTexture>,
    bar: Option<(String, MemoryRenderBuffer)>,
    ring: Option<(String, MemoryRenderBuffer)>,
}

impl Default for Magnifier {
    fn default() -> Self { Magnifier { on: false, step: 2, whole: false, hover: None, moved: Point::default(), held: None, picture: None, bar: None, ring: None } }
}

/// The part of the screen that's shown `zoom` times as big in a place of `shown` size, with the pointer in its middle, never past the edges.
fn part(at: Point<f64, Logical>, screen: Size<f64, Logical>, shown: Size<f64, Logical>, zoom: f64) -> Rectangle<f64, Logical> {
    let size: Size<f64, Logical> = ((shown.w / zoom).min(screen.w), (shown.h / zoom).min(screen.h)).into();
    Rectangle::new(((at.x - size.w / 2.0).clamp(0.0, screen.w - size.w), (at.y - size.h / 2.0).clamp(0.0, screen.h - size.h)).into(), size)
}

/// Over the whole screen the pointer stays where the hand is: at the left edge the left of it is seen, at the right the right.
fn whole(at: Point<f64, Logical>, screen: Size<f64, Logical>, zoom: f64) -> Rectangle<f64, Logical> {
    let k = 1.0 - 1.0 / zoom;
    Rectangle::new((at.x.clamp(0.0, screen.w) * k, at.y.clamp(0.0, screen.h) * k).into(), (screen.w / zoom, screen.h / zoom).into())
}

fn spots() -> [(On, f32, f32); 4] { [(On::Less, 208.0, 50.0), (On::More, 272.0, 50.0), (On::Whole, 336.0, 140.0), (On::Off, 480.0, 36.0)] }

impl Brackhorn {
    pub fn magnifier_zoom(&mut self, by: i32) {
        let m = &mut self.magnifier;
        if !m.on { if by > 0 { *m = Magnifier { on: true, step: m.step, whole: m.whole, ..Default::default() }; } }
        else if by < 0 && m.step == 0 { return self.magnifier_off() }
        else { m.step = (m.step as i32 + by).clamp(0, STEPS.len() as i32 - 1) as usize; }
        self.queue_redraw_all();
    }

    pub fn magnifier_off(&mut self) {
        let m = &self.magnifier;
        self.magnifier = Magnifier { step: m.step, whole: m.whole, ..Default::default() };
        self.queue_redraw_all();
    }

    fn magnifier_output(&self) -> Option<Output> { self.output_under(self.pointer.current_location()).filter(|_| self.magnifier.on) }

    /// Where the lens is, and the bar under it, on its screen.
    fn magnifier_places(&self, output: &Output) -> Option<(Rectangle<f64, Logical>, Rectangle<f64, Logical>)> {
        let geo = self.output_geometry(output)?.size.to_f64();
        let w = LENS.0.min(geo.w - 40.0);
        let h = LENS.1.min(geo.h * 0.45);
        let first = Point::<f64, Logical>::from((geo.w - w - (geo.w * 0.113).min(219.0), 78.0f64.min(geo.h * 0.08)));
        let at = first + self.magnifier.moved;
        let at = Point::from((at.x.clamp(8.0, geo.w - w - 8.0), at.y.clamp(8.0, (geo.h - h - GAP - BAR.1 - 52.0).max(8.0))));
        Some((Rectangle::new(at, (w, h).into()), Rectangle::new((at.x + w - BAR.0.min(w), at.y + h + GAP).into(), BAR.into())))
    }

    fn magnifier_hit(&self, pos: Point<f64, Logical>) -> Option<On> {
        let o = self.magnifier_output()?;
        let geo = self.output_geometry(&o)?;
        let (lens, bar) = self.magnifier_places(&o)?;
        let p = pos - geo.loc.to_f64();
        if bar.contains(p) {
            let x = (p.x - bar.loc.x) as f32;
            return Some(spots().into_iter().find(|(_, sx, w)| x >= *sx && x < sx + w).map_or(On::Bar, |s| s.0));
        }
        (!self.magnifier.whole && lens.contains(p)).then_some(On::Bar)
    }

    pub fn magnifier_has(&self, pos: Point<f64, Logical>) -> bool { self.magnifier.held.is_some() || self.magnifier_hit(pos).is_some() }

    pub fn magnifier_moved(&mut self, pos: Point<f64, Logical>) {
        if !self.magnifier.on { return }
        if let Some(from) = self.magnifier.held { self.magnifier.moved += pos - from; self.magnifier.held = Some(pos); }
        self.magnifier.hover = self.magnifier_hit(pos);
        // (every move shows another part)
        self.queue_redraw_all();
    }

    pub fn magnifier_button(&mut self, state: ButtonState) -> bool {
        if state == ButtonState::Released { return self.magnifier.held.take().is_some() || self.magnifier_hit(self.pointer.current_location()).is_some() }
        let pos = self.pointer.current_location();
        let Some(on) = self.magnifier_hit(pos) else { return false };
        match on {
            On::Less => self.magnifier_zoom(-1),
            On::More => self.magnifier_zoom(1),
            On::Whole => self.magnifier.whole = !self.magnifier.whole,
            On::Off => self.magnifier_off(),
            On::Bar => self.magnifier.held = Some(pos),
        }
        self.queue_redraw_all();
        true
    }

    /// Adds it to a finished scene.
    pub fn magnify(&mut self, output: &Output, scene: &mut SceneResult) {
        if self.magnifier_output().as_ref() != Some(output) || self.locked || self.greeter.is_some() { return }
        let (Some(geo), Some((lens, bar))) = (self.output_geometry(output), self.magnifier_places(output)) else { return };
        let scale = Scale::from(output.current_scale().fractional_scale());
        let phys: Size<i32, Physical> = geo.size.to_f64().to_physical(scale).to_i32_round();
        let zoom = STEPS[self.magnifier.step];
        let at = self.pointer.current_location() - geo.loc.to_f64();
        let screen = geo.size.to_f64();
        let (from, to) = if self.magnifier.whole { (whole(at, screen, zoom), Rectangle::from_size(screen)) } else { (part(at, screen, lens.size, zoom), lens) };
        let s = scale.x as f32;
        let p = self.ui.palette.clone();
        let key = format!("{s} {zoom} {} {:?} {}", self.magnifier.whole, self.magnifier.hover, p.primary.hex());
        if self.magnifier.bar.as_ref().is_none_or(|b| b.0 != key) {
            let (w, h) = (BAR.0 as f32, BAR.1 as f32);
            let mut c = Canvas::new(w, h, s);
            c.rounded_rect(0.0, 0.0, w, h, 14.0, p.surface);
            c.rounded_rect_outline(0.0, 0.0, w, h, 14.0, 1.0, p.outline_variant);
            c.text(&self.ui.fonts, &format!("Magnifier, {}%", (zoom * 100.0) as i32), 18.0, h / 2.0, 14.5, Weight::Medium, Align::Start, p.on_surface);
            for (on, x, bw) in spots() {
                let lit = self.magnifier.hover == Some(on);
                if on != On::Off { c.rounded_rect(x, 12.0, bw, h - 24.0, (h - 24.0) / 2.0, p.surface.layer(p.on_surface, if lit { 0.26 } else { 0.16 })); } else if lit { c.circle(x + bw / 2.0, h / 2.0, 17.0, p.on_surface.with_alpha(0.14)); }
                let (cx, cy) = (x + bw / 2.0, h / 2.0);
                match on {
                    On::Less => c.rounded_rect(cx - 5.5, cy - 0.9, 11.0, 1.8, 0.0, p.on_surface),
                    On::More => c.symbol(Symbol::Plus, cx, cy, 15.0, p.on_surface),
                    On::Whole => { c.text(&self.ui.fonts, if self.magnifier.whole { "Lens" } else { "Whole screen" }, cx, cy, 14.0, Weight::Medium, Align::Center, p.on_surface); }
                    _ => c.symbol(Symbol::Close, cx, cy, 14.0, p.on_surface),
                }
            }
            self.magnifier.bar = Some((key, buffer(&c)));
        }
        let key = format!("{s} {:?} {}", lens.size, p.primary.hex());
        if self.magnifier.ring.as_ref().is_none_or(|b| b.0 != key) {
            let (w, h) = (lens.size.w as f32 + 6.0, lens.size.h as f32 + 6.0);
            let mut c = Canvas::new(w, h, s);
            c.rounded_rect_outline(1.5, 1.5, w - 3.0, h - 3.0, 8.0, 3.0, p.primary);
            self.magnifier.ring = Some((key, buffer(&c)));
        }

        let renderer = self.backend.renderer();
        let size = phys.to_logical(1).to_buffer(1, Transform::Normal);
        if self.magnifier.picture.as_ref().is_none_or(|t| smithay::backend::renderer::Texture::size(t) != size) { self.magnifier.picture = renderer.create_buffer(Fourcc::Abgr8888, size).ok(); }
        let Some(mut picture) = self.magnifier.picture.clone() else { return };
        {
            let Ok(mut fb) = renderer.bind(&mut picture) else { return };
            if OutputDamageTracker::new(phys, scale, Transform::Normal).render_output(renderer, &mut fb, 0, &scene.elements, [0.0, 0.0, 0.0, 1.0]).is_err() { return }
        }
        let mut over = Vec::new();
        let mut put = |b: &Option<(String, MemoryRenderBuffer)>, r: Rectangle<f64, Logical>| if let Some((_, b)) = b
            && let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(renderer, r.loc.to_physical(scale), b, None, None, Some(r.size.to_i32_round()), Kind::Unspecified) { over.push(BrackhornElement::Memory(e)); };
        put(&self.magnifier.bar, bar);
        if !self.magnifier.whole { put(&self.magnifier.ring, Rectangle::new(lens.loc - Point::from((3.0, 3.0)), (lens.size.w + 6.0, lens.size.h + 6.0).into())); }
        let k = scale.x;
        let src = Rectangle::new((from.loc.x * k, from.loc.y * k).into(), (from.size.w * k, from.size.h * k).into());
        let context = self.backend.renderer().context_id();
        // (a new one every time: what's in it is never the same)
        over.push(BrackhornElement::Texture(TextureRenderElement::from_static_texture(Id::new(), context, to.loc.to_physical(scale), picture, 1, Transform::Normal, None, Some(src), Some(to.size.to_i32_round()), None, Kind::Unspecified)));
        over.append(&mut scene.elements);
        scene.elements = over;
    }
}

fn buffer(c: &Canvas) -> MemoryRenderBuffer { MemoryRenderBuffer::from_slice(c.pixmap.data(), Fourcc::Abgr8888, c.physical_size(), 1, Transform::Normal, None) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_never_looks_past_the_screen() {
        let screen = Size::from((1920.0, 1080.0));
        for z in STEPS {
            for at in [(0.0, 0.0), (1919.0, 1079.0), (960.0, 540.0), (5.0, 1000.0)] {
                for r in [part(at.into(), screen, LENS.into(), z), whole(at.into(), screen, z)] {
                    assert!(r.loc.x >= 0.0 && r.loc.y >= 0.0 && r.loc.x + r.size.w <= 1920.001 && r.loc.y + r.size.h <= 1080.001, "{z} {at:?} {r:?}");
                }
            }
        }
        let r = part((960.0, 540.0).into(), screen, LENS.into(), 2.0);
        assert_eq!((r.loc.x + r.size.w / 2.0, r.loc.y + r.size.h / 2.0), (960.0, 540.0));
    }

    #[test]
    fn over_the_whole_screen_the_pointer_is_where_the_hand_is() {
        let screen = Size::from((1920.0, 1080.0));
        for at in [(0.0, 0.0), (700.0, 300.0), (1920.0, 1080.0)] {
            let r = whole(at.into(), screen, 3.0);
            assert!((((at.0 - r.loc.x) * 3.0) - at.0).abs() < 0.001 && (((at.1 - r.loc.y) * 3.0) - at.1).abs() < 0.001);
        }
    }
}
