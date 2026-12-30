//! Personalization: the wallpaper, dark or light, the colour, how see-through things are, the bar and how things move.

use serde_json::{Value, json};

use crate::page::{Block, Did, row};

pub const COLORS: [&str; 7] = ["#F7630C", "#E23B3B", "#D9A514", "#2FA866", "#3B82F6", "#8B5CF6", "#C9C9CE"];
const LOOKS: [&str; 3] = ["dark", "light", "sun"];
const EDGES: [&str; 4] = ["bottom", "top", "left", "right"];
const MOVES: [&str; 3] = ["normal", "less", "none"];
/// How many stand beside each other.
const SHOWN: usize = 5;

pub enum Ask { Set(&'static str, Value), Pick, Nothing }

fn words(w: &[&str]) -> Vec<String> { w.iter().map(|s| s.to_string()).collect() }

/// The desktop's own pictures, by name; the one it starts with first.
pub fn papers() -> Vec<String> {
    let mut more: Vec<String> = std::fs::read_dir("/usr/share/brackhorn/wallpapers").into_iter().flatten().flatten()
        .map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jpg" || e == "png")).map(|p| p.to_string_lossy().into_owned()).collect();
    more.sort();
    let first = "/usr/share/brackhorn/wallpaper.jpg".to_string();
    if std::path::Path::new(&first).is_file() { more.insert(0, first); }
    more
}

/// The ones shown: with the person's own picture in front when it's none of ours.
pub fn shown(desk: &Value, papers: &[String]) -> (Vec<String>, Option<usize>) {
    let now = desk["look"]["wallpaper"].as_str().unwrap_or("");
    let mut out: Vec<String> = papers.iter().take(SHOWN).cloned().collect();
    if !now.is_empty() && !out.iter().any(|p| p == now) { out.insert(0, now.into()); out.truncate(SHOWN); }
    let at = out.iter().position(|p| p == now);
    (out, at)
}

fn name(path: &str) -> String {
    if path == "/usr/share/brackhorn/wallpaper.jpg" { return "Brackhorn".into(); }
    let stem = std::path::Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    if path.starts_with("/usr/share/brackhorn/") {
        let s = stem.trim_start_matches(|c: char| c.is_ascii_digit() || c == '-').replace('-', " ");
        return s.chars().take(1).flat_map(char::to_uppercase).chain(s.chars().skip(1)).collect();
    }
    if stem.is_empty() { "None".into() } else { format!("Your own: {stem}") }
}

pub fn blocks(desk: &Value, papers: &[String]) -> Vec<Block> {
    let (look, bar) = (&desk["look"], &desk["bar"]);
    let at = |list: &[&str], v: &Value| list.iter().position(|x| *v == **x);
    let (pictures, chosen) = shown(desk, papers);
    let see = look["see_through"].as_f64().unwrap_or(0.0);
    let accent = look["accent"].as_str().unwrap_or("").to_uppercase();
    vec![
        Block::Card(vec![
            row("", "").pictures(pictures, chosen),
            row("Wallpaper", &name(look["wallpaper"].as_str().unwrap_or(""))).button("pick", "Pick a picture"),
        ]),
        Block::Heading("Colors".into()),
        Block::Card(vec![
            row("Dark or light", "").choice("look", words(&["Dark", "Light", "By the sun"]), at(&LOOKS, &look["is"])),
            row("Color", "Buttons, switches and what’s chosen").colors("accent", words(&COLORS), COLORS.iter().position(|c| *c == accent)),
            row("See through", "The bar and menus let the wallpaper shine through").slider("see-through", (see / 60.0) as f32, format!("{see:.0}")),
        ]),
        Block::Heading("Bar and menu".into()),
        Block::Card(vec![
            row("Where the bar is", "").choice("bar-edge", words(&["Bottom", "Top", "Left", "Right"]), at(&EDGES, &bar["edge"])),
            row("Hide the bar", "It comes back when the mouse goes there").switch("bar-hide", bar["hide"] == true),
            row("Movement", "Windows and menus glide").choice("movement", words(&["Normal", "Less", "None"]), at(&MOVES, &look["movement"])),
        ]),
    ]
}

pub fn did(desk: &Value, papers: &[String], id: &str, did: &Did) -> Ask {
    let one = |list: &[&str], i: usize| list.get(i).map(|s| json!(s));
    let set = |what: &'static str, v: Option<Value>| v.map_or(Ask::Nothing, |v| Ask::Set(what, v));
    match (id, did) {
        ("pick", _) => Ask::Pick,
        ("look", Did::Chose(i)) => set("look", one(&LOOKS, *i)),
        ("accent", Did::Chose(i)) => set("accent", one(&COLORS, *i)),
        ("see-through", Did::Slid(v, _)) => Ask::Set("see-through", json!((v * 60.0).round())),
        ("bar-edge", Did::Chose(i)) => set("bar-edge", one(&EDGES, *i)),
        ("bar-hide", Did::Switched(on)) => Ask::Set("bar-hide", json!(on)),
        ("movement", Did::Chose(i)) => set("movement", one(&MOVES, *i)),
        (id, _) => match id.strip_prefix("picture:").and_then(|n| n.parse::<usize>().ok()).and_then(|i| shown(desk, papers).0.get(i).cloned()) {
            Some(p) => Ask::Set("wallpaper", json!(p)),
            None => Ask::Nothing,
        },
    }
}

/// Asks for a picture with the desktop's own window for that. None when nobody picked one.
pub fn pick(title: &str, accept: &str, kinds: &[&str]) -> Result<Option<String>, String> {
    let home = std::env::var("HOME").unwrap_or_default();
    let pictures = format!("{home}/Pictures");
    let folder = if std::path::Path::new(&pictures).is_dir() { pictures } else { home };
    let globs: Vec<Value> = kinds.iter().map(|g| json!([0, g])).collect();
    let ask = json!({ "title": title, "accept_label": accept, "multiple": false, "directory": false, "folder": folder.as_bytes(), "filters": [["What fits here", globs]], "filter": 0 });
    let said = std::process::Command::new("brackhorn-picker").arg("--request").arg(ask.to_string()).output().map_err(|e| format!("The window to pick a file didn't open: {e}"))?;
    let v: Value = serde_json::from_slice(&said.stdout).unwrap_or(Value::Null);
    let bytes: Vec<u8> = v["paths"][0].as_array().into_iter().flatten().filter_map(|b| b.as_u64().map(|b| b as u8)).collect();
    Ok((!bytes.is_empty()).then(|| String::from_utf8_lossy(&bytes).into_owned()))
}

#[cfg(test)]
pub fn example() -> Vec<String> {
    let mut v = vec!["/usr/share/brackhorn/wallpaper.jpg".to_string()];
    v.extend(["1-lake", "2-forest", "3-dusk", "4-plain"].map(|n| format!("/usr/share/brackhorn/wallpapers/{n}.jpg")));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn your_own_picture_stands_in_front_and_is_marked() {
        let papers = example();
        let mut desk = json!({ "look": { "wallpaper": papers[2], "is": "sun", "accent": "#3b82f6", "see_through": 20, "movement": "less" }, "bar": { "edge": "left", "hide": true } });
        assert_eq!(shown(&desk, &papers).1, Some(2));
        assert_eq!(name(&papers[2]), "Forest");
        desk["look"]["wallpaper"] = json!("/home/sam/Pictures/Dog.png");
        let (list, at) = shown(&desk, &papers);
        assert_eq!((list.len(), at, list[0].as_str()), (5, Some(0), "/home/sam/Pictures/Dog.png"));
        assert_eq!(name(&list[0]), "Your own: Dog");
        assert!(matches!(did(&desk, &papers, "picture:1", &Did::Pressed), Ask::Set("wallpaper", v) if v == json!(papers[0])));
        assert!(matches!(did(&desk, &papers, "picture:9", &Did::Pressed), Ask::Nothing));
    }
}
