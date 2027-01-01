//! The keyboard shortcuts somebody can change: what each does, its keys, and whether some keys are free to be one.
//! Alt+Tab, Super with a number, the volume and brightness keys and the way out of a stuck screen always stay.

use smithay::input::keyboard::{Keysym, ModifiersState, xkb};

use crate::{config::Config, input::Action};

pub struct Shortcut {
    pub id: &'static str,
    pub name: &'static str,
    /// As they are until somebody changes them.
    pub keys: &'static [&'static str],
    does: fn(&Config) -> Action,
}

pub const SHORTCUTS: &[Shortcut] = &[
    Shortcut { id: "menu", name: "Open the menu", keys: &["super+space", "super+a"], does: |_| Action::ToggleLauncher },
    Shortcut { id: "terminal", name: "Terminal", keys: &["super+Return", "super+t"], does: |c| Action::Spawn(c.terminal()) },
    Shortcut { id: "files", name: "Files", keys: &["super+e"], does: |c| Action::Spawn(c.files()) },
    Shortcut { id: "browser", name: "Web browser", keys: &["super+b"], does: |c| Action::Spawn(c.browser()) },
    Shortcut { id: "settings", name: "Settings", keys: &["super+i"], does: |_| Action::Settings },
    Shortcut { id: "monitor", name: "Task Manager", keys: &["ctrl+shift+Escape"], does: |_| Action::Spawn("brackhorn-monitor".into()) },
    Shortcut { id: "lock", name: "Lock the PC", keys: &["super+l"], does: |_| Action::Lock },
    Shortcut { id: "power", name: "Sleep, sign out, turn off", keys: &["super+Escape", "super+shift+e"], does: |_| Action::PowerMenu },
    Shortcut { id: "close", name: "Close the window", keys: &["alt+F4", "super+q", "super+w"], does: |_| Action::Close },
    Shortcut { id: "maximize", name: "Make the window as big as the screen", keys: &["super+Up"], does: |_| Action::ToggleMaximize },
    Shortcut { id: "minimize", name: "Put the window away", keys: &["super+Down"], does: |_| Action::Minimize },
    Shortcut { id: "left", name: "Window on the left half", keys: &["super+Left"], does: |_| Action::TileLeft },
    Shortcut { id: "right", name: "Window on the right half", keys: &["super+Right"], does: |_| Action::TileRight },
    Shortcut { id: "fullscreen", name: "Full screen", keys: &["super+f"], does: |_| Action::ToggleFullscreen },
    Shortcut { id: "desktop-before", name: "The desktop before", keys: &["super+Page_Up", "super+shift+Left"], does: |_| Action::WorkspaceRelative(-1) },
    Shortcut { id: "desktop-next", name: "The next desktop", keys: &["super+Page_Down", "super+shift+Right"], does: |_| Action::WorkspaceRelative(1) },
    Shortcut { id: "shot", name: "Picture of the screen", keys: &["Print", "super+shift+s"], does: |_| Action::Screenshot },
    Shortcut { id: "shot-area", name: "Picture of a part", keys: &["shift+Print"], does: |_| Action::ScreenshotArea },
    Shortcut { id: "shot-window", name: "Picture of the window", keys: &["alt+shift+Print", "alt+shift+Sys_Req"], does: |_| Action::ScreenshotWindow },
    Shortcut { id: "replay", name: "Save what just happened", keys: &["super+alt+r"], does: |_| Action::SaveReplay },
    Shortcut { id: "stop-recording", name: "Stop recording", keys: &["ctrl+shift+r"], does: |_| Action::StopRecording },
    Shortcut { id: "desktop", name: "Show the desktop", keys: &["super+d"], does: |_| Action::ShowDesktop },
    Shortcut { id: "windows", name: "All open windows", keys: &["super+Tab"], does: |_| Action::Overview },
    Shortcut { id: "keyboard", name: "On-screen keyboard", keys: &["ctrl+super+o"], does: |_| Action::Keyboard },
    Shortcut { id: "talk", name: "Type by talking", keys: &["super+h"], does: |_| Action::Talk },
    Shortcut { id: "bigger", name: "Magnifier, and bigger", keys: &["super+equal", "super+KP_Add"], does: |_| Action::Magnify(1) },
    Shortcut { id: "smaller", name: "Magnifier smaller, then off", keys: &["super+minus", "super+KP_Subtract"], does: |_| Action::Magnify(-1) },
    Shortcut { id: "copied", name: "Copied lately", keys: &["super+v"], does: |_| Action::Fly(crate::flyouts::Fly::Clips { at: 0 }) },
    Shortcut { id: "emoji", name: "Emoji", keys: &["super+period"], does: |_| Action::Fly(crate::flyouts::Fly::Emoji { find: String::new(), group: 0, at: 0, scroll: 0 }) },
    Shortcut { id: "calendar", name: "Calendar", keys: &["super+n"], does: |_| Action::Fly(crate::flyouts::Fly::Calendar { month: 0 }) },
    Shortcut { id: "hdr", name: "HDR on or off", keys: &["super+shift+h"], does: |_| Action::ToggleHdr },
    Shortcut { id: "vrr", name: "Smooth refresh", keys: &["super+shift+v"], does: |_| Action::CycleVrr },
];

/// The same key whether or not Shift made it a capital.
fn plain(k: Keysym) -> Keysym {
    match k.key_char() {
        Some(c) if c.is_alphabetic() => { let mut l = c.to_lowercase(); match (l.next(), l.next()) { (Some(c), None) => Keysym::from_char(c), _ => k } }
        _ => k,
    }
}

/// "super+shift+h" and so on, always in the same order.
pub fn written(mods: &ModifiersState, key: Keysym) -> String {
    let mut out = String::new();
    for (on, word) in [(mods.ctrl, "ctrl+"), (mods.logo, "super+"), (mods.alt, "alt+"), (mods.shift, "shift+")] { if on { out.push_str(word); } }
    out + &xkb::keysym_get_name(plain(key))
}

fn is(keys: &str, mods: &ModifiersState, key: Keysym) -> bool {
    let mut parts: Vec<&str> = keys.split('+').collect();
    let Some(name) = parts.pop() else { return false };
    let has = |w: &str| parts.contains(&w);
    has("ctrl") == mods.ctrl && has("super") == mods.logo && has("alt") == mods.alt && has("shift") == mods.shift
        && plain(xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS)) == plain(key)
}

/// The keys it has now, and whether somebody chose them.
pub fn keys(s: &Shortcut, config: &Config) -> (Vec<String>, bool) {
    match config.shortcuts.get(s.id) { Some(k) => (vec![k.clone()], true), None => (s.keys.iter().map(|k| k.to_string()).collect(), false) }
}

pub fn find(mods: &ModifiersState, key: Keysym, config: &Config) -> Option<&'static Shortcut> {
    // (what somebody chose goes before what something else had from the start)
    SHORTCUTS.iter().find(|s| config.shortcuts.get(s.id).is_some_and(|k| is(k, mods, key)))
        .or_else(|| SHORTCUTS.iter().find(|s| !config.shortcuts.contains_key(s.id) && s.keys.iter().any(|k| is(k, mods, key))))
}

pub fn action(mods: &ModifiersState, key: Keysym, config: &Config) -> Option<Action> {
    find(mods, key, config).map(|s| (s.does)(config))
}

pub fn is_modifier(key: Keysym) -> bool {
    use Keysym as K;
    matches!(key, K::Shift_L | K::Shift_R | K::Control_L | K::Control_R | K::Alt_L | K::Alt_R | K::Super_L | K::Super_R | K::Meta_L | K::Meta_R
        | K::ISO_Level3_Shift | K::Caps_Lock | K::Num_Lock | K::Hyper_L | K::Hyper_R)
}

/// Why these keys can't be `id`'s, in words; nothing when they can.
pub fn why_not(id: &str, mods: &ModifiersState, key: Keysym, config: &Config, always: bool) -> Option<String> {
    let alone = !mods.ctrl && !mods.logo && !mods.alt;
    let on_its_own = (Keysym::F1.raw()..=Keysym::F35.raw()).contains(&key.raw()) || matches!(key, Keysym::Print | Keysym::Pause | Keysym::Scroll_Lock | Keysym::Menu);
    if alone && !on_its_own { return Some("Hold Ctrl, Alt or the Super key with it, or it would be typed.".into()); }
    if always { return Some("Those keys always do the same thing. Pick others.".into()); }
    find(mods, key, config).filter(|s| s.id != id).map(|s| format!("“{}” has those keys already. Nothing changed.", s.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(ctrl: bool, logo: bool, alt: bool, shift: bool) -> ModifiersState { ModifiersState { ctrl, logo, alt, shift, ..Default::default() } }

    #[test]
    fn every_shortcut_has_keys_that_are_only_its_own() {
        let c = Config::default();
        let mut seen = std::collections::HashSet::new();
        for s in SHORTCUTS {
            assert!(!s.keys.is_empty(), "{}", s.id);
            for k in s.keys {
                assert!(seen.insert(*k), "{k} twice");
                assert_ne!(xkb::keysym_from_name(k.rsplit('+').next().unwrap(), xkb::KEYSYM_NO_FLAGS), Keysym::NoSymbol, "{k}");
            }
        }
        assert_eq!(find(&m(false, true, false, true), Keysym::H, &c).unwrap().id, "hdr");
        assert_eq!(find(&m(false, true, false, true), Keysym::h, &c).unwrap().id, "hdr");
        assert!(find(&m(true, true, false, true), Keysym::h, &c).is_none(), "one more key is another shortcut");
    }

    #[test]
    fn changed_keys_take_the_old_ones_away_and_come_back() {
        let mut c = Config::default();
        let new = written(&m(true, false, true, false), Keysym::T);
        assert_eq!(new, "ctrl+alt+t");
        c.shortcuts.insert("terminal".into(), new);
        assert_eq!(find(&m(true, false, true, false), Keysym::t, &c).unwrap().id, "terminal");
        assert!(find(&m(false, true, false, false), Keysym::Return, &c).is_none());
        c.shortcuts.clear();
        assert_eq!(find(&m(false, true, false, false), Keysym::Return, &c).unwrap().id, "terminal");
    }

    #[test]
    fn keys_that_cant_be_one_say_why() {
        let c = Config::default();
        assert!(why_not("files", &m(false, false, false, true), Keysym::a, &c, false).unwrap().contains("typed"));
        assert!(why_not("files", &m(false, true, false, false), Keysym::i, &c, false).unwrap().contains("Settings"));
        assert!(why_not("files", &m(false, true, false, false), Keysym::e, &c, false).is_none(), "its own");
        assert!(why_not("files", &m(false, false, false, false), Keysym::F9, &c, false).is_none());
        assert!(why_not("files", &m(false, true, false, false), Keysym::_1, &c, true).is_some());
    }
}
