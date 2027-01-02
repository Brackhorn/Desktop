//! The sections down the side, and what the search finds in them.

pub struct Section {
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static str,
    /// Below the "Brackhorn" line: what this system adds.
    pub ours: bool,
    /// What else somebody may type for it.
    pub words: &'static str,
}

const fn s(id: &'static str, name: &'static str, icon: &'static str, ours: bool, words: &'static str) -> Section {
    Section { id, name, icon, ours, words }
}

pub const SECTIONS: [Section; 23] = [
    s("system", "System", "pc", false, "about name computer memory processor storage power battery restart"),
    s("display", "Display", "sun", false, "screen monitor resolution refresh rate hz scale size hdr vrr brightness night light cooler"),
    s("sound", "Sound", "sound", false, "audio volume speakers headphones microphone mic output input"),
    s("notices", "Notifications", "bell", false, "quiet do not disturb pop up messages"),
    s("network", "Network", "net", false, "wifi wi-fi internet ethernet cable vpn"),
    s("bluetooth", "Bluetooth", "bt", false, "pair headphones controller wireless"),
    s("printers", "Printers", "print", false, "print scan paper"),
    s("input", "Mouse and keyboard", "mouse", false, "touchpad pointer speed scroll layout typing keys repeat controller gamepad"),
    s("personalization", "Personalization", "brush", false, "theme wallpaper background colors accent dark light fonts look animations"),
    s("bar", "Start and bar", "bar", false, "taskbar panel menu tiles icons middle small clock seconds cpu memory names hide edge"),
    s("apps", "Apps", "apps", false, "default browser remove uninstall start up"),
    s("accounts", "Accounts", "user", false, "password sign in user picture people"),
    s("time", "Time and language", "time", false, "clock date zone region language format"),
    s("access", "Accessibility", "access", false, "text size contrast motion zoom reader"),
    s("privacy", "Privacy and security", "lock", false, "lock firewall permissions camera location"),
    s("updates", "Updates", "up", false, "update version restore point driver nvidia news"),
    s("game", "Game Mode", "game", true, "steam controller start in games handheld"),
    s("remote", "Remote play", "cast", true, "stream pc phone tv"),
    s("devices", "Your devices", "flag", true, "link tailscale phone laptop files"),
    s("server", "Home server", "server", true, "jellyfin movies backup voice studio services"),
    s("lights", "Lights and fans", "fan", true, "rgb cooler speed temperature"),
    s("ai", "AI", "ai", true, "models assistant helper control undo pilot ithil command center"),
    s("help", "Help and logs", "help", true, "problem report bug support"),
];

pub fn index(id: &str) -> Option<usize> {
    SECTIONS.iter().position(|s| s.id == id)
}

/// The sections that have every word typed, the ones named so first.
pub fn find(typed: &str) -> Vec<usize> {
    let typed = typed.to_lowercase();
    let typed: Vec<&str> = typed.split_whitespace().collect();
    let mut found: Vec<(bool, usize)> = SECTIONS.iter().enumerate().filter_map(|(i, s)| {
        let name = s.name.to_lowercase();
        let has = |w: &&str| name.split(' ').chain(s.words.split(' ')).any(|x| x.starts_with(w));
        typed.iter().all(has).then(|| (!typed.iter().all(|w| name.contains(w)), i))
    }).collect();
    found.sort();
    found.into_iter().map(|(_, i)| i).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sections_icon_draws_inside_its_field() { for s in SECTIONS.iter() { crate::icon::tests::inside(s.icon); } }

    #[test]
    fn what_people_type_is_found() {
        let first = |t: &str| find(t).first().map(|&i| SECTIONS[i].id);
        for (typed, id) in [("disp", "display"), ("hz", "display"), ("night light", "display"), ("wifi", "network"), ("jelly", "server"), ("Home", "server"), ("wallp", "personalization"), ("taskb", "bar"), ("Bar", "bar"), ("start menu", "bar"), ("nvidia", "updates"), ("up", "updates")] {
            assert_eq!(first(typed), Some(id), "{typed}");
        }
        assert_eq!(find("").len(), SECTIONS.len());
        assert!(find("zzz").is_empty());
    }
}
