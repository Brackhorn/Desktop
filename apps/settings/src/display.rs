//! Display: the screens, how big everything is, resolution, refresh rate, HDR and smooth refresh.

use serde_json::{Value, json};

use crate::page::{Block, Did, row};

const SCALES: [f64; 5] = [1.0, 1.25, 1.5, 1.75, 2.0];
const WHITE: (f64, f64) = (80.0, 480.0);
/// Minutes until the screens go off; 0 is never.
const OFF: [u64; 9] = [1, 3, 5, 10, 15, 30, 60, 120, 0];

fn minutes(m: u64) -> String {
    match m { 0 => "Never".into(), 1 => "1 minute".into(), 60 => "1 hour".into(), 120 => "2 hours".into(), m => format!("{m} minutes") }
}
const VRR: [&str; 3] = ["auto", "on", "off"];

#[derive(Default)]
pub struct Display {
    /// The screen the page is about (its plug's name); the first when that one is gone.
    pub screen: Option<String>,
    /// The board for moving screens around is open, and where they've been dragged so far.
    pub moving: Option<Vec<(String, f32, f32, f32, f32)>>,
}

pub enum Ask { Set(&'static str, String, Value), Nothing }

fn parts(mode: &str) -> Option<(u32, u32, f64)> {
    let (size, hz) = mode.split_once('@')?;
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, hz.parse().ok()?))
}

fn hz(n: f64) -> String {
    if (n - n.round()).abs() < 0.06 { format!("{:.0} Hz", n) } else { format!("{n:.2} Hz") }
}

fn inches(s: &Value) -> Option<u32> {
    let (w, h) = (s["mm"][0].as_f64()?, s["mm"][1].as_f64()?);
    let d = ((w * w + h * h).sqrt() / 25.4).round();
    (d >= 3.0).then_some(d as u32)
}

pub fn name(s: &Value) -> String {
    let made = format!("{} {}", s["make"].as_str().unwrap_or(""), s["model"].as_str().unwrap_or(""));
    let made = made.trim();
    if made.is_empty() || made.eq_ignore_ascii_case("unknown unknown") { s["name"].as_str().unwrap_or("Screen").into() } else { made.into() }
}

impl Display {
    fn at(&self, desk: &Value) -> usize {
        let screens = desk["screens"].as_array().map_or(&[][..], Vec::as_slice);
        self.screen.as_deref().and_then(|n| screens.iter().position(|s| s["name"] == n)).unwrap_or(0)
    }

    pub fn blocks(&self, desk: &Value, cooler: bool) -> Vec<Block> {
        let screens = desk["screens"].as_array().map_or(&[][..], Vec::as_slice);
        let Some(s) = screens.get(self.at(desk)) else { return vec![Block::Card(vec![row("No screen is on", "Plug one in, and it shows up here.").icon("pc")])] };
        if let Some(places) = &self.moving {
            return vec![
                Block::Card(vec![row("Move screens around", "Drag them the way they stand on your desk. The mouse goes from one to the next where they touch.").icon("pc").button("moving-stop", "Cancel").main_button("moving-done", "Done")]),
                Block::Screens(places.clone()),
            ];
        }
        let mode = parts(s["mode"].as_str().unwrap_or("")).unwrap_or((0, 0, 0.0));
        let modes: Vec<(u32, u32, f64)> = s["modes"].as_array().into_iter().flatten().filter_map(|m| parts(m.as_str()?)).collect();
        let (sizes, rates) = (sizes(&modes), rates(&modes, mode));
        let what = format!("{}{} × {} at {}", inches(s).map_or(String::new(), |i| format!("{i}-inch, ")), mode.0, mode.1, hz(mode.2));
        let title = if screens.len() == 1 { "Main screen".to_string() } else { name(s) };
        let mut top = Vec::new();
        if screens.len() > 1 { top.push(row("Screen", "Which one to change").list("screen", screens.iter().map(name).collect(), Some(self.at(desk)))); }
        top.push(row(&title, &what).icon("pc").button("move", "Move screens around").off_unless(screens.len() > 1, &format!("{what}. Only one screen is plugged in.")));
        let scale = s["scale"].as_f64().unwrap_or(1.0);
        top.push(row("Size of everything", "Bigger text, windows and buttons").choice("scale", SCALES.map(|x| format!("{:.0}%", x * 100.0)).to_vec(), SCALES.iter().position(|x| (x - scale).abs() < 0.01)));
        top.push(row("Resolution", "").list("size", sizes.iter().map(|(w, h)| format!("{w} × {h}")).collect(), sizes.iter().position(|z| *z == (mode.0, mode.1))).off_unless(sizes.len() > 1, "This screen has only one."));
        top.push(row("Refresh rate", "").list("hz", rates.iter().map(|r| hz(*r)).collect(), rates.iter().position(|r| (r - mode.2).abs() < 0.002)).off_unless(rates.len() > 1, "This screen has only one."));
        let yes = |k: &str| s[k].as_bool() == Some(true);
        let white = s["sdr_white"].as_f64().unwrap_or(203.0);
        vec![Block::Card(top), Block::Card(vec![
            row("HDR", "Brighter highlights in games and movies").switch("hdr", yes("hdr")).off_unless(yes("hdr_capable"), "This screen can't show HDR."),
            row("Normal brightness while HDR is on", "").slider("white", ((white - WHITE.0) / (WHITE.1 - WHITE.0)) as f32, format!("{white:.0}")).off_unless(yes("hdr"), "Turn HDR on to change this."),
            row("Smooth refresh (VRR)", "The screen follows the game").choice("vrr", ["In games", "Always", "Off"].map(String::from).to_vec(), VRR.iter().position(|v| s["vrr"] == *v)).off_unless(yes("vrr_capable"), "This screen can't do it."),
        ]), Block::Heading("From Brackhorn".into()), Block::Card(vec![
            row("Night light", "Warmer colors from sunset to sunrise").switch("night", desk["night_light"].as_bool() == Some(true)).off_unless(screens.iter().any(|s| s["warm_capable"].as_bool() == Some(true)), "This graphics card can't change a screen's colors."),
            row("Turn the screen off", "After nobody has used the PC for a while").list("screen-off", OFF.iter().map(|m| minutes(*m)).collect(), OFF.iter().position(|m| desk["screen_off"].as_u64() == Some(*m))),
            row("Cooler screen", "The little screen on your cooler. Apps and the mouse stay off it.").button("cooler", "Choose what it shows").off_unless(cooler, "The Cooler Screen app isn't on this PC. It's in the Store."),
        ])]
    }

    pub fn did(&mut self, desk: &Value, id: &str, did: &Did) -> Ask {
        let screens = desk["screens"].as_array().cloned().unwrap_or_default();
        let Some(s) = screens.get(self.at(desk)) else { return Ask::Nothing };
        let screen = s["name"].as_str().unwrap_or("").to_string();
        let now = parts(s["mode"].as_str().unwrap_or("")).unwrap_or((0, 0, 0.0));
        let modes: Vec<(u32, u32, f64)> = s["modes"].as_array().into_iter().flatten().filter_map(|m| parts(m.as_str()?)).collect();
        let words = |(w, h, r): (u32, u32, f64)| json!(format!("{w}x{h}@{r:.3}"));
        match (id, did) {
            ("screen", Did::Chose(i)) => { self.screen = screens.get(*i).and_then(|s| s["name"].as_str()).map(String::from); Ask::Nothing }
            ("scale", Did::Chose(i)) => Ask::Set("scale", screen, json!(SCALES[*i])),
            ("size", Did::Chose(i)) => {
                let Some(&(w, h)) = sizes(&modes).get(*i) else { return Ask::Nothing };
                // The refresh rate nearest the one it has: 180 Hz stays 180 Hz where the new size can do it.
                let near = modes.iter().filter(|m| (m.0, m.1) == (w, h)).min_by(|a, b| (a.2 - now.2).abs().total_cmp(&(b.2 - now.2).abs()));
                near.map_or(Ask::Nothing, |m| Ask::Set("mode", screen, words(*m)))
            }
            ("hz", Did::Chose(i)) => rates(&modes, now).get(*i).map_or(Ask::Nothing, |r| Ask::Set("mode", screen, words((now.0, now.1, *r)))),
            ("hdr", Did::Switched(on)) => Ask::Set("hdr", screen, json!(on)),
            ("white", Did::Slid(v, _)) => Ask::Set("sdr-white", screen, json!((WHITE.0 + *v as f64 * (WHITE.1 - WHITE.0)).round())),
            ("vrr", Did::Chose(i)) => Ask::Set("vrr", screen, json!(VRR[*i])),
            ("night", Did::Switched(on)) => Ask::Set("night-light", String::new(), json!(on)),
            ("screen-off", Did::Chose(i)) => Ask::Set("screen-off", String::new(), json!(OFF[*i])),
            ("move", _) => {
                self.moving = Some(screens.iter().map(|s| { let n = |i: usize| s["rect"][i].as_f64().unwrap_or(0.0) as f32; (name_of(s), n(0), n(1), n(2), n(3)) }).collect());
                Ask::Nothing
            }
            ("moving-stop", _) => { self.moving = None; Ask::Nothing }
            ("moving-done", _) => self.moving.take().map_or(Ask::Nothing, |p| Ask::Set("positions", String::new(), json!(p.iter().map(|s| json!([s.0, s.1, s.2])).collect::<Vec<_>>()))),
            _ => Ask::Nothing,
        }
    }

    /// A screen was dragged to (x, y) and let go: it snaps against the nearest edge of another one.
    pub fn drop_screen(&mut self, which: &str, x: f32, y: f32) {
        let Some(places) = &mut self.moving else { return };
        let Some(i) = places.iter().position(|p| p.0 == which) else { return };
        let (w, h) = (places[i].3, places[i].4);
        let others: Vec<_> = places.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, p)| p.clone()).collect();
        let free = |x: f32, y: f32| others.iter().all(|o| x + w <= o.1 + 0.5 || o.1 + o.3 <= x + 0.5 || y + h <= o.2 + 0.5 || o.2 + o.4 <= y + 0.5);
        let mut best: Option<(f32, f32, f32)> = None;
        for o in &others {
            // Along an edge it keeps its place, at least a tenth of it touching; close to a corner it lines up.
            let line = |v: f32, size: f32, from: f32, long: f32| {
                let keep = 0.1 * size.min(long);
                let v = v.clamp(from - size + keep, from + long - keep);
                [from, from + long - size, from + (long - size) / 2.0].into_iter().find(|t| (t - v).abs() < 60.0).unwrap_or(v)
            };
            for (cx, cy) in [(o.1 + o.3, line(y, h, o.2, o.4)), (o.1 - w, line(y, h, o.2, o.4)), (line(x, w, o.1, o.3), o.2 + o.4), (line(x, w, o.1, o.3), o.2 - h)] {
                let far = (cx - x).hypot(cy - y);
                if free(cx, cy) && best.is_none_or(|b| far < b.2) { best = Some((cx, cy, far)); }
            }
        }
        if let Some((nx, ny, _)) = best { (places[i].1, places[i].2) = (nx.round(), ny.round()); }
    }
}

fn name_of(s: &Value) -> String { s["name"].as_str().unwrap_or("").into() }

fn sizes(modes: &[(u32, u32, f64)]) -> Vec<(u32, u32)> {
    let mut v: Vec<(u32, u32)> = modes.iter().map(|m| (m.0, m.1)).collect();
    v.dedup();
    let mut seen = Vec::new();
    v.retain(|z| if seen.contains(z) { false } else { seen.push(*z); true });
    v
}

fn rates(modes: &[(u32, u32, f64)], now: (u32, u32, f64)) -> Vec<f64> {
    let mut v: Vec<f64> = modes.iter().filter(|m| (m.0, m.1) == (now.0, now.1)).map(|m| m.2).collect();
    v.sort_by(|a, b| b.total_cmp(a));
    v.dedup_by(|a, b| (*a - *b).abs() < 0.002);
    v
}

#[cfg(test)]
pub fn example() -> Value {
    json!({ "screens": [
        { "name": "DP-1", "make": "MSI", "model": "MAG 27", "mm": [597, 336], "mode": "2560x1440@179.999", "scale": 1.25, "rect": [0, 0, 2048, 1152],
          "modes": ["2560x1440@179.999", "2560x1440@144.000", "2560x1440@59.951", "1920x1080@120.000", "1920x1080@60.000", "1280x720@60.000"],
          "warm_capable": true, "hdr_capable": true, "hdr": true, "sdr_white": 203.0, "vrr_capable": true, "vrr": "auto" },
        { "name": "HDMI-A-1", "make": "TCL", "model": "55R635", "mm": [1210, 680], "mode": "1920x1080@60.000", "scale": 1.0, "rect": [2048, 0, 1920, 1080],
          "modes": ["1920x1080@60.000"], "hdr_capable": false, "hdr": false, "sdr_white": 203.0, "vrr_capable": false, "vrr": "auto" } ], "trial": null, "night_light": false, "screen_off": 15 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_size_keeps_the_nearest_refresh_rate() {
        let (mut d, desk) = (Display::default(), example());
        let Ask::Set(what, screen, v) = d.did(&desk, "size", &Did::Chose(1)) else { panic!() };
        assert_eq!((what, screen.as_str(), v), ("mode", "DP-1", json!("1920x1080@120.000")));
        let Ask::Set(_, _, v) = d.did(&desk, "hz", &Did::Chose(1)) else { panic!() };
        assert_eq!(v, json!("2560x1440@144.000"));
    }

    #[test]
    fn a_dragged_screen_lands_beside_another_never_on_it() {
        let (mut d, desk) = (Display::default(), example());
        d.did(&desk, "move", &Did::Pressed);
        for (x, y) in [(-1700.0, 90.0), (300.0, 200.0), (100.0, 1300.0), (9000.0, 9000.0)] {
            d.drop_screen("HDMI-A-1", x, y);
            let p = d.moving.clone().unwrap();
            let (a, b) = (&p[0], &p[1]);
            let over = |a0: f32, a1: f32, b0: f32, b1: f32| a0.max(b0) < a1.min(b1);
            let (ox, oy) = (over(a.1, a.1 + a.3, b.1, b.1 + b.3), over(a.2, a.2 + a.4, b.2, b.2 + b.4));
            assert!(!(ox && oy), "on top of it: {p:?}");
            assert!(ox || oy, "they don't touch: {p:?}");
        }
        d.drop_screen("HDMI-A-1", -1900.0, 20.0);
        assert_eq!(&d.moving.as_ref().unwrap()[1].1, &-1920.0);
        assert_eq!(&d.moving.as_ref().unwrap()[1].2, &0.0, "it lines up when it's nearly there");
    }

    #[test]
    fn what_a_screen_cant_do_says_so() {
        let mut d = Display { screen: Some("HDMI-A-1".into()), moving: None };
        let blocks = d.blocks(&example(), true);
        let off: Vec<String> = blocks.iter().flat_map(|b| if let Block::Card(r) = b { r.clone() } else { vec![] }).filter(|r| r.controls.iter().any(|c| !c.on)).map(|r| { assert!(!r.sub.is_empty(), "{} doesn't say why", r.title); r.title }).collect();
        assert_eq!(off, ["Resolution", "Refresh rate", "HDR", "Normal brightness while HDR is on", "Smooth refresh (VRR)"]);
        d.screen = Some("gone".into());
        assert!(!d.blocks(&example(), true).is_empty());
    }
}
