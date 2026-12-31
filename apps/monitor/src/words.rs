//! Numbers as people say them.

use chrono::{DateTime, Local, NaiveDate, TimeZone};

pub const GIB: f64 = 1073741824.0;

fn scaled(b: f64, by: f64) -> (f64, &'static str) { let u = ["B", "KB", "MB", "GB", "TB"]; let (mut x, mut i) = (b.max(0.0), 0); while x >= by && i < 4 { x /= by; i += 1; } (x, u[i]) }
fn short(x: f64) -> String { if x >= 100.0 || (x - x.round()).abs() < 0.05 { format!("{}", x.round()) } else { format!("{x:.1}") } }
/// What drives hold, in thousands.
pub fn size(b: f64) -> String { let (x, u) = scaled(b, 1000.0); format!("{} {u}", short(x)) }
/// What memory holds, in 1024s.
pub fn size1024(b: f64) -> String { let (x, u) = scaled(b, 1024.0); format!("{} {u}", if u == "MB" || u == "KB" || u == "B" { format!("{}", x.round()) } else { short(x) }) }
pub fn bare(b: f64) -> String { size1024(b).split(' ').next().unwrap_or("").to_string() }
pub fn of1024(used: f64, total: f64) -> String { let (_, u) = scaled(total, 1024.0); let i = ["B", "KB", "MB", "GB", "TB"].iter().position(|x| *x == u).unwrap_or(0) as i32; let f = |n: f64| short(n / 1024f64.powi(i)); format!("{} of {} {u}", f(used), f(total)) }
pub fn rate(b: f64) -> String { if b < 5_000.0 { "0".into() } else if b >= 10e6 { format!("{} MB/s", (b / 1e6).round()) } else { format!("{:.1} MB/s", (b / 1e6).max(0.1)) } }
pub fn pct(v: f32) -> String { format!("{}%", v.max(0.0).round()) }
/// With a part of one while it's small.
pub fn small_pct(v: f32) -> String { if v < 0.05 { "0%".into() } else if v < 2.0 { format!("{v:.1}%") } else { pct(v) } }
pub fn ghz(m: u32) -> String { format!("{:.1} GHz", m as f32 / 1000.0) }
/// From Celsius, as sensors say it.
pub fn warm(c: f32) -> String { format!("{} °F", (c * 9.0 / 5.0 + 32.0).round()) }
pub fn thousands(n: f64) -> String { let s = format!("{}", n.round() as i64); let mut o = String::new(); for (i, c) in s.chars().enumerate() { if i > 0 && (s.len() - i) % 3 == 0 { o.push(','); } o.push(c); } o }
pub fn plural(n: usize, one: &str) -> String { if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") } }
pub fn hours(h: f32) -> String { let m = (h * 60.0).round() as u32; if m < 60 { format!("{m} min") } else { format!("{} h {} min", m / 60, m % 60) } }
pub fn uptime(s: u64) -> String { let (d, h, m) = (s / 86400, s / 3600 % 24, s / 60 % 60); if d > 0 { format!("{} {h} h", plural(d as usize, "day")) } else { format!("{h} h {m} min") } }
pub fn hms(s: f64) -> String { let s = s.max(0.0) as u64; format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) }

/// "Intel(R) Core(TM) i7-13620H CPU @ 2.40GHz" is Intel Core i7-13620H.
pub fn short_cpu(n: &str) -> String {
    let n = n.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let n = n.split(" @").next().unwrap_or("");
    let n = n.split(" with ").next().unwrap_or("");
    n.split_whitespace().filter(|w| !matches!(*w, "CPU" | "Processor") && !w.ends_with("-Core")).collect::<Vec<_>>().join(" ")
}

pub fn disk_kind(d: &crate::sample::Disk) -> String { if d.name.starts_with("nvme") { "SSD (NVMe)" } else if d.name.starts_with("mmcblk") { "Memory card" } else if d.ssd { "SSD" } else { "Hard drive" }.into() }

/// "Today at 3:00 AM", "Yesterday at…", "Dec 24 at…".
pub fn when(t: i64) -> String { match Local.timestamp_opt(t, 0).single() { Some(d) if t > 0 => when_at(d, Local::now()), _ => String::new() } }
fn when_at(d: DateTime<Local>, now: DateTime<Local>) -> String {
    let days = (d.date_naive() - now.date_naive()).num_days();
    let day = match days { 0 => "Today".to_string(), -1 => "Yesterday".into(), 1 => "Tomorrow".into(), 2..=6 => d.format("%A").to_string(), _ => d.format("%b %-d").to_string() };
    format!("{day} at {}", d.format("%-I:%M %p"))
}
pub fn day_words(d: &str) -> String { NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%b %-d").to_string()).unwrap_or_else(|_| d.into()) }

/// When a timer goes off, from how it's written down: "*-*-* 03:00:00" is every day at 3:00 AM.
pub fn calendar(c: &str) -> Option<String> {
    let c = c.trim();
    let time = |t: &str| -> Option<String> {
        let mut p = t.split(':');
        let (h, m): (u32, u32) = (p.next()?.parse().ok()?, p.next()?.parse().ok()?);
        (h < 24 && m < 60).then(|| format!("{}:{m:02} {}", if h % 12 == 0 { 12 } else { h % 12 }, if h < 12 { "AM" } else { "PM" }))
    };
    match c { "hourly" | "*-*-* *:00:00" => return Some("Every hour".into()), "daily" => return Some("Every day".into()), "weekly" => return Some("Every week".into()), "monthly" => return Some("Every month".into()), _ => {} }
    let f: Vec<&str> = c.split_whitespace().collect();
    match f.as_slice() {
        ["*-*-*", t] => {
            if let Some(n) = t.split(':').next().and_then(|h| h.split_once('/')).and_then(|(_, n)| n.parse::<u32>().ok()) { return Some(if n == 1 { "Every hour".into() } else { format!("Every {n} hours") }); }
            Some(match time(t)?.as_str() { "12:00 AM" => "Every day".into(), t => format!("Every day at {t}") })
        }
        ["*-*-01", _] => Some("Every month".into()),
        [d, "*-*-*", t] => {
            let day = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].iter().position(|x| x == d)?;
            let t = time(t)?;
            Some(if t == "12:00 AM" { "Every week".into() } else { format!("{}s at {t}", ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"][day]) })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_speeds() {
        assert_eq!((size(61e9), size(3.1e9), size(14.2e12), size(512.0)), ("61 GB".into(), "3.1 GB".into(), "14.2 TB".into(), "512 B".into()));
        assert_eq!((size1024(6.2 * GIB), size1024(640.4 * 1048576.0), of1024(3.6 * GIB, 16.0 * GIB)), ("6.2 GB".into(), "640 MB".into(), "3.6 of 16 GB".into()));
        assert_eq!((rate(12e6), rate(100e3), rate(20.0), rate(3.4e6)), ("12 MB/s".into(), "0.1 MB/s".into(), "0".into(), "3.4 MB/s".into()));
        assert_eq!((warm(66.0), warm(61.0), small_pct(0.44), small_pct(18.2)), ("151 °F".into(), "142 °F".into(), "0.4%".into(), "18%".into()));
        assert_eq!((hours(4.17), uptime(90_000), hms(3725.0), thousands(2140.0)), ("4 h 10 min".into(), "1 day 1 h".into(), "1:02:05".into(), "2,140".into()));
        assert_eq!((short_cpu("13th Gen Intel(R) Core(TM) i7-13620H"), short_cpu("AMD Ryzen 7 7840HS w/ Radeon"), short_cpu("AMD Ryzen 5 5600X 6-Core Processor")), ("13th Gen Intel Core i7-13620H".into(), "AMD Ryzen 7 7840HS w/ Radeon".into(), "AMD Ryzen 5 5600X".into()));
    }

    #[test]
    fn when_things_happen() {
        for (c, is) in [("*-*-* 03:00:00", "Every day at 3:00 AM"), ("*-*-* 00:00:00", "Every day"), ("Mon *-*-* 00:00:00", "Every week"), ("Sun *-*-* 14:30:00", "Sundays at 2:30 PM"), ("*-*-* 00/6:00:00", "Every 6 hours"), ("*-*-* *:00:00", "Every hour"), ("*-*-01 00:00:00", "Every month"), ("weekly", "Every week")] { assert_eq!(calendar(c).as_deref(), Some(is), "{c}"); }
        assert_eq!(calendar("*-02-29 1..3:00"), None);
        let now = Local.with_ymd_and_hms(2026, 12, 31, 12, 0, 0).unwrap();
        let at = |d, h| when_at(Local.with_ymd_and_hms(2026, 12, d, h, 5, 0).unwrap(), now);
        assert_eq!((at(31, 3), at(30, 15), at(24, 0)), ("Today at 3:05 AM".into(), "Yesterday at 3:05 PM".into(), "Dec 24 at 12:05 AM".into()));
    }
}
