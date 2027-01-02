//! Windows programs on Brackhorn: what a file is (file.rs, sign.rs), the room each one has (space.rs), what it may use and how it's kept to that
//! (boxed.rs, sound.rs), starting it (run.rs), and which way (way.rs), what an installer put in (install.rs, lnk.rs, registry.rs), and what it's missing (parts.rs).
//! The windows are in main.rs; Settings uses this for its page, and Files for what opens what.

pub mod boxed;
pub mod file;
pub mod install;
pub mod lnk;
pub mod parts;
pub mod registry;
pub mod run;
pub mod sign;
pub mod sound;
pub mod space;
pub mod way;

/// A size the way people say it.
pub fn human(bytes: u64) -> String {
    let (mut v, mut u) = (bytes as f64, 0);
    while v >= 999.5 && u < 4 { v /= 1024.0; u += 1; }
    let unit = ["bytes", "KB", "MB", "GB", "TB"][u];
    if u >= 3 && v < 99.95 { format!("{v:.1} {unit}") } else { format!("{v:.0} {unit}") }
}

/// "today", "yesterday" or the date.
pub fn when(at: i64) -> String {
    use chrono::{Local, TimeZone};
    let Some(t) = Local.timestamp_opt(at, 0).single() else { return "some time ago".into() };
    match (Local::now().date_naive() - t.date_naive()).num_days() {
        0 => "today".into(),
        1 => "yesterday".into(),
        _ => t.format("on %B %-d, %Y").to_string(),
    }
}

pub fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64) }

/// A program by its name: beside this one, where the desktop's are, or on the PATH.
pub fn tool(name: &str) -> Option<std::path::PathBuf> {
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(name)));
    let on_path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&on_path).map(|d| d.join(name)).chain(beside).chain([std::path::Path::new("/usr/lib/brackhorn").join(name)]).find(|p| {
        use std::os::unix::fs::PermissionsExt;
        p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_and_days_are_said_plainly() {
        assert_eq!([super::human(210 << 20), super::human(1536 << 20), super::human(900), super::human(38 << 20)], ["210 MB", "1.5 GB", "900 bytes", "38 MB"]);
        assert_eq!((super::when(super::now()).as_str(), super::when(1_798_000_000).starts_with("on December 2")), ("today", true));
    }
}
