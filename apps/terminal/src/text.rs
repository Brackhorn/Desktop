//! What's in the text on screen: finding words in all of it, and web addresses that can be opened.

use alacritty_terminal::{
    event::EventListener,
    grid::Dimensions,
    index::{Column, Direction, Line, Point},
    term::{Term, cell::Flags, search::{Match, RegexIter, RegexSearch}},
    vte::ansi::{ClearMode, Handler},
};

/// More than this many aren't counted.
pub const MOST: usize = 5000;

/// Every place `what` is, from the oldest line to the newest. Capitals only count when some were typed.
pub fn find<T>(term: &Term<T>, what: &str) -> Vec<Match> {
    if what.is_empty() { return Vec::new(); }
    let mut plain = String::new();
    for c in what.chars() {
        if r"\.+*?()|[]{}^$".contains(c) { plain.push('\\'); }
        plain.push(c);
    }
    let Ok(mut regex) = RegexSearch::new(&plain) else { return Vec::new() };
    let start = Point::new(term.topmost_line(), Column(0));
    let end = Point::new(term.bottommost_line(), term.last_column());
    RegexIter::new(start, end, Direction::Right, term, &mut regex).take(MOST).collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link { pub at: Match, pub to: String }

const STARTS: [&str; 5] = ["https://", "http://", "ftp://", "file://", "mailto:"];

/// The addresses in a line, as places in it.
fn addresses(line: &[char]) -> Vec<(usize, usize)> {
    let mut all = Vec::new();
    let mut i = 0;
    while i < line.len() {
        let start = STARTS.iter().find(|s| s.chars().enumerate().all(|(n, c)| line.get(i + n).is_some_and(|l| l.eq_ignore_ascii_case(&c))));
        let Some(start) = start.filter(|_| i == 0 || !line[i - 1].is_alphanumeric()) else { i += 1; continue };
        let mut end = i + start.len();
        while end < line.len() && !line[end].is_whitespace() && !line[end].is_control() && !"<>\"'`{}|\\^\u{2502}".contains(line[end]) { end += 1; }
        // What ends a sentence or closes a bracket around it isn't part of it.
        while end > i {
            let last = line[end - 1];
            let count = |c: char| line[i..end].iter().filter(|x| **x == c).count();
            let extra = matches!(last, '.' | ',' | ';' | ':' | '!' | '?' | '*') || (last == ')' && count(')') > count('(')) || (last == ']' && count(']') > count('['));
            if !extra { break; }
            end -= 1;
        }
        if end > i + start.len() { all.push((i, end)); }
        i = end.max(i + 1);
    }
    all
}

/// The addresses on the part of the text that shows. One that goes on over the edge onto the next line is one address.
pub fn links<T>(term: &Term<T>) -> Vec<Link> {
    let grid = term.grid();
    let (first, cols) = (-(grid.display_offset() as i32), term.columns());
    let last = first + term.screen_lines() as i32 - 1;
    let wraps = |l: i32| grid[Line(l)][Column(cols - 1)].flags.contains(Flags::WRAPLINE);
    let mut l = first;
    while l > term.topmost_line().0 && first - l < 5 && wraps(l - 1) { l -= 1; }
    let mut all = Vec::new();
    let (mut text, mut places) = (Vec::new(), Vec::new());
    while l <= last {
        for c in 0..cols {
            let cell = &grid[Line(l)][Column(c)];
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) { continue; }
            text.push(cell.c);
            places.push(Point::new(Line(l), Column(c)));
        }
        if !wraps(l) || l == last {
            all.extend(addresses(&text).into_iter().map(|(a, b)| Link { at: places[a]..=places[b - 1], to: text[a..b].iter().collect() }));
            text.clear();
            places.clear();
        }
        l += 1;
    }
    all
}

/// What to open at a place: a program's own link, or an address in the text.
pub fn link_at<T>(term: &Term<T>, at: Point) -> Option<String> {
    if let Some(own) = term.grid()[at].hyperlink() {
        return STARTS.iter().any(|s| own.uri().to_lowercase().starts_with(s)).then(|| own.uri().to_string());
    }
    links(term).into_iter().find(|l| l.at.contains(&at)).map(|l| l.to)
}

/// Takes everything away but the line being typed, which goes to the top.
pub fn clear<T: EventListener>(term: &mut Term<T>) {
    let mut line = term.grid().cursor.point.line.0;
    while line > 0 && term.grid()[Line(line - 1)][term.last_column()].flags.contains(Flags::WRAPLINE) { line -= 1; }
    if line > 0 {
        term.scroll_up(line as usize);
        term.move_up(line as usize);
    }
    term.clear_screen(ClearMode::Saved);
    term.selection = None;
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{event::VoidListener, term::Config, vte::ansi::Processor};

    use super::*;
    use crate::GridSize;

    fn term(cols: usize, text: &str) -> Term<VoidListener> {
        let mut term = Term::new(Config::default(), &GridSize { cols, lines: 4 }, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, text.as_bytes());
        term
    }

    #[test]
    fn finds_words_in_everything_that_was_said() {
        let t = term(40, "grep -rn error logs\r\nno errors found\r\nError 5: busy\r\na\r\nb\r\nc\r\nd (error)\r\n");
        let all = find(&t, "error");
        assert_eq!(all.len(), 4);
        assert_eq!(all[0].start().column.0, 9);
        assert!(all[0].start().line.0 < 0, "it's among what scrolled away");
        assert_eq!(find(&t, "Error").len(), 1);
        assert_eq!(find(&t, "(error)").len(), 1);
        assert_eq!(find(&t, "nothing").len(), 0);
        assert_eq!(find(&t, "").len(), 0);
    }

    #[test]
    fn clearing_keeps_the_line_being_typed() {
        let mut t = term(10, "a\r\nb\r\nc\r\nd\r\ne\r\n$ abcdefghijk");
        assert!(t.history_size() > 0);
        clear(&mut t);
        let row = |t: &Term<VoidListener>, l: i32| (0..10).map(|c| t.grid()[Line(l)][Column(c)].c).collect::<String>();
        assert_eq!((row(&t, 0).as_str(), row(&t, 1).trim_end(), row(&t, 2).trim_end()), ("$ abcdefgh", "ijk", ""), "also when it goes over the edge");
        assert_eq!((t.history_size(), t.grid().cursor.point), (0, Point::new(Line(1), Column(3))));
        clear(&mut t);
        assert_eq!(row(&t, 0), "$ abcdefgh", "twice does no harm");
    }

    #[test]
    fn web_addresses_and_where_they_end() {
        let t = term(60, "See https://brackhorn.com. (http://a.b/c_(d)) xhttps://no\r\n");
        assert_eq!(links(&t).iter().map(|l| l.to.as_str()).collect::<Vec<_>>(), ["https://brackhorn.com", "http://a.b/c_(d)"]);
        assert_eq!(link_at(&t, Point::new(Line(0), Column(6))).as_deref(), Some("https://brackhorn.com"));
        assert_eq!(link_at(&t, Point::new(Line(0), Column(25))), None);
        // over the edge
        let t = term(20, "go https://brackhorn.com/one/two ok\r\n");
        assert_eq!(link_at(&t, Point::new(Line(1), Column(3))).as_deref(), Some("https://brackhorn.com/one/two"));
        // a link a program made itself, and one that isn't for opening
        let t = term(40, "\x1b]8;;https://a.b\x1b\\here\x1b]8;;\x1b\\ \x1b]8;;run:x\x1b\\no\x1b]8;;\x1b\\\r\n");
        assert_eq!(link_at(&t, Point::new(Line(0), Column(1))).as_deref(), Some("https://a.b"));
        assert_eq!(link_at(&t, Point::new(Line(0), Column(5))), None);
    }
}
