//! Between two dates.

use brackhorn_app::{Align, AppPalette, Canvas, Fonts, Keysym, Symbol, Weight};
use chrono::{Datelike, Days, Local, Months, NaiveDate};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hit { Box(usize), Back, On, Day(NaiveDate) }

pub struct Dates { days: [NaiveDate; 2], active: usize, /// The month that's shown.
    month: NaiveDate }

type Rect = (f32, f32, f32, f32);

fn plural(n: i64, one: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") } }
fn both(a: (i64, &str), b: (i64, &str), c: (i64, &str)) -> String {
    let all: Vec<String> = [a, b, c].iter().filter(|x| x.0 > 0).map(|x| plural(x.0, x.1)).collect();
    match all.len() { 0 => String::new(), 1 => all[0].clone(), n => format!("{} and {}", all[..n - 1].join(", "), all[n - 1]) }
}

/// "185 days", and the same as months and as weeks.
pub fn between(a: NaiveDate, b: NaiveDate) -> (String, String) {
    let (a, b) = (a.min(b), a.max(b));
    let days = (b - a).num_days();
    let mut months = (b.year() - a.year()) as i64 * 12 + b.month() as i64 - a.month() as i64;
    let after = |m: i64| a.checked_add_months(Months::new(m as u32)).unwrap_or(a);
    if months > 0 && after(months) > b { months -= 1; }
    let left = (b - after(months)).num_days();
    let first = if months > 0 { both((months / 12, "year"), (months % 12, "month"), (left, "day")) } else { String::new() };
    let weeks = if days >= 7 { both((days / 7, "week"), (days % 7, "day"), (0, "")) } else { String::new() };
    let more = [first, weeks].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ");
    (if days == 0 { "The same day".into() } else { plural(days, "day") }, more)
}

fn first(d: NaiveDate) -> NaiveDate { d.with_day(1).unwrap_or(d) }

impl Dates {
    pub fn new() -> Dates { let now = Local::now().date_naive(); Dates { days: [now, now], active: 1, month: first(now) } }

    fn boxes(w: f32, top: f32) -> [Rect; 2] { let bw = (w - 32.0 - 10.0) / 2.0; [(16.0, top + 34.0, bw, 54.0), (26.0 + bw, top + 34.0, bw, 54.0)] }
    fn arrows(w: f32, top: f32) -> [Rect; 2] { [(w - 16.0 - 68.0, top + 170.0, 32.0, 32.0), (w - 16.0 - 32.0, top + 170.0, 32.0, 32.0)] }

    fn grid(&self, w: f32, h: f32, top: f32) -> Vec<(NaiveDate, Rect)> {
        let y = top + 232.0;
        let (dw, dh) = ((w - 32.0) / 7.0, ((h - y - 14.0) / 6.0).clamp(22.0, 52.0));
        let begin = self.month - Days::new(self.month.weekday().num_days_from_sunday() as u64);
        (0..42).map(|i| (begin + Days::new(i), (16.0 + (i % 7) as f32 * dw, y + (i / 7) as f32 * dh, dw, dh))).collect()
    }

    pub fn hit(&self, x: f32, y: f32, w: f32, h: f32, top: f32) -> Option<Hit> {
        let has = |r: &Rect| x >= r.0 && x < r.0 + r.2 && y >= r.1 && y < r.1 + r.3;
        if let Some(i) = Self::boxes(w, top).iter().position(has) { return Some(Hit::Box(i)); }
        if let Some(i) = Self::arrows(w, top).iter().position(has) { return Some([Hit::Back, Hit::On][i]); }
        self.grid(w, h, top).into_iter().find(|(_, r)| has(r)).map(|(d, _)| Hit::Day(d))
    }

    pub fn click(&mut self, hit: Hit) {
        match hit {
            Hit::Box(i) => { self.active = i; self.month = first(self.days[i]); }
            Hit::Back => self.turn(-1),
            Hit::On => self.turn(1),
            Hit::Day(d) => { self.days[self.active] = d; self.month = first(d); }
        }
    }

    pub fn turn(&mut self, by: i32) { let m = Months::new(by.unsigned_abs()); self.month = if by < 0 { self.month.checked_sub_months(m) } else { self.month.checked_add_months(m) }.unwrap_or(self.month); }

    pub fn key(&mut self, k: Keysym) -> bool {
        let d = self.days[self.active];
        let to = match k {
            Keysym::Left => d.pred_opt(), Keysym::Right => d.succ_opt(), Keysym::Up => d.checked_sub_days(Days::new(7)), Keysym::Down => d.checked_add_days(Days::new(7)),
            Keysym::Page_Up => d.checked_sub_months(Months::new(1)), Keysym::Page_Down => d.checked_add_months(Months::new(1)), Keysym::Home => Some(Local::now().date_naive()),
            Keysym::Tab | Keysym::ISO_Left_Tab => { self.click(Hit::Box(1 - self.active)); return true; }
            _ => return false,
        };
        if let Some(d) = to { self.click(Hit::Day(d)); }
        true
    }

    pub fn said(&self) -> String { between(self.days[0], self.days[1]).0 }

    #[allow(clippy::too_many_arguments)]
    pub fn draw(&self, c: &mut Canvas, f: &Fonts, p: &AppPalette, w: f32, h: f32, top: f32, hover: Option<Hit>) {
        c.text(f, "Between two dates", 18.0, top + 13.0, 17.0, Weight::Medium, Align::Start, p.on_surface);
        for (i, b) in Self::boxes(w, top).iter().enumerate() {
            c.rounded_rect(b.0, b.1, b.2, b.3, 10.0, p.surface_container);
            if i == self.active { c.rounded_rect_outline(b.0, b.1, b.2, b.3, 10.0, 2.0, p.primary_container); } else if hover == Some(Hit::Box(i)) { c.rounded_rect_outline(b.0, b.1, b.2, b.3, 10.0, 1.0, p.outline_variant); }
            c.text(f, ["From", "To"][i], b.0 + 14.0, b.1 + 18.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
            c.text(f, &self.days[i].format("%b %-d, %Y").to_string(), b.0 + 14.0, b.1 + 36.0, 15.0, Weight::Medium, Align::Start, p.on_surface);
        }
        let (days, more) = between(self.days[0], self.days[1]);
        c.text(f, &days, 18.0, top + 117.0, 28.0, Weight::Medium, Align::Start, p.on_surface);
        let mut size = 14.5;
        while size > 11.0 && Canvas::text_width(f, &more, size, Weight::Regular) > w - 36.0 { size -= 0.5; }
        c.text(f, &more, 18.0, top + 145.0, size, Weight::Regular, Align::Start, p.on_surface_variant);
        c.rounded_rect(16.0, top + 162.0, w - 32.0, 1.0, 0.0, p.outline_variant.with_alpha(0.6));
        c.text(f, &self.month.format("%B %Y").to_string(), 18.0, top + 186.0, 15.0, Weight::Medium, Align::Start, p.on_surface);
        for (i, r) in Self::arrows(w, top).iter().enumerate() {
            if hover == Some([Hit::Back, Hit::On][i]) { c.rounded_rect(r.0, r.1, r.2, r.3, 8.0, p.on_surface.with_alpha(0.08)); }
            c.symbol([Symbol::ArrowLeft, Symbol::ArrowRight][i], r.0 + 16.0, r.1 + 16.0, 16.0, p.on_surface);
        }
        let (today, (a, b)) = (Local::now().date_naive(), (self.days[0].min(self.days[1]), self.days[0].max(self.days[1])));
        for (i, (d, r)) in self.grid(w, h, top).into_iter().enumerate() {
            let (cx, cy) = (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0);
            if i < 7 { c.text(f, ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"][i], cx, top + 218.0, 12.5, Weight::Medium, Align::Center, p.on_surface_variant); }
            let radius = (r.3 / 2.0 - 1.5).min(18.0);
            if d > a && d < b { c.rounded_rect(r.0, cy - radius, r.2, radius * 2.0, 0.0, p.secondary_container.with_alpha(0.55)); }
            if a != b && (d == a || d == b) { let half = if d == a { cx } else { r.0 }; c.rounded_rect(half, cy - radius, r.2 / 2.0, radius * 2.0, 0.0, p.secondary_container.with_alpha(0.55)); }
            let end = d == a || d == b;
            if end { c.circle(cx, cy, radius, p.primary_container); } else if hover == Some(Hit::Day(d)) { c.circle(cx, cy, radius, p.on_surface.with_alpha(0.09)); }
            if d == today && !end { c.rounded_rect_outline(cx - radius, cy - radius, radius * 2.0, radius * 2.0, radius, 1.5, p.primary_container); }
            c.text(f, &d.day().to_string(), cx, cy, 14.0, if end { Weight::Medium } else { Weight::Regular }, Align::Center, if end { p.on_primary_container } else if d.month() == self.month.month() { p.on_surface } else { p.on_surface_variant.with_alpha(0.6) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn d(y: i32, m: u32, day: u32) -> NaiveDate { NaiveDate::from_ymd_opt(y, m, day).unwrap() }

    #[test]
    fn how_long_it_is() {
        for (a, b, days, more) in [
            (d(2026, 12, 31), d(2027, 7, 4), "185 days", "6 months and 4 days, 26 weeks and 3 days"),
            (d(2027, 7, 4), d(2026, 12, 31), "185 days", "6 months and 4 days, 26 weeks and 3 days"),
            (d(2026, 12, 31), d(2027, 1, 1), "1 day", ""),
            (d(2026, 12, 24), d(2026, 12, 31), "7 days", "1 week"),
            (d(2024, 2, 29), d(2025, 2, 28), "365 days", "1 year, 52 weeks and 1 day"),
            (d(2000, 1, 1), d(2026, 3, 3), "9558 days", "26 years, 2 months and 2 days, 1365 weeks and 3 days"),
            (d(2026, 5, 5), d(2026, 5, 5), "The same day", "")] {
            assert_eq!(between(a, b), (days.to_string(), more.to_string()), "{a} to {b}");
        }
    }

    #[test]
    fn choosing_days() {
        let mut p = Dates { days: [d(2026, 12, 31), d(2026, 12, 31)], active: 1, month: d(2026, 12, 1) };
        for _ in 0..7 { p.click(Hit::On); }
        assert_eq!(p.month, d(2027, 7, 1));
        let grid = p.grid(440.0, 640.0, 66.0);
        assert!(grid[0].0 == d(2027, 6, 27) && grid.iter().all(|(_, r)| r.0 + r.2 <= 440.0 && r.1 + r.3 <= 640.0));
        let (_, r) = grid.iter().find(|g| g.0 == d(2027, 7, 4)).unwrap();
        assert_eq!(p.hit(r.0 + 5.0, r.1 + 5.0, 440.0, 640.0, 66.0), Some(Hit::Day(d(2027, 7, 4))));
        p.click(Hit::Day(d(2027, 7, 4)));
        assert_eq!(p.said(), "185 days");
        p.key(Keysym::Page_Down);
        assert_eq!((p.days[1], p.month), (d(2027, 8, 4), d(2027, 8, 1)));
        assert!(p.grid(360.0, 520.0, 66.0).iter().all(|(_, r)| r.1 + r.3 <= 520.0));
    }
}
