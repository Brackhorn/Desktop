//! From one unit to another: what they are, and the page.

use crate::eval::format;
use brackhorn_app::{Align, AppPalette, Canvas, Color, Fonts, Keysym, Symbol, Weight};

/// How much of the kind's own measure one is: so many of it, or on a scale that begins elsewhere, or the other way round.
#[derive(Clone, Copy, Debug)]
enum By { Times(f64), Scale(f64, f64), Under(f64) }

pub struct Unit { name: &'static str, short: &'static str, by: By }
pub struct Kind { name: &'static str, units: &'static [Unit] }

const fn t(name: &'static str, short: &'static str, k: f64) -> Unit { Unit { name, short, by: By::Times(k) } }

/// The first two of a kind are what it begins with.
pub const KINDS: [Kind; 14] = [
    Kind { name: "Length", units: &[t("Miles", "mi", 1609.344), t("Kilometers", "km", 1000.0), t("Feet", "ft", 0.3048), t("Inches", "in", 0.0254), t("Yards", "yd", 0.9144), t("Meters", "m", 1.0), t("Centimeters", "cm", 0.01), t("Millimeters", "mm", 0.001), t("Nautical miles", "nmi", 1852.0), t("Thousandths of an inch", "mil", 0.0000254)] },
    Kind { name: "Weight", units: &[t("Pounds", "lb", 0.45359237), t("Kilograms", "kg", 1.0), t("Ounces", "oz", 0.028349523125), t("Tons", "US ton", 907.18474), t("Grams", "g", 0.001), t("Metric tons", "t", 1000.0), t("Milligrams", "mg", 0.000001), t("Stone", "st", 6.35029318)] },
    Kind { name: "Heat", units: &[Unit { name: "Fahrenheit", short: "°F", by: By::Scale(5.0 / 9.0, 459.67) }, Unit { name: "Celsius", short: "°C", by: By::Scale(1.0, 273.15) }, t("Kelvin", "K", 1.0)] },
    Kind { name: "Speed", units: &[t("Miles an hour", "mph", 0.44704), t("Kilometers an hour", "km/h", 1.0 / 3.6), t("Knots", "kn", 1852.0 / 3600.0), t("Feet a second", "ft/s", 0.3048), t("Meters a second", "m/s", 1.0)] },
    Kind { name: "Liquids", units: &[t("Gallons", "gal", 3.785411784), t("Liters", "L", 1.0), t("Quarts", "qt", 0.946352946), t("Pints", "pt", 0.473176473), t("Cups", "cup", 0.2365882365), t("Fluid ounces", "fl oz", 0.0295735295625), t("Tablespoons", "tbsp", 0.01478676478125), t("Teaspoons", "tsp", 0.00492892159375), t("Milliliters", "mL", 0.001), t("Barrels of oil", "bbl", 158.987294928), t("Gallons in Britain", "UK gal", 4.54609)] },
    Kind { name: "Data", units: &[t("Gigabytes", "GB", 1e9), t("Megabytes", "MB", 1e6), t("Terabytes", "TB", 1e12), t("Kilobytes", "KB", 1e3), t("Bytes", "B", 1.0), t("Bits", "bit", 0.125), t("Megabits", "Mbit", 125_000.0), t("Gigabits", "Gbit", 125_000_000.0), t("Gibibytes", "GiB", 1_073_741_824.0), t("Mebibytes", "MiB", 1_048_576.0), t("Tebibytes", "TiB", 1_099_511_627_776.0)] },
    Kind { name: "Area", units: &[t("Acres", "ac", 4046.8564224), t("Square feet", "ft²", 0.09290304), t("Square miles", "mi²", 2_589_988.110336), t("Square yards", "yd²", 0.83612736), t("Square inches", "in²", 0.00064516), t("Square meters", "m²", 1.0), t("Hectares", "ha", 10_000.0), t("Square kilometers", "km²", 1_000_000.0)] },
    Kind { name: "Space", units: &[t("Cubic yards", "yd³", 0.764554857984), t("Cubic feet", "ft³", 0.028316846592), t("Cubic inches", "in³", 0.000016387064), t("Cubic meters", "m³", 1.0), t("Bushels", "bu", 0.03523907016688)] },
    Kind { name: "Time", units: &[t("Hours", "h", 3600.0), t("Minutes", "min", 60.0), t("Seconds", "s", 1.0), t("Days", "days", 86_400.0), t("Weeks", "weeks", 604_800.0), t("Years", "years", 31_556_952.0), t("Milliseconds", "ms", 0.001)] },
    Kind { name: "Energy", units: &[t("Calories in food", "Cal", 4184.0), t("Kilojoules", "kJ", 1000.0), t("Kilowatt hours", "kWh", 3_600_000.0), t("BTU", "BTU", 1055.05585262), t("Foot-pounds", "ft·lb", 1.3558179483314), t("Joules", "J", 1.0)] },
    Kind { name: "Power", units: &[t("Horsepower", "hp", 745.69987158227), t("Kilowatts", "kW", 1000.0), t("Watts", "W", 1.0), t("BTU an hour", "BTU/h", 0.29307107017222)] },
    Kind { name: "Pressure", units: &[t("Pounds a square inch", "psi", 6894.757293168), t("Bar", "bar", 100_000.0), t("Kilopascals", "kPa", 1000.0), t("Atmospheres", "atm", 101_325.0), t("Inches of mercury", "inHg", 3386.389)] },
    Kind { name: "Fuel", units: &[Unit { name: "Miles a gallon", short: "mpg", by: By::Times(1.609344 / 3.785411784) }, Unit { name: "Liters for 100 km", short: "L/100 km", by: By::Under(100.0) }, t("Kilometers a liter", "km/L", 1.0), t("Miles a British gallon", "UK mpg", 1.609344 / 4.54609)] },
    Kind { name: "Angle", units: &[t("Degrees", "°", 1.0), t("Radians", "rad", 180.0 / std::f64::consts::PI), t("Turns", "turns", 360.0), t("Gradians", "gon", 0.9)] },
];

fn change(v: f64, from: By, to: By) -> f64 {
    let own = match from { By::Times(k) => v * k, By::Scale(k, add) => (v + add) * k, By::Under(k) => k / v };
    match to { By::Times(k) => own / k, By::Scale(k, add) => own / k - add, By::Under(k) => k / own }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit { Box(usize), Name(usize), Key(usize), Choice(usize, usize), Away }

const PAD: [&str; 12] = ["7", "8", "9", "4", "5", "6", "1", "2", "3", ".", "0", "⌫"];

pub struct Units {
    kind: usize,
    units: [usize; 2],
    /// Which box is written in, and what's in it.
    active: usize,
    text: String,
    /// The next number begins anew.
    fresh: bool,
    /// Whose unit is being chosen, and how far down the list is.
    choosing: Option<(usize, f32)>,
}

type Rect = (f32, f32, f32, f32);
const LINE: f32 = 34.0;

impl Units {
    pub fn new(kind: usize, a: usize, b: usize) -> Units {
        let kind = if kind < KINDS.len() { kind } else { 0 };
        let n = KINDS[kind].units.len();
        Units { kind, units: if a < n && b < n && a != b { [a, b] } else { [0, 1] }, active: 0, text: "1".into(), fresh: true, choosing: None }
    }
    pub fn kept(&self) -> [usize; 3] { [self.kind, self.units[0], self.units[1]] }

    fn value(&self) -> f64 { self.text.replace('−', "-").parse().unwrap_or(0.0) }
    fn unit(&self, i: usize) -> &'static Unit { &KINDS[self.kind].units[self.units[i]] }

    pub fn shown(&self, i: usize) -> String {
        if i == self.active { return if self.text.is_empty() { "0".into() } else { crate::eval::group_numbers(&self.text) }; }
        let v = change(self.value(), self.unit(self.active).by, self.unit(i).by);
        if !v.is_finite() { return "–".into(); }
        // (seven figures: more only shows what a computer's numbers leave over)
        let keep = 10f64.powi(6 - v.abs().max(1e-12).log10().floor() as i32);
        format(if keep.is_finite() && keep > 0.0 { (v * keep).round() / keep } else { v })
    }

    pub fn press(&mut self, key: &str) {
        if std::mem::take(&mut self.fresh) && key != "⌫" && key != "−" { self.text.clear(); }
        match key {
            "⌫" => { self.text.pop(); }
            // (only heat goes below nothing)
            "−" => if self.text.starts_with('−') { self.text = self.text.trim_start_matches('−').into(); } else { self.text.insert(0, '−'); },
            "." if self.text.contains('.') => {}
            "." if self.text.is_empty() => self.text = "0.".into(),
            _ if self.text.chars().filter(char::is_ascii_digit).count() >= 15 => {}
            "0" if self.text == "0" => {}
            k => { if self.text == "0" { self.text.clear(); } self.text.push_str(k); }
        }
    }

    pub fn paste(&mut self, text: &str) {
        let clean: String = text.trim().replace(',', "").replace('−', "-");
        if let Some(v) = clean.split_whitespace().next().and_then(|n| n.parse::<f64>().ok()).filter(|v| v.is_finite()) { self.text = format(v).replace(',', ""); self.fresh = true; }
    }

    fn write_in(&mut self, i: usize) {
        if i == self.active { return; }
        let now = self.shown(i).replace(',', "");
        // (one that's too long to be written goes on from 1)
        self.text = if now.replace('−', "-").parse::<f64>().is_ok() { now } else { "1".into() };
        (self.active, self.fresh) = (i, true);
    }

    fn choose(&mut self, which: usize, kind: usize, unit: usize) {
        if kind != self.kind {
            self.kind = kind;
            self.units[which] = unit;
            self.units[1 - which] = if unit == 1 { 0 } else { 1 };
            (self.text, self.fresh) = ("1".into(), true);
        } else if self.units[1 - which] == unit { self.units.swap(0, 1); } else { self.units[which] = unit; }
        self.choosing = None;
    }

    fn boxes(w: f32, top: f32) -> [Rect; 2] { [(16.0, top, w - 32.0, 81.0), (16.0, top + 91.0, w - 32.0, 81.0)] }

    fn keys(w: f32, h: f32, top: f32) -> Vec<Rect> {
        let y = top + 210.0;
        let (kw, kh) = ((w - 32.0 - 16.0) / 3.0, ((h - y - 16.0 - 24.0) / 4.0).clamp(30.0, 84.0));
        (0..12).map(|i| (16.0 + (i % 3) as f32 * (kw + 8.0), y + (i / 3) as f32 * (kh + 8.0), kw, kh)).collect()
    }

    /// The list, over the page: names of kinds, and their units.
    fn list(w: f32, h: f32, top: f32) -> Rect { (16.0, top, w - 32.0, h - top - 16.0) }
    fn lines() -> impl Iterator<Item = (f32, usize, Option<usize>)> {
        KINDS.iter().enumerate().flat_map(|(k, kind)| std::iter::once((k, None)).chain((0..kind.units.len()).map(move |u| (k, Some(u))))).enumerate().map(|(i, (k, u))| (i as f32 * LINE, k, u))
    }
    fn tall() -> f32 { Self::lines().count() as f32 * LINE }

    fn hit(&self, x: f32, y: f32, w: f32, h: f32, top: f32, f: &Fonts) -> Option<Hit> {
        let has = |r: &Rect| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
        if let Some((_, scroll)) = self.choosing {
            let l = Self::list(w, h, top);
            if !has(&l) { return Some(Hit::Away); }
            return Self::lines().find(|(ly, _, _)| { let at = l.1 + 6.0 + ly - scroll; y >= at && y < at + LINE }).and_then(|(_, k, u)| u.map(|u| Hit::Choice(k, u)));
        }
        for (i, b) in Self::boxes(w, top).iter().enumerate() {
            let name = (b.0 + 6.0, b.1 + 48.0, Canvas::text_width(f, self.unit(i).name, 14.0, Weight::Regular) + 40.0, 30.0);
            if has(&name) { return Some(Hit::Name(i)); }
            if has(b) { return Some(Hit::Box(i)); }
        }
        Self::keys(w, h, top).iter().position(has).map(Hit::Key)
    }

    pub fn over(&self, x: f32, y: f32, w: f32, h: f32, top: f32, f: &Fonts) -> Option<Hit> { self.hit(x, y, w, h, top, f).filter(|h| *h != Hit::Away) }

    pub fn click(&mut self, x: f32, y: f32, w: f32, h: f32, top: f32, f: &Fonts) {
        match self.hit(x, y, w, h, top, f) {
            Some(Hit::Box(i)) => self.write_in(i),
            Some(Hit::Name(i)) => {
                let at = Self::lines().find(|(_, k, u)| *k == self.kind && *u == Some(self.units[i])).map_or(0.0, |l| l.0);
                let l = Self::list(w, h, top);
                self.choosing = Some((i, (at - l.3 / 2.0).clamp(0.0, (Self::tall() + 12.0 - l.3).max(0.0))));
            }
            Some(Hit::Key(i)) => self.press(PAD[i]),
            Some(Hit::Choice(k, u)) => if let Some((which, _)) = self.choosing { self.choose(which, k, u); },
            Some(Hit::Away) => self.choosing = None,
            None => {}
        }
    }

    pub fn scroll(&mut self, by: f32, w: f32, h: f32, top: f32) { if let Some((_, s)) = &mut self.choosing { *s = (*s + by).clamp(0.0, (Self::tall() + 12.0 - Self::list(w, h, top).3).max(0.0)); } }

    /// Whether the key was for it.
    pub fn key(&mut self, k: Keysym, text: Option<&str>) -> bool {
        match k {
            Keysym::Escape if self.choosing.is_some() => self.choosing = None,
            Keysym::Escape | Keysym::Delete => (self.text, self.fresh) = (String::new(), false),
            Keysym::BackSpace => { self.fresh = false; self.press("⌫") }
            Keysym::Tab | Keysym::Up | Keysym::Down | Keysym::ISO_Left_Tab => self.write_in(1 - self.active),
            _ => match text {
                Some("-" | "−") => self.press("−"),
                Some("." | ",") => self.press("."),
                Some(d) if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => self.press(d),
                _ => return false,
            },
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, c: &mut Canvas, f: &Fonts, p: &AppPalette, w: f32, h: f32, top: f32, hover: Option<Hit>) {
        for (i, b) in Self::boxes(w, top).iter().enumerate() {
            c.rounded_rect(b.0, b.1, b.2, b.3, 12.0, p.surface_container);
            if i == self.active { c.rounded_rect_outline(b.0, b.1, b.2, b.3, 12.0, 2.0, p.primary_container); } else if hover == Some(Hit::Box(i)) { c.rounded_rect_outline(b.0, b.1, b.2, b.3, 12.0, 1.0, p.outline_variant); }
            let text = self.shown(i);
            let mut size = 34.0;
            while size > 15.0 && Canvas::text_width(f, &text, size, Weight::Medium) > b.2 - 36.0 { size -= 1.0; }
            let end = c.text(f, &text, b.0 + 16.0, b.1 + 31.0, size, Weight::Medium, Align::Start, p.on_surface);
            if i == self.active { c.rounded_rect(b.0 + 18.0 + end, b.1 + 15.0, 2.0, 32.0, 1.0, p.primary_container); }
            let name = self.unit(i).name;
            let color = if hover == Some(Hit::Name(i)) { p.on_surface } else { p.on_surface_variant };
            let nw = c.text(f, name, b.0 + 16.0, b.1 + 62.0, 14.0, Weight::Regular, Align::Start, color);
            c.symbol(Symbol::ChevronDown, b.0 + 26.0 + nw, b.1 + 62.0, 13.0, color);
        }
        c.text(f, &Canvas::ellipsize(f, "Length, weight, heat, speed, liquids, data and more", 13.0, Weight::Regular, w - 40.0), 20.0, top + 191.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
        for (i, r) in Self::keys(w, h, top).iter().enumerate() {
            let (bg, fg) = if i == 11 { (p.secondary_container, p.on_secondary_container) } else { (p.surface_container_high, p.on_surface) };
            c.rounded_rect(r.0, r.1, r.2, r.3, 12.0, if hover == Some(Hit::Key(i)) { bg.layer(fg, 0.08) } else { bg });
            let (cx, cy) = (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0);
            if i == 11 { crate::erase(c, cx, cy, fg); } else { c.text(f, PAD[i], cx, cy, 19.0, Weight::Medium, Align::Center, fg); }
        }
        let Some((which, scroll)) = self.choosing else { return };
        let l = Self::list(w, h, top);
        c.shadow(l.0, l.1, l.2, l.3, 14.0, 10.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
        c.rounded_rect(l.0, l.1, l.2, l.3, 14.0, p.surface_container);
        for (ly, k, u) in Self::lines() {
            let y = l.1 + 6.0 + ly - scroll;
            if y < l.1 + 2.0 || y + LINE > l.1 + l.3 - 2.0 { continue; }
            let cy = y + LINE / 2.0;
            let Some(u) = u else { c.text(f, KINDS[k].name, l.0 + 16.0, cy + 3.0, 13.0, Weight::Medium, Align::Start, p.primary); continue };
            let on = k == self.kind && u == self.units[which];
            if on { c.rounded_rect(l.0 + 6.0, y + 1.0, l.2 - 16.0, LINE - 2.0, 8.0, p.secondary_container); } else if hover == Some(Hit::Choice(k, u)) { c.rounded_rect(l.0 + 6.0, y + 1.0, l.2 - 16.0, LINE - 2.0, 8.0, p.on_surface.with_alpha(0.07)); }
            let unit = &KINDS[k].units[u];
            c.text(f, unit.name, l.0 + 16.0, cy, 14.5, Weight::Regular, Align::Start, if on { p.on_secondary_container } else { p.on_surface });
            c.text(f, unit.short, l.0 + l.2 - 22.0, cy, 13.0, Weight::Regular, Align::End, p.on_surface_variant);
        }
        let all = Self::tall() + 12.0;
        if all > l.3 { let bar = (l.3 * l.3 / all).max(30.0); c.rounded_rect(l.0 + l.2 - 7.0, l.1 + 3.0 + (l.3 - bar - 6.0) * scroll / (all - l.3), 4.0, bar, 2.0, p.outline.with_alpha(0.7)); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(kind: &str, v: f64, a: &str, b: &str) -> f64 {
        let k = KINDS.iter().find(|k| k.name == kind).unwrap();
        let u = |n: &str| k.units.iter().find(|u| u.name == n || u.short == n).unwrap().by;
        change(v, u(a), u(b))
    }

    #[test]
    fn known_ones() {
        for (kind, v, a, b, is) in [("Length", 26.5, "Miles", "Kilometers", 42.647616), ("Weight", 1.0, "Tons", "Pounds", 2000.0), ("Heat", 212.0, "°F", "°C", 100.0), ("Heat", -40.0, "°C", "°F", -40.0), ("Heat", 0.0, "K", "°F", -459.67),
            ("Speed", 60.0, "mph", "km/h", 96.56064), ("Liquids", 1.0, "gal", "fl oz", 128.0), ("Liquids", 1.0, "cup", "tbsp", 16.0), ("Data", 1.0, "GiB", "MiB", 1024.0), ("Data", 100.0, "Mbit", "MB", 12.5), ("Area", 1.0, "ac", "ft²", 43560.0),
            ("Space", 1.0, "yd³", "ft³", 27.0), ("Time", 1.0, "weeks", "h", 168.0), ("Fuel", 30.0, "mpg", "L/100 km", 7.840486), ("Fuel", 7.840486, "L/100 km", "mpg", 30.0), ("Pressure", 1.0, "atm", "psi", 14.695949), ("Angle", 180.0, "°", "rad", std::f64::consts::PI)] {
            let got = from(kind, v, a, b);
            assert!((got - is).abs() < is.abs().max(1.0) * 1e-6, "{v} {a} is {got} {b}, not {is}");
        }
    }

    #[test]
    fn writing_on_either_side() {
        let mut u = Units::new(0, 0, 1);
        for k in ["2", "6", ".", "5", "."] { u.press(k); }
        assert_eq!((u.shown(0), u.shown(1)), ("26.5".into(), "42.64762".into()));
        u.write_in(1);
        assert_eq!(u.shown(1), "42.64762");
        for k in ["1", "0"] { u.press(k); }
        assert_eq!((u.shown(0), u.shown(1)), ("6.213712".into(), "10".into()));
        // The same unit on both sides swaps them.
        u.choose(0, 0, 1);
        assert_eq!(u.units, [1, 0]);
        u.choose(0, 2, 1);
        assert_eq!((u.kind, u.units, u.shown(1)), (2, [1, 0], "1".into()));
        assert_eq!(u.shown(0), "−17.22222");
        u.press("−"); assert_eq!(u.shown(1), "−1");
        u.paste("1,250.5 degrees"); assert_eq!(u.shown(1), "1,250.5");
        assert_eq!(Units::new(99, 0, 0).kept(), [0, 0, 1]);
    }

    #[test]
    fn everything_fits() {
        let f = brackhorn_app::fonts();
        for (w, h) in [(360.0, 520.0), (440.0, 640.0), (900.0, 900.0)] {
            let all = Units::keys(w, h, 66.0);
            assert!(all.iter().all(|r| r.0 + r.2 <= w && r.1 + r.3 <= h), "{w} by {h}: {:?}", all.last());
        }
        for k in &KINDS { for u in k.units { assert!(Canvas::text_width(&f, u.name, 14.5, Weight::Regular) + Canvas::text_width(&f, u.short, 13.0, Weight::Regular) < 270.0, "{}", u.name); } }
    }
}
