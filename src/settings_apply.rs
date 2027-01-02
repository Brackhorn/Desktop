//! Applies changes made in Brackhorn Settings to the running session and saves them.

use smithay::{input::keyboard::{Keysym, ModifiersState}, output::Output, reexports::calloop::timer::{TimeoutAction, Timer}, reexports::wayland_server::Resource};

use crate::{
    config::{Edge, VrrMode},
    state::{Brackhorn, ostate},
    ui::settings::{ACCENTS, AudioView, AudioDeviceView, ChoiceId, SCALES, SCHEMES, SDR_RANGE, SetHit, SettingsView, SliderId, ToggleId},
};

/// Which side of the screen a place on it (each way 0 to 1) is nearest; it has to be well over to one to leave the one it's at.
fn side((x, y): (f64, f64), now: Edge) -> Edge {
    let far = [(Edge::Top, y), (Edge::Bottom, 1.0 - y), (Edge::Left, x), (Edge::Right, 1.0 - x)];
    far.into_iter().min_by(|a, b| a.1.total_cmp(&b.1)).filter(|a| a.1 < 0.15).map_or(now, |a| a.0)
}

#[cfg(test)]
mod side_tests {
    use super::*;

    #[test]
    fn a_pulled_bar_goes_to_the_side_it_was_pulled_to() {
        assert_eq!(side((0.5, 0.98), Edge::Bottom), Edge::Bottom);
        assert_eq!(side((0.5, 0.5), Edge::Bottom), Edge::Bottom);
        assert_eq!(side((0.03, 0.5), Edge::Bottom), Edge::Left);
        assert_eq!(side((0.97, 0.4), Edge::Left), Edge::Right);
        assert_eq!(side((0.4, 0.05), Edge::Right), Edge::Top);
    }
}

impl Brackhorn {
    fn settings_output(&self) -> Option<Output> {
        self.output_under(self.pointer.current_location())
    }

    pub fn settings_view(&self, output: &Output) -> SettingsView {
        let st = ostate(output);
        let scale = output.current_scale().fractional_scale();
        let scale_index = SCALES
            .iter()
            .enumerate()
            .min_by(|a, b| (a.1 - scale).abs().total_cmp(&(b.1 - scale).abs()))
            .map(|(i, _)| i)
            .unwrap_or(0);
        let mode = output
            .current_mode()
            .map(|m| format!("{}×{} @ {:.0} Hz", m.size.w, m.size.h, m.refresh as f64 / 1000.0))
            .unwrap_or_default();
        let props = output.physical_properties();
        let a = &self.config.appearance;
        let accent = a
            .accent
            .as_deref()
            .and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
            .and_then(|v| ACCENTS.iter().position(|x| *x == Some(v)))
            .unwrap_or(0);
        SettingsView {
            output_name: output.name(),
            output_desc: format!("{} {}", props.make, props.model).trim().to_string(),
            mode,
            scale_index,
            hdr_capable: st.hdr_capable.get(),
            hdr_on: st.hdr_enabled.get(),
            sdr_white: st.sdr_white_nits.get().round() as i32,
            brightness: st.backlight.as_ref().map(|bl| {
                // While dragging, show the level we asked for, not sysfs lagging behind.
                let level = self.config.display.get(&output.name()).and_then(|d| d.brightness).or_else(|| bl.get());
                (level.unwrap_or(1.0) * 100.0).round() as i32
            }),
            vrr_capable: st.vrr_capable.get(),
            vrr_mode: match st.vrr_mode.get() {
                VrrMode::Auto => 0,
                VrrMode::On => 1,
                VrrMode::Off => 2,
            },
            vrr_active: st.vrr_active.get(),
            dark: a.dark,
            animations: a.animations,
            scheme: SCHEMES.iter().position(|(id, _)| *id == a.scheme).unwrap_or(0),
            accent,
            wallpaper: a.wallpaper.clone(),
            natural_scroll: self.config.input.natural_scroll,
            tap_to_click: self.config.input.tap_to_click,
            accel: (self.config.input.pointer_accel * 100.0).round() as i32,
            accel_flat: self.config.input.accel_profile != "adaptive",
            scroll_speed: (crate::input::scroll_speed(self.config.input.scroll_speed) * 10.0).round() as i32,
            gpu: self.backend.gpu_name(),
            audio: AudioView {
                output: self.ui.volume.map(|(v, muted)| AudioDeviceView {
                    name: self.ui.audio_output_name.clone(), volume: (v * 100.0).round() as u16, muted }),
                input: self.ui.microphone.map(|(v, muted)| AudioDeviceView {
                    name: self.ui.audio_input_name.clone(), volume: (v * 100.0).round() as u16, muted }),
                level: self.ui.microphone_level, monitor: self.ui.microphone_monitor,
            },
        }
    }

    fn display_config(&mut self, output: &Output) -> &mut crate::config::Display {
        self.config.display.entry(output.name()).or_default()
    }

    /// A hidden bar comes and goes with the pointer (ui/mod.rs, tend_bar).
    pub fn tend_bar(&mut self) {
        if !self.config.bar.hide || self.locked || self.greeter.is_some() { return; }
        let at = self.pointer.current_location();
        let Some(output) = self.output_under(at) else { return };
        if !self.has_bar(&output) { return; }
        let Some(geo) = self.output_geometry(&output) else { return };
        let full = self.fullscreen_window(&output).is_some();
        if let Some(wait) = self.ui.tend_bar(geo, at, full) && !self.ui.bar_timer {
            self.ui.bar_timer = self.loop_handle.insert_source(Timer::from_duration(wait), |_, _, state| {
                state.ui.bar_timer = false;
                state.tend_bar();
                TimeoutAction::Drop
            }).is_ok();
        }
    }

    /// The bar follows the pointer to the side of the screen it's nearest.
    pub(crate) fn pull_bar(&mut self) {
        let at = self.pointer.current_location();
        let Some(geo) = self.output_under(at).and_then(|o| self.output_geometry(&o)) else { return };
        let to = side(((at.x - geo.loc.x as f64) / geo.size.w.max(1) as f64, (at.y - geo.loc.y as f64) / geo.size.h.max(1) as f64), self.config.bar.edge);
        if to != self.config.bar.edge { self.config.bar.edge = to; self.rebar(); self.queue_redraw_all(); }
    }

    /// The bar's place, whether it hides and how see-through things are, as the settings say now.
    fn rebar(&mut self) {
        self.config.save();
        self.ui.set_bar(&self.config.bar, self.config.appearance.see_through);
        for output in self.outputs.clone() { self.relayout_output(&output); }
    }

    /// Settings asks for something about the look, the bar, the mouse or the keyboard. None when it's none of those.
    pub fn set_personal(&mut self, what: &str, value: &serde_json::Value) -> Option<Result<(), String>> {
        let wrong = || Some(Err("That isn't something it can be set to.".to_string()));
        let words = value.as_str().unwrap_or_default();
        macro_rules! on { () => { match value.as_bool() { Some(b) => b, None => return wrong() } } }
        macro_rules! number { () => { match value.as_f64() { Some(n) if n.is_finite() => n, _ => return wrong() } } }
        let (mut save, mut inputs) = (true, false);
        match what {
            "look" => {
                match words {
                    "dark" | "light" => { self.config.appearance.by_the_sun = false; self.config.appearance.dark = words == "dark"; }
                    "sun" => self.config.appearance.by_the_sun = true,
                    _ => return wrong(),
                }
                self.tend_look();
                self.retheme(false);
            }
            "accent" => {
                if words.len() != 7 || !words.starts_with('#') || u32::from_str_radix(&words[1..], 16).is_err() { return wrong(); }
                self.config.appearance.accent = Some(words.to_uppercase());
                self.retheme(false);
            }
            "wallpaper" => {
                let path = std::path::PathBuf::from(words);
                if !path.is_file() { return Some(Err("That picture isn't there any more.".into())); }
                if image::image_dimensions(&path).is_err() { return Some(Err("That file isn't a picture the desktop can show.".into())); }
                self.config.appearance.wallpaper = Some(path);
                self.retheme(true);
            }
            "see-through" => {
                let n = number!().round().clamp(0.0, 60.0) as u32;
                if n != self.config.appearance.see_through { self.config.appearance.see_through = n; self.ui.set_see_through(n); }
            }
            "movement" => {
                let (on, less) = match words { "normal" => (true, false), "less" => (true, true), "none" => (false, false), _ => return wrong() };
                (self.config.appearance.animations, self.config.appearance.less_motion) = (on, less);
                crate::ui::set_animations(on);
                crate::ui::set_less_motion(less);
            }
            "bar-edge" => {
                self.config.bar.edge = match words { "bottom" => Edge::Bottom, "top" => Edge::Top, "left" => Edge::Left, "right" => Edge::Right, _ => return wrong() };
                self.rebar();
            }
            "bar-hide" => { self.config.bar.hide = on!(); self.rebar(); }
            "bar-middle" | "bar-together" | "bar-screens" | "bar-lock" | "bar-search" | "bar-windows" | "bar-meters" | "bar-seconds" | "bar-bell" | "bar-keyboard" | "bar-end" | "bar-pictures" | "bar-numbers" => {
                let (on, b) = (on!(), &mut self.config.bar);
                *match what {
                    "bar-middle" => &mut b.middle, "bar-together" => &mut b.together, "bar-screens" => &mut b.every_screen, "bar-lock" => &mut b.lock, "bar-search" => &mut b.search, "bar-windows" => &mut b.windows,
                    "bar-meters" => &mut b.meters, "bar-seconds" => &mut b.seconds, "bar-bell" => &mut b.bell, "bar-keyboard" => &mut b.keyboard, "bar-pictures" => &mut b.pictures, "bar-numbers" => &mut b.numbers, _ => &mut b.end,
                } = on;
                self.rebar();
            }
            "bar-size" => { self.config.bar.size = match serde_json::from_value(value.clone()) { Ok(v) => v, Err(_) => return wrong() }; self.rebar(); }
            "start-size" => { self.config.start.size = match serde_json::from_value(value.clone()) { Ok(v) => v, Err(_) => return wrong() }; self.ui.set_start(self.config.start.clone()); }
            "start-look" => {
                self.config.start.look = match serde_json::from_value(value.clone()) { Ok(v) => v, Err(_) => return wrong() };
                // (the bar of one is taller than the other's: windows get what's left)
                self.ui.close_all();
                self.fly_close();
                self.ui.set_start(self.config.start.clone());
                self.rebar();
            }
            "start-lately" => { self.config.start.lately = on!(); self.ui.set_start(self.config.start.clone()); }
            "bar-names" => { self.config.bar.names = match serde_json::from_value(value.clone()) { Ok(v) => v, Err(_) => return wrong() }; self.rebar(); }
            "pointer-speed" => { self.config.input.pointer_accel = (number!().clamp(-1.0, 1.0) * 100.0).round() / 100.0; inputs = true; }
            "pointer-faster" => { self.config.input.accel_profile = if on!() { "adaptive" } else { "flat" }.into(); inputs = true; }
            "scroll-speed" => { let (lo, hi) = crate::input::SCROLL_SPEED; self.config.input.scroll_speed = (number!().clamp(lo, hi) * 10.0).round() / 10.0; }
            "left-handed" => { self.config.input.left_handed = on!(); inputs = true; }
            "tap" => { self.config.input.tap_to_click = on!(); inputs = true; }
            "natural" => { self.config.input.natural_scroll = on!(); inputs = true; }
            "controller" => {
                self.config.input.controller = on!();
                self.pad_switched();
            }
            "controller-speed" => self.config.input.controller_speed = (crate::pad::speed(number!()) * 20.0).round() / 20.0,
            "pointer-size" => {
                let size = number!().clamp(16.0, 96.0) as u32;
                self.config.appearance.cursor_size = size;
                self.cursor.set_size(size);
                self.apply_xwayland_scale();
            }
            "repeat" => {
                let rate = number!().round().clamp(0.0, 80.0) as i32;
                self.config.input.repeat_rate = rate;
                self.keyboard.change_repeat_info(rate, self.config.input.repeat_delay);
            }
            "layout" => {
                let (layout, variant) = words.split_once(' ').unwrap_or((words, ""));
                let plain = |s: &str| s.chars().all(|c| c.is_ascii_alphanumeric() || "_-,".contains(c));
                if layout.is_empty() || !plain(layout) || !plain(variant) { return wrong(); }
                let keyboard = self.keyboard.clone();
                let input = crate::config::Input { keyboard_layout: layout.into(), keyboard_variant: variant.into(), ..self.config.input.clone() };
                let (all, variants, options) = input.xkb();
                if keyboard.set_xkb_config(self, smithay::input::keyboard::XkbConfig { layout: &all, variant: &variants, options, ..Default::default() }).is_err() {
                    return Some(Err("That layout can't be used here. The keyboard stays as it was.".into()));
                }
                (self.config.input.keyboard_layout, self.config.input.keyboard_variant) = (layout.into(), variant.into());
            }
            "more-layouts" => {
                let Some(list) = value.as_array() else { return wrong() };
                let list: Vec<String> = list.iter().filter_map(|v| v.as_str().map(String::from)).collect();
                // (xkb has room for four)
                if list.len() > 3 { return Some(Err("Three more is the most a keyboard can have.".into())); }
                if list.iter().any(|l| l.is_empty() || !l.chars().all(|c| c.is_ascii_alphanumeric() || "_- ".contains(c))) { return wrong(); }
                let input = crate::config::Input { more_layouts: list.clone(), ..self.config.input.clone() };
                let (layout, variant, options) = input.xkb();
                let keyboard = self.keyboard.clone();
                if keyboard.set_xkb_config(self, smithay::input::keyboard::XkbConfig { layout: &layout, variant: &variant, options, ..Default::default() }).is_err() {
                    return Some(Err("That layout can't be used here. The keyboard stays as it was.".into()));
                }
                self.config.input.more_layouts = list;
            }
            "text-size" => {
                self.config.access.text = (number!() / 5.0).round().clamp(20.0, 26.0) as u32 * 5;
                brackhorn_ui::set_text_scale(self.config.access.text as f32 / 100.0);
                self.retheme(false);
            }
            "contrast" => { self.config.access.contrast = on!(); crate::config::set_contrast(self.config.access.contrast); self.retheme(false); }
            "zoom" => { self.config.access.zoom = on!(); if !self.config.access.zoom { self.magnifier_off(); } }
            "one-key" => { self.config.access.one_key = on!(); self.let_go_of_keys(); }
            "colors" => {
                use crate::config::Colors;
                self.config.access.colors = match words { "none" => Colors::None, "green" => Colors::Green, "red" => Colors::Red, "blue" => Colors::Blue, "gray" => Colors::Gray, _ => return wrong() };
                self.queue_redraw_all();
            }
            "flash" => { self.config.access.flash = on!(); self.tend_flash(); if self.config.access.flash { self.flash_now(); } }
            "keyboard-by-itself" => { self.config.access.keyboard = on!(); if !self.config.access.keyboard { self.osk_hide(); } }
            "screen-keyboard" => { save = false; if on!() { self.osk_show() } else { self.osk_hide() } }
            "hours-24" => { self.config.time.hours_24 = on!(); crate::config::set_hours_24(self.config.time.hours_24); }
            "week-monday" => { self.config.time.monday = on!(); crate::config::set_monday(self.config.time.monday); }
            "replay" => { self.config.recorder.replay = on!(); self.tend_replay(); }
            "replay-seconds" => { self.config.recorder.replay_seconds = number!().round().clamp(15.0, 900.0) as u32; self.replay_again(); }
            "shortcut" => {
                self.desk_link.listen_for(words);
                save = false;
                // (and says so when nobody pressed anything)
                let _ = self.loop_handle.insert_source(Timer::from_duration(std::time::Duration::from_millis(10_200)), |_, _, state| { state.tell_settings(true); TimeoutAction::Drop });
            }
            "shortcut-back" => { if words.is_empty() { self.config.shortcuts.clear(); } else { self.config.shortcuts.remove(words); } }
            _ => return None,
        }
        if inputs { self.backend.reconfigure_inputs(&self.config.input); }
        if save { self.config.save(); }
        Some(Ok(()))
    }

    /// The keys somebody pressed for the shortcut Settings asked about.
    pub fn new_shortcut(&mut self, mods: &ModifiersState, key: Keysym, always: bool) {
        let Some(id) = self.desk_link.heard_keys() else { return };
        if key == Keysym::Escape && !mods.ctrl && !mods.alt && !mods.logo && !mods.shift { return self.tell_settings(true); }
        match crate::shortcuts::why_not(&id, mods, key, &self.config, always) {
            Some(why) => self.desk_link.shortcut_said(why),
            None => { self.config.shortcuts.insert(id, crate::shortcuts::written(mods, key)); self.config.save(); }
        }
        self.tell_settings(true);
    }

    /// The look, the bar, the mouse and the keyboard as they are, for Settings.
    pub fn personal_view(&self) -> serde_json::Value {
        use serde_json::json;
        let (a, i) = (&self.config.appearance, &self.config.input);
        let layout = if i.keyboard_layout.is_empty() { std::env::var("XKB_DEFAULT_LAYOUT").unwrap_or_default() } else { i.keyboard_layout.clone() };
        json!({
            "look": { "is": if a.by_the_sun { "sun" } else if a.dark { "dark" } else { "light" }, "accent": a.accent, "wallpaper": a.wallpaper, "see_through": a.see_through.min(60),
                "movement": if !a.animations { "none" } else if a.less_motion { "less" } else { "normal" } },
            "access": { "text": self.config.access.text, "zoom": self.config.access.zoom, "contrast": self.config.access.contrast, "one_key": self.config.access.one_key, "keyboard": self.osk_on(), "colors": self.config.access.colors, "flash": self.config.access.flash, "keyboard_by_itself": self.config.access.keyboard },
            "time": { "hours_24": self.config.time.hours_24, "monday": self.config.time.monday },
            "bar": self.config.bar,
            "start": self.config.start,
            // (a game or a movie is open: somebody who'd ask something waits)
            "busy": self.idle_inhibitors.iter().any(|s| s.is_alive()) || self.outputs.iter().any(|o| self.fullscreen_window(o).is_some()),
            "replay": { "on": self.config.recorder.replay, "seconds": self.config.recorder.replay_seconds, "runs": self.recording.replays() },
            "input": { "speed": i.pointer_accel, "faster": i.accel_profile == "adaptive", "scroll": crate::input::scroll_speed(i.scroll_speed), "left_handed": i.left_handed,
                "size": self.cursor.size, "touchpad": self.backend.touchpad(), "tap": i.tap_to_click, "natural": i.natural_scroll,
                "layout": if layout.is_empty() { "us".into() } else { layout }, "variant": i.keyboard_variant, "more": i.more_layouts, "repeat": i.repeat_rate,
                "pad": self.pad.here(), "controller": i.controller, "controller_speed": crate::pad::speed(i.controller_speed) },
            "shortcuts": crate::shortcuts::SHORTCUTS.iter().map(|s| { let (keys, own) = crate::shortcuts::keys(s, &self.config); json!({ "id": s.id, "name": s.name, "keys": keys, "own": own }) }).collect::<Vec<_>>(),
        })
    }

    pub fn retheme(&mut self, wallpaper_changed: bool) {
        self.theme = if wallpaper_changed {
            crate::theme::Theme::new(&self.config.appearance)
        } else {
            self.theme.recolor(&self.config.appearance)
        };
        self.ui.set_theme(&self.theme);
        // Photo pixels survive a recolor, but the generated background uses
        // palette colours and must be rasterized again after accent/mode changes.
        if wallpaper_changed || self.theme.wallpaper.is_none() {
            self.wallpaper_generation += 1;
        }
        self.queue_redraw_all();
    }

    pub fn apply_setting(&mut self, hit: SetHit) {
        let Some(output) = self.settings_output() else {
            return;
        };
        match hit {
            SetHit::Close => self.ui.close_settings(),
            SetHit::OpenNetwork | SetHit::OpenBluetooth => {
                let command = if hit == SetHit::OpenNetwork { "brackhorn-network" } else { "brackhorn-bluetooth" };
                self.ui.close_settings();
                self.open_single_instance(command);
            }
            SetHit::Nav(page) => {
                if let Some(s) = &mut self.ui.settings {
                    s.page = page;
                }
            }
            SetHit::Card => {}
            SetHit::DefaultOpen(category) => {
                if let Some(s) = &mut self.ui.settings {
                    s.menu = if s.menu == Some(category) { None } else { Some(category) };
                }
            }
            SetHit::DefaultDismiss => {
                if let Some(s) = &mut self.ui.settings {
                    s.menu = None;
                }
            }
            SetHit::DefaultPick(category, option) => {
                let mut failed = false;
                if let Some(s) = &mut self.ui.settings {
                    s.menu = None;
                    if let Some(apps) = s.default_apps.get_mut(category)
                        && let Some(choice) = apps.options.get(option)
                    {
                        match crate::ui::default_apps::save(&crate::ui::default_apps::CATEGORIES[category], &choice.id) {
                            Ok(()) => apps.current = Some(option),
                            Err(error) => {
                                tracing::warn!("couldn't save default app: {error}");
                                failed = true;
                            }
                        }
                    }
                }
                if failed {
                    self.ui.show_osd(crate::ui::canvas::Symbol::Close, "Couldn't save default app", None);
                }
            }
            SetHit::Title => {
                let pos = self.pointer.current_location();
                if let Some(s) = &mut self.ui.settings {
                    s.moving = Some((pos, s.offset));
                }
            }
            SetHit::Toggle(ToggleId::OutputMute) => {
                if let Some((_, muted)) = self.ui.volume.as_mut() { *muted = !*muted; }
                if let Some(audio) = self.audio.as_mut() { audio.send(crate::audio::AudioCmd::ToggleMute); }
            }
            SetHit::Toggle(ToggleId::MicrophoneMute) => {
                if let Some((_, muted)) = self.ui.microphone.as_mut() { *muted = !*muted; }
                self.ui.microphone_level = 0;
                if let Some(audio) = self.audio.as_mut() { audio.send(crate::audio::AudioCmd::ToggleMicrophoneMute); }
            }
            SetHit::Toggle(ToggleId::Hdr) => {
                let on = !ostate(&output).hdr_enabled.get();
                self.set_output_hdr(&output, on);
            }
            SetHit::Toggle(ToggleId::Dark) => {
                self.config.appearance.dark = !self.config.appearance.dark;
                self.config.appearance.by_the_sun = false;
                self.config.save();
                self.retheme(false);
            }
            SetHit::Toggle(ToggleId::Animations) => {
                self.config.appearance.animations = !self.config.appearance.animations;
                crate::ui::set_animations(self.config.appearance.animations);
                self.config.save();
            }
            SetHit::Toggle(ToggleId::NaturalScroll) => {
                self.config.input.natural_scroll = !self.config.input.natural_scroll;
                self.backend.reconfigure_inputs(&self.config.input);
                self.config.save();
            }
            SetHit::Toggle(ToggleId::TapToClick) => {
                self.config.input.tap_to_click = !self.config.input.tap_to_click;
                self.backend.reconfigure_inputs(&self.config.input);
                self.config.save();
            }
            SetHit::Choice(ChoiceId::Scale, i) => {
                let scale = SCALES[i];
                self.set_output_scale(&output, scale);
            }
            SetHit::Choice(ChoiceId::Vrr, i) => {
                let mode = [VrrMode::Auto, VrrMode::On, VrrMode::Off][i];
                self.set_output_vrr(&output, mode);
            }
            SetHit::Choice(ChoiceId::Scheme, i) => {
                self.config.appearance.scheme = SCHEMES[i].0.to_string();
                self.config.save();
                self.retheme(false);
            }
            SetHit::Choice(ChoiceId::AccelProfile, i) => {
                self.config.input.accel_profile = if i == 0 { "flat" } else { "adaptive" }.into();
                self.backend.reconfigure_inputs(&self.config.input);
                self.config.save();
            }
            SetHit::Slider(id, value) => {
                self.set_slider(&output, id, value);
                if !matches!(id, SliderId::OutputVolume | SliderId::MicrophoneVolume) { self.config.save(); }
            }
            SetHit::Accent(i) => {
                self.config.appearance.accent = ACCENTS[i].map(|v| format!("#{v:06x}"));
                self.config.save();
                self.retheme(false);
            }
            SetHit::Wallpaper(i) => {
                let path = self
                    .ui
                    .settings
                    .as_ref()
                    .and_then(|s| s.wallpapers.get(i))
                    .map(|(p, _)| p.clone());
                if let Some(path) = path {
                    self.config.appearance.wallpaper = path;
                    self.config.save();
                    self.retheme(true);
                }
            }
        }
        self.ui.mark_dirty();
        self.queue_redraw_all();
    }

    /// Updates a slider live (while dragging); saving happens on release.
    pub fn set_slider(&mut self, output: &Output, id: SliderId, value: f32) {
        match id {
            SliderId::OutputVolume => self.set_volume(value.clamp(0.0, 1.0), false),
            SliderId::MicrophoneVolume => {
                let value = (value.clamp(0.0, 1.0) * crate::audio::MIC_MAX * 100.0).round() / 100.0;
                let muted = self.ui.microphone.is_some_and(|(_, muted)| muted);
                self.ui.microphone = Some((value, muted && value <= 0.0));
                if let Some(audio) = self.audio.as_mut() { audio.send(crate::audio::AudioCmd::SetMicrophone(value)); }
            }
            SliderId::SdrWhite => {
                let nits = (SDR_RANGE.0 + value * (SDR_RANGE.1 - SDR_RANGE.0)).round();
                ostate(output).sdr_white_nits.set(nits);
                self.display_config(output).sdr_white_nits = nits;
            }
            SliderId::Brightness => {
                let level = (value.clamp(crate::backlight::MIN, 1.0) * 100.0).round() / 100.0;
                if let Some(bl) = ostate(output).backlight.as_ref() {
                    bl.set(level);
                    self.display_config(output).brightness = Some(level);
                }
            }
            SliderId::ScrollSpeed => {
                let (lo, hi) = crate::input::SCROLL_SPEED;
                // Tenths, so the label reads cleanly.
                self.config.input.scroll_speed = ((lo + value as f64 * (hi - lo)) * 10.0).round() / 10.0;
            }
            SliderId::PointerAccel => {
                let accel = ((value * 2.0 - 1.0) * 100.0).round() / 100.0;
                self.config.input.pointer_accel = accel as f64;
                self.backend.reconfigure_inputs(&self.config.input);
            }
        }
        self.ui.mark_dirty();
        self.queue_redraw_all();
    }
}
