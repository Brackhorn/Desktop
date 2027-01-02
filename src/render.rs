//! Assembles the per-output scene, front to back.


use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                AsRenderElements, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                solid::SolidColorRenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                texture::TextureRenderElement,
            },
            gles::{GlesRenderer, GlesTexture},
        },
    },
    desktop::{Window, layer_map_for_output},
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    utils::{Logical, Physical, Point, Rectangle, Scale, Transform},
    wayland::{compositor::with_states, shell::wlr_layer::Layer},
};

use crate::{
    color::ColorElement,
    handlers::xdg::window_title,
    shell::is_managed,
    state::{Brackhorn, WindowMode, ostate, wstate},
    ui::{TaskInfo, UiInfo},
};

smithay::backend::renderer::element::render_elements! {
    pub BrackhornElement<=GlesRenderer>;
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Memory=MemoryRenderBufferRenderElement<GlesRenderer>,
    Solid=SolidColorRenderElement,
    Texture=TextureRenderElement<GlesTexture>,
    Color=ColorElement,
    Anim=crate::anim::AnimElement,
    Small=crate::overview::Small,
    Through=crate::hdr::HdrElement,
}

#[path = "wallpaper_worker.rs"]
pub mod wallpaper_worker;

/// A window that draws its own edges and never said it's solid: it may be a round one, or one that's half there. A line around it would show the
/// rectangle it isn't.
fn see_through(window: &Window) -> bool {
    window.toplevel().is_some_and(|t| {
        with_states(t.wl_surface(), |states| {
            let mut data = states.cached_state.get::<smithay::wayland::compositor::SurfaceAttributes>();
            data.current().opaque_region.as_ref().is_none_or(|r| r.rects.is_empty())
        })
    })
}

/// Cached wallpaper buffer per output.
pub struct WallpaperCache {
    pub generation: u64,
    pub size: (i32, i32),
    pub buffer: MemoryRenderBuffer,
}

pub struct SceneResult {
    pub elements: Vec<BrackhornElement>,
    /// True while something is animating and another frame should follow.
    pub animating: bool,
}

impl Brackhorn {
    pub fn ui_info(&self, output: &Output) -> UiInfo {
        let focused = self.focused_window();
        let one = self.outputs.len() < 2;
        let geo = self.output_geometry(output).unwrap_or_default();
        // (a window on no screen at all shows on the first one's bar)
        let here = |o: Option<Output>| one || o.as_ref().or(self.outputs.first()) == Some(output);
        // Everything open gets a button, whichever workspace it is on.
        let mut tasks: Vec<TaskInfo> = self
            .workspaces
            .iter()
            .flat_map(|space| space.elements())
            .filter(|w| is_managed(w))
            .map(|w| TaskInfo {
                id: w.id(),
                app_id: crate::handlers::xdg::window_app_id(w),
                title: window_title(w),
                focused: focused.as_ref() == Some(w),
                minimized: false,
                urgent: wstate(w).urgent.get(),
                here: here(self.output_for_window(w)),
            })
            .collect();
        tasks.extend(
            self.minimized
                .iter()
                .map(|(_, w)| TaskInfo {
                    id: w.id(),
                    app_id: crate::handlers::xdg::window_app_id(w),
                    title: window_title(w),
                    focused: false,
                    minimized: true,
                    urgent: wstate(w).urgent.get(),
                    here: one || wstate(w).minimized_loc.get().map_or_else(|| here(None), |at| geo.contains(at) || (here(None) && !self.outputs.iter().any(|o| self.output_geometry(o).is_some_and(|g| g.contains(at))))),
                }),
        );
        // Stable order (by window id) so icons don't jump around on focus.
        tasks.sort_by_key(|t| t.id);
        let st = ostate(output);
        UiInfo {
            workspaces: self.workspaces.len(),
            active_ws: self.active_ws,
            occupied: self
                .workspaces
                .iter()
                .enumerate()
                .map(|(i, s)| s.elements().any(is_managed) || self.minimized.iter().any(|(ws, _)| *ws == i))
                .collect(),
            tasks,
            hdr: st.hdr_capable.get().then(|| st.hdr_enabled.get()),
            vrr: st.vrr_capable.get().then(|| st.vrr_active.get()),
            fullscreen: self.fullscreen_window(output).is_some(),
            bar: self.has_bar(output),
            settings: self.ui.settings.is_some().then(|| self.settings_view(output)),
        }
    }
}

fn rel(pos: Point<i32, Logical>, origin: Point<i32, Logical>, scale: Scale<f64>) -> Point<i32, Physical> {
    (pos - origin).to_f64().to_physical(scale).to_i32_round()
}

fn layer_elements(
    renderer: &mut GlesRenderer,
    output: &Output,
    layer: Layer,
    scale: Scale<f64>,
    out: &mut Vec<BrackhornElement>,
) {
    let map = layer_map_for_output(output);
    for surface in map.layers_on(layer).rev() {
        let Some(geo) = map.layer_geometry(surface) else {
            continue;
        };
        let loc = geo.loc.to_f64().to_physical(scale).to_i32_round();
        out.extend(
            surface
                .render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(renderer, loc, scale, 1.0)
                .into_iter()
                .map(BrackhornElement::Surface),
        );
    }
}

/// The rounded-corner clip for a window whose content sits at `content`
/// (render-target physical pixels), or `None` if it should stay square.
pub fn window_clip(
    window: &Window,
    content: Rectangle<i32, Physical>,
    radius: f32,
    scale: Scale<f64>,
    target_h: i32,
) -> Option<crate::color::Clip> {
    let st = wstate(window);
    // Client-decorated windows draw their own corners and shadows.
    if st.mode.get() != WindowMode::Floating || !st.ssd.get() || radius <= 0.0 {
        return None;
    }
    let r = radius * scale.x as f32;
    Some(crate::color::Clip {
        rect: content.to_f64(),
        // The title bar rounds the top.
        radii: [0.0, 0.0, r, r],
        target_h: target_h as f32,
    })
}

/// Where an app with tabs draws them: a subsurface that begins exactly a title bar's height above its window. It's shown on the
/// title bar, and only what the app says takes clicks (the tabs) goes to it; the rest is still the title bar.
pub fn title_strip(window: &Window) -> Option<smithay::reexports::wayland_server::protocol::wl_surface::WlSurface> {
    if crate::shell::titlebar_height(window) == 0 {
        return None;
    }
    smithay::wayland::compositor::get_children(window.toplevel()?.wl_surface()).into_iter().find(|child| {
        smithay::wayland::compositor::with_states(child, |states| {
            states.cached_state.get::<smithay::wayland::compositor::SubsurfaceCachedState>().current().location.y == -crate::shell::TITLEBAR
        })
    })
}

/// Puts what was pushed for `strip` since `from` before `to`, where the title bar is.
pub fn lift_strip(out: &mut Vec<BrackhornElement>, from: usize, to: usize, strip: Option<&smithay::backend::renderer::element::Id>) {
    use smithay::backend::renderer::element::Element;
    let Some(id) = strip else { return };
    let mut at = to;
    for i in from..out.len() {
        if out[i].id() == id {
            let e = out.remove(i);
            out.insert(at, e);
            at += 1;
        }
    }
}

pub fn strip_id(window: &Window) -> Option<smithay::backend::renderer::element::Id> {
    title_strip(window).map(|s| smithay::backend::renderer::element::Id::from_wayland_resource(&s))
}

/// Ids of the surfaces making up a window's popups, and of what it draws in its title bar, which are never clipped.
fn popup_ids(window: &Window) -> Vec<smithay::backend::renderer::element::Id> {
    let mut ids: Vec<_> = strip_id(window).into_iter().collect();
    if let Some(toplevel) = window.toplevel() {
        for (popup, _) in smithay::desktop::PopupManager::popups_for_surface(toplevel.wl_surface()) {
            smithay::wayland::compositor::with_surface_tree_downward(
                popup.wl_surface(),
                (),
                |_, _, _| smithay::wayland::compositor::TraversalAction::DoChildren(()),
                |surface, _, _| ids.push(smithay::backend::renderer::element::Id::from_wayland_resource(surface)),
                |_, _, _| true,
            );
        }
    }
    ids
}

/// Window surfaces, wrapped for colour management where the client tagged
/// them and clipped to rounded corners with `clip`.
#[allow(clippy::too_many_arguments)]
pub fn window_elements(
    renderer: &mut GlesRenderer,
    window: &Window,
    loc: Point<i32, Physical>,
    scale: Scale<f64>,
    alpha: f32,
    hdr: Option<&crate::color::OutputColor>,
    clip: Option<crate::color::Clip>,
    out: &mut Vec<BrackhornElement>,
) {
    let elems = window.render_elements::<WaylandSurfaceRenderElement<GlesRenderer>>(renderer, loc, scale, alpha);
    let popups = if clip.is_some() { popup_ids(window) } else { Vec::new() };
    for e in elems {
        let clip = clip.filter(|_| !popups.contains(smithay::backend::renderer::element::Element::id(&e)));
        out.push(crate::color::wrap_surface(renderer, e, scale, hdr, clip));
    }
}

pub fn output_elements(state: &mut Brackhorn, output: &Output) -> SceneResult {
    let mut overlay = state.flash(output);
    overlay.extend(state.screenshot_overlay(output));
    overlay.extend(state.talk_elements(output));
    overlay.extend(state.recording_overlay(output));
    overlay.extend(state.ai_overlay(output));
    let mut scene = output_elements_inner(state, output, false);
    overlay.append(&mut scene.elements);
    scene.elements = overlay;
    state.magnify(output, &mut scene);
    state.shift_colors(output, &mut scene);
    scene
}

/// The capture scene omits screenshot controls, pointer and selection overlay.
pub fn output_elements_for_capture(state: &mut Brackhorn, output: &Output) -> SceneResult {
    output_elements_inner(state, output, true)
}

fn output_elements_inner(state: &mut Brackhorn, output: &Output, capture: bool) -> SceneResult {
    let fly = state.fly_elements(output);
    let overview = state.overview_at();
    let osk = state.osk_elements(output);
    let mut out: Vec<BrackhornElement> = Vec::new();
    let mut animating = false;
    let Some(output_geo) = state.workspaces[state.active_ws].output_geometry(output) else {
        return SceneResult {
            elements: out,
            animating: animating | crate::ui::take_anim_running(),
        };
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    let origin = output_geo.loc;
    let output_name = output.name();
    let ost = ostate(output);
    let hdr = crate::color::OutputColor::for_output(ost);
    let hdr = hdr.as_ref();
    state.ui.warm_icons(scale.x);
    let info = state.ui_info(output);
    let focused = state.focused_window();

    let radius = state.theme.radius;
    let work_area = state.work_area(output);
    let hide_tool = capture || state.screenshot_active();
    let renderer = state.backend.renderer();

    // Pointer.
    let pointer_pos = state.pointer.current_location();
    if !capture && output_geo.to_f64().contains(pointer_pos) && !state.pointer_hidden_until_motion && !state.ai.has_pointer() {
        let icon_override = state.cursor.override_icon().or_else(|| {
            (!state.pointer.is_grabbed()).then_some(state.shell_cursor).flatten()
        });
        let status = state.cursor_status.clone();
        match (icon_override, status) {
            (None, CursorImageStatus::Hidden) => {}
            (None, CursorImageStatus::Surface(surface)) => {
                let hotspot = with_states(&surface, |states| {
                    states
                        .data_map
                        .get::<CursorImageSurfaceData>()
                        .map(|d| d.lock().unwrap().hotspot)
                        .unwrap_or_default()
                });
                let pos = (pointer_pos - hotspot.to_f64() - origin.to_f64())
                    .to_physical(scale)
                    .to_i32_round();
                out.extend(
                    render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                        renderer,
                        &surface,
                        pos,
                        scale,
                        1.0,
                        Kind::Cursor,
                    )
                    .into_iter()
                    .map(BrackhornElement::Surface),
                );
            }
            (icon, status) => {
                let icon = icon.unwrap_or(match status {
                    CursorImageStatus::Named(icon) => icon,
                    _ => smithay::input::pointer::CursorIcon::Default,
                });
                let iscale = scale.x.ceil().max(1.0) as u32;
                animating |= state.cursor.is_animated(icon, iscale);
                let (buffer, (hx, hy), px) = state.cursor.get(icon, iscale, state.start_time.elapsed());
                let logical_size = (
                    (px.0 as f64 / iscale as f64).round() as i32,
                    (px.1 as f64 / iscale as f64).round() as i32,
                );
                let hot = Point::<f64, Logical>::from((hx as f64 / iscale as f64, hy as f64 / iscale as f64));
                let pos = (pointer_pos - hot - origin.to_f64()).to_physical(scale);
                if let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    pos,
                    &buffer,
                    None,
                    Some(Rectangle::from_size((px.0 as f64, px.1 as f64).into())),
                    Some(logical_size.into()),
                    Kind::Cursor,
                ) {
                    out.push(BrackhornElement::Memory(e));
                }
            }
        }
        if let Some(icon) = &state.dnd_icon {
            let pos = (pointer_pos - origin.to_f64()).to_physical(scale).to_i32_round();
            out.extend(
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    icon,
                    pos,
                    scale,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(BrackhornElement::Surface),
            );
        }
    }

    // An administrator password prompt sits above everything else.
    if let Some(dialog) = state.auth.take() {
        let hover = state.ui.auth_hit(output_geo, pointer_pos);
        state.ui.auth_elements(renderer, &dialog, &output_name, output_geo, scale.x, hover, &mut out);
        state.auth = Some(dialog);
    }

    // The login screen: just the greeter over the wallpaper.
    if let Some(greeter) = state.greeter.take() {
        out.extend(osk);
        let hover = state.ui.greeter_hit(&greeter, output_geo, pointer_pos);
        state.ui.greeter_elements(renderer, &greeter, &output_name, output_geo, scale.x, hover, &mut out);
        state.greeter = Some(greeter);
        push_wallpaper(state, output, &mut out);
        return SceneResult {
            elements: out,
            animating: crate::ui::take_anim_running(),
        };
    }

    // A locked session shows only the lock surface.
    if state.locked {
        out.extend(osk);
        if let Some(lock) = ost.lock_surface.borrow().as_ref() {
            out.extend(
                render_elements_from_surface_tree::<_, WaylandSurfaceRenderElement<GlesRenderer>>(
                    renderer,
                    lock.wl_surface(),
                    (0, 0),
                    scale,
                    1.0,
                    Kind::Unspecified,
                )
                .into_iter()
                .map(BrackhornElement::Surface),
            );
        }
        return SceneResult {
            elements: out,
            animating: animating | crate::ui::take_anim_running(),
        };
    }

    let fullscreen = {
        let space = &state.workspaces[state.active_ws];
        // Only when it's on top: alt-tabbing away from a fullscreen game shows the desktop.
        space
            .elements()
            .rev()
            .find(|w| (!hide_tool || !crate::screenshot::is_tool(w)) && space.outputs_for_element(w).contains(output))
            .filter(|w| overview.is_none() && wstate(w).mode.get() == WindowMode::Fullscreen)
            .cloned()
    };

    if let Some(window) = fullscreen {
        out.extend(osk);
        state.ui.switcher_element(renderer, &output_name, output_geo, scale.x, &mut out);
        // Do not composite stale flyouts/dialogue layers over a fullscreen
        // transition. KDE hides shell popups while the fullscreen surface is
        // being established, avoiding one-frame flashes of old UI.
        state.ui.launcher_elements(renderer, &output_name, output_geo, scale.x, &mut out);
        let space = &state.workspaces[state.active_ws];
        let loc = space.element_location(&window).unwrap_or_default() - window.geometry().loc;
        window_elements(renderer, &window, rel(loc, origin, scale), scale, 1.0, hdr, None, &mut out);
        // Popups/menus of other windows (e.g. X11 override-redirect) still show above.
        return SceneResult {
            elements: out,
            animating: animating | crate::ui::take_anim_running(),
        };
    }

    out.extend(state.ui.overlay_elements(renderer, &output_name, output_geo, scale.x, info.settings.as_ref()));
    animating |= state.ui.launcher.animating();
    animating |= state.ui.animations_running();
    out.extend(fly);
    out.extend(osk);
    layer_elements(renderer, output, Layer::Overlay, scale, &mut out);
    out.extend(state.ui.snap_elements(renderer, output_geo, scale.x));

    layer_elements(renderer, output, Layer::Top, scale, &mut out);
    out.extend(state.ui.bar_element(renderer, &output_name, output_geo, scale.x, &info));
    state.ui.launcher_elements(renderer, &output_name, output_geo, scale.x, &mut out);

    if let Some(t) = overview {
        state.overview_elements(output, t, hdr, &mut out);
        push_wallpaper(state, output, &mut out);
        return SceneResult { elements: out, animating: state.overview_moving() | crate::ui::take_anim_running() };
    }

    // Windows animating out sit above the remaining windows.
    state.ghosts.retain(|g| !g.done());
    for ghost in state.ghosts.iter().rev() {
        if hide_tool { continue; }
        if ghost.workspace == state.active_ws
            && let Some(e) = ghost.element(renderer, origin, scale)
        {
            out.push(e);
            animating = true;
        }
    }

    // Windows, top to bottom. During a workspace switch both spaces slide.
    let transition = state.ui.workspace_transition();
    let mut spaces: Vec<(usize, i32)> = vec![(state.active_ws, 0)];
    if let Some((from, to, t)) = transition {
        animating = true;
        let dir = if to > from { 1.0 } else { -1.0 };
        let w = output_geo.size.w as f64;
        let incoming = (dir * w * (1.0 - t)) as i32;
        let outgoing = (-dir * w * t) as i32;
        spaces = vec![(to, incoming), (from, outgoing)];
    }
    for (ws, dx) in spaces {
        let space = &state.workspaces[ws];
        for window in space.elements().rev() {
            if hide_tool && crate::screenshot::is_tool(window) { continue; }
            let Some(loc) = space.element_location(window) else {
                continue;
            };
            let geo = window.geometry();
            let bbox = Rectangle::new(loc - geo.loc, window.bbox().size);
            if !bbox.overlaps(Rectangle::new(output_geo.loc - Point::from((dx, 0)), output_geo.size)) {
                continue;
            }
            let st = wstate(window);
            let alpha = st.anim.get().map_or(1.0, |a| a.opacity());
            let shift: Point<i32, Logical> = (dx, 0).into();
            let render_loc = loc - geo.loc + shift;
            let mut win: Vec<BrackhornElement> = Vec::new();
            // Outline floating windows like the shell flyouts (front-most, so pushed first).
            if st.mode.get() == WindowMode::Floating && (st.ssd.get() || !see_through(window)) {
                let t_h = if st.ssd.get() { crate::shell::TITLEBAR } else { 0 };
                let frame = Rectangle::new(
                    loc + shift - Point::from((0, t_h)) - origin,
                    (geo.size.w, geo.size.h + t_h).into(),
                );
                // GTK and other client-decorated windows are square in Brackhorn.
                let r = if st.ssd.get() { radius } else { 0.0 };
                win.extend(state.ui.window_outline_elements(renderer, window.id(), frame, r, scale.x, alpha));
            }
            let bar_at = win.len();
            if st.ssd.get() {
                let bar_w = crate::shell::titlebar_width(window, Rectangle::new(loc, geo.size), work_area);
                let frame = Rectangle::new(
                    loc + shift - Point::from((0, crate::shell::TITLEBAR)) - origin,
                    (bar_w, crate::shell::TITLEBAR).into(),
                );
                let title = window_title(window);
                let maximized = st.mode.get() != WindowMode::Floating;
                if let Some(e) = state.ui.titlebar_element(
                    renderer,
                    window.id(),
                    &title,
                    &crate::handlers::xdg::window_app_id(window),
                    frame,
                    focused.as_ref() == Some(window),
                    maximized,
                    crate::shell::title_buttons(window),
                    scale.x,
                    alpha,
                ) {
                    win.push(e);
                }
            }
            let content = Rectangle::new(
                rel(loc + shift, origin, scale),
                geo.size.to_f64().to_physical(scale).to_i32_round(),
            );
            let target_h = output_geo.size.to_f64().to_physical(scale).to_i32_round::<i32>().h;
            let clip = window_clip(window, content, radius, scale, target_h);
            let from = win.len();
            window_elements(renderer, window, rel(render_loc, origin, scale), scale, alpha, hdr, clip, &mut win);
            lift_strip(&mut win, from, bar_at, strip_id(window).as_ref());
            if st.ssd.get() {
                // Behind the client: fills a fractional-scale gap under the title bar.
                if let Some(e) = state.ui.titlebar_seam_element(window.id(), loc + shift - origin, geo.size.w, scale.x, alpha) {
                    win.push(e);
                }
            }

            // Geometry animation (open, maximize, restore, unminimize).
            if let Some(mut a) = st.anim.get() {
                let t_h = crate::shell::titlebar_height(window);
                let actual = Rectangle::new(
                    loc - Point::from((0, t_h)),
                    (geo.size.w, geo.size.h + t_h).into(),
                ).to_f64();
                if let Some(shown) = a.advance(actual, geo.size) {
                    animating = true;
                    st.anim.set(Some(a));
                    let offset = (shift - origin).to_f64();
                    let actual = Rectangle::new(actual.loc + offset, actual.size);
                    let shown = Rectangle::new(shown.loc + offset, shown.size);
                    out.extend(crate::anim::transform(win, actual, shown, scale));
                } else {
                    st.anim.set(None);
                    out.extend(win);
                }
            } else {
                out.extend(win);
            }
        }
    }

    layer_elements(renderer, output, Layer::Bottom, scale, &mut out);
    layer_elements(renderer, output, Layer::Background, scale, &mut out);

    push_wallpaper(state, output, &mut out);

    SceneResult {
        elements: out,
        animating: animating | crate::ui::take_anim_running(),
    }
}

/// The wallpaper, drawn last (bottom-most).
pub(crate) fn push_wallpaper(state: &mut Brackhorn, output: &Output, out: &mut Vec<BrackhornElement>) {
    let Some(output_geo) = state.workspaces[state.active_ws].output_geometry(output) else {
        return;
    };
    let scale = Scale::from(output.current_scale().fractional_scale());
    let output_name = output.name();
    let phys = output_geo.size.to_f64().to_physical(scale).to_i32_round::<i32>();
    let size = (phys.w, phys.h);
    let stale = state.wallpapers.get(&output_name)
        .is_none_or(|w| w.size != size || w.generation != state.wallpaper_generation);
    if stale {
        if state.wallpaper_worker.is_none() {
            state.wallpaper_worker = Some(wallpaper_worker::Worker::new(&state.loop_handle));
        }
        state.wallpaper_worker.as_mut().unwrap().retain_outputs(&state.outputs);
        state.wallpaper_worker.as_mut().unwrap().request(
            output_name.clone(), size, state.wallpaper_generation, &state.theme,
        );
    }
    let renderer = state.backend.renderer();
    if let Some(wp) = state.wallpapers.get(&output_name)
        && let Ok(e) = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (0.0, 0.0),
            &wp.buffer,
            None,
            Some(Rectangle::from_size((wp.size.0 as f64, wp.size.1 as f64).into())),
            Some(output_geo.size),
            Kind::Unspecified,
        )
    {
        out.push(BrackhornElement::Memory(e));
    }

}
