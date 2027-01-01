//! What comes up while the pointer rests on an app on the bar: its windows, live and small, and what it plays, with its buttons. And the little
//! icons that are behind the arrow.

use brackhorn_ui::canvas::{Align, Fonts, Symbol, Weight};
use smithay::{
    backend::renderer::element::{Element, utils::{Relocate, RelocateRenderElement, RescaleRenderElement}},
    desktop::Window,
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Physical, Point, Rectangle, Scale},
};
use std::time::Duration;

use super::{Do, Fly, Pen, Song, Spot};
use crate::{handlers::xdg::{window_app_id, window_title}, render::{BrackhornElement, strip_id, window_clip, window_elements}, state::Brackhorn, theme::Palette, ui::Hit};

const PAD: f32 = 10.0;
const NAME: f32 = 36.0;
const SONG: f32 = 84.0;
const CELL: f32 = 46.0;
/// How long the pointer rests before it comes, and how long it may be away before it goes.
const RESTS: Duration = Duration::from_millis(420);
const AWAY: Duration = Duration::from_millis(260);

/// How wide each window's card is and how many fit, in `room`.
fn cards(n: usize, room: f32) -> (f32, usize) {
    let n = n.max(1);
    let w = (room / n as f32).min(226.0).floor();
    if w >= 130.0 { (w, n) } else { (130.0, ((room / 130.0) as usize).max(1)) }
}

/// Whether what plays is this app's, by what it calls itself on the bus ("org.mpris.MediaPlayer2.firefox.instance_1").
fn plays(bus: &str, app: &str, name: &str) -> bool {
    let said = bus.trim_start_matches("org.mpris.MediaPlayer2.").split('.').next().unwrap_or("").to_lowercase();
    let (said, last) = (said.trim_start_matches("brackhorn-").trim_start_matches("hearth-").to_string(), app.to_lowercase());
    let last = last.rsplit('.').next().unwrap_or("").trim_start_matches("brackhorn-").trim_start_matches("hearth-");
    !said.is_empty() && (said == last || said == name.to_lowercase() || (said.len() > 3 && last.starts_with(&said)))
}

impl Brackhorn {
    fn peeking(&self) -> bool { matches!(self.fly.open, Some(Fly::Peek { .. })) }

    /// The pointer went somewhere else: what it rests on comes up after a moment, what it left goes after one.
    pub fn rest_on(&mut self) {
        self.fly.rests += 1;
        let this = self.fly.rests;
        let on_app = matches!(self.ui.hover, Some(Hit::Task(_)));
        let wait = match (self.peeking(), on_app) {
            (true, true) => return self.peek(),
            (true, false) if self.ui.hover == Some(Hit::Fly) => return,
            (true, false) => AWAY,
            (false, true) if self.fly.open.is_none() && self.config.bar.pictures => RESTS,
            _ => return,
        };
        let _ = self.loop_handle.insert_source(Timer::from_duration(wait), move |_, _, state| {
            if state.fly.rests == this { if matches!(state.ui.hover, Some(Hit::Task(_))) { state.peek(); } else if state.peeking() { state.fly_close(); state.queue_redraw_all(); } }
            TimeoutAction::Drop
        });
    }

    /// A press anywhere on the bar: nothing comes up until the pointer goes to another app.
    pub fn rest_over(&mut self) { self.fly.rests += 1; }

    fn peek(&mut self) {
        let Some(Hit::Task(id)) = self.ui.hover else { return };
        if self.locked || self.ui.context_menu.is_some() || self.ui.launcher.is_open() || self.ui.slide.is_some() || self.overview_on() || self.pointer.is_grabbed() { return }
        let at = self.pointer.current_location();
        let Some(output) = self.output_under(at) else { return };
        let Some(geo) = self.output_geometry(&output) else { return };
        let info = self.ui_info(&output);
        let Some(item) = self.ui.bar_items(&info).into_iter().find(|i| i.windows.contains(&id)) else { return };
        let bar = crate::ui::bar_rect(geo, self.ui.edge);
        let middle = self.ui.bar_hits((bar.size.w, bar.size.h), &info).into_iter().find(|(_, h)| *h == item.hit).map(|(r, _)| r.loc + Point::from((r.size.w / 2, r.size.h / 2)));
        self.fly.near = middle.map_or(at, |m| (geo.loc + bar.loc + m).to_f64());
        self.fly.output = output.name();
        let name = item.app.map(|a| self.ui.apps[a].name.clone()).unwrap_or_else(|| item.app_id.clone());
        let was = self.peeking();
        self.fly.shown = None;
        self.fly.hover = None;
        self.fly.open = Some(Fly::Peek { windows: item.windows, app: item.app_id, name });
        self.fly_do(Do::Look);
        if !was {
            // (what plays goes on by itself while it's looked at)
            let _ = self.loop_handle.insert_source(Timer::from_duration(Duration::from_secs(1)), |_, _, state| {
                if !state.peeking() { return TimeoutAction::Drop }
                state.fly_do(Do::Look);
                TimeoutAction::ToDuration(Duration::from_secs(1))
            });
        }
        self.queue_redraw_all();
    }

    fn peek_windows(&self, ids: &[usize]) -> Vec<Window> {
        let all = self.window_list();
        ids.iter().filter_map(|i| all.iter().find(|w| w.id() == *i).cloned()).collect()
    }

    /// Its song, its windows with where each one's picture goes, and how big all of it is.
    fn peek_plan(&self, windows: &[usize], app: &str, name: &str) -> (Option<&Song>, Vec<(Window, (f32, f32, f32, f32))>, f32, (f32, f32)) {
        let song = self.fly.sound.song.as_ref().filter(|s| plays(&s.bus, app, name));
        let list = self.peek_windows(windows);
        // (a player with one window says what it plays, and that's enough)
        let own = song.is_some() && list.len() < 2 && !["firefox", "chrom", "brave", "edge", "browser"].iter().any(|b| app.to_lowercase().contains(b));
        let list = if own { Vec::new() } else { list };
        let room = self.fly_output().and_then(|o| self.output_geometry(&o)).map_or(800.0, |g| g.size.w as f32) - 48.0 - PAD * 2.0;
        let (w, fit) = cards(list.len(), room);
        let top = if song.is_some() { SONG } else { 0.0 };
        let pic = (w - 20.0, ((w - 20.0) * 0.62).round());
        let v: Vec<_> = list.into_iter().take(fit).enumerate().map(|(i, win)| (win, (PAD + w * i as f32 + 10.0, top + PAD + NAME, pic.0, pic.1))).collect();
        let (wide, high) = (PAD * 2.0 + w * v.len() as f32, top + if v.is_empty() { 0.0 } else { PAD * 2.0 + NAME + pic.1 + 10.0 });
        (song, v, w, (if song.is_some() { wide.max(420.0) } else { wide }, high))
    }

    /// The names' pictures, looked for before anything is drawn.
    pub(super) fn peek_pictures(&mut self, scale: f32) {
        let Some(Fly::Peek { app, .. }) = self.fly.open.clone() else { return };
        if let Some(n) = self.ui.icon_for_app_id(&app) { self.ui.icons.get(&n, (18.0 * scale).round() as u32); }
    }

    pub(super) fn peek_key(&self) -> String {
        match &self.fly.open {
            Some(Fly::Peek { windows, app, name }) => { let (_, v, _, _) = self.peek_plan(windows, app, name); format!("{:?}", v.iter().map(|(w, _)| (w.id(), window_title(w))).collect::<Vec<_>>()) }
            Some(Fly::Tray) => format!("{:?}", self.ui.tray_items.iter().map(|t| (t.id.clone(), t.icon_name.clone())).collect::<Vec<_>>()),
            _ => String::new(),
        }
    }

    pub(super) fn draw_peek<'a>(&'a self, windows: &[usize], app: &str, name: &str, scale: f32, f: &'a Fonts, p: &'a Palette) -> Pen<'a> {
        let (song, v, each, (w, h)) = self.peek_plan(windows, app, name);
        let mut d = Pen::new(w.max(60.0), h.max(20.0), scale, f, p, &self.fly.hover);
        let (text, soft) = (p.on_surface, p.on_surface_variant);
        if let Some(g) = song {
            match self.fly.art.as_ref().filter(|a| a.0 == g.art).and_then(|a| a.1.as_ref()) {
                Some(a) => d.c.image_cover(a, 14.0, 13.0, 58.0, 58.0, 8.0),
                None => { d.c.rounded_rect(14.0, 13.0, 58.0, 58.0, 8.0, p.surface_container_highest); d.c.symbol(Symbol::Music, 43.0, 42.0, 26.0, soft); }
            }
            let most = w - 86.0 - 130.0;
            let (title, by) = (d.cut(&g.title, 14.5, Weight::Medium, most), d.cut(if g.by.is_empty() { name } else { &g.by }, 12.5, Weight::Regular, most));
            d.text(&title, 86.0, 33.0, 14.5, Weight::Medium, Align::Start, text);
            d.text(&by, 86.0, 53.0, 12.5, Weight::Regular, Align::Start, soft);
            for (x, what) in [(w - 112.0, "Previous"), (w - 72.0, "PlayPause"), (w - 32.0, "Next")] { d.song_button(x, 42.0, what, g.playing); }
        }
        let icon = self.ui.icon_for_app_id(app).and_then(|n| self.ui.icons.seen(&n, (18.0 * scale).round() as u32));
        for (win, (x, y, pw, ph)) in &v {
            let (id, cx) = (win.id(), x - 10.0);
            let (card, close) = (Spot::Peek(id), Spot::PeekClose(id));
            let lit = d.over(&card) || d.over(&close);
            if lit { d.c.rounded_rect(cx, y - NAME, each, NAME + ph + 10.0, 10.0, text.with_alpha(0.09)); }
            d.spot((cx, y - NAME, each, NAME + ph + 10.0), card);
            if let Some(i) = &icon { d.c.image(i, *x, y - 27.0, 18.0, 18.0, 1.0); }
            let from = if icon.is_some() { x + 26.0 } else { *x };
            let t = d.cut(&window_title(win), 13.0, Weight::Regular, x + pw - from - 30.0);
            d.text(&t, from, y - 18.0, 13.0, Weight::Regular, Align::Start, text);
            let (bx, by) = (x + pw - 13.0, y - 18.0);
            if d.over(&close) { d.c.rounded_rect(bx - 13.0, by - 11.0, 26.0, 22.0, 6.0, brackhorn_ui::Color::rgba(0.82, 0.2, 0.22, 1.0)); }
            d.c.symbol(Symbol::Close, bx, by, 12.0, if lit { text } else { soft });
            d.spot((bx - 14.0, by - 14.0, 28.0, 28.0), close);
            d.c.rounded_rect(*x, *y, *pw, *ph, 6.0, p.surface_container_lowest);
        }
        d
    }

    /// The windows themselves, over their places on the panel.
    pub(super) fn peek_elements(&mut self, output: &Output, panel: Rectangle<f64, Logical>) -> Vec<BrackhornElement> {
        let Some(Fly::Peek { windows, app, name }) = self.fly.open.clone() else { return Vec::new() };
        let Some(geo) = self.output_geometry(output) else { return Vec::new() };
        let v = self.peek_plan(&windows, &app, &name).1;
        let scale = Scale::from(output.current_scale().fractional_scale());
        let high = geo.size.to_f64().to_physical(scale).to_i32_round::<i32>().h;
        let corner = panel.loc - geo.loc.to_f64();
        let mut out = Vec::new();
        let renderer = self.backend.renderer();
        for (w, (x, y, pw, ph)) in v {
            let size = w.geometry().size.to_f64();
            if size.w < 1.0 || size.h < 1.0 { continue }
            let k = (pw as f64 / size.w).min(ph as f64 / size.h).min(1.0);
            let at = Point::<f64, Logical>::from((corner.x + x as f64 + (pw as f64 - size.w * k) / 2.0, corner.y + y as f64 + (ph as f64 - size.h * k) / 2.0));
            let to: Point<i32, Physical> = at.to_physical(scale).to_i32_round();
            let loc: Point<i32, Physical> = (at - w.geometry().loc.to_f64()).to_physical(scale).to_i32_round();
            let content = Rectangle::new(to, size.to_physical(scale).to_i32_round());
            let mut e = Vec::new();
            window_elements(renderer, &w, loc, scale, 1.0, None, window_clip(&w, content, 6.0, scale, high), &mut e);
            let strip = strip_id(&w);
            out.extend(e.into_iter().filter(|e| strip.as_ref() != Some(e.id())).filter_map(crate::anim::to_inner)
                .map(|e| BrackhornElement::Small(RelocateRenderElement::from_element(RescaleRenderElement::from_element(e, to, Scale::from((k, k))), Point::<i32, Physical>::from((0, 0)), Relocate::Relative))));
        }
        out
    }

    pub(super) fn peek_pressed(&mut self, id: usize, close: bool) {
        let Some(w) = self.peek_windows(&[id]).pop() else { return };
        if !close { self.fly_close(); return self.activate_window(&w); }
        self.close_window(&w);
        let last = match &mut self.fly.open { Some(Fly::Peek { windows, .. }) => { windows.retain(|i| *i != id); windows.is_empty() } _ => false };
        if last { self.fly_close(); }
    }

    /// The right button on one of the little icons: its own menu.
    pub fn fly_right(&mut self) -> bool {
        let Some(Spot::Tray(i)) = self.fly_spot(self.pointer.current_location()) else { return false };
        self.open_context_menu(&Hit::Tray(i))
    }

    /// The little icons behind the arrow, in rows of three.
    pub(super) fn draw_tray<'a>(&'a self, scale: f32, f: &'a Fonts, p: &'a Palette) -> Pen<'a> {
        let icons = self.ui.tray_seen((20.0 * scale).ceil() as u32);
        let n = icons.len().max(1);
        let (cols, rows) = (n.min(3), n.div_ceil(3));
        let mut d = Pen::new(20.0 + cols as f32 * CELL, 20.0 + rows as f32 * CELL, scale, f, p, &self.fly.hover);
        for (at, (i, icon)) in icons.iter().enumerate() {
            let (x, y, spot) = (10.0 + (at % 3) as f32 * CELL, 10.0 + (at / 3) as f32 * CELL, Spot::Tray(*i));
            d.c.rounded_rect(x + 3.0, y + 3.0, CELL - 6.0, CELL - 6.0, 9.0, p.on_surface.with_alpha(if d.over(&spot) { 0.16 } else { 0.07 }));
            d.c.image(icon, x + CELL / 2.0 - 10.0, y + CELL / 2.0 - 10.0, 20.0, 20.0, 1.0);
            d.spot((x, y, CELL, CELL), spot);
        }
        d
    }
}

impl Pen<'_> {
    pub(super) fn song_button(&mut self, x: f32, cy: f32, what: &'static str, playing: bool) {
        let text = self.p.on_surface;
        if self.over(&Spot::Song(what)) { self.c.circle(x, cy, 17.0, text.with_alpha(0.12)); }
        let tri = |d: &mut Self, x: f32, way: f32| d.c.polygon(&[(x - 5.0 * way, cy - 6.0), (x + 5.0 * way, cy), (x - 5.0 * way, cy + 6.0)], text, 1.0, text);
        match what {
            "PlayPause" if playing => { self.c.rounded_rect(x - 6.0, cy - 7.0, 4.0, 14.0, 1.0, text); self.c.rounded_rect(x + 2.0, cy - 7.0, 4.0, 14.0, 1.0, text); }
            "PlayPause" => self.c.polygon(&[(x - 5.0, cy - 8.0), (x + 8.0, cy), (x - 5.0, cy + 8.0)], text, 1.0, text),
            "Next" => { tri(self, x - 1.0, 1.0); self.c.rounded_rect(x + 5.0, cy - 6.5, 2.0, 13.0, 0.0, text); }
            _ => { tri(self, x + 1.0, -1.0); self.c.rounded_rect(x - 7.0, cy - 6.5, 2.0, 13.0, 0.0, text); }
        }
        self.spot((x - 18.0, cy - 18.0, 36.0, 36.0), Spot::Song(what));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_windows_fit_the_screen() {
        assert_eq!(cards(1, 1200.0), (226.0, 1));
        assert_eq!(cards(3, 1200.0), (226.0, 3));
        assert_eq!(cards(8, 1200.0), (150.0, 8));
        let (w, n) = cards(40, 1200.0);
        assert!(w * n as f32 <= 1200.0 && n == 9);
        assert_eq!(cards(5, 60.0).1, 1);
    }

    #[test]
    fn a_song_is_shown_on_the_app_that_plays_it() {
        assert!(plays("org.mpris.MediaPlayer2.firefox.instance_1_42", "firefox", "Firefox"));
        assert!(plays("org.mpris.MediaPlayer2.brackhorn-music", "brackhorn-music", "Music"));
        assert!(plays("org.mpris.MediaPlayer2.spotify", "com.spotify.Client", "Spotify"));
        assert!(!plays("org.mpris.MediaPlayer2.vlc", "brackhorn-files", "Files"));
        assert!(!plays("org.mpris.MediaPlayer2.", "x", "X"));
    }
}
