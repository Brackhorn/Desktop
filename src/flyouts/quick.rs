//! The quick panel of the look like Windows 11's: Wi-Fi, Bluetooth and the rest in one place, over the bar's end.

use super::{Fly, Pen, QUICK, Spot, links::Tap};
use crate::{state::Brackhorn, tray::NetworkLink};
use brackhorn_ui::canvas::{Align, Symbol, Weight};

pub const W: f32 = 380.0;

impl Brackhorn {
    pub(super) fn draw_quick(&self, d: &mut Pen) -> f32 {
        let (text, soft) = (d.p.on_surface, d.p.on_surface_variant);
        let wifi = self.fly.links.wifi_now();
        let blue = self.fly.links.blue_now();
        // What each one is now; one that can't be switched here opens its own page.
        let (net, name, lit, tap) = match (&wifi, self.ui.network) {
            (Some((true, on, name)), link) if link != NetworkLink::Ethernet || *on => (Symbol::Wifi, name.clone().unwrap_or_else(|| "Wi-Fi".into()), *on, Tap::WifiOn(!on)),
            (_, NetworkLink::Ethernet) => (Symbol::Ethernet, "Cable".into(), true, Tap::Panel(Box::new(Fly::Wifi { asks: None, scroll: 0 }))),
            _ => (Symbol::Wifi, "Wi-Fi".into(), false, Tap::Panel(Box::new(Fly::Wifi { asks: None, scroll: 0 }))),
        };
        let wifis = Tap::Panel(Box::new(Fly::Wifi { asks: None, scroll: 0 }));
        let blues = Tap::Panel(Box::new(Fly::Bluetooth));
        let (bt_on, bt) = blue.map_or((false, blues.clone()), |(path, on)| (on, Tap::Blue(path, !on)));
        let comfort = &self.config.comfort;
        let all: [(Symbol, String, bool, Tap, Option<Tap>); 6] = [
            (net, name, lit, tap, Some(wifis)),
            (Symbol::Bluetooth, "Bluetooth".into(), bt_on, bt, Some(blues)),
            (Symbol::Moon, "Night light".into(), comfort.night_light, Tap::Night, None),
            (Symbol::Bell, "Quiet".into(), comfort.quiet, Tap::Quiet, None),
            (Symbol::Monitor, "Remote play".into(), false, Tap::Open("remote"), None),
            (Symbol::Apps, "Accessibility".into(), false, Tap::Open("access"), None),
        ];
        let each = (W - 48.0 - 24.0) / 3.0;
        for (i, (symbol, name, on, tap, list)) in all.into_iter().enumerate() {
            let (x, y) = (24.0 + (i % 3) as f32 * (each + 12.0), 24.0 + (i / 3) as f32 * 96.0);
            let spot = Spot::Link(tap);
            let base = if on { d.p.primary_container } else { d.p.surface_container_high };
            let ink = if on { d.p.on_primary_container } else { text };
            let over = d.over(&spot);
            d.c.rounded_rect(x, y, each, 58.0, 8.0, base.layer(ink, if over { 0.1 } else { 0.0 }));
            if i == 5 { person(d, x + each / 2.0, y + 29.0, ink); } else { d.c.symbol(symbol, x + each / 2.0, y + 29.0, 21.0, ink); }
            d.spot((x, y, each, 58.0), spot);
            // (the words under Wi-Fi and Bluetooth open what's near)
            let words = d.cut(&name, 12.5, Weight::Regular, each - if list.is_some() { 14.0 } else { 0.0 });
            let wide = brackhorn_ui::canvas::Canvas::text_width(d.f, &words, 12.5, Weight::Regular);
            let mid = x + each / 2.0 - if list.is_some() { 6.0 } else { 0.0 };
            let list = list.map(Spot::Link);
            let bright = list.as_ref().is_some_and(|l| d.over(l));
            d.text(&words, mid, y + 73.0, 12.5, Weight::Regular, Align::Center, if bright { d.p.primary } else { text });
            if let Some(l) = list { d.c.symbol(Symbol::ChevronRight, mid + wide / 2.0 + 9.0, y + 73.5, 8.0, if bright { d.p.primary } else { soft }); d.spot((x, y + 60.0, each, 28.0), l); }
        }
        let mut y = 24.0 + 192.0 + 24.0;
        if let Some(v) = self.brightness_now() {
            d.c.symbol(Symbol::Brightness, 34.0, y, 20.0, text);
            d.slider(QUICK.0, y, QUICK.1, v, true);
            d.spot((QUICK.0 - 12.0, y - 18.0, QUICK.1 + 24.0, 36.0), Spot::Link(Tap::Bright));
            y += 44.0;
        }
        let (v, muted) = self.ui.volume.unwrap_or((0.0, true));
        if d.over(&Spot::Mute) { d.c.circle(34.0, y, 16.0, text.with_alpha(0.12)); }
        d.c.symbol(if muted { Symbol::VolumeMute } else { Symbol::Volume }, 34.0, y, 20.0, if muted { soft } else { text });
        d.slider(QUICK.0, y, QUICK.1 - 26.0, if muted { 0.0 } else { v }, !muted);
        d.spot((QUICK.0 - 12.0, y - 18.0, QUICK.1 - 10.0, 36.0), Spot::Volume);
        d.spot((16.0, y - 18.0, 36.0, 36.0), Spot::Mute);
        let apps = Spot::Link(Tap::Panel(Box::new(Fly::Sound { outputs: false })));
        if d.over(&apps) { d.c.circle(W - 28.0, y, 15.0, text.with_alpha(0.12)); }
        d.c.symbol(Symbol::ChevronRight, W - 28.0, y, 11.0, text);
        d.spot((W - 44.0, y - 18.0, 32.0, 36.0), apps);
        y += 34.0;
        d.c.corners_rect(1.0, y, W - 2.0, 47.0, [0.0, 0.0, 13.0, 13.0], d.p.surface_container_lowest.with_alpha(0.6));
        d.c.rounded_rect(1.0, y, W - 2.0, 1.0, 0.0, d.p.outline_variant);
        let says = match self.ui.battery_now() {
            Some((level, _)) => { let left = self.fly.links.time_left(); if left.is_empty() { format!("{level}%") } else { format!("{level}%, {}", lower(&left)) } }
            None => "Plugged in".into(),
        };
        if self.ui.battery_now().is_some() {
            let more = Spot::Link(Tap::Panel(Box::new(Fly::Battery)));
            if d.over(&more) { d.c.rounded_rect(12.0, y + 6.0, W - 76.0, 36.0, 8.0, text.with_alpha(0.08)); }
            d.spot((12.0, y + 4.0, W - 76.0, 40.0), more);
        }
        d.text(&says, 24.0, y + 24.0, 13.5, Weight::Regular, Align::Start, text);
        let all = Spot::Link(Tap::Open(""));
        if d.over(&all) { d.c.circle(W - 34.0, y + 24.0, 17.0, text.with_alpha(0.12)); }
        d.c.symbol(Symbol::Settings, W - 34.0, y + 24.0, 18.0, text);
        d.spot((W - 54.0, y + 4.0, 40.0, 40.0), all);
        y + 48.0
    }
}

fn lower(t: &str) -> String { let mut c = t.chars(); c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default() }

/// Somebody with their arms out: the sign for accessibility.
fn person(d: &mut Pen, x: f32, y: f32, ink: brackhorn_ui::Color) {
    d.c.circle(x, y - 8.5, 2.3, ink);
    d.c.line(x - 8.0, y - 4.0, x + 8.0, y - 4.0, 1.7, ink);
    d.c.line(x, y - 4.0, x, y + 2.0, 1.7, ink);
    d.c.line(x, y + 2.0, x - 4.5, y + 9.5, 1.7, ink);
    d.c.line(x, y + 2.0, x + 4.5, y + 9.5, 1.7, ink);
}
