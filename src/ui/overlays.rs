//! Power menu, window switcher, OSD, notifications, snap preview and title bars.

use smithay::{
    backend::renderer::gles::GlesRenderer,
    utils::{Logical, Point, Rectangle},
};

use crate::config::Edge;
use super::{
    Hit, Layer, bar::{bar_rect, beside}, PowerAction, Ui, UiInfo,
    canvas::{Align, Canvas, Symbol, Weight},
    hash_of, rk, solid,
};
use crate::{render::BrackhornElement, shell::TITLEBAR};

const MENU_W: i32 = 232;
const MENU_ITEM_H: i32 = 48;
const TOAST_W: i32 = 380;
/// With a button on it.
const TOAST_WIDE: i32 = 410;
const TOAST_H: i32 = 76;
/// A notice shows this many lines of its words at most; each after the first makes it this much taller.
const TOAST_LINES: usize = 4;
const TOAST_LINE_H: i32 = 18;
const SWITCH_TILE: i32 = 104;
/// Title bar button width, as on Windows 10.
const BTN_W: f32 = 46.0;
const VOLUME_IN: std::time::Duration = std::time::Duration::from_millis(250);
const VOLUME_OUT: std::time::Duration = std::time::Duration::from_millis(150);
pub(super) const CLOSE_RED: crate::theme::Color = crate::theme::Color::rgba(0.91, 0.07, 0.14, 1.0);

/// Title bar buttons, right to left.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleButton {
    Close = 0,
    Maximize = 1,
    Minimize = 2,
}

impl TitleButton {
    pub fn of(fixed: bool, child: bool) -> &'static [TitleButton] {
        use TitleButton::*;
        match (fixed, child) { (false, _) => &[Close, Maximize, Minimize], (true, false) => &[Close, Minimize], (true, true) => &[Close] }
    }
}

fn snap_strips(w: i32, h: i32, r: i32) -> [(i32, i32, i32, i32, f32); 7] {
    [
        (r, 0, w - 2 * r, 2, 0.7), (r, h - 2, w - 2 * r, 2, 0.7),
        (0, r, 2, h - 2 * r, 0.7), (w - 2, r, 2, h - 2 * r, 0.7),
        (r, 0, w - 2 * r, h, 0.18),
        (0, r, r, h - 2 * r, 0.18), (w - r, r, r, h - 2 * r, 0.18),
    ]
}

impl Ui {
    pub fn power_actions(&self) -> Vec<PowerAction> {
        let mut actions = Vec::new();
        if crate::session::game_mode().is_some() { actions.push(PowerAction::GameMode); }
        actions.push(PowerAction::Lock);
        actions.extend([
            PowerAction::Suspend,
            PowerAction::Logout,
            PowerAction::Reboot,
            PowerAction::Shutdown,
        ]);
        actions
    }

    /// Opens upwards from the start menu's power button (or the taskbar corner).
    fn power_menu_rect(&self, output: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let n = self.power_actions().len() as i32;
        let h = n * MENU_ITEM_H + 16;
        let free = beside(output, self.edge);
        if self.launcher.is_open() {
            // (above its button, which is at the foot of the start menu)
            let card = super::launcher::card_rect(output, self.edge, &self.start);
            let x = if self.start.look == crate::start::Look::Lumen { card.loc.x + 10 } else { card.loc.x + card.size.w - MENU_W - 12 };
            return Rectangle::new((x, (card.loc.y + card.size.h - 66 - h).max(4)).into(), (MENU_W, h).into());
        }
        let x = if self.edge == Edge::Right { free.size.w - MENU_W - 8 } else { free.loc.x + 8 };
        let y = if self.edge == Edge::Bottom { free.size.h - 8 - h } else { free.loc.y + 8 };
        Rectangle::new((x, y).into(), (MENU_W, h).into())
    }

    /// A notice's words in lines that fit it.
    pub fn toast_lines(&self, n: &super::Notification) -> Vec<String> {
        let room = match self.toast_button(n) { Some((_, w)) => TOAST_WIDE as f32 - 88.0 - w - 12.0, None => TOAST_W as f32 - 88.0 };
        Canvas::wrap(&self.fonts, &n.body, 13.0, Weight::Regular, room, TOAST_LINES)
    }

    /// The first of a notice's buttons, which stands on it, and how wide that is. The others are on the bell.
    fn toast_button<'a>(&self, n: &'a super::Notification) -> Option<(&'a (String, String), f32)> {
        let a = n.actions.iter().find(|a| a.0 != "default" && !a.1.trim().is_empty())?;
        Some((a, (Canvas::text_width(&self.fonts, &a.1, 14.0, Weight::Medium) + 36.0).ceil().min(150.0)))
    }

    /// Where it stands on the notice: as far from its end as its picture is from the beginning.
    fn toast_button_rect(&self, output: Rectangle<i32, Logical>, i: usize) -> Option<Rectangle<i32, Logical>> {
        let (r, (_, w)) = (self.toast_rect(output, i), self.toast_button(self.notifications.get(i)?)?);
        Some(Rectangle::new((r.loc.x + r.size.w - 16 - w as i32, r.loc.y + (r.size.h - 36) / 2).into(), (w as i32, 36).into()))
    }

    /// Toasts stack upwards from the bottom-right corner, above the taskbar, each as tall as its words.
    fn toast_rect(&self, output: Rectangle<i32, Logical>, i: usize) -> Rectangle<i32, Logical> {
        let tall = |n: &super::Notification| TOAST_H + (n.lines.len() as i32 - 1).max(0) * TOAST_LINE_H;
        let below: i32 = self.notifications.iter().take(i).map(|n| tall(n) + 8).sum();
        let h = self.notifications.get(i).map_or(TOAST_H, tall);
        let free = beside(output, self.edge);
        let w = if self.notifications.get(i).is_some_and(|n| self.toast_button(n).is_some()) { TOAST_WIDE } else { TOAST_W };
        Rectangle::new(
            (free.loc.x + free.size.w - w - 12, free.loc.y + free.size.h - 12 - below - h).into(),
            (w, h).into(),
        )
    }

    fn context_menu_rect(&self, output: Rectangle<i32, Logical>) -> Option<Rectangle<i32, Logical>> {
        let menu = self.context_menu.as_ref()?;
        let (w, h) = menu.size;
        let x = menu.anchor.x.clamp(4, (output.size.w - w - 4).max(4));
        let y = if menu.up { menu.anchor.y - h } else { menu.anchor.y };
        Some(Rectangle::new((x, y.clamp(4, (output.size.h - h - 4).max(4))).into(), (w, h).into()))
    }

    /// The menu beside it, level with the line it belongs to where that fits.
    fn more_menu_rect(&self, output: Rectangle<i32, Logical>) -> Option<Rectangle<i32, Logical>> {
        let (menu, main) = (self.context_menu.as_ref()?, self.context_menu_rect(output)?);
        let at = menu.more?;
        let (w, h) = menu.more_size;
        let down: i32 = menu.rows[..at.min(menu.rows.len())].iter().map(super::MenuRow::height).sum();
        let right = main.loc.x + main.size.w + 4;
        let x = if right + w <= output.size.w - 4 { right } else { (main.loc.x - w - 4).max(4) };
        let free = beside(output, self.edge);
        let most = (free.loc.y + free.size.h - h - 4).max(4);
        Some(Rectangle::new((x, (main.loc.y + down + if menu.title.is_empty() { 0 } else { super::MENU_TITLE }).clamp(4, most)).into(), (w, h).into()))
    }

    pub fn volume_rect(&self, output: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        let (w, h) = (360, 104);
        let free = beside(output, self.edge);
        // (next to its button: the far end of the bar)
        let x = if self.edge == Edge::Left { free.loc.x + 8 } else { free.loc.x + free.size.w - w - 8 };
        let y = if self.edge == Edge::Top { free.loc.y + 8 } else { free.loc.y + free.size.h - h - 8 };
        Rectangle::new((x, y).into(), (w, h).into())
    }

    /// The slider track within the flyout, relative to the output.
    pub fn volume_track(&self, output: Rectangle<i32, Logical>) -> (f64, f64, f64) {
        let r = self.volume_rect(output);
        let x = r.loc.x as f64 + 64.0;
        let w = r.size.w as f64 - 64.0 - 70.0;
        let y = r.loc.y as f64 + 68.0;
        (x, w, y)
    }

    fn switcher_rect(&self, output: Rectangle<i32, Logical>) -> Option<Rectangle<i32, Logical>> {
        let n = self.switcher.as_ref()?.windows.len().min(10) as i32;
        let w = n * SWITCH_TILE + 32;
        let h = SWITCH_TILE + 64;
        Some(Rectangle::new(
            ((output.size.w - w) / 2, (output.size.h - h) / 2).into(),
            (w, h).into(),
        ))
    }

    /// Hit test the shell UI at `pos` (global logical coordinates).
    pub fn hit_test(&mut self, output: Rectangle<i32, Logical>, pos: Point<f64, Logical>, info: &UiInfo) -> Option<Hit> {
        let local = pos - output.loc.to_f64();
        let inside = |r: Rectangle<i32, Logical>| r.to_f64().contains(local);
        let bar = bar_rect(output, self.edge);
        let on_bar = info.bar && !info.fullscreen && self.bar_there(output) && inside(bar);

        if self.volume_flyout.is_some() {
            let r = self.volume_rect(output);
            if inside(r) {
                let (tx, tw, ty) = self.volume_track(output);
                if local.x < r.loc.x as f64 + 52.0 && (local.y - ty).abs() < 22.0 {
                    return Some(Hit::VolumeMute);
                }
                if local.x >= tx - 10.0 && local.x <= tx + tw + 10.0 && (local.y - ty).abs() < 18.0 {
                    return Some(Hit::VolumeSlider(((local.x - tx) / tw).clamp(0.0, 1.0) as f32));
                }
                return Some(Hit::VolumeFlyout);
            }
            if !on_bar {
                return Some(Hit::VolumeBackdrop);
            }
        }
        if let Some(rect) = self.context_menu_rect(output) {
            if let Some(menu) = self.context_menu.as_ref() {
                if let Some(r) = self.more_menu_rect(output).filter(|r| inside(*r)) {
                    let rows = menu.more.and_then(|i| menu.rows.get(i)).map(|r| r.more.as_slice()).unwrap_or_default();
                    return Some(super::row_at(rows, false, local.y - r.loc.y as f64).filter(|i| rows[*i].usable()).map_or(Hit::Aside, Hit::MenuMore));
                }
                if inside(rect) {
                    return Some(super::row_at(&menu.rows, !menu.title.is_empty(), local.y - rect.loc.y as f64).filter(|i| menu.rows[*i].usable()).map_or(Hit::Aside, Hit::MenuItem));
                }
            }
            return Some(Hit::MenuBackdrop);
        }
        if let Some(view) = &info.settings
            && !on_bar
            && let Some(hit) = self.settings_hit(output, pos, view)
        {
            return Some(hit);
        }
        if self.power_menu.is_some() {
            let menu = self.power_menu_rect(output);
            if inside(menu) {
                let idx = ((local.y - menu.loc.y as f64 - 8.0) / MENU_ITEM_H as f64).floor();
                let actions = self.power_actions();
                if idx >= 0.0 && (idx as usize) < actions.len() {
                    return Some(Hit::PowerItem(actions[idx as usize]));
                }
                return Some(Hit::PowerBackdrop);
            }
            if !on_bar {
                return Some(Hit::PowerBackdrop);
            }
        }
        if self.launcher.is_open() && !on_bar {
            return Some(self.launcher_hit(output, pos));
        }
        if let Some(rect) = self.switcher_rect(output)
            && inside(rect)
        {
            let i = ((local.x - rect.loc.x as f64 - 16.0) / SWITCH_TILE as f64).floor();
            return Some(Hit::SwitcherItem(i.max(0.0) as usize));
        }
        for (i, n) in self.notifications.iter().take(4).enumerate() {
            if self.toast_button_rect(output, i).is_some_and(&inside) { return Some(Hit::NotificationButton(n.id)); }
            if inside(self.toast_rect(output, i)) {
                return Some(Hit::Notification(n.id));
            }
        }
        if on_bar {
            let hits = self.bar_hits((bar.size.w, bar.size.h), info);
            let p: Point<i32, Logical> = (local - bar.loc.to_f64()).to_i32_floor();
            return Some(
                hits.into_iter()
                    .find(|(r, _)| r.contains(p))
                    .map(|(_, h)| h)
                    .unwrap_or(Hit::BarEmpty),
            );
        }
        None
    }

    /// Overlay elements for one output, front to back.
    pub fn overlay_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output: Rectangle<i32, Logical>,
        scale: f64,
        settings: Option<&super::settings::SettingsView>,
    ) -> Vec<BrackhornElement> {
        let mut out = Vec::new();
        self.volume_element(renderer, output_name, output, scale, &mut out);
        self.context_menu_element(renderer, output_name, output, scale, &mut out);
        self.power_menu_element(renderer, output_name, output, scale, &mut out);
        self.osd_element(renderer, output_name, output, scale, &mut out);
        self.toast_elements(renderer, output_name, output, scale, &mut out);
        self.switcher_element(renderer, output_name, output, scale, &mut out);
        if let Some(view) = settings {
            self.settings_elements(renderer, output_name, output, scale, view, &mut out);
        }
        out
    }

    fn cached(
        &mut self,
        renderer: &mut GlesRenderer,
        cache_key: String,
        rect: Rectangle<i32, Logical>,
        key: u64,
        output: Rectangle<i32, Logical>,
        scale: f64,
        alpha: f32,
        draw: impl FnOnce(&mut Ui, f32) -> Canvas,
    ) -> Option<BrackhornElement> {
        let stale = self
            .overlays
            .get(&cache_key)
            .and_then(|v| v.first())
            .is_none_or(|l| l.key != key);
        if stale {
            let canvas = draw(self, scale as f32);
            self.overlays
                .insert(cache_key.clone(), vec![Layer::from_canvas(&canvas, rect, key)]);
        }
        self.overlays
            .get(&cache_key)?
            .first()?
            .element(renderer, output.loc, scale, alpha, Point::default())
    }

    fn volume_element(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output: Rectangle<i32, Logical>,
        scale: f64,
        out: &mut Vec<BrackhornElement>,
    ) {
        let key_name = format!("{output_name}/volume");
        // Windows 10 flyout: rises a little and fades in; reverses smoothly
        // if toggled mid-way.
        let open = self.volume_flyout.is_some();
        if open {
            self.volume_anim.retarget(1.0, VOLUME_IN, super::Curve::FLUENT_DECELERATE);
        } else {
            self.volume_anim.retarget(0.0, VOLUME_OUT, super::Curve::FLUENT_ACCELERATE);
        }
        let v = self.volume_anim.value();
        if !open {
            if v > 0.001
                && let Some(e) = self
                    .overlays
                    .get(&key_name)
                    .and_then(|l| l.first())
                    .and_then(|l| l.element(renderer, output.loc, scale, v as f32, (0.0, 0.0).into()))
            {
                out.push(e);
            }
            return;
        }
        let rect = self.volume_rect(output);
        let (vol, muted) = self.volume.unwrap_or((0.0, false));
        let hover = format!("{:?}", self.hover);
        let key = hash_of(&(rk(rect), (vol * 1000.0) as i32, muted, hover, (scale * 1000.0) as i64));
        let (tx, tw, ty) = self.volume_track(output);
        let track = (tx - rect.loc.x as f64, tw, ty - rect.loc.y as f64);
        let mute_hover = self.hover == Some(Hit::VolumeMute);
        let stale = self
            .overlays
            .get(&format!("{output_name}/volume"))
            .and_then(|v| v.first())
            .is_none_or(|l| l.key != key);
        if stale {
            let p = self.palette.clone();
            let fonts = self.fonts.clone();
            let (w, h) = (rect.size.w as f32, rect.size.h as f32);
            let mut c = Canvas::new(w, h, scale as f32);
            c.rounded_rect(0.0, 0.0, w, h, 8.0, p.surface.with_alpha(self.solid));
            c.rounded_rect_outline(0.0, 0.0, w, h, 8.0, 1.0, p.outline_variant.with_alpha(0.6));
            c.text(&fonts, "Speakers", 20.0, 26.0, 13.0, Weight::Medium, Align::Start, p.on_surface_variant);
            let (tx, tw, ty) = (track.0 as f32, track.1 as f32, track.2 as f32);
            if mute_hover {
                c.circle(30.0, ty, 20.0, p.secondary_container.with_alpha(0.3));
            }
            let sym = super::bar::volume_symbol(Some((vol, muted)));
            c.symbol(sym, 30.0, ty, 22.0, p.on_surface);
            let v = if muted { 0.0 } else { vol.clamp(0.0, 1.0) };
            c.control_slider(tx, ty, tw, v, p.controls(), !muted);
            let pct = format!("{}", (vol * 100.0).round() as i32);
            c.text(&fonts, &pct, w - 24.0, ty, 13.0, Weight::Medium, Align::End, if muted { p.on_surface_variant } else { p.on_surface });
            self.overlays.insert(key_name.clone(), vec![Layer::from_canvas(&c, rect, key)]);
        }
        if let Some(e) = self
            .overlays
            .get(&key_name)
            .and_then(|l| l.first())
            .and_then(|l| l.element(renderer, output.loc, scale, v as f32, (0.0, 0.0).into()))
        {
            out.push(e);
        }
    }

    fn context_menu_element(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output: Rectangle<i32, Logical>,
        scale: f64,
        out: &mut Vec<BrackhornElement>,
    ) {
        let Some(rect) = self.context_menu_rect(output) else { return };
        let Some(menu) = self.context_menu.clone() else { return };
        let (main, more) = match menu.keyed.as_ref().or(self.hover.as_ref()) { Some(Hit::MenuItem(i)) => (Some(*i), None), Some(Hit::MenuMore(i)) => (menu.more, Some(*i)), _ => (menu.more, None) };
        let alpha = super::anim_t(menu.opened, std::time::Duration::from_millis(100)) as f32;
        if let Some((r, row)) = self.more_menu_rect(output).zip(menu.more.and_then(|i| menu.rows.get(i))) {
            let key = hash_of(&(rk(r), format!("{:?}", row.more), more, (scale * 1000.0) as i64));
            let e = self.cached(renderer, format!("{output_name}/context-more"), r, key, output, scale, 1.0, |ui, s| ui.draw_menu(r, "", &row.more, more, s));
            out.extend(e);
        }
        let key = hash_of(&(rk(rect), &menu.title, format!("{:?}", menu.rows), main, (scale * 1000.0) as i64));
        let e = self.cached(renderer, format!("{output_name}/context"), rect, key, output, scale, alpha, |ui, s| ui.draw_menu(rect, &menu.title, &menu.rows, main, s));
        out.extend(e);
    }

    fn draw_menu(&mut self, rect: Rectangle<i32, Logical>, title: &str, rows: &[super::MenuRow], hover: Option<usize>, s: f32) -> Canvas {
        let (p, fonts) = (self.palette.clone(), self.fonts.clone());
        let (w, h) = (rect.size.w as f32, rect.size.h as f32);
        let mut c = Canvas::new(w, h, s);
        c.rounded_rect(0.0, 0.0, w, h, 10.0, p.surface_container.with_alpha(self.solid));
        c.rounded_rect_outline(0.0, 0.0, w, h, 10.0, 1.0, p.outline_variant.with_alpha(0.6));
        let mut y = super::MENU_PAD as f32;
        if !title.is_empty() {
            let title = Canvas::ellipsize(&fonts, title, 12.0, Weight::Medium, w - 32.0);
            c.text(&fonts, &title, 18.0, y + 14.0, 12.0, Weight::Medium, Align::Start, p.on_surface_variant);
            c.rounded_rect(14.0, y + 29.0, w - 28.0, 1.0, 0.0, p.outline_variant);
            y += super::MENU_TITLE as f32;
        }
        for (i, r) in rows.iter().enumerate() {
            let high = r.height() as f32;
            let mid = y + high / 2.0;
            if r.label.is_empty() {
                c.rounded_rect(14.0, mid.round(), w - 28.0, 1.0, 0.0, p.outline_variant);
            } else if r.action.is_none() && r.more.is_empty() {
                c.text(&fonts, &Canvas::ellipsize(&fonts, &r.label, 12.5, Weight::Regular, w - 36.0), 18.0, mid, 12.5, Weight::Regular, Align::Start, p.on_surface_variant);
            } else {
                if hover == Some(i) && r.usable() { c.rounded_rect(6.0, y, w - 12.0, high, 7.0, p.on_surface.with_alpha(0.09)); }
                let mut x = 20.0;
                if let Some(on) = r.tick {
                    if on { c.line(x - 1.0, mid, x + 3.0, mid + 4.0, 1.6, p.primary); c.line(x + 3.0, mid + 4.0, x + 10.0, mid - 4.0, 1.6, p.primary); }
                    x += 22.0;
                }
                let color = if r.danger { p.error } else { p.on_surface };
                let color = if r.usable() { color } else { color.with_alpha(0.4) };
                let mut end = w - 20.0;
                if !r.more.is_empty() { c.symbol(Symbol::ChevronRight, w - 22.0, mid, 14.0, p.on_surface_variant); end -= 22.0; }
                else if !r.keys.is_empty() { c.text(&fonts, &r.keys, end, mid, 12.5, Weight::Regular, Align::End, p.on_surface_variant); end -= Canvas::text_width(&fonts, &r.keys, 12.5, Weight::Regular) + 12.0; }
                c.text(&fonts, &Canvas::ellipsize(&fonts, &r.label, 14.0, Weight::Regular, end - x), x, mid, 14.0, Weight::Regular, Align::Start, color);
            }
            y += high;
        }
        c
    }

    fn power_menu_element(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output: Rectangle<i32, Logical>,
        scale: f64,
        out: &mut Vec<BrackhornElement>,
    ) {
        let Some(opened) = self.power_menu else {
            return;
        };
        let rect = self.power_menu_rect(output);
        let hover = match &self.hover {
            Some(Hit::PowerItem(a)) => Some(*a),
            _ => None,
        };
        let key = hash_of(&(rk(rect), format!("{hover:?}"), (scale * 1000.0) as i64));
        let alpha = super::anim_t(opened, std::time::Duration::from_millis(120)) as f32;
        let actions = self.power_actions();
        let e = self.cached(renderer, format!("{output_name}/power"), rect, key, output, scale, alpha, |ui, s| {
            let p = ui.palette.clone();
            let fonts = ui.fonts.clone();
            let (w, h) = (rect.size.w as f32, rect.size.h as f32);
            let mut c = Canvas::new(w, h, s);
            // Same surface + outline as the Alt-Tab switcher (white in light mode).
            c.rounded_rect(0.0, 0.0, w, h, 20.0, p.surface.with_alpha(ui.solid));
            c.rounded_rect_outline(0.0, 0.0, w, h, 20.0, 1.0, p.outline_variant.with_alpha(0.6));
            for (i, action) in actions.iter().enumerate() {
                let y = 8.0 + i as f32 * MENU_ITEM_H as f32;
                let danger = matches!(action, PowerAction::Shutdown | PowerAction::Reboot);
                if hover == Some(*action) {
                    let bg = if danger { p.error.with_alpha(0.16) } else { p.secondary_container.with_alpha(0.3) };
                    c.rounded_rect(8.0, y, w - 16.0, MENU_ITEM_H as f32, 14.0, bg);
                }
                let sym = match action {
                    PowerAction::GameMode => Symbol::Gamepad,
                    PowerAction::Lock => Symbol::Lock,
                    PowerAction::Suspend => Symbol::Sleep,
                    PowerAction::Logout => Symbol::Logout,
                    PowerAction::Reboot => Symbol::Restart,
                    PowerAction::Shutdown => Symbol::Power,
                };
                let color = if danger && hover == Some(*action) { p.error } else { p.on_surface };
                let cy = y + MENU_ITEM_H as f32 / 2.0;
                c.symbol(sym, 34.0, cy, 20.0, p.on_surface_variant);
                c.text(&fonts, action.label(), 58.0, cy, 14.0, Weight::Medium, Align::Start, color);
            }
            c
        });
        out.extend(e);
    }

    fn osd_element(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output: Rectangle<i32, Logical>,
        scale: f64,
        out: &mut Vec<BrackhornElement>,
    ) {
        let Some(osd) = &self.osd else {
            return;
        };
        let (symbol, text, value) = (osd.symbol, osd.text.clone(), osd.value);
        let w = 320;
        let h = 60;
        let rect = Rectangle::new(((output.size.w - w) / 2, output.size.h - h - 96).into(), (w, h).into());
        let key = hash_of(&(&text, value.map(|v| (v * 100.0) as i32), format!("{symbol:?}"), (scale * 1000.0) as i64));
        let e = self.cached(renderer, format!("{output_name}/osd"), rect, key, output, scale, 1.0, |ui, s| {
            let p = ui.palette.clone();
            let fonts = ui.fonts.clone();
            let (w, h) = (w as f32, h as f32);
            let mut c = Canvas::new(w, h, s);
            // Same surface as the tray/context menu (white in light mode).
            let accent = matches!(symbol, Symbol::Vrr);
            let (bg, fg) = if accent { p.accent_fill() } else { (p.surface, p.on_surface) };
            c.rounded_rect(0.0, 0.0, w, h, h / 2.0, bg);
            if !accent {
                c.rounded_rect_outline(0.0, 0.0, w, h, h / 2.0, 1.0, p.outline_variant.with_alpha(0.6));
            }
            c.symbol(symbol, 32.0, h / 2.0, 22.0, fg);
            match value {
                Some(v) => {
                    let track_x = 60.0;
                    let track_w = w - track_x - 64.0;
                    c.rounded_rect(track_x, h / 2.0 - 3.0, track_w, 6.0, 3.0, fg.with_alpha(0.25));
                    c.rounded_rect(track_x, h / 2.0 - 3.0, track_w * v.clamp(0.0, 1.0), 6.0, 3.0, if accent { fg } else { p.primary });
                    c.text(&fonts, &text, w - 24.0, h / 2.0, 14.0, Weight::Medium, Align::End, fg);
                }
                None => {
                    c.text(&fonts, &text, 60.0, h / 2.0, 15.0, Weight::Medium, Align::Start, fg);
                }
            }
            c
        });
        out.extend(e);
    }

    fn toast_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output: Rectangle<i32, Logical>,
        scale: f64,
        out: &mut Vec<BrackhornElement>,
    ) {
        let toasts: Vec<_> = self.notifications.iter().take(4).cloned().collect();
        for (i, n) in toasts.into_iter().enumerate() {
            let rect = self.toast_rect(output, i);
            let hovered = self.hover == Some(Hit::Notification(n.id));
            let on_button = self.hover == Some(Hit::NotificationButton(n.id));
            let button = self.toast_button(&n).map(|(a, w)| (a.1.clone(), w));
            let key = hash_of(&(n.id, &n.summary, &n.body, &n.icon, hovered, on_button, button.as_ref().map(|b| b.0.as_str()), rk(rect), (scale * 1000.0) as i64));
            let alpha = super::anim_t(n.created, std::time::Duration::from_millis(180)) as f32;
            let e = self.cached(
                renderer,
                format!("{output_name}/toast/{}", n.id),
                rect,
                key,
                output,
                scale,
                alpha,
                |ui, s| {
                    let p = ui.palette.clone();
                    let fonts = ui.fonts.clone();
                    let (w, h) = (rect.size.w as f32, rect.size.h as f32);
                    let mut c = Canvas::new(w, h, s);
                    let bg = if hovered { p.surface_container_highest } else { p.surface_container_high };
                    c.rounded_rect(0.0, 0.0, w, h, 20.0, bg);
                    c.rounded_rect_outline(0.0, 0.0, w, h, 20.0, 1.0, p.outline_variant.with_alpha(0.4));
                    let icon_px = (40.0 * s).round() as u32;
                    let icon = (!n.icon.is_empty())
                        .then(|| ui.icons.get(&n.icon, icon_px).cloned())
                        .flatten()
                        .or_else(|| {
                            ui.icon_for_app_id(&n.app_name)
                                .and_then(|name| ui.icons.get(&name, icon_px).cloned())
                        });
                    match icon {
                        Some(icon) => c.image(&icon, 16.0, (h - 40.0) / 2.0, 40.0, 40.0, 1.0),
                        None => {
                            c.circle(36.0, h / 2.0, 20.0, p.primary_container);
                            c.symbol(Symbol::Bell, 36.0, h / 2.0, 20.0, p.on_primary_container);
                        }
                    }
                    let tx = 72.0;
                    let tw = w - tx - 16.0 - button.as_ref().map_or(0.0, |b| b.1 + 12.0);
                    if let Some((words, bw)) = &button {
                        let (bg, fg) = p.accent_fill();
                        let (x, y) = (w - 16.0 - bw, (h - 36.0) / 2.0);
                        c.rounded_rect(x, y, *bw, 36.0, 18.0, if on_button { bg.layer(fg, 0.1) } else { bg });
                        let words = Canvas::ellipsize(&fonts, words, 14.0, Weight::Medium, bw - 20.0);
                        c.text(&fonts, &words, x + bw / 2.0, h / 2.0, 14.0, Weight::Medium, Align::Center, fg);
                    }
                    let summary = Canvas::ellipsize(&fonts, &n.summary, 14.0, Weight::Medium, tw);
                    // (the middle of the title and its words together stays in the middle of the notice)
                    let mut y = (h - n.lines.len() as f32 * TOAST_LINE_H as f32) / 2.0;
                    c.text(&fonts, &summary, tx, y, 14.0, Weight::Medium, Align::Start, p.on_surface);
                    y += 21.0;
                    for line in &n.lines {
                        c.text(&fonts, line, tx, y, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
                        y += TOAST_LINE_H as f32;
                    }
                    c
                },
            );
            out.extend(e);
        }
    }

    pub(crate) fn switcher_element(
        &mut self,
        renderer: &mut GlesRenderer,
        output_name: &str,
        output: Rectangle<i32, Logical>,
        scale: f64,
        out: &mut Vec<BrackhornElement>,
    ) {
        let Some(rect) = self.switcher_rect(output) else {
            return;
        };
        let Some(sw) = &self.switcher else {
            return;
        };
        let items: Vec<(String, String)> = sw
            .windows
            .iter()
            .take(10)
            .map(|w| (crate::handlers::xdg::window_app_id(w), crate::handlers::xdg::window_title(w)))
            .collect();
        let index = sw.index.min(items.len().saturating_sub(1));
        let key = hash_of(&(&items, index, rk(rect), (scale * 1000.0) as i64));
        let e = self.cached(renderer, format!("{output_name}/switcher"), rect, key, output, scale, 1.0, |ui, s| {
            let p = ui.palette.clone();
            let fonts = ui.fonts.clone();
            let (w, h) = (rect.size.w as f32, rect.size.h as f32);
            let mut c = Canvas::new(w, h, s);
            c.rounded_rect(0.0, 0.0, w, h, 28.0, p.surface.with_alpha(ui.solid));
            c.rounded_rect_outline(0.0, 0.0, w, h, 28.0, 1.0, p.outline_variant.with_alpha(0.6));
            let icon_px = (56.0 * s).round() as u32;
            for (i, (app_id, _)) in items.iter().enumerate() {
                let x = 16.0 + i as f32 * SWITCH_TILE as f32;
                if i == index {
                    c.rounded_rect(x + 4.0, 12.0, SWITCH_TILE as f32 - 8.0, SWITCH_TILE as f32 - 8.0, 20.0, p.secondary_container);
                    c.rounded_rect_outline(x + 4.0, 12.0, SWITCH_TILE as f32 - 8.0, SWITCH_TILE as f32 - 8.0, 20.0, 2.0, p.primary);
                }
                let icon = ui
                    .icon_for_app_id(app_id)
                    .and_then(|name| ui.icons.get(&name, icon_px).cloned())
                    .or_else(|| ui.icons.get("application-x-executable", icon_px).cloned());
                let ix = x + (SWITCH_TILE as f32 - 56.0) / 2.0;
                match icon {
                    Some(icon) => c.image(&icon, ix, 12.0 + (SWITCH_TILE as f32 - 8.0 - 56.0) / 2.0, 56.0, 56.0, 1.0),
                    None => c.circle(x + SWITCH_TILE as f32 / 2.0, 12.0 + (SWITCH_TILE as f32 - 8.0) / 2.0, 26.0, p.tertiary_container),
                }
            }
            if let Some((_, title)) = items.get(index) {
                let title = Canvas::ellipsize(&fonts, title, 14.0, Weight::Medium, w - 32.0);
                c.text(&fonts, &title, w / 2.0, h - 26.0, 14.0, Weight::Medium, Align::Center, p.on_surface);
            }
            c
        });
        out.extend(e);
    }

    /// A snap preview uses GPU rectangles and four tiny cached corner textures.
    /// Switching targets never rasterizes or uploads a screen-sized image.
    pub fn snap_elements(&mut self, renderer: &mut GlesRenderer, output: Rectangle<i32, Logical>, scale: f64) -> Vec<BrackhornElement> {
        let Some(rect) = self.snap_preview.filter(|rect| output.overlaps(*rect)) else { return vec![] };
        let inset = Rectangle::new(rect.loc + Point::from((6, 6)), rect.size - smithay::utils::Size::from((12, 12)));
        if inset.size.w <= 0 || inset.size.h <= 0 { return vec![]; }
        let r = (self.radius + 8.0).ceil().min((inset.size.w / 2) as f32).min((inset.size.h / 2) as f32).max(1.0) as i32;
        let (x, y, w, h) = (inset.loc.x, inset.loc.y, inset.size.w, inset.size.h);
        let color = self.palette.primary_container;
        let mut elements = Vec::with_capacity(11);
        for (i, (cx, cy, ox, oy)) in [
            (x, y, 0, 0), (x + w - r, y, -r, 0),
            (x + w - r, y + h - r, -r, -r), (x, y + h - r, 0, -r),
        ].into_iter().enumerate() {
            let cache = format!("snap-corner/{i}/{r}/{}", (scale * 1000.0) as i64);
            if !self.overlays.contains_key(&cache) {
                let mut c = Canvas::new(r as f32, r as f32, scale as f32);
                c.rounded_rect(ox as f32, oy as f32, (r * 2) as f32, (r * 2) as f32, r as f32, color.with_alpha(0.18));
                c.rounded_rect_outline(ox as f32, oy as f32, (r * 2) as f32, (r * 2) as f32, r as f32, 2.0, color.with_alpha(0.7));
                self.overlays.insert(cache.clone(), vec![Layer::from_canvas(&c, Rectangle::from_size((r, r).into()), 0)]);
            }
            if let Some(e) = self.overlays.get(&cache).and_then(|v| v.first()).and_then(|l| {
                l.element(renderer, output.loc, scale, 1.0, Point::from((cx - output.loc.x, cy - output.loc.y)).to_f64())
            }) { elements.push(e); }
        }
        // Borders first (front-to-back); three non-overlapping fill strips
        // underneath preserve the same single alpha coverage as the corners.
        for (i, (px, py, pw, ph, alpha)) in snap_strips(w, h, r).into_iter().enumerate() {
            if pw > 0 && ph > 0 {
                elements.push(solid(&mut self.snap_fill[i], Rectangle::new((x + px, y + py).into(), (pw, ph).into()),
                    scale, color.with_alpha(alpha)));
            }
        }
        elements
    }

    /// The server-side title bar for a window whose frame is at `frame` (global logical).
    #[allow(clippy::too_many_arguments)]
    pub fn titlebar_element(
        &mut self,
        renderer: &mut GlesRenderer,
        window_id: usize,
        title: &str,
        app_id: &str,
        frame: Rectangle<i32, Logical>,
        focused: bool,
        maximized: bool,
        has: &'static [TitleButton],
        scale: f64,
        alpha: f32,
    ) -> Option<BrackhornElement> {
        let hover = self.titlebar_hover.filter(|(id, _)| *id == window_id).map(|(_, b)| b);
        let w = frame.size.w;
        let key = hash_of(&(title, app_id, w, focused, maximized, hover, has.len(), (scale * 1000.0) as i64));
        if self.titlebars.get(&window_id).is_none_or(|l| l.key != key) {
            let p = self.palette.clone();
            let fonts = self.fonts.clone();
            let (fw, fh) = (w as f32, TITLEBAR as f32);
            let mut c = Canvas::new(fw, fh, scale as f32);
            // Same colour as the Settings window, so every frame matches the desktop's own surfaces.
            let bg = p.surface;
            let r = if maximized { 0.0 } else { self.radius };
            // A floating frame's outline covers its outermost device pixel, so
            // the fill stops one pixel short there; otherwise its antialiased
            // corner leaks white outside the outline's arc.
            let inset = if maximized { 0.0 } else { 1.0 / scale as f32 };
            c.corners_rect(inset, inset, fw - 2.0 * inset, fh - inset, [r - inset, r - inset, 0.0, 0.0], bg);
            let fg = if focused { p.on_surface } else { p.on_surface_variant };
            let icon_px = (18.0 * scale as f32).round() as u32;
            let icon = self
                .icon_for_app_id(app_id)
                .and_then(|n| self.icons.get(&n, icon_px).cloned());
            let text_x = match icon {
                Some(icon) => {
                    c.image(&icon, 12.0, fh / 2.0 - 9.0, 18.0, 18.0, 1.0);
                    38.0
                }
                None => 14.0,
            };
            let buttons_w = has.len() as f32 * BTN_W;
            let label = Canvas::ellipsize(&fonts, title, 13.0, Weight::Regular, fw - buttons_w - text_x - 12.0);
            c.text(&fonts, &label, text_x, fh / 2.0, 13.0, Weight::Regular, Align::Start, fg);
            for (i, button) in has.iter().enumerate() {
                let sym = match button {
                    TitleButton::Close => Symbol::Close,
                    TitleButton::Maximize if maximized => Symbol::Restore,
                    TitleButton::Maximize => Symbol::Maximize,
                    TitleButton::Minimize => Symbol::Minimize,
                };
                let bx = fw - (i as f32 + 1.0) * BTN_W;
                let hovered = hover == Some(*button as u8);
                if hovered {
                    let hb = if i == 0 { CLOSE_RED } else { p.secondary_container.with_alpha(0.3) };
                    // Keep the top-right corner rounded under the close button.
                    let tr = if i == 0 { r } else { 0.0 };
                    let right = if i == 0 { inset } else { 0.0 };
                    c.corners_rect(bx, inset, BTN_W - right, fh - inset, [0.0, (tr - inset).max(0.0), 0.0, 0.0], hb);
                }
                let color = if hovered && i == 0 { crate::theme::Color::rgba(1.0, 1.0, 1.0, 1.0) } else { fg };
                c.symbol(sym, bx + BTN_W / 2.0, fh / 2.0, 16.0, color);
            }
            let rect = Rectangle::from_size((w, TITLEBAR).into());
            self.titlebars.insert(window_id, Layer::from_canvas(&c, rect, key));
        }
        self.titlebars
            .get(&window_id)?
            .element(renderer, frame.loc, scale, alpha, Point::default())
    }

    /// A strip in the title bar colour drawn *behind* the client across the
    /// seam between title bar and content. At fractional scales (38px × 1.75 =
    /// 66.5) a client may round its top edge a pixel lower than the bar ends,
    /// leaving a see-through line; this fills it and is hidden elsewhere.
    pub fn titlebar_seam_element(
        &mut self,
        window_id: usize,
        content_top: Point<i32, Logical>,
        width: i32,
        scale: f64,
        alpha: f32,
    ) -> Option<BrackhornElement> {
        if width <= 0 {
            return None;
        }
        let color = self.palette.surface.with_alpha(alpha);
        let buf = self.titlebar_seams.entry(window_id).or_default();
        let rect = Rectangle::new(content_top - Point::from((0, 2)), (width, 4).into());
        Some(super::solid(buf, rect, scale, color))
    }

    /// Which title bar button (if any) is at `local` within a frame of width `w`.
    pub fn titlebar_button_at(w: i32, local: Point<f64, Logical>, has: &[TitleButton]) -> Option<TitleButton> {
        if local.y < 0.0 || local.y >= TITLEBAR as f64 {
            return None;
        }
        let from_right = w as f64 - local.x;
        if from_right < 0.0 {
            return None;
        }
        has.get((from_right / BTN_W as f64) as usize).copied()
    }

    /// Drops cached title bars for windows that no longer exist.
    pub fn retain_titlebars(&mut self, alive: &[usize]) {
        self.titlebars.retain(|id, _| alive.contains(id));
        self.window_outlines.retain(|id, _| alive.contains(id));
        self.titlebar_seams.retain(|id, _| alive.contains(id));
    }

    /// The same 1px outline the shell flyouts wear, around a window frame at
    /// `rect` (output-relative logical). Four GPU strips plus tiny cached
    /// corner textures, so it never rasterizes a window-sized image.
    #[allow(clippy::too_many_arguments)]
    pub fn window_outline_elements(
        &mut self,
        renderer: &mut GlesRenderer,
        window_id: usize,
        rect: Rectangle<i32, Logical>,
        radius: f32,
        scale: f64,
        alpha: f32,
    ) -> Vec<BrackhornElement> {
        let (x, y, w, h) = (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
        if w < 2 || h < 2 {
            return vec![];
        }
        // Opaque: the flyout outline pre-blended over the window surface, so
        // the white window beneath can't show through the antialiased arcs.
        let (o, bg) = (self.palette.outline_variant, self.palette.surface);
        let k = 0.6 * o.a;
        let color = crate::theme::Color::rgba(
            o.r * k + bg.r * (1.0 - k),
            o.g * k + bg.g * (1.0 - k),
            o.b * k + bg.b * (1.0 - k),
            1.0,
        );
        // The straight strips are 1 logical px rounded to whole device px;
        // the corner arcs use the same width so the line is even all round.
        let thickness = (scale as f32).round().max(1.0) / scale as f32;
        let r = if radius > 0.0 { radius.ceil().min((w / 2) as f32).min((h / 2) as f32) as i32 } else { 0 };
        let mut elements = Vec::with_capacity(8);
        if r > 0 {
            let tint = hash_of(&color.to_array().map(f32::to_bits));
            for (i, (cx, cy, ox, oy)) in [
                (x, y, 0, 0), (x + w - r, y, -r, 0),
                (x + w - r, y + h - r, -r, -r), (x, y + h - r, 0, -r),
            ].into_iter().enumerate() {
                let cache = format!("outline-corner2/{i}/{r}/{}/{tint}", (scale * 1000.0) as i64);
                if !self.overlays.contains_key(&cache) {
                    let mut c = Canvas::new(r as f32, r as f32, scale as f32);
                    c.rounded_rect_outline(ox as f32, oy as f32, (r * 2) as f32, (r * 2) as f32, r as f32, thickness, color);
                    self.overlays.insert(cache.clone(), vec![Layer::from_canvas(&c, Rectangle::from_size((r, r).into()), 0)]);
                }
                if let Some(e) = self.overlays.get(&cache).and_then(|v| v.first()).and_then(|l| {
                    l.element(renderer, Point::from((cx, cy)), scale, alpha, Point::default())
                }) {
                    elements.push(e);
                }
            }
        }
        let bufs = self.window_outlines.entry(window_id).or_default();
        let strips = [
            (x + r, y, w - 2 * r, 1),
            (x + r, y + h - 1, w - 2 * r, 1),
            (x, y + r, 1, h - 2 * r),
            (x + w - 1, y + r, 1, h - 2 * r),
        ];
        for (buf, (sx, sy, sw, sh)) in bufs.iter_mut().zip(strips) {
            if sw > 0 && sh > 0 {
                elements.push(super::solid(buf, Rectangle::new((sx, sy).into(), (sw, sh).into()), scale, color.with_alpha(alpha)));
            }
        }
        elements
    }
}

#[cfg(test)]
mod snap_preview_tests {
    use super::*;

    #[test]
    fn a_window_has_only_the_buttons_that_do_something() {
        use TitleButton::*;
        let at = |right: f64, has| crate::ui::Ui::titlebar_button_at(600, Point::from((600.0 - right, 10.0)), has);
        let b = BTN_W as f64;
        let all = TitleButton::of(false, true);
        assert_eq!([at(1.0, all), at(b + 1.0, all), at(2.0 * b + 1.0, all), at(3.0 * b + 1.0, all), at(-1.0, all)], [Some(Close), Some(Maximize), Some(Minimize), None, None]);
        let fixed = TitleButton::of(true, false);
        assert_eq!([at(1.0, fixed), at(b + 1.0, fixed), at(2.0 * b + 1.0, fixed)], [Some(Close), Some(Minimize), None]);
        assert_eq!(TitleButton::of(true, true), &[Close]);
    }

    #[test]
    fn preview_fill_covers_the_rounded_rect_once_without_gaps_or_double_shading() {
        let (w, h, r) = (120, 80, 20);
        let strips = snap_strips(w, h, r);
        for y in 0..h {
            for x in 0..w {
                let corners = (x < r || x >= w - r) && (y < r || y >= h - r);
                let fills = strips[4..].iter().filter(|&&(sx, sy, sw, sh, _)| x >= sx && x < sx + sw && y >= sy && y < sy + sh).count();
                assert_eq!(fills, usize::from(!corners), "fill overlap or gap at {x},{y}");
            }
        }
    }
}
