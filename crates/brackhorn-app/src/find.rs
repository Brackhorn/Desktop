//! The find box the Terminal and Notepad share: its words, how many there are, and up, down and close.

use crate::{Align, AppPalette, Canvas, Editor, Fonts, Symbol, Weight};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindHit { Text, Up, Down, Close }

/// Where it is: left, top, width, height.
pub type Place = (f32, f32, f32, f32);

pub fn hit(at: Place, x: f32, y: f32) -> Option<FindHit> {
    if x < at.0 || x >= at.0 + at.2 || y < at.1 || y >= at.1 + at.3 { return None; }
    Some(match at.0 + at.2 - x {
        d if d < 31.0 => FindHit::Close,
        d if d < 53.0 => FindHit::Down,
        d if d < 76.0 => FindHit::Up,
        _ => FindHit::Text,
    })
}

/// "3 of 4"; more than `most` aren't counted.
pub fn count(what: &str, at: usize, all: usize, most: usize) -> String {
    match (what.is_empty(), all) {
        (true, _) => String::new(),
        (_, 0) => "Not found".into(),
        (_, n) if n >= most => format!("{} of {n}+", at + 1),
        (_, n) => format!("{} of {n}", at + 1),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(c: &mut Canvas, f: &Fonts, p: &AppPalette, (x, y, w, h): Place, words: &Editor, said: &str, typing: bool, hover: Option<FindHit>) {
    let mid = y + h / 2.0;
    crate::text_goes(x, y, (w - 76.0).max(0.0), h);
    c.rounded_rect(x, y, w, h, h / 2.0, p.surface);
    if typing { c.rounded_rect_outline(x, y, w, h, h / 2.0, 2.0, p.primary_container); } else { c.rounded_rect_outline(x, y, w, h, h / 2.0, 1.0, p.outline_variant); }
    c.symbol(Symbol::Search, x + 22.0, mid, 15.0, p.on_surface_variant);
    for (at, from_end, symbol, size) in [(FindHit::Up, 64.0, Symbol::ArrowUp, 15.0), (FindHit::Down, 42.0, Symbol::ArrowDown, 15.0), (FindHit::Close, 20.0, Symbol::Close, 12.0)] {
        if hover == Some(at) { c.circle(x + w - from_end, mid, 11.0, p.surface_container_highest); }
        c.symbol(symbol, x + w - from_end, mid, size, p.on_surface);
    }
    c.text(f, said, x + w - 82.0, mid, 13.0, Weight::Regular, Align::End, p.on_surface_variant);
    let left = x + 40.0;
    let room = (w - 40.0 - 82.0 - Canvas::text_width(f, said, 13.0, Weight::Regular) - 10.0).max(20.0);
    let wide = |s: &str| Canvas::text_width(f, s, 14.0, Weight::Regular);
    let (text, caret) = (&words.text, words.cursor());
    let mut start = 0;
    while start < caret && wide(&text[start..caret]) > room - 2.0 { start += text[start..].chars().next().map_or(1, char::len_utf8); }
    let mut end = text.len();
    while end > caret && wide(&text[start..end]) > room { end = text[..end].char_indices().next_back().map_or(0, |(i, _)| i); }
    let chosen = words.selection();
    let (a, b) = (chosen.start.clamp(start, end), chosen.end.clamp(start, end));
    if typing && a < b { c.rounded_rect(left + wide(&text[start..a]), mid - 10.0, wide(&text[a..b]), 20.0, 2.0, p.secondary_container); }
    c.text(f, &text[start..end], left, mid, 14.0, Weight::Regular, Align::Start, p.on_surface);
    if typing { c.rounded_rect(left + wide(&text[start..caret]), mid - 9.0, 1.5, 18.0, 0.0, p.primary); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_many() {
        assert_eq!((count("a", 2, 4, 10), count("a", 0, 0, 10), count("", 0, 0, 10), count("a", 0, 10, 10)), ("3 of 4".into(), "Not found".into(), String::new(), "1 of 10+".into()));
    }
}
