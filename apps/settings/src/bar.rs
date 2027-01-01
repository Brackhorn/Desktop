//! Start and the bar: how big Start is, where the bar is, what's on it and how the apps stand there.

use serde_json::{Value, json};

use crate::{page::{Block, Did, row}, personal::Ask};

const EDGES: [&str; 4] = ["bottom", "top", "left", "right"];
const SIZES: [&str; 3] = ["small", "normal", "big"];
const LOOKS: [&str; 3] = ["lumen", "eleven", "glass"];
const STARTS: [&str; 3] = ["small", "big", "whole"];
const NAMES: [&str; 3] = ["never", "open", "always"];

pub fn blocks(desk: &Value) -> Vec<Block> {
    let b = &desk["bar"];
    let at = |list: &[&str], v: &Value| list.iter().position(|x| *v == **x);
    let words = |w: &[&str]| -> Vec<String> { w.iter().map(|s| s.to_string()).collect() };
    let two = |v: &Value| v.as_bool().map(usize::from);
    let start = &desk["start"];
    // (down a side of the screen the bar is Lumen's own, whatever the look)
    let eleven = start["look"] == "eleven" && b["edge"] != "left" && b["edge"] != "right";
    vec![
        Block::Card(vec![
            row("How it looks", "Your pins and settings stay when you change it"),
            row("", "").pictures(LOOKS.iter().map(|l| format!("look:{l}")).collect(), at(&LOOKS, &start["look"])),
            row("How big Start is", "").choice("start-size", words(&["Small", "Big", "Whole screen"]), at(&STARTS, &start["size"])).off_unless(start["look"] != "glass", "Glass has one size"),
            row("Lately", "What you opened last, in Start").switch("start-lately", start["lately"] == true).off_unless(start["look"] != "glass", "Glass doesn’t show it"),
        ]),
        Block::Card(vec![
            row("Where the bar is", "").choice("bar-edge", words(&["Bottom", "Top", "Left", "Right"]), at(&EDGES, &b["edge"])),
            row("Icons", "").choice("bar-middle", words(&["At the left", "In the middle"]), two(&b["middle"])).off_unless(!eleven, "Eleven has them in the middle"),
            row("Size", "").choice("bar-size", words(&["Small", "Normal", "Big"]), at(&SIZES, &b["size"])),
            row("Hide it by itself", "It comes back when the mouse goes there").switch("bar-hide", b["hide"] == true),
        ]),
        Block::Card(vec![
            row("Names beside the icons", "When there’s room").choice("bar-names", words(&["Never", "Open apps", "Always"]), at(&NAMES, &b["names"])).off_unless(!eleven, "Eleven shows icons alone"),
            row("More windows of one app", "").choice("bar-together", words(&["One button", "A button each"]), two(&b["together"]).map(|i| 1 - i)),
            row("On more screens", "The bar shows the apps that are on that screen").choice("bar-screens", words(&["Main screen", "Every screen"]), two(&b["every_screen"])),
        ]),
        Block::Card(vec![
            row("Pictures of the windows", "When the mouse rests on an app").switch("bar-pictures", b["pictures"] == true),
            row("Numbers and progress on the icons", "New messages, downloads and copying").switch("bar-numbers", b["numbers"] == true),
            row("Edge that shows the desktop", "At the end of the bar").switch("bar-end", b["end"] == true).off_unless(!eleven, "Not on Eleven’s bar"),
            row("CPU and memory", "Click it for Task Manager").switch("bar-meters", b["meters"] == true).off_unless(!eleven, "Not on Eleven’s bar"),
        ]),
    ]
}

pub fn did(id: &str, did: &Did) -> Ask {
    let one = |what: &'static str, list: &[&str], i: usize| list.get(i).map_or(Ask::Nothing, |s| Ask::Set(what, json!(s)));
    match (id, did) {
        ("picture:0" | "picture:1" | "picture:2", _) => one("start-look", &LOOKS, id[8..].parse().unwrap_or(9)),
        ("start-size", Did::Chose(i)) => one("start-size", &STARTS, *i),
        ("start-lately", Did::Switched(on)) => Ask::Set("start-lately", json!(on)),
        ("bar-edge", Did::Chose(i)) => one("bar-edge", &EDGES, *i),
        ("bar-size", Did::Chose(i)) => one("bar-size", &SIZES, *i),
        ("bar-names", Did::Chose(i)) => one("bar-names", &NAMES, *i),
        ("bar-middle", Did::Chose(i)) => Ask::Set("bar-middle", json!(*i == 1)),
        ("bar-together", Did::Chose(i)) => Ask::Set("bar-together", json!(*i == 0)),
        ("bar-screens", Did::Chose(i)) => Ask::Set("bar-screens", json!(*i == 1)),
        ("bar-hide", Did::Switched(on)) => Ask::Set("bar-hide", json!(on)),
        ("bar-pictures", Did::Switched(on)) => Ask::Set("bar-pictures", json!(on)),
        ("bar-numbers", Did::Switched(on)) => Ask::Set("bar-numbers", json!(on)),
        ("bar-end", Did::Switched(on)) => Ask::Set("bar-end", json!(on)),
        ("bar-meters", Did::Switched(on)) => Ask::Set("bar-meters", json!(on)),
        _ => Ask::Nothing,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_chosen_is_what_is_set() {
        let set = |id: &str, d: Did| match did(id, &d) { Ask::Set(what, v) => (what, v), _ => ("", Value::Null) };
        assert_eq!(set("bar-together", Did::Chose(1)), ("bar-together", json!(false)));
        assert_eq!(set("bar-middle", Did::Chose(1)), ("bar-middle", json!(true)));
        assert_eq!(set("bar-size", Did::Chose(2)), ("bar-size", json!("big")));
        assert_eq!(set("picture:1", Did::Pressed), ("start-look", json!("eleven")));
        assert_eq!(set("start-size", Did::Chose(2)), ("start-size", json!("whole")));
        assert_eq!(set("bar-size", Did::Chose(7)), ("", Value::Null));
    }
}
