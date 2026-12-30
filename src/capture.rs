//! Lets programs picture a screen: screenshots (grim), recording (wf-recorder), Remote Play and calls (the portal).
//! Two protocols do the same job: the older wlr-screencopy, which most tools speak, and the newer
//! ext-image-copy-capture. A program that asks for what changed waits until something did, so a still screen costs nothing.
use std::sync::{Mutex, atomic::{AtomicU64, Ordering}};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{Bind, ExportMem, Offscreen, TextureMapping, damage::OutputDamageTracker, gles::GlesTexture},
    },
    output::{Output, WeakOutput},
    reexports::{
        wayland_protocols_wlr::screencopy::v1::server::{
            zwlr_screencopy_frame_v1::{self as wlr_frame, ZwlrScreencopyFrameV1},
            zwlr_screencopy_manager_v1::{self as wlr_manager, ZwlrScreencopyManagerV1},
        },
        wayland_server::{
            Client, DataInit, DisplayHandle, New, Resource,
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_shm},
        },
    },
    utils::{Buffer, Logical, Physical, Rectangle, Size, Transform},
    wayland::{
        Dispatch2, GlobalDispatch2,
        image_capture_source::{
            ImageCaptureSource, ImageCaptureSourceHandler, OutputCaptureSourceHandler, OutputCaptureSourceState,
        },
        image_copy_capture::{
            BufferConstraints, CaptureFailureReason, Frame, FrameRef, ImageCopyCaptureHandler, ImageCopyCaptureState, Session, SessionRef,
        },
        shm::with_buffer_contents_mut,
    },
};
use tracing::{debug, warn};

use crate::state::Brackhorn;

const FORMAT: wl_shm::Format = wl_shm::Format::Xrgb8888;

/// A screen's picture as it was last drawn for a program; only what changed since is drawn again.
struct Target {
    output: WeakOutput,
    size: Size<i32, Physical>,
    scale: f64,
    transform: Transform,
    cursor: bool,
    texture: GlesTexture,
    tracker: OutputDamageTracker,
    used: std::time::Instant,
    drawn: bool,
}

pub struct CaptureState {
    source: OutputCaptureSourceState,
    copy: ImageCopyCaptureState,
    sessions: Vec<Session>,
    /// Programs waiting for the screen to change.
    waiting_wlr: Vec<WlrCopy>,
    waiting_ext: Vec<(SessionRef, Frame)>,
    targets: Vec<Target>,
}

/// How often each screen has changed, and the change a program saw last.
#[derive(Default)]
struct Changes(AtomicU64);
#[derive(Default)]
struct Seen(AtomicU64);

fn changes(output: &Output) -> u64 {
    output.user_data().insert_if_missing_threadsafe(|| Changes(AtomicU64::new(1)));
    output.user_data().get::<Changes>().map_or(1, |c| c.0.load(Ordering::Relaxed))
}

impl CaptureState {
    pub fn new(dh: &DisplayHandle) -> Self {
        dh.create_global::<Brackhorn, ZwlrScreencopyManagerV1, _>(3, WlrGlobal);
        CaptureState {
            source: OutputCaptureSourceState::new::<Brackhorn>(dh),
            copy: ImageCopyCaptureState::new::<Brackhorn>(dh),
            sessions: Vec::new(),
            waiting_wlr: Vec::new(),
            waiting_ext: Vec::new(),
            targets: Vec::new(),
        }
    }
}

/// The size of a screen's picture in its own pixels, before turning.
fn raw_size(output: &Output) -> Option<Size<i32, Physical>> {
    output.current_mode().map(|m| m.size).filter(|s| s.w > 0 && s.h > 0)
}

/// A part of the screen in logical pixels (already turned) as pixels of its own picture (not turned).
fn part(area: Rectangle<i32, Logical>, scale: f64, transform: Transform, raw: Size<i32, Physical>) -> Option<Rectangle<i32, Physical>> {
    let turned = transform.transform_size(raw);
    let area = area.to_f64().to_physical(scale).to_i32_round().intersection(Rectangle::from_size(turned))?;
    if area.is_empty() { return None; }
    Some(transform.invert().transform_rect_in(area, &turned))
}

/// Copies `area` out of a full picture (R, G, B, A; top row first unless `upside_down`) as X, R, G, B words.
fn copy_part(from: &[u8], width: usize, height: usize, upside_down: bool, area: Rectangle<i32, Physical>, to: &mut dyn FnMut(usize, &[u8])) {
    let (x, y, w, h) = (area.loc.x as usize, area.loc.y as usize, area.size.w as usize, area.size.h as usize);
    let mut line = vec![0u8; w * 4];
    for row in 0..h {
        let r = if upside_down { height - 1 - (y + row) } else { y + row };
        let start = (r * width + x) * 4;
        for (d, s) in line.chunks_exact_mut(4).zip(from[start..start + w * 4].chunks_exact(4)) {
            d.copy_from_slice(&[s[2], s[1], s[0], 255]);
        }
        to(row, &line);
    }
}

impl CaptureState {
    /// A program is looking at a screen (Remote Play, a recorder, a call), or did a moment ago.
    pub fn watched(&self) -> bool {
        !self.waiting_wlr.is_empty() || !self.waiting_ext.is_empty() || self.targets.iter().any(|t| t.used.elapsed().as_secs() < 30)
    }
}

impl Brackhorn {
    /// Draws the screen and copies `area` of it into a program's buffer.
    fn picture_into(&mut self, output: &Output, cursor: bool, area: Option<Rectangle<i32, Physical>>, buffer: &WlBuffer) -> Result<(), String> {
        if !self.outputs.contains(output) { return Err("that screen is gone".into()); }
        let size = raw_size(output).ok_or("the screen is off")?;
        let scale = output.current_scale().fractional_scale();
        let transform = output.current_transform();
        let area = area.unwrap_or(Rectangle::from_size(size));
        if area.intersection(Rectangle::from_size(size)) != Some(area) { return Err("the screen's size changed".into()); }

        crate::ui::begin_frame(std::time::Instant::now());
        let scene = if cursor { crate::render::output_elements(self, output) } else { crate::render::output_elements_for_capture(self, output) };
        let buffer_size: Size<i32, Buffer> = size.to_logical(1).to_buffer(1, Transform::Normal);
        self.capture.targets.retain(|t| {
            t.used.elapsed().as_secs() < 10
                && t.output.upgrade().is_some_and(|o| &o != output || (t.size == size && t.scale == scale && t.transform == transform))
        });
        let renderer = self.backend.renderer();
        let at = match self.capture.targets.iter().position(|t| t.cursor == cursor && t.output.upgrade().as_ref() == Some(output)) {
            Some(at) => at,
            None => {
                let texture = renderer.create_buffer(Fourcc::Abgr8888, buffer_size).map_err(|e| e.to_string())?;
                self.capture.targets.push(Target {
                    output: output.downgrade(), size, scale, transform, cursor, texture,
                    tracker: OutputDamageTracker::new(size, scale, transform), used: std::time::Instant::now(), drawn: false,
                });
                self.capture.targets.len() - 1
            }
        };
        let target = &mut self.capture.targets[at];
        target.used = std::time::Instant::now();
        let mut fb = renderer.bind(&mut target.texture).map_err(|e| e.to_string())?;
        target
            .tracker
            .render_output(renderer, &mut fb, usize::from(target.drawn), &scene.elements, [0.0, 0.0, 0.0, 1.0])
            .map_err(|e| format!("{e:?}"))?;
        target.drawn = true;
        let mapping = renderer.copy_framebuffer(&fb, Rectangle::from_size(buffer_size), Fourcc::Abgr8888).map_err(|e| e.to_string())?;
        let upside_down = !mapping.flipped();
        let pixels = renderer.map_texture(&mapping).map_err(|e| e.to_string())?;
        with_buffer_contents_mut(buffer, |ptr, len, data| {
            let (offset, stride, w, h) = (data.offset as usize, data.stride as usize, area.size.w as usize, area.size.h as usize);
            if data.format != FORMAT && data.format != wl_shm::Format::Argb8888 { return Err("the buffer's colours aren't the ones offered".to_string()); }
            if data.width < area.size.w || data.height < area.size.h || stride < w * 4 || offset + stride * (h - 1) + w * 4 > len {
                return Err("the buffer is too small".to_string());
            }
            copy_part(pixels, size.w as usize, size.h as usize, upside_down, area, &mut |row, line| {
                // SAFETY: every row's end was checked against the pool's length just above. The memory is shared with
                // the program, so it's only written through the pointer, never borrowed.
                unsafe { std::ptr::copy_nonoverlapping(line.as_ptr(), ptr.add(offset + row * stride), line.len()) }
            });
            Ok(())
        })
        .map_err(|e| format!("{e:?}"))?
    }

    /// A screen was drawn with something new on it: the programs waiting for that get their picture.
    pub fn screen_changed(&mut self, output: &Output) {
        crate::session::say_ready();
        self.tell_settings(false);
        changes(output);
        if let Some(c) = output.user_data().get::<Changes>() { c.0.fetch_add(1, Ordering::Relaxed); }
        if self.capture.waiting_wlr.is_empty() && self.capture.waiting_ext.is_empty() { return; }
        // After this frame has been handed over, not in the middle of it.
        let output = output.clone();
        self.loop_handle.insert_idle(move |state| {
            for copy in std::mem::take(&mut state.capture.waiting_wlr) {
                if copy.output.upgrade().is_none_or(|o| o == output) { state.finish_wlr(copy); } else { state.capture.waiting_wlr.push(copy); }
            }
            for (session, frame) in std::mem::take(&mut state.capture.waiting_ext) {
                if source_output(&session.source()).is_none_or(|o| o == output) { state.finish_ext(&session, frame); } else { state.capture.waiting_ext.push((session, frame)); }
            }
        });
    }

    fn finish_wlr(&mut self, copy: WlrCopy) {
        if !copy.frame.is_alive() { return; }
        let done = match copy.output.upgrade() {
            Some(output) => {
                let now = changes(&output);
                self.picture_into(&output, copy.cursor, Some(copy.area), &copy.buffer).map(|()| note_seen(&copy.frame, &output, now))
            }
            None => Err("that screen is gone".into()),
        };
        match done {
            Ok(()) => {
                copy.frame.flags(wlr_frame::Flags::empty());
                if copy.damage { copy.frame.damage(0, 0, copy.area.size.w as u32, copy.area.size.h as u32); }
                let t = std::time::Duration::from(self.clock.now());
                copy.frame.ready((t.as_secs() >> 32) as u32, t.as_secs() as u32, t.subsec_nanos());
            }
            Err(why) => { warn!("a program couldn't picture the screen: {why}"); copy.frame.failed(); }
        }
    }

    fn finish_ext(&mut self, session: &SessionRef, frame: Frame) {
        let Some(output) = source_output(&session.source()) else { return frame.fail(CaptureFailureReason::Stopped) };
        let Some(now_wanted) = constraints(&output) else { return frame.fail(CaptureFailureReason::Unknown) };
        if session.current_constraints().is_none_or(|c| c.size != now_wanted.size) {
            session.update_constraints(now_wanted);
            return frame.fail(CaptureFailureReason::BufferConstraints);
        }
        let at = changes(&output);
        match self.picture_into(&output, session.draw_cursor(), None, &frame.buffer()) {
            Ok(()) => {
                session.user_data().insert_if_missing_threadsafe(Seen::default);
                if let Some(s) = session.user_data().get::<Seen>() { s.0.store(at, Ordering::Relaxed); }
                frame.success(output.current_transform(), None, self.clock.now());
            }
            Err(why) => { warn!("a program couldn't picture the screen: {why}"); frame.fail(CaptureFailureReason::Unknown); }
        }
    }
}

fn source_output(source: &ImageCaptureSource) -> Option<Output> {
    source.user_data().get::<WeakOutput>().and_then(|o| o.upgrade())
}

fn constraints(output: &Output) -> Option<BufferConstraints> {
    let size = raw_size(output)?;
    Some(BufferConstraints { size: size.to_logical(1).to_buffer(1, Transform::Normal), shm: vec![FORMAT, wl_shm::Format::Argb8888], dma: None })
}

// ---- ext-image-copy-capture

impl ImageCaptureSourceHandler for Brackhorn {}

impl OutputCaptureSourceHandler for Brackhorn {
    fn output_capture_source_state(&mut self) -> &mut OutputCaptureSourceState { &mut self.capture.source }
    fn output_source_created(&mut self, source: ImageCaptureSource, output: &Output) {
        source.user_data().insert_if_missing_threadsafe(|| output.downgrade());
    }
}

impl ImageCopyCaptureHandler for Brackhorn {
    fn image_copy_capture_state(&mut self) -> &mut ImageCopyCaptureState { &mut self.capture.copy }
    fn capture_constraints(&mut self, source: &ImageCaptureSource) -> Option<BufferConstraints> { constraints(&source_output(source)?) }
    fn new_session(&mut self, session: Session) {
        debug!("a program started picturing a screen");
        self.capture.sessions.push(session);
    }
    fn frame(&mut self, session: &SessionRef, frame: Frame) {
        let seen = session.user_data().get::<Seen>().map_or(0, |s| s.0.load(Ordering::Relaxed));
        match source_output(&session.source()) {
            Some(output) if seen == changes(&output) => self.capture.waiting_ext.push((session.clone(), frame)),
            _ => self.finish_ext(session, frame),
        }
    }
    fn frame_aborted(&mut self, frame: FrameRef) { self.capture.waiting_ext.retain(|(_, f)| **f != frame); }
    fn session_destroyed(&mut self, session: SessionRef) {
        self.capture.waiting_ext.retain(|(s, _)| *s != session);
        self.capture.sessions.retain(|s| **s != session);
    }
}

// ---- wlr-screencopy

struct WlrGlobal;
/// What a program has seen of each screen, so it's told about a change that came between two pictures.
type SeenBy = std::sync::Arc<Mutex<Vec<(WeakOutput, u64)>>>;
struct WlrManager(SeenBy);
struct WlrFrame {
    output: Option<WeakOutput>,
    cursor: bool,
    area: Option<Rectangle<i32, Physical>>,
    used: std::sync::atomic::AtomicBool,
    seen: SeenBy,
}
struct WlrCopy {
    frame: ZwlrScreencopyFrameV1,
    output: WeakOutput,
    cursor: bool,
    area: Rectangle<i32, Physical>,
    buffer: WlBuffer,
    damage: bool,
}

fn seen_by(seen: &SeenBy, output: &Output) -> u64 {
    seen.lock().unwrap().iter().find(|(o, _)| o.upgrade().as_ref() == Some(output)).map_or(0, |(_, n)| *n)
}

fn note_seen(frame: &ZwlrScreencopyFrameV1, output: &Output, n: u64) {
    let Some(data) = frame.data::<WlrFrame>() else { return };
    let mut seen = data.seen.lock().unwrap();
    seen.retain(|(o, _)| o.upgrade().is_some_and(|o| &o != output));
    seen.push((output.downgrade(), n));
}

impl GlobalDispatch2<ZwlrScreencopyManagerV1, Brackhorn> for WlrGlobal {
    fn bind(&self, _: &mut Brackhorn, _: &DisplayHandle, _: &Client, resource: New<ZwlrScreencopyManagerV1>, init: &mut DataInit<'_, Brackhorn>) {
        init.init(resource, WlrManager(SeenBy::default()));
    }
}

impl Dispatch2<ZwlrScreencopyManagerV1, Brackhorn> for WlrManager {
    fn request(&self, _: &mut Brackhorn, _: &Client, _: &ZwlrScreencopyManagerV1, request: wlr_manager::Request, _: &DisplayHandle, init: &mut DataInit<'_, Brackhorn>) {
        let (frame, cursor, output, region) = match request {
            wlr_manager::Request::CaptureOutput { frame, overlay_cursor, output } => (frame, overlay_cursor, output, None),
            wlr_manager::Request::CaptureOutputRegion { frame, overlay_cursor, output, x, y, width, height } =>
                (frame, overlay_cursor, output, Some(Rectangle::<i32, Logical>::new((x, y).into(), (width.max(0), height.max(0)).into()))),
            _ => return,
        };
        let output = Output::from_resource(&output);
        let area = output.as_ref().and_then(|o| {
            let raw = raw_size(o)?;
            match region {
                None => Some(Rectangle::from_size(raw)),
                Some(r) => part(r, o.current_scale().fractional_scale(), o.current_transform(), raw),
            }
        });
        let frame = init.init(frame, WlrFrame {
            output: output.map(|o| o.downgrade()), cursor: cursor != 0, area,
            used: false.into(), seen: self.0.clone(),
        });
        let Some(area) = area else { return frame.failed() };
        frame.buffer(FORMAT, area.size.w as u32, area.size.h as u32, area.size.w as u32 * 4);
        if frame.version() >= 3 { frame.buffer_done(); }
    }
}

impl Dispatch2<ZwlrScreencopyFrameV1, Brackhorn> for WlrFrame {
    fn request(&self, state: &mut Brackhorn, _: &Client, frame: &ZwlrScreencopyFrameV1, request: wlr_frame::Request, _: &DisplayHandle, _: &mut DataInit<'_, Brackhorn>) {
        let (buffer, damage) = match request {
            wlr_frame::Request::Copy { buffer } => (buffer, false),
            wlr_frame::Request::CopyWithDamage { buffer } => (buffer, true),
            _ => return,
        };
        if self.used.swap(true, Ordering::Relaxed) {
            return frame.post_error(wlr_frame::Error::AlreadyUsed, "this frame was already used");
        }
        let (Some(area), Some(output)) = (self.area, self.output.clone()) else { return frame.failed() };
        let copy = WlrCopy { frame: frame.clone(), output: output.clone(), cursor: self.cursor, area, buffer, damage };
        match output.upgrade() {
            Some(output) if damage && seen_by(&self.seen, &output) == changes(&output) => state.capture.waiting_wlr.push(copy),
            _ => state.finish_wlr(copy),
        }
    }

    fn destroyed(&self, state: &mut Brackhorn, _: ClientId, frame: &ZwlrScreencopyFrameV1) {
        state.capture.waiting_wlr.retain(|c| &c.frame != frame);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect<K>(x: i32, y: i32, w: i32, h: i32) -> Rectangle<i32, K> { Rectangle::new((x, y).into(), (w, h).into()) }

    #[test]
    fn a_part_of_the_screen_is_found_at_any_scale_and_turn() {
        let raw: Size<i32, Physical> = (1920, 1080).into();
        assert_eq!(part(rect(10, 20, 100, 50), 1.0, Transform::Normal, raw), Some(rect(10, 20, 100, 50)));
        assert_eq!(part(rect(10, 20, 100, 50), 1.5, Transform::Normal, raw), Some(rect(15, 30, 150, 75)));
        // What hangs over the edge is left out, and nothing at all is no picture.
        assert_eq!(part(rect(1900, 1060, 100, 100), 1.0, Transform::Normal, raw), Some(rect(1900, 1060, 20, 20)));
        assert_eq!(part(rect(3000, 0, 10, 10), 1.0, Transform::Normal, raw), None);
        // A screen on its side: the part is as big, the other way round, and inside its picture.
        let turned = part(rect(0, 0, 100, 50), 1.0, Transform::_90, raw).unwrap();
        assert_eq!((turned.size.w, turned.size.h), (50, 100));
        assert!(Rectangle::from_size(raw).contains_rect(turned));
    }

    #[test]
    fn the_right_pixels_are_copied_the_right_way_up() {
        // 2 x 2: red, green / blue, white.
        let picture = [255, 0, 0, 9, 0, 255, 0, 9, 0, 0, 255, 9, 255, 255, 255, 9];
        let take = |upside_down, area| {
            let mut out = Vec::new();
            copy_part(&picture, 2, 2, upside_down, area, &mut |_, line| out.extend_from_slice(line));
            out
        };
        assert_eq!(take(false, rect(1, 0, 1, 2)), [0, 255, 0, 255, 255, 255, 255, 255]);
        assert_eq!(take(true, rect(0, 0, 1, 1)), [255, 0, 0, 255], "the last row comes first");
    }
}
