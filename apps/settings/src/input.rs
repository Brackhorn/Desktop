//! Mouse and keyboard: the pointer, scrolling, the touchpad, the layout, repeating keys and every shortcut.

use serde_json::{Value, json};

use crate::page::{Block, Did, Kind, row};

const SIZES: [u64; 3] = [24, 36, 48];
const SCROLL: (f64, f64) = (0.5, 4.0);
const REPEAT: (f64, f64) = (5.0, 60.0);
const STICK: (f64, f64) = (0.2, 3.0);

#[derive(Default)]
pub struct Input {
    /// The list of shortcuts is open.
    pub shortcuts: bool,
    pub layouts: Vec<Keys>,
}

/// A keyboard layout: its name, and how the system calls it ("us", "us intl").
#[derive(Clone, Debug, PartialEq)]
pub struct Keys { pub name: String, pub id: String }

pub enum Ask { Set(&'static str, Value), Nothing }

/// Every layout and its kinds, from the list every system has.
pub fn layouts(text: &str) -> Vec<Keys> {
    let (mut part, mut out, mut names) = ("", Vec::new(), std::collections::HashMap::new());
    for l in text.lines() {
        if let Some(p) = l.strip_prefix("! ") { part = p.trim(); continue; }
        let Some((id, name)) = l.trim().split_once(char::is_whitespace) else { continue };
        let name = name.trim();
        match part {
            "layout" if id != "custom" => { names.insert(id.to_string(), name.to_string()); out.push(Keys { name: name.into(), id: id.into() }); }
            "variant" => if let Some((of, name)) = name.split_once(": ")
                && names.contains_key(of) { out.push(Keys { name: name.trim().into(), id: format!("{of} {id}") }); },
            _ => {}
        }
    }
    out.sort_by_key(|k| k.name.to_lowercase());
    out
}

/// "super+shift+h" as it's written on the keys.
pub fn shown(keys: &str) -> String {
    keys.split('+').map(|k| match k {
        "super" => "Super".to_string(), "ctrl" => "Ctrl".into(), "alt" => "Alt".into(), "shift" => "Shift".into(),
        "Return" => "Enter".into(), "Escape" => "Esc".into(), "space" => "Space".into(), "Page_Up" => "Page Up".into(), "Page_Down" => "Page Down".into(),
        "Up" => "↑".into(), "Down" => "↓".into(), "Left" => "←".into(), "Right" => "→".into(), "Sys_Req" => "Print".into(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.replace('_', " "),
    }).collect::<Vec<_>>().join(" + ")
}

/// Twice as fast is as far along the slider wherever it starts.
fn along(s: f64, (lo, hi): (f64, f64)) -> f64 { ((s / lo).ln() / (hi / lo).ln()).clamp(0.0, 1.0) }
fn scroll_at(s: f64) -> f64 { along(s, SCROLL) }

impl Input {
    pub fn blocks(&self, desk: &Value) -> Vec<Block> {
        let i = &desk["input"];
        if self.shortcuts { return self.keys(desk); }
        let n = |k: &str| i[k].as_f64().unwrap_or(0.0);
        let on = |k: &str| i[k] == true;
        let speed = (n("speed") + 1.0) / 2.0;
        let scroll = scroll_at(i["scroll"].as_f64().unwrap_or(1.0));
        let repeat = ((n("repeat") - REPEAT.0) / (REPEAT.1 - REPEAT.0)).clamp(0.0, 1.0);
        let fast = along(i["controller_speed"].as_f64().unwrap_or(1.0), STICK);
        let pad = on("touchpad");
        let id = format!("{} {}", i["layout"].as_str().unwrap_or("us"), i["variant"].as_str().unwrap_or(""));
        let at = self.layouts.iter().position(|k| k.id == id.trim());
        vec![
            Block::Card(vec![
                row("Pointer speed", "").icon("mouse").slider("pointer-speed", speed as f32, format!("{:.0}", speed * 100.0)),
                row("Speeds up when you move fast", "Turn it off for shooters").switch("pointer-faster", on("faster")),
                row("Scrolling", "").slider("scroll-speed", scroll as f32, format!("{:.0}", scroll * 100.0)),
                row("Main button", "").choice("left-handed", vec!["Left".into(), "Right".into()], Some(on("left_handed") as usize)),
                row("Pointer size", "").choice("pointer-size", vec!["Normal".into(), "Big".into(), "Biggest".into()], SIZES.iter().position(|s| i["size"] == *s)),
            ]),
            Block::Heading("Touchpad".into()),
            Block::Card(vec![
                row("Tap to click", "").switch("tap", on("tap")).off_unless(pad, "This PC has no touchpad."),
                row("Scroll the other way", "The page follows your fingers").switch("natural", on("natural")).off_unless(pad, "This PC has no touchpad."),
            ]),
            Block::Heading("Controller".into()),
            Block::Card(vec![
                row("Use the desktop with a controller", "The right stick moves the pointer, A clicks. Games have it to themselves").icon("game").switch("controller", on("controller")).off_unless(on("pad"), "No controller is connected."),
                row("Pointer speed", "").slider("controller-speed", fast as f32, format!("{}×", n("controller_speed"))).off_unless(on("pad") && on("controller"), if on("pad") { "It's switched off above." } else { "No controller is connected." }),
            ]),
            Block::Heading("Keyboard".into()),
            Block::Card(vec![
                row("Layout", "").list("layout", self.layouts.iter().map(|k| k.name.clone()).collect(), at).off_unless(!self.layouts.is_empty(), "The list of layouts isn't on this PC."),
                row("Hold a key to repeat it", "").slider("repeat", repeat as f32, if n("repeat") < 1.0 { "Never" } else if repeat < 0.3 { "Slow" } else if repeat < 0.62 { "Normal" } else { "Fast" }.into()),
                row("Shortcuts", "See them all, or change one").button("shortcuts", "Open"),
            ]),
        ]
    }

    fn keys(&self, desk: &Value) -> Vec<Block> {
        let waits = desk["keys_for"].as_str().unwrap_or("");
        let list = desk["shortcuts"].as_array().map_or(&[][..], Vec::as_slice);
        let said = desk["keys_said"].as_str().unwrap_or("Press the keys beside something to give it others. Esc leaves them as they were.");
        let changed = list.iter().any(|s| s["own"] == true);
        let mut top = row("Shortcuts", said).icon("doc").button("keys-back", "Put them all back").main_button("keys-done", "Done");
        top.controls[0].on = changed;
        vec![Block::Card(vec![top]), Block::Card(list.iter().map(|s| {
            let id = s["id"].as_str().unwrap_or("");
            let mut keys: Vec<String> = s["keys"].as_array().into_iter().flatten().filter_map(|k| k.as_str().map(shown)).collect();
            keys.dedup();
            let mut line = row(s["name"].as_str().unwrap_or(""), "");
            if s["own"] == true { line = line.button(&format!("key-back:{id}"), "Put back"); }
            line.button(&format!("key:{id}"), &if waits == id { "Press the new keys…".to_string() } else { keys.join("  or  ") })
        }).collect())]
    }

    pub fn did(&mut self, id: &str, did: &Did) -> Ask {
        let n = |v: f64, k: f64| json!((v * k).round() / k);
        match (id.split_once(':').unwrap_or((id, "")), did) {
            (("pointer-speed", _), Did::Slid(v, _)) => Ask::Set("pointer-speed", n(*v as f64 * 2.0 - 1.0, 100.0)),
            (("pointer-faster", _), Did::Switched(on)) => Ask::Set("pointer-faster", json!(on)),
            (("scroll-speed", _), Did::Slid(v, _)) => Ask::Set("scroll-speed", n(SCROLL.0 * (SCROLL.1 / SCROLL.0).powf(*v as f64), 10.0)),
            (("controller", _), Did::Switched(on)) => Ask::Set("controller", json!(on)),
            (("controller-speed", _), Did::Slid(v, _)) => Ask::Set("controller-speed", n(STICK.0 * (STICK.1 / STICK.0).powf(*v as f64), 20.0)),
            (("left-handed", _), Did::Chose(i)) => Ask::Set("left-handed", json!(*i == 1)),
            (("pointer-size", _), Did::Chose(i)) => Ask::Set("pointer-size", json!(SIZES[(*i).min(2)])),
            (("tap", _), Did::Switched(on)) => Ask::Set("tap", json!(on)),
            (("natural", _), Did::Switched(on)) => Ask::Set("natural", json!(on)),
            (("layout", _), Did::Chose(i)) => self.layouts.get(*i).map_or(Ask::Nothing, |k| Ask::Set("layout", json!(k.id))),
            (("repeat", _), Did::Slid(v, _)) => Ask::Set("repeat", n(REPEAT.0 + *v as f64 * (REPEAT.1 - REPEAT.0), 1.0)),
            (("shortcuts", _), _) => { self.shortcuts = true; Ask::Nothing }
            (("keys-done", _), _) => { self.shortcuts = false; Ask::Set("shortcut", json!("")) }
            (("keys-back", _), _) => Ask::Set("shortcut-back", json!("")),
            (("key-back", what), _) => Ask::Set("shortcut-back", json!(what)),
            (("key", what), _) => Ask::Set("shortcut", json!(what)),
            _ => Ask::Nothing,
        }
    }
}

/// How wide a list is that has hundreds of names: not as wide as its longest.
pub fn long_list(k: &Kind) -> bool { matches!(k, Kind::List { names, .. } if names.len() > 60) }

#[cfg(test)]
pub fn example() -> (Input, Value) {
    let layouts = layouts("! model\n  pc105 Generic\n\n! layout\n  us              English (US)\n  de              German\n  custom          A user-defined custom Layout\n\n! variant\n  intl            us: English (US, intl., with dead keys)\n  neo             de: German (Neo 2)\n\n! option\n  grp Switching\n");
    let one = |id: &str, name: &str, keys: &[&str], own: bool| json!({ "id": id, "name": name, "keys": keys, "own": own });
    (Input { shortcuts: false, layouts }, json!({
        "input": { "speed": 0.1, "faster": false, "scroll": 1.15, "left_handed": false, "size": 24, "touchpad": true, "tap": true, "natural": true, "layout": "us", "variant": "", "repeat": 43, "pad": true, "controller": true, "controller_speed": 1.0 },
        "shortcuts": [one("menu", "Open the menu", &["super+space", "super+a"], false), one("terminal", "Terminal", &["ctrl+alt+t"], true), one("files", "Files", &["super+e"], false), one("shot-window", "Picture of the window", &["alt+shift+Print", "alt+shift+Sys_Req"], false)],
        "keys_for": "files", "keys_said": null }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layouts_are_read_with_their_kinds() {
        let l = example().0.layouts;
        assert_eq!(l.iter().map(|k| k.id.as_str()).collect::<Vec<_>>(), ["us", "us intl", "de", "de neo"]);
    }

    #[test]
    fn keys_are_written_as_on_the_keyboard() {
        assert_eq!(shown("super+shift+h"), "Super + Shift + H");
        assert_eq!(shown("ctrl+shift+Escape"), "Ctrl + Shift + Esc");
        assert_eq!(shown("super+Page_Up"), "Super + Page Up");
    }

    #[test]
    fn a_slider_says_what_it_sets() {
        let (mut i, _) = example();
        for s in [0.5, 1.0, 2.0, 4.0] {
            let Ask::Set(_, v) = i.did("scroll-speed", &Did::Slid(scroll_at(s) as f32, true)) else { panic!() };
            assert!((v.as_f64().unwrap() - s).abs() < 0.06, "{s} {v}");
        }
        for s in [0.2, 1.0, 1.5, 3.0] {
            let Ask::Set(_, v) = i.did("controller-speed", &Did::Slid(along(s, STICK) as f32, true)) else { panic!() };
            assert!((v.as_f64().unwrap() - s).abs() < 0.03, "{s} {v}");
        }
        let Ask::Set(_, v) = i.did("pointer-speed", &Did::Slid(0.5, true)) else { panic!() };
        assert_eq!(v, json!(0.0));
    }

    #[test]
    fn the_same_keys_arent_said_twice_and_a_changed_one_can_go_back() {
        let (mut i, desk) = example();
        i.did("shortcuts", &Did::Pressed);
        let b = i.blocks(&desk);
        let Block::Card(rows) = &b[1] else { panic!() };
        let text = |r: usize, c: usize| if let Kind::Button { text, .. } = &rows[r].controls[c].kind { text.clone() } else { panic!() };
        assert_eq!(text(0, 0), "Super + Space  or  Super + A");
        assert_eq!((text(1, 0), text(1, 1)), ("Put back".into(), "Ctrl + Alt + T".into()));
        assert_eq!(text(2, 0), "Press the new keys…");
        assert_eq!(text(3, 0), "Alt + Shift + Print");
    }
}
