//! Terminal colours, derived from the palette Brackhorn exports.

use alacritty_terminal::vte::ansi::Rgb;

#[derive(Clone)]
pub struct Palette {
    pub background: Rgb,
    pub foreground: Rgb,
    pub cursor: Rgb,
    pub selection: Rgb,
    pub on_selection: Rgb,
    pub ansi: [Rgb; 16],
}

fn hex(s: &str) -> Option<Rgb> {
    let s = s.trim().trim_start_matches('#');
    let v = u32::from_str_radix(s, 16).ok()?;
    Some(Rgb {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    })
}

const fn rgb(v: u32) -> Rgb {
    Rgb {
        r: (v >> 16) as u8,
        g: (v >> 8) as u8,
        b: v as u8,
    }
}

/// The looks to choose from. The first follows the desktop.
pub const LOOKS: [&str; 4] = ["As the desktop", "Ember", "Night", "Daylight"];

fn own(background: u32, foreground: u32, cursor: u32, ansi: [u32; 16]) -> Palette {
    let (background, foreground, cursor) = (rgb(background), rgb(foreground), rgb(cursor));
    Palette { background, foreground, cursor, selection: mix(background, cursor, 0.4), on_selection: foreground, ansi: ansi.map(rgb) }
}

impl Palette {
    /// One of [`LOOKS`].
    pub fn look(n: usize) -> Palette {
        match n {
            1 => own(0x0f0b09, 0xf4ece3, 0xff8a3d, [
                0x2a201b, 0xff5d5d, 0x9bd36a, 0xffd166, 0x6cb6ff, 0xe58fd8, 0x5fd3c6, 0xe7dccf,
                0x7a685a, 0xff8a7a, 0xb8e68c, 0xffe29a, 0x9ccfff, 0xf2b3e8, 0x8be8dd, 0xfffaf3,
            ]),
            2 => own(0x0c1016, 0xe9eef4, 0x3fd0b8, [
                0x1d2531, 0xff6b6b, 0x8bd17c, 0xffb547, 0x63a7ff, 0xd08cf0, 0x3fd0b8, 0xd3dae3,
                0x5d6978, 0xff8f8f, 0xa9e69c, 0xffd08a, 0x93c3ff, 0xe3b2f7, 0x7fe6d4, 0xffffff,
            ]),
            3 => own(0xf7f1ea, 0x2a1d15, 0xd9601a, [
                0x2a1d15, 0xc4382c, 0x3b8a2e, 0xa86b00, 0x2463b5, 0xa2449a, 0x13867c, 0xd9cfc4,
                0x7a6a5d, 0xe0503f, 0x4fa53f, 0xc58300, 0x3a7bd5, 0xbf5cb6, 0x1fa596, 0xffffff,
            ]),
            _ => Palette::load(),
        }
    }

    /// The five colors shown on its card.
    pub fn five(&self, n: usize) -> [Rgb; 5] { [if n == 0 { self.cursor } else { self.ansi[1] }, self.ansi[2], self.ansi[4], self.ansi[3], self.ansi[5]] }

    /// Reads `~/.local/state/brackhorn/colors.json`, falling back to built-in colours.
    pub fn load() -> Palette {
        let mut p = Palette {
            background: rgb(0x141218),
            foreground: rgb(0xe6e0e9),
            cursor: rgb(0xd0bcff),
            selection: rgb(0x4f378b),
            on_selection: rgb(0xeaddff),
            ansi: [
                rgb(0x1d1b20), rgb(0xf08a80), rgb(0x6fd49a), rgb(0xe8c46a),
                rgb(0x7fb4f0), rgb(0xd0bcff), rgb(0x9fd8d8), rgb(0xcac4d0),
                rgb(0x49454f), rgb(0xffb4ab), rgb(0xc3efbc), rgb(0xffe6a8),
                rgb(0xd3e3fd), rgb(0xeaddff), rgb(0xbdf2f2), rgb(0xf4eff4),
            ],
        };
        let dir = std::env::var_os("XDG_STATE_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state"));
        let Ok(text) = std::fs::read_to_string(dir.join("brackhorn/colors.json")) else {
            return p;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            return p;
        };
        let get = |k: &str| json.get(k).and_then(|v| v.as_str()).and_then(hex);
        if let Some(c) = get("surface") {
            p.background = c;
        }
        if let Some(c) = get("on_surface") {
            p.foreground = c;
        }
        if let Some(c) = get("primary") {
            p.cursor = c;
        }
        if let Some(c) = get("primary_container") {
            p.selection = c;
        }
        if let Some(c) = get("on_primary_container") {
            p.on_selection = c;
        }
        if let Some(c) = get("surface_container_highest") {
            p.ansi[0] = c;
        }
        if let Some(c) = get("outline") {
            p.ansi[8] = c;
        }
        // On a light page the same colors, deep enough to read.
        if p.background.r as u32 + p.background.g as u32 + p.background.b as u32 > 384 {
            for c in &mut p.ansi { *c = mix(*c, rgb(0x000000), 0.55); }
        }
        p
    }

    /// Colour for a 256-colour index.
    pub fn indexed(&self, i: u8) -> Rgb {
        match i {
            0..=15 => self.ansi[i as usize],
            16..=231 => {
                let i = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                Rgb {
                    r: level(i / 36),
                    g: level((i / 6) % 6),
                    b: level(i % 6),
                }
            }
            _ => {
                let v = 8 + (i - 232) * 10;
                Rgb { r: v, g: v, b: v }
            }
        }
    }
}

pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Rgb {
        r: m(a.r, b.r),
        g: m(a.g, b.g),
        b: m(a.b, b.b),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_look_can_be_read() {
        let light = |c: Rgb| { let f = |v: u8| { let v = v as f32 / 255.0; if v <= 0.04 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) } }; 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b) };
        let apart = |a: Rgb, b: Rgb| { let (a, b) = (light(a), light(b)); (a.max(b) + 0.05) / (a.min(b) + 0.05) };
        for n in 0..LOOKS.len() {
            let p = Palette::look(n);
            assert!(apart(p.foreground, p.background) > 7.0, "{}", LOOKS[n]);
            assert!(apart(p.on_selection, p.selection) > 3.0, "{}: what's chosen", LOOKS[n]);
            for i in 1..7 { assert!(apart(p.ansi[i], p.background) > 3.0, "{} color {i}", LOOKS[n]); }
        }
    }
}
