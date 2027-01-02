//! What each page looks like.

use brackhorn_app::{Align, Canvas, Color, Weight};
use serde_json::Value;

use crate::{Do, Page, Tasks, apps, dev::{self, Part, at, kind_of, s_of}, sample::{Group, Kid, Row, Sample}, ui::*, words::*};

/// What a page says once it's drawn: how tall what's scrolled is, and its rows (their keys, and from where to where in that).
#[derive(Default)]
pub struct Out { pub tall: f32, pub room: f32, pub rows: Vec<(String, f32, f32)> }

pub const TOP: f32 = 70.0;

fn title(u: &mut Ui, x: f32, name: &str) -> f32 { let p = u.p; x + u.bold(name, x, 36.0, 28.0, p.on_surface) + 22.0 }

/// Covers what was scrolled up under a page's top.
fn cover(u: &mut Ui, a: Rect, h: f32) { let k = u.p.surface; u.c.rounded_rect(a.x, a.y, a.w, h, 0.0, k); u.clip = (0.0, a.y + a.h); }

pub fn page(u: &mut Ui, a: &Tasks, r: Rect) -> Out {
    match a.page {
        Page::Processes => processes(u, a, r),
        Page::Performance => performance(u, a, r),
        Page::Details => details(u, a, r),
        Page::Settings => settings(u, a, r),
        Page::Startup => startup(u, a, r),
        _ => list(u, a, r),
    }
}

// ------------------------------------------------------------------ tables

#[derive(Clone, Copy)]
pub struct Col { pub key: &'static str, pub title: &'static str, w: f32, right: bool, /// Whether it begins with the most.
    most: bool }
const fn col(key: &'static str, title: &'static str, w: f32, right: bool, most: bool) -> Col { Col { key, title, w, right, most } }

const PROCESSES: [Col; 10] = [col("name", "Name", 0.0, false, false), col("pid", "PID", 84.0, true, false), col("status", "Status", 158.0, true, false), col("cpu", "CPU", 98.0, true, true), col("mem", "Memory", 125.0, true, true), col("swap", "Compressed", 138.0, true, true), col("disk", "Disk", 118.0, true, true), col("net", "Network", 125.0, true, true), col("gpu", "GPU", 98.0, true, true), col("power", "Power", 112.0, true, true)];

/// The columns there's room for, with enough of it left for the names.
fn that_fit(w: f32) -> Vec<Col> {
    let mut l = PROCESSES.to_vec();
    for k in ["swap", "power", "status", "net", "pid"] { if w - l.iter().map(|c| c.w).sum::<f32>() >= 250.0 { break; } l.retain(|c| c.key != k); }
    l
}

pub const DETAILS: [Col; 13] = [col("name", "Name", 190.0, false, false), col("pid", "PID", 78.0, true, false), col("ppid", "Started by", 88.0, true, false), col("status", "Status", 112.0, false, false), col("user", "Whose", 104.0, false, false), col("cpu", "CPU", 66.0, true, true), col("cputime", "CPU time", 92.0, true, true), col("mem", "Memory", 94.0, true, true), col("swap", "Compressed", 104.0, true, true), col("threads", "Threads", 78.0, true, true), col("nice", "How important", 118.0, true, false), col("cores", "Cores", 66.0, true, false), col("cmd", "Started as", 0.0, false, false)];

fn widths(cols: &[Col], w: f32) -> Vec<f32> { let fixed: f32 = cols.iter().map(|c| c.w).sum(); cols.iter().map(|c| if c.w > 0.0 { c.w } else { (w - fixed).max(150.0) }).collect() }

/// The names of the columns, pressed to sort by them; with what all of it uses over some.
fn heads(u: &mut Ui, a: &Tasks, table: &'static str, cols: &[Col], x: f32, w: f32, bottom: f32, totals: &[(&str, String)]) {
    let p = u.p;
    let (key, desc) = a.sorted(table);
    let mut cx = x;
    for (c, cw) in cols.iter().zip(widths(cols, w)) {
        let on = key == c.key;
        let r = Rect::new(cx, bottom - if totals.is_empty() { 30.0 } else { 48.0 }, cw, if totals.is_empty() { 30.0 } else { 48.0 });
        let color = if on || u.hot(r) { p.on_surface } else { p.on_surface_variant };
        let mark = if on { if desc { " ▾" } else { " ▴" } } else { "" };
        let name = u.fit(&format!("{}{mark}", c.title), 14.0, Weight::Regular, cw - 14.0);
        let (tx, al) = if c.right { (cx + cw - 12.0, Align::End) } else { (cx + 14.0, Align::Start) };
        u.text(&name, tx, bottom - 17.0, 14.0, Weight::Regular, al, color);
        if let Some((_, t)) = totals.iter().find(|t| t.0 == c.key) { u.text(t, tx, bottom - 37.0, 16.5, Weight::Medium, al, p.on_surface); }
        u.hit(r, Do::Sort(table, c.key, if on { !desc } else { c.most }));
        cx += cw;
    }
    u.c.rounded_rect(x, bottom - 1.0, w, 1.0, 0.0, p.outline_variant);
}

struct Shown { text: String, heat: usize, quiet: bool, color: Option<Color> }
fn say(s: impl Into<String>) -> Shown { Shown { text: s.into(), heat: 0, quiet: false, color: None } }
fn quiet(s: impl Into<String>) -> Shown { Shown { quiet: true, ..say(s) } }
fn hot(s: impl Into<String>, heat: usize) -> Shown { Shown { heat, ..say(s) } }

/// What's in front of a row's name: how deep it is, whether it's folded or open, and what's behind it.
#[derive(Default)]
struct Lead { deep: usize, fold: Option<bool>, tag: String, /// Quietly after the name, where there's room: how it was started.
    cmd: String }

#[allow(clippy::too_many_arguments)]
fn row(u: &mut Ui, a: &Tasks, key: &str, cols: &[Col], cells: Vec<Shown>, lead: Lead, x: f32, y: f32, w: f32, h: f32) {
    let p = u.p;
    let r = Rect::new(x, y, w, h);
    let on = a.sel.as_deref() == Some(key);
    if on { u.c.rounded_rect(x, y, w, h, 0.0, p.secondary_container); } else if u.hot(r) { u.c.rounded_rect(x, y, w, h, 0.0, p.on_surface.with_alpha(0.04)); }
    u.hit(r, Do::Row(key.into()));
    let mut cx = x;
    for (i, ((c, cw), s)) in cols.iter().zip(widths(cols, w)).zip(cells).enumerate() {
        let mid = y + h / 2.0;
        if s.heat > 0 { u.c.rounded_rect(cx + 3.0, y + 3.0, cw - 6.0, h - 6.0, 5.0, p.primary_container.with_alpha([0.0, 0.12, 0.22, 0.36, 0.52, 0.68][s.heat.min(5)])); }
        let color = s.color.unwrap_or(if s.quiet { p.on_surface_variant } else { p.on_surface });
        if i > 0 { let t = u.fit(&s.text, 14.5, Weight::Regular, cw - 18.0); u.text(&t, if c.right { cx + cw - 12.0 } else { cx + 14.0 }, mid, 14.5, Weight::Regular, if c.right { Align::End } else { Align::Start }, color); cx += cw; continue; }
        let mut tx = cx + 14.0 + lead.deep as f32 * 34.0;
        if let Some(open) = lead.fold {
            let b = Rect::new(tx - 8.0, y, 24.0, h);
            u.text(if open { "▾" } else { "▸" }, tx + 3.0, mid, 13.0, Weight::Regular, Align::Center, p.on_surface_variant);
            u.hit(b, Do::Fold(key.into()));
        }
        if lead.deep == 0 && c.key == "name" && cols.iter().any(|c| c.key == "gpu") { tx += 11.0; }
        let tw = if lead.tag.is_empty() { 0.0 } else { u.width(&lead.tag, 12.0, Weight::Medium) + 26.0 };
        let t = u.fit(&s.text, 14.5, Weight::Medium, cx + cw - tx - 8.0 - tw);
        let n = u.text(&t, tx, mid, 14.5, if lead.deep == 0 { Weight::Medium } else { Weight::Regular }, Align::Start, color);
        if !lead.tag.is_empty() { let k = paint(p); let color = match lead.tag.as_str() { "AI" => k.warn, "Brackhorn" => k.good, _ => k.gpu }; u.tag(&lead.tag, tx + n + 10.0, mid, color); }
        let (from, end) = (tx + n + 14.0 + tw, cx + cw - 10.0);
        if !lead.cmd.is_empty() && end - from > 60.0 { let t = u.fit(&lead.cmd, 12.5, Weight::Regular, end - from); u.text(&t, from, mid, 12.5, Weight::Regular, Align::Start, p.on_surface_variant); }
        cx += cw;
    }
    u.c.rounded_rect(x, y + h - 1.0, w, 1.0, 0.0, p.outline_variant.with_alpha(0.35));
}

fn sort<T>(rows: &mut [T], key: &str, desc: bool, num: impl Fn(&T, &str) -> Option<f64>, name: impl Fn(&T, &str) -> String) {
    if key.is_empty() { return; }
    rows.sort_by(|x, y| {
        let o = match (num(x, key), num(y, key)) { (Some(a), Some(b)) => a.total_cmp(&b), _ => name(x, key).to_lowercase().cmp(&name(y, key).to_lowercase()) };
        (if desc { o.reverse() } else { o }).then_with(|| name(x, "name").to_lowercase().cmp(&name(y, "name").to_lowercase()))
    });
}

// ------------------------------------------------------------------ Processes

pub fn power(cpu: f32, gpu: f32, asleep: bool) -> (&'static str, usize) {
    if asleep { return ("None", 0); }
    let u = cpu + gpu / 2.0;
    if u < 1.0 { ("Very low", 0) } else if u < 5.0 { ("Low", 0) } else if u < 15.0 { ("Some", 2) } else if u < 60.0 { ("High", 4) } else { ("Very high", 5) }
}

/// From hardly any to a lot.
pub fn heat(kind: &str, v: f32) -> usize { let steps: [f32; 5] = match kind { "mem" => [0.5, 2.0, 5.0, 10.0, 18.0], "disk" => [0.1, 1.0, 10.0, 50.0, 150.0], "net" => [0.1, 1.0, 5.0, 20.0, 60.0], _ => [0.5, 5.0, 15.0, 30.0, 50.0] }; steps.iter().filter(|x| v >= **x).count() }

fn state(g: &Group) -> &'static str { if g.suspended { if g.frozen { "Asleep, to save memory" } else if g.kind == "game" { "Quick resume" } else { "Paused" } } else if g.eco { "Efficiency mode" } else { "" } }

fn fits(g: &Group, q: &str) -> bool {
    q.is_empty() || [&g.name, &g.exe, &g.desktop, &g.tag, &apps::plain(&g.name)].iter().any(|s| s.to_lowercase().contains(q)) || g.pids.iter().any(|p| p.to_string().starts_with(q)) || g.children.iter().any(|c| [&c.name, &c.cmd, &apps::plain(&c.name)].iter().any(|s| s.to_lowercase().contains(q)))
}

/// What a program's network use is, as the one that counts it says. None: it isn't known.
fn net_of(a: &Tasks, name: &str, pids: &[i32]) -> Option<f64> {
    let apps = at(a.said("netapps"), "apps").as_array()?;
    let mine = apps.iter().filter(|x| s_of(at(x, "name")) == name || at(x, "pid").as_i64().is_some_and(|p| pids.contains(&(p as i32))));
    Some(mine.map(|x| at(x, "down").as_f64().unwrap_or(0.0) + at(x, "up").as_f64().unwrap_or(0.0)).sum())
}

#[allow(clippy::too_many_arguments)]
fn numbers(cols: &[Col], s: &Sample, name: String, pid: i32, state: &str, cpu: f32, mem: u64, swap: u64, disk: u64, gpu: f32, net: Option<f64>, asleep: bool, kid: bool) -> Vec<Shown> {
    let zero = |b: u64| if b == 0 { "0".to_string() } else { size1024(b as f64) };
    let no_gpu = s.gpus.is_empty();
    cols.iter().map(|c| match c.key {
        "name" => say(name.clone()), "pid" => quiet(pid.to_string()), "status" => say(state),
        "cpu" => hot(small_pct(cpu), heat("cpu", cpu)), "mem" => hot(size1024(mem as f64), heat("mem", 100.0 * mem as f32 / s.mem.total.max(1) as f32)), "swap" => say(zero(swap)),
        "disk" => hot(rate(disk as f64), heat("disk", disk as f32 / 1e6)), "net" => match net { Some(n) => hot(rate(n), heat("net", n as f32 / 1e6)), None => quiet("–") },
        "gpu" => if no_gpu { quiet("–") } else { hot(small_pct(gpu), heat("cpu", gpu)) },
        _ => if kid { say("") } else { let (w, h) = power(cpu, gpu, asleep); hot(w, h) },
    }).collect()
}

fn group_num(g: &Group, k: &str, net: impl Fn(&Group) -> Option<f64>) -> Option<f64> { Some(match k { "pid" => g.pid as f64, "cpu" => g.cpu as f64, "mem" => g.mem as f64, "swap" => g.swap as f64, "disk" => g.disk as f64, "net" => net(g).unwrap_or(0.0), "gpu" => g.gpu as f64, "power" => (g.cpu + g.gpu / 2.0) as f64, _ => return None }) }
fn kid_num(c: &Kid, k: &str) -> Option<f64> { Some(match k { "pid" => c.pid as f64, "cpu" => c.cpu as f64, "mem" => c.mem as f64, "swap" => c.swap as f64, "disk" => c.disk as f64, "gpu" => c.gpu as f64, "power" => (c.cpu + c.gpu / 2.0) as f64, _ => return None }) }

fn processes(u: &mut Ui, a: &Tasks, r: Rect) -> Out {
    let p = u.p;
    let (x, w) = (r.x + 24.0, r.w - 48.0);
    let cols = that_fit(w);
    let bottom = TOP + 52.0;
    let every = a.pref("view") == "all";
    let mut out = Out { room: r.h - bottom, ..Out::default() };
    let mut y = bottom - a.scroll;
    u.clip = (bottom, r.y + r.h);
    let begin = y;
    let seen = |y: f32, h: f32| y + h > bottom && y < r.h;
    if let Some(s) = &a.sample {
        let q = a.query.text.trim().to_lowercase();
        let (key, desc) = a.sorted("processes");
        let net = |g: &Group| net_of(a, &g.name, &g.pids);
        let mut gs: Vec<&Group> = s.groups.iter().filter(|g| fits(g, &q)).collect();
        sort(&mut gs, &key, desc, |g, k| group_num(g, k, net), |g, k| if k == "status" { state(g).into() } else { apps::plain(&g.name) });
        if every {
            let mut kids: Vec<(Kid, &Group)> = gs.iter().flat_map(|g| if g.children.is_empty() { vec![(Kid { pid: g.pid, name: g.name.clone(), cmd: g.cmd.clone(), cpu: g.cpu, mem: g.mem, swap: g.swap, disk: g.disk, gpu: g.gpu, ..Kid::default() }, *g)] } else { g.children.iter().map(|c| (c.clone(), *g)).collect() }).filter(|(c, g)| q.is_empty() || c.name.to_lowercase().contains(&q) || apps::plain(&c.name).to_lowercase().contains(&q) || c.cmd.to_lowercase().contains(&q) || g.name.to_lowercase().contains(&q) || c.pid.to_string().starts_with(&q)).collect();
            sort(&mut kids, &key, desc, |c, k| kid_num(&c.0, k), |c, _| apps::plain(&c.0.name));
            for (c, g) in kids {
                let k = format!("a/{}", c.pid);
                if seen(y, 36.0) { let asleep = matches!(c.state, 'T' | 't'); let cells = numbers(&cols, s, apps::plain(&c.name), c.pid, if asleep { "Paused" } else { "" }, c.cpu, c.mem, c.swap, c.disk, c.gpu, net_of(a, "\0", &[c.pid]), asleep, false); row(u, a, &k, &cols, cells, Lead { tag: if c.ai { "AI".into() } else if g.children.is_empty() { g.tag.clone() } else { String::new() }, cmd: c.cmd.clone(), ..Lead::default() }, x, y, w, 36.0); }
                out.rows.push((k, y - begin, 36.0));
                y += 36.0;
            }
        } else {
            for (label, kind) in [("Apps", 0), ("Brackhorn", 1), ("Background", 2)] {
                let of: Vec<&&Group> = gs.iter().filter(|g| kind == match g.kind.as_str() { "app" | "game" => 0, "system" => 1, _ => 2 }).collect();
                if of.is_empty() { continue; }
                if seen(y, 37.0) { u.c.rounded_rect(x, y, w, 37.0, 0.0, p.surface_container_low.layer(p.on_surface, 0.02)); u.bold(&format!("{label} ({})", of.len()), x + 14.0, y + 18.5, 14.5, p.on_surface); }
                y += 37.0;
                for g in of {
                    let open = a.open.contains(&g.id) && !g.children.is_empty();
                    let name = if g.children.len() > 1 && !open { format!("{} ({})", apps::plain(&g.name), g.children.len()) } else { apps::plain(&g.name) };
                    if seen(y, 38.0) { let cells = numbers(&cols, s, name, g.pid, state(g), g.cpu, g.mem, g.swap, g.disk, g.gpu, net(g), g.suspended, false); row(u, a, &g.id, &cols, cells, Lead { deep: 0, fold: (!g.children.is_empty()).then_some(open), tag: if g.tag.is_empty() && g.children.iter().any(|c| c.ai) { "AI".into() } else { g.tag.clone() }, cmd: if g.children.is_empty() && matches!(g.kind.as_str(), "background" | "system") { g.cmd.clone() } else { String::new() } }, x, y, w, 38.0); }
                    out.rows.push((g.id.clone(), y - begin, 38.0));
                    y += 38.0;
                    if !open { continue; }
                    let mut kids = g.children.clone();
                    sort(&mut kids, &key, desc, kid_num, |c, _| apps::plain(&c.name));
                    for c in kids {
                        let k = format!("{}/{}", g.id, c.pid);
                        if seen(y, 34.0) { let asleep = matches!(c.state, 'T' | 't'); let cells = numbers(&cols, s, apps::plain(&c.name), c.pid, if asleep { "Paused" } else { "" }, c.cpu, c.mem, c.swap, c.disk, c.gpu, net_of(a, "\0", &[c.pid]), asleep, true); row(u, a, &k, &cols, cells, Lead { deep: 1, fold: None, tag: if c.ai { "AI".into() } else { String::new() }, cmd: c.cmd.clone() }, x, y, w, 34.0); }
                        out.rows.push((k, y - begin, 34.0));
                        y += 34.0;
                    }
                }
            }
        }
        if out.rows.is_empty() { u.text(if q.is_empty() { "Looking…" } else { "Nothing that runs is called that" }, r.x + r.w / 2.0, bottom + 60.0, 15.0, Weight::Regular, Align::Center, p.on_surface_variant); }
    } else { u.text("Looking…", r.x + r.w / 2.0, bottom + 60.0, 15.0, Weight::Regular, Align::Center, p.on_surface_variant); }
    out.tall = y - begin + 16.0;
    cover(u, r, bottom);
    let tx = title(u, x, "Processes");
    let mut end = x + w;
    let t = a.target();
    let (can, eco) = (t.as_ref().is_some_and(|t| !t.kept), t.as_ref().and_then(|t| a.group(&t.group)).is_some_and(|g| g.eco));
    end -= u.button(end, 18.0, true, "End task", Look::Bad, can, Do::End) + 10.0;
    let tight = w < 900.0;
    if !tight { end -= u.button(end, 18.0, true, "Show where it is", Look::Plain, t.as_ref().is_some_and(|t| !t.path.is_empty()), Do::Where) + 10.0; }
    if w > 720.0 { end -= u.button(end, 18.0, true, "Efficiency mode", if eco { Look::On } else { Look::Plain }, can, Do::Eco) + 10.0; }
    let after = u.tabs(tx, 18.0, &[("Apps and groups", !every, Do::Set("view", Value::from("groups"))), ("All processes", every, Do::Set("view", Value::from("all")))]);
    if after + u.button_w("Run a program") + 12.0 < end { u.button(end, 18.0, true, "Run a program", Look::Plain, true, Do::Run); }
    let totals: Vec<(&str, String)> = a.sample.as_ref().map(|s| {
        let most = |v: Vec<f32>| v.into_iter().reduce(f32::max);
        // (of what the quickest link that's up can do)
        let net = s.nets.iter().filter(|n| n.up && n.speed > 0).map(|n| 100.0 * ((n.recv + n.send) as f32 * 8.0 / 1e6) / n.speed as f32).reduce(f32::max);
        vec![("cpu", pct(s.cpu.total)), ("mem", pct(100.0 * s.mem.used as f32 / s.mem.total.max(1) as f32)), ("disk", most(s.disks.iter().map(|d| d.active).collect()).map(pct).unwrap_or("–".into())), ("net", net.map(pct).unwrap_or("–".into())), ("gpu", most(s.gpus.iter().filter_map(|g| g.busy).collect()).map(pct).unwrap_or("–".into()))]
    }).unwrap_or_default();
    heads(u, a, "processes", &cols, x, w, bottom, &totals);
    out
}

// ------------------------------------------------------------------ Details

fn importance(n: i32) -> &'static str { match n { i32::MIN..=-11 => "High", -10..=-1 => "Above normal", 0 => "Normal", 1..=9 => "Below normal", _ => "Low" } }

fn details(u: &mut Ui, a: &Tasks, r: Rect) -> Out {
    let p = u.p;
    let (x, w) = (r.x + 24.0, r.w - 48.0);
    let hidden = a.hidden();
    let mut cols: Vec<Col> = DETAILS.iter().filter(|c| c.key == "name" || !hidden.iter().any(|h| h == c.key)).copied().collect();
    // What there's no room for steps aside, the least asked for first.
    for k in ["ppid", "cores", "threads", "swap", "cputime", "user", "nice", "cmd", "status"] { if w - cols.iter().map(|c| if c.w > 0.0 { c.w } else { 150.0 }).sum::<f32>() >= 0.0 { break; } cols.retain(|c| c.key != k); }
    if !cols.iter().any(|c| c.w == 0.0) { cols[0].w = 0.0; }
    let bottom = TOP + 30.0;
    let mut out = Out { room: r.h - bottom, ..Out::default() };
    u.clip = (bottom, r.y + r.h);
    let q = a.query.text.trim().to_lowercase();
    let mut rows: Vec<&Row> = a.sample.as_ref().map(|s| s.details.iter().filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q) || apps::plain(&r.name).to_lowercase().contains(&q) || r.pid.to_string().starts_with(&q) || r.cmd.to_lowercase().contains(&q) || r.user.to_lowercase().contains(&q)).collect()).unwrap_or_default();
    let (key, desc) = a.sorted("details");
    sort(&mut rows, &key, desc, |r, k| Some(match k { "pid" => r.pid as f64, "ppid" => r.ppid as f64, "cpu" => r.cpu as f64, "cputime" => r.cputime as f64, "mem" => r.mem as f64, "swap" => r.swap as f64, "threads" => r.threads as f64, "nice" => r.nice as f64, _ => return None }), |r, k| match k { "status" => r.status.into(), "user" => r.user.clone(), "cmd" => r.cmd.clone(), "cores" => r.cores.clone(), _ => apps::plain(&r.name) });
    for (i, d) in rows.iter().enumerate() {
        let y = bottom - a.scroll + i as f32 * 32.0;
        out.rows.push((d.pid.to_string(), i as f32 * 32.0, 32.0));
        if y + 32.0 < bottom || y > r.h { continue; }
        let cells = cols.iter().map(|c| match c.key {
            "name" => say(apps::plain(&d.name)), "pid" => quiet(d.pid.to_string()), "ppid" => quiet(d.ppid.to_string()), "status" => say(match d.status { "Suspended" => "Paused", s => s }), "user" => if d.mine { say(d.user.clone()) } else { quiet(d.user.clone()) },
            "cpu" => hot(small_pct(d.cpu), heat("cpu", d.cpu)), "cputime" => quiet(hms(d.cputime as f64)), "mem" => say(size1024(d.mem as f64)), "swap" => quiet(if d.swap > 0 { size1024(d.swap as f64) } else { "0".into() }), "threads" => quiet(d.threads.to_string()), "nice" => say(importance(d.nice)), "cores" => quiet(d.cores.clone()), _ => quiet(d.cmd.clone()),
        }).collect();
        row(u, a, &d.pid.to_string(), &cols, cells, Lead::default(), x, y, w, 32.0);
    }
    if rows.is_empty() { u.text(if a.sample.as_ref().is_some_and(|s| s.has_details) { "Nothing that runs is called that" } else { "Looking…" }, r.x + r.w / 2.0, bottom + 60.0, 15.0, Weight::Regular, Align::Center, p.on_surface_variant); }
    out.tall = rows.len() as f32 * 32.0 + 16.0;
    cover(u, r, bottom);
    let tx = title(u, x, "Details");
    let mut end = x + w;
    end -= u.button(end, 18.0, true, "End task", Look::Bad, a.target().is_some_and(|t| !t.kept), Do::End) + 10.0;
    end -= u.button(end, 18.0, true, "Columns…", Look::Plain, true, Do::Columns) + 10.0;
    let sub = u.fit("Every process with its number", 14.0, Weight::Regular, end - tx);
    u.plain(&sub, tx, 38.0, 14.0, p.on_surface_variant);
    heads(u, a, "details", &cols, x, w, bottom, &[]);
    out
}

// ------------------------------------------------------------------ what starts and runs

const FIVE: [(&str, Page); 5] = [("Startup apps", Page::Startup), ("Services", Page::Services), ("App history", Page::History), ("Scheduled tasks", Page::Tasks), ("Users", Page::Users)];

fn five(u: &mut Ui, a: &Tasks, x: f32, end: f32) -> f32 {
    let now = FIVE.iter().find(|f| f.1 == a.page).map_or("", |f| f.0);
    let tx = title(u, x, now);
    let all: f32 = FIVE.iter().map(|f| u.button_w(f.0) + 4.0).sum();
    // (where they don't fit, the way there is the row of signs at the left)
    if tx + all > end { return tx; }
    let list: Vec<(&str, bool, Do)> = FIVE.iter().map(|f| (f.0, f.1 == a.page, Do::Page(f.1))).collect();
    u.tabs(tx, 18.0, &list)
}

fn vs(v: &Value, k: &str) -> String { v.get(k).map(s_of).unwrap_or_default() }
fn vn(v: &Value, k: &str) -> f64 { v.get(k).and_then(Value::as_f64).unwrap_or(0.0) }
/// The helpers are from before the new name.
fn ours(s: String) -> String { s.replace("Hearth OS", "Brackhorn OS").replace("Hearth", "Brackhorn").replace(" (started by Brackhorn)", "") }

/// What a service is called and what it's for.
pub fn service_words(unit: &str, desc: &str) -> (String, String) {
    let stem = unit.trim_end_matches(".service");
    for (start, name, what) in [("bluetooth", "Bluetooth", "Headphones, controllers, mice"), ("cups", "Printing", "Printers and scanners"), ("smbd", "Sharing", "Your folders on other PCs"), ("NetworkManager", "Network", "Wi-Fi and wired networks"), ("tailscaled", "Tailscale", "Your own private network"), ("upower", "Battery", "How full it is, and power"), ("udisks", "Drives", "Drives and USB sticks"), ("avahi", "Finding things nearby", "Printers and PCs on your network"), ("fwupd", "Firmware", "Updates for the PC's own parts"), ("ssh", "Remote terminal", "Signing in from another PC"), ("lactd", "Graphics card tuning", "Fans, power and speed of the card")] {
        if stem == start || stem.starts_with(start) && !stem[start.len()..].starts_with(|c: char| c.is_ascii_lowercase()) || stem == format!("{start}d") { return (name.into(), what.into()); }
    }
    (stem.to_string(), ours(desc.to_string()))
}

fn starts(s: &str) -> &'static str { match s { "Automatic" => "By itself", "When needed" => "When needed", "Off" => "Not by itself", _ => "–" } }

pub fn task_when(r: &Value) -> String {
    let c = vs(r, "calendar");
    if let Some(w) = calendar(&c) { return w; }
    let next = vn(r, "next") as i64;
    if next > 0 { when(next) } else if vs(r, "next").is_empty() || vn(r, "next") == 0.0 { "Off".into() } else { vs(r, "next") }
}

fn task_name(r: &Value) -> String { let d = ours(vs(r, "desc")); if d.is_empty() { vs(r, "unit").trim_end_matches(".timer").to_string() } else { d } }
fn result(r: &Value, k: &Paint) -> (String, Option<Color>) { match vs(r, "result").as_str() { "OK" if vn(r, "last") > 0.0 => ("Fine".into(), Some(k.good)), "OK" | "" => ("–".into(), None), x => (x.into(), Some(k.bad)) } }

fn startup(u: &mut Ui, a: &Tasks, r: Rect) -> Out {
    let (p, k) = (u.p, paint(u.p));
    let (x, w) = (r.x + 24.0, r.w - 48.0);
    let bottom = TOP + 30.0;
    let mut out = Out { room: r.h - bottom, ..Out::default() };
    u.clip = (bottom, r.y + r.h);
    let begin = bottom - a.scroll;
    let mut y = begin;
    let narrow = w < 900.0;
    let cols: Vec<Col> = [col("name", "Name", 0.0, false, false), col("publisher", "Made by", 190.0, false, false), col("on", "Starts", 160.0, false, true), col("impact", "Slows the start", 150.0, true, true), col("added", "Adds", 120.0, true, true), col("starts", "When", 300.0, false, false)].into_iter().filter(|c| !narrow || !matches!(c.key, "publisher" | "starts")).collect();
    let q = a.query.text.trim().to_lowercase();
    let mut rows: Vec<Value> = a.lists.get("startup").and_then(|v| v.get("items")).and_then(Value::as_array).cloned().unwrap_or_default();
    rows.retain(|r| q.is_empty() || ["name", "publisher", "id"].iter().any(|k| vs(r, k).to_lowercase().contains(&q)));
    let (key, desc) = a.sorted("startup");
    let weight = |r: &Value| match vs(r, "impact").as_str() { "High" => 4.0, "Medium" => 3.0, "Low" => 2.0, "None" => 1.0, _ => 0.0 };
    sort(&mut rows, &key, desc, |r, k| match k { "on" => Some((vs(r, "on") == "true") as u8 as f64), "added" => Some(vn(r, "added")), "impact" => Some(weight(r)), _ => None }, |r, k| vs(r, k));
    for it in &rows {
        let id = vs(it, "id");
        let on = vs(it, "on") == "true";
        let can = vs(it, "canChange") == "true" && !a.busy.contains("startup-set");
        out.rows.push((id.clone(), y - begin, 54.0));
        if y + 54.0 > bottom && y < r.h {
            let impact = vs(it, "impact");
            let cells = cols.iter().map(|c| match c.key {
                "name" => say(ours(vs(it, "name"))), "publisher" => quiet(match ours(vs(it, "publisher")).as_str() { "Service" | "" => "–".into(), s => s.to_string() }), "on" => say(""),
                "impact" => Shown { color: match impact.as_str() { "High" => Some(k.warn), "Low" => Some(k.good), "Medium" => None, _ => Some(p.on_surface_variant) }, ..say(if on && matches!(impact.as_str(), "High" | "Medium" | "Low" | "None") { impact.as_str() } else { "–" }) },
                "added" => say(if on && vn(it, "added") > 0.0 { format!("{:.1} s", vn(it, "added")) } else { "–".into() }), _ => quiet(match vs(it, "starts").as_str() { "" => "–", s if s.contains("minimized") => "when you sign in, put away", _ => "when you sign in" }),
            }).collect();
            row(u, a, &id, &cols, cells, Lead::default(), x, y, w, 54.0);
            let ws = widths(&cols, w);
            let sx = x + 14.0 + cols.iter().zip(&ws).take_while(|(c, _)| c.key != "on").map(|(_, w)| w).sum::<f32>();
            u.switch(sx, y + 11.0, on, can, Do::List("startup", id.clone(), if on { "off".into() } else { "on".into() }));
            u.plain(if on { "On" } else { "Off" }, sx + 65.0, y + 27.0, 14.5, if can { p.on_surface } else { p.on_surface_variant });
        }
        y += 54.0;
    }
    if rows.is_empty() { u.plain(match a.lists.get("startup") { None => "Looking…", Some(v) if v.is_null() => "It can't be read here", _ => "Nothing starts by itself" }, x + 14.0, y + 27.0, 14.5, p.on_surface_variant); y += 54.0; }
    y += 22.0;
    // Below: the services people know, and what's done at set times.
    let known: Vec<Value> = service_rows(a, true).into_iter().take(4).collect();
    let tasks: Vec<Value> = task_rows(a).into_iter().take(4).collect();
    let two = w > 940.0;
    let left = if two { ((w - 16.0) * 0.545).round() } else { w };
    let h = |n: usize| 40.0 + 26.0 + n.max(1) as f32 * 34.0 + 62.0;
    let tall = h(known.len().max(if two { tasks.len() } else { 0 }));
    let (tx, ty, tw) = if two { (x + left + 16.0, y, w - left - 16.0) } else { (x, y + tall + 16.0, w) };
    services_card(u, a, &known, Rect::new(x, y, left, tall), &mut out, begin);
    tasks_card(u, a, &tasks, Rect::new(tx, ty, tw, if two { tall } else { h(tasks.len()) }), &mut out, begin);
    y = ty + if two { tall } else { h(tasks.len()) };
    out.tall = y - begin + 20.0;
    cover(u, r, bottom);
    let boot = a.lists.get("startup").map(|v| vn(v, "bootSeconds")).filter(|b| *b > 0.0).map(|b| format!("Last start: {} s until the desktop", b.round())).unwrap_or_default();
    let bw = u.width(&boot, 14.5, Weight::Regular);
    let after = five(u, a, x, x + w);
    if after + bw < x + w { u.text(&boot, x + w, 36.0, 14.5, Weight::Regular, Align::End, p.on_surface_variant); }
    heads(u, a, "startup", &cols, x, w, bottom, &[]);
    out
}

/// A row of a small table in a card, which can be chosen.
fn small_row(u: &mut Ui, a: &Tasks, key: &str, cells: &[(String, f32, bool, Option<Color>)], r: Rect) {
    let p = u.p;
    u.rule(r.x, r.y, r.w);
    if a.sel.as_deref() == Some(key) { u.c.rounded_rect(r.x - 8.0, r.y + 2.0, r.w + 16.0, r.h - 3.0, 7.0, p.secondary_container); } else if u.hot(r) { u.c.rounded_rect(r.x - 8.0, r.y + 2.0, r.w + 16.0, r.h - 3.0, 7.0, p.on_surface.with_alpha(0.05)); }
    let mut cx = r.x;
    for (t, w, right, color) in cells { let s = u.fit(t, 14.0, Weight::Regular, w - 10.0); u.text(&s, if *right { cx + w - 14.0 } else { cx }, r.middle(), 14.0, Weight::Regular, if *right { Align::End } else { Align::Start }, color.unwrap_or(p.on_surface)); cx += w; }
    u.hit(r, Do::Row(key.into()));
}

fn small_heads(u: &mut Ui, names: &[(&str, f32, bool)], x: f32, y: f32) { let p = u.p; let mut cx = x; for (n, w, right) in names { u.text(n, if *right { cx + w - 14.0 } else { cx }, y, 13.0, Weight::Regular, if *right { Align::End } else { Align::Start }, p.on_surface_variant); cx += w; } }

fn services_card(u: &mut Ui, a: &Tasks, rows: &[Value], r: Rect, out: &mut Out, begin: f32) {
    let (p, k) = (u.p, paint(u.p));
    u.c.rounded_rect(r.x, r.y, r.w, r.h, 14.0, p.surface_container);
    let (x, w) = (r.x + PAD, r.w - PAD * 2.0);
    u.bold("Services", x, r.y + 25.0, 15.5, p.on_surface);
    let ws = [w * 0.215, w * 0.10, w * 0.165, w * 0.185, w * 0.335];
    small_heads(u, &[("Name", ws[0], false), ("PID", ws[1], true), ("Now", ws[2], false), ("Starts", ws[3], false), ("What it's for", ws[4], false)], x, r.y + 52.0);
    let mut y = r.y + 66.0;
    if rows.is_empty() { u.plain(if a.lists.contains_key("services") { "There are none here" } else { "Looking…" }, x, y + 17.0, 14.0, p.on_surface_variant); }
    for s in rows {
        let (name, what) = service_words(&vs(s, "unit"), &vs(s, "desc"));
        let runs = vs(s, "status") == "Running";
        let id = format!("s/{}", vs(s, "id"));
        out.rows.push((id.clone(), y - begin, 34.0));
        small_row(u, a, &id, &[(name, ws[0], false, None), (match vn(s, "pid") { n if n > 0.0 => format!("{n}"), _ => "–".into() }, ws[1], true, None), (vs(s, "status"), ws[2], false, if runs { Some(k.good) } else if vs(s, "status") == "Failed" { Some(k.bad) } else { None }), (starts(&vs(s, "starts")).into(), ws[3], false, None), (what, ws[4], false, None)], Rect::new(x, y, w, 34.0));
        y += 34.0;
    }
    service_buttons(u, a, x, r.y + r.h - 50.0, r.right() - 14.0);
}

/// What can be done with the service that's chosen.
fn service_buttons(u: &mut Ui, a: &Tasks, mut x: f32, y: f32, end: f32) {
    let s = a.chosen("services", "s/");
    let (can, why) = s.as_ref().map_or((false, "Choose one first"), |s| if a.busy.contains("service") { (false, "") } else { crate::may(s) });
    let runs = s.as_ref().is_some_and(|s| vs(s, "status") == "Running");
    let id = s.as_ref().map(|s| vs(s, "id")).unwrap_or_default();
    for (n, what, ok) in [("Start", "start", !runs), ("Stop", "stop", runs), ("Start again", "restart", runs)] { x += u.button(x, y, false, n, Look::Plain, can && ok, Do::List("services", id.clone(), what.into())) + 8.0; }
    let now = s.as_ref().map(|s| if vs(s, "starts") == "Automatic" { "enable" } else { "disable" }).unwrap_or("enable");
    let all = vec![("enable".to_string(), "By itself".to_string()), ("disable".into(), "When needed".into())];
    let dw = u.width(if now == "enable" { "By itself" } else { "When needed" }, 14.5, Weight::Medium) + 56.0;
    let settable = can && s.as_ref().is_some_and(|s| matches!(vs(s, "startup").as_str(), "enabled" | "disabled"));
    x += u.drop(x + dw, y, "service.starts", &all, now, settable) + 12.0;
    let p = u.p;
    if !why.is_empty() && end - x > 80.0 { let t = u.fit(why, 13.0, Weight::Regular, end - x); u.plain(&t, x, y + 18.0, 13.0, p.on_surface_variant); }
}

fn tasks_card(u: &mut Ui, a: &Tasks, rows: &[Value], r: Rect, out: &mut Out, begin: f32) {
    let (p, k) = (u.p, paint(u.p));
    u.c.rounded_rect(r.x, r.y, r.w, r.h, 14.0, p.surface_container);
    let (x, w) = (r.x + PAD, r.w - PAD * 2.0);
    u.bold("Scheduled tasks", x, r.y + 25.0, 15.5, p.on_surface);
    let ws = [w * 0.41, w * 0.385, w * 0.205];
    small_heads(u, &[("Task", ws[0], false), ("When", ws[1], false), ("Last time", ws[2], false)], x, r.y + 52.0);
    let mut y = r.y + 66.0;
    if rows.is_empty() { u.plain(if a.lists.contains_key("timers") { "There are none yet" } else { "Looking…" }, x, y + 17.0, 14.0, p.on_surface_variant); }
    for t in rows {
        let id = format!("t/{}", vs(t, "id"));
        let (res, color) = result(t, &k);
        out.rows.push((id.clone(), y - begin, 34.0));
        small_row(u, a, &id, &[(task_name(t), ws[0], false, None), (task_when(t), ws[1], false, None), (res, ws[2], false, color)], Rect::new(x, y, w, 34.0));
        y += 34.0;
    }
    let by = r.y + r.h - 50.0;
    let nx = x + u.button(x, by, false, "New task", Look::First, true, Do::NewTask) + 8.0;
    let t = a.chosen("timers", "t/");
    u.button(nx, by, false, "Run it now", Look::Plain, t.as_ref().is_some_and(|t| vs(t, "canChange") == "true") && !a.busy.contains("service"), Do::List("timers", t.map(|t| vs(&t, "id")).unwrap_or_default(), "run".into()));
}

fn service_rows(a: &Tasks, known: bool) -> Vec<Value> {
    let q = a.query.text.trim().to_lowercase();
    let mut rows: Vec<Value> = a.lists.get("services").and_then(|v| v.get("services")).and_then(Value::as_array).cloned().unwrap_or_default();
    let name = |r: &Value| service_words(&vs(r, "unit"), &vs(r, "desc"));
    rows.retain(|r| (!known || name(r).0 != vs(r, "unit").trim_end_matches(".service") && !vs(r, "unit").contains('@')) && (q.is_empty() || { let (n, w) = name(r); [n, w, vs(r, "unit")].iter().any(|s| s.to_lowercase().contains(&q)) || vs(r, "pid").starts_with(&q) }));
    if known { let order = ["Bluetooth", "Printing", "Sharing", "Network", "Tailscale"]; rows.sort_by_key(|r| (order.iter().position(|o| *o == name(r).0).unwrap_or(9), vs(r, "status") != "Running")); rows.dedup_by_key(|r| name(r).0); }
    rows
}

fn task_rows(a: &Tasks) -> Vec<Value> {
    let q = a.query.text.trim().to_lowercase();
    let mut rows: Vec<Value> = a.lists.get("timers").and_then(|v| v.get("timers")).and_then(Value::as_array).cloned().unwrap_or_default();
    rows.retain(|r| q.is_empty() || task_name(r).to_lowercase().contains(&q) || vs(r, "unit").to_lowercase().contains(&q));
    rows
}

fn list(u: &mut Ui, a: &Tasks, r: Rect) -> Out {
    let (p, k) = (u.p, paint(u.p));
    let (x, w) = (r.x + 24.0, r.w - 48.0);
    let narrow = w < 900.0;
    let (name, cols): (&'static str, Vec<Col>) = match a.page {
        Page::History => ("history", vec![col("name", "Name", 0.0, false, false), col("cpu", "Processor time", 150.0, true, true), col("read", "Read", 130.0, true, true), col("write", "Written", 130.0, true, true), col("last", "Last used", 230.0, false, true)]),
        Page::Users => ("users", vec![col("name", "Who", 0.0, false, false), col("status", "Now", 190.0, false, false), col("cpu", "CPU", 110.0, true, true), col("mem", "Memory", 130.0, true, true), col("procs", "Processes", 120.0, true, true)]),
        Page::Services => ("services", vec![col("name", "Name", 230.0, false, false), col("pid", "PID", 84.0, true, false), col("status", "Now", 110.0, false, false), col("starts", "Starts", 140.0, false, false), col("desc", "What it's for", 0.0, false, false), col("group", "Whose", 110.0, false, false)]),
        _ => ("timers", vec![col("name", "Task", 0.0, false, false), col("next", "When", 230.0, false, false), col("last", "Last time", 210.0, false, true), col("result", "How it went", 130.0, false, false), col("runs", "What it runs", 250.0, false, false)]),
    };
    let cols: Vec<Col> = cols.into_iter().filter(|c| !narrow || !matches!(c.key, "group" | "runs" | "write" | "pid")).collect();
    let foot = if matches!(a.page, Page::Services | Page::Tasks | Page::History) { 62.0 } else { 0.0 };
    let bottom = TOP + 30.0;
    let mut out = Out { room: r.h - bottom - foot, ..Out::default() };
    u.clip = (bottom, r.y + r.h - foot);
    let q = a.query.text.trim().to_lowercase();
    let mut rows = match a.page {
        Page::Services => service_rows(a, false), Page::Tasks => task_rows(a),
        _ => { let mut v: Vec<Value> = a.lists.get(name).and_then(|v| v.get(if name == "history" { "apps" } else { "users" })).and_then(Value::as_array).cloned().unwrap_or_default(); v.retain(|r| q.is_empty() || vs(r, "name").to_lowercase().contains(&q) || vs(r, "full").to_lowercase().contains(&q)); v }
    };
    let (key, desc) = a.sorted(name);
    let words = |r: &Value, k: &str| match (a.page, k) { (Page::Services, "name") => service_words(&vs(r, "unit"), "").0, (Page::Services, "desc") => service_words(&vs(r, "unit"), &vs(r, "desc")).1, (Page::Tasks, "name") => task_name(r), _ => vs(r, k) };
    sort(&mut rows, &key, desc, |r, k| if matches!(k, "cpu" | "read" | "write" | "last" | "mem" | "procs" | "next" | "pid") { Some(vn(r, k)) } else { None }, words);
    for (i, it) in rows.iter().enumerate() {
        let y = bottom - a.scroll + i as f32 * 40.0;
        let id = match a.page { Page::Services => format!("s/{}", vs(it, "id")), Page::Tasks => format!("t/{}", vs(it, "id")), _ => vs(it, "name") };
        out.rows.push((id.clone(), i as f32 * 40.0, 40.0));
        if y + 40.0 < bottom || y > r.h { continue; }
        let cells = cols.iter().map(|c| match (a.page, c.key) {
            (Page::History, "cpu") => say(hms(vn(it, "cpu"))), (Page::History, "last") => quiet(when(vn(it, "last") as i64)), (Page::History, "read" | "write") => say(size(vn(it, c.key))),
            (Page::Users, "name") => say(format!("{}{}{}", vs(it, "name"), match vs(it, "full") { f if f.is_empty() => String::new(), f => format!(" ({f})") }, if vs(it, "you") == "true" { ", you" } else { "" })),
            (Page::Users, "status") => say(if vs(it, "signedIn") == "true" { "Signed in" } else { "Not signed in" }), (Page::Users, "cpu") => say(small_pct(vn(it, "cpu") as f32)), (Page::Users, "mem") => say(size1024(vn(it, "mem"))),
            (Page::Services, "pid") => quiet(match vn(it, "pid") { n if n > 0.0 => format!("{n}"), _ => "–".into() }), (Page::Services, "starts") => say(starts(&vs(it, "starts"))), (Page::Services, "group") => quiet(match vs(it, "group").as_str() { "System" => "The system's".to_string(), s => s.to_string() }),
            (Page::Services, "status") => Shown { color: match vs(it, "status").as_str() { "Running" => Some(k.good), "Failed" => Some(k.bad), _ => None }, ..say(vs(it, "status")) },
            (Page::Tasks, "next") => say(task_when(it)), (Page::Tasks, "last") => quiet(match when(vn(it, "last") as i64) { s if s.is_empty() => "Not yet".into(), s => s }), (Page::Tasks, "result") => { let (t, color) = result(it, &k); Shown { color, ..say(t) } } (Page::Tasks, "runs") => quiet(vs(it, "runs")),
            _ => say(words(it, c.key)),
        }).collect();
        row(u, a, &id, &cols, cells, Lead::default(), x, y, w, 40.0);
    }
    if rows.is_empty() { u.text(match a.lists.get(name) { None => "Looking…", Some(v) if v.is_null() => "It can't be read here", _ if !q.is_empty() => "Nothing here is called that", _ => "There's nothing here yet" }, r.x + r.w / 2.0, bottom + 60.0, 15.0, Weight::Regular, Align::Center, p.on_surface_variant); }
    out.tall = rows.len() as f32 * 40.0 + 12.0;
    cover(u, r, bottom);
    if foot > 0.0 {
        let fy = r.y + r.h - foot;
        u.c.rounded_rect(r.x, fy, r.w, foot, 0.0, p.surface_container_low);
        u.c.rounded_rect(r.x, fy, r.w, 1.0, 0.0, p.outline_variant);
        match a.page {
            Page::Services => service_buttons(u, a, x, fy + 13.0, x + w),
            Page::Tasks => {
                let t = a.chosen("timers", "t/");
                let can = t.as_ref().is_some_and(|t| vs(t, "canChange") == "true") && !a.busy.contains("service") && !a.busy.contains("timer");
                let id = t.as_ref().map(|t| vs(t, "id")).unwrap_or_default();
                let on = t.as_ref().is_some_and(|t| vn(t, "next") > 0.0);
                let own = t.as_ref().is_some_and(|t| vs(t, "unit").starts_with("hearth-task-"));
                let mut bx = x + u.button(x, fy + 13.0, false, "New task", Look::First, true, Do::NewTask) + 8.0;
                for (n, what, ok) in [("Run it now", "run", true), (if on { "Turn it off" } else { "Turn it on" }, if on { "off" } else { "on" }, true), ("Delete it", "delete", own)] { bx += u.button(bx, fy + 13.0, false, n, Look::Plain, can && ok, Do::List("timers", id.clone(), what.into())) + 8.0; }
                if t.is_some() && vs(t.as_ref().unwrap(), "canChange") != "true" && x + w - bx > 80.0 { u.plain("It's the system's", bx + 4.0, fy + 31.0, 13.0, p.on_surface_variant); }
            }
            _ => { u.button(x, fy + 13.0, false, "Begin again from now", Look::Plain, !rows.is_empty(), Do::ClearHistory); }
        }
    }
    let after = five(u, a, x, x + w);
    let sub = match a.page { Page::History => { let since = a.lists.get("history").map(|v| vn(v, "since") as i64).unwrap_or(0); if since > 0 { format!("Since {}", when(since).replace("Today", "today").replace("Yesterday", "yesterday")) } else { String::new() } } _ => String::new() };
    if after + u.width(&sub, 14.5, Weight::Regular) < x + w { u.text(&sub, x + w, 36.0, 14.5, Weight::Regular, Align::End, p.on_surface_variant); }
    heads(u, a, name, &cols, x, w, bottom, &[]);
    out
}

// ------------------------------------------------------------------ Performance

pub struct Device { pub key: String, name: String, sub: String, values: Vec<f32>, most: f32, color: Color }

pub fn devices(a: &Tasks, s: &Sample, k: &Paint, accent: Color) -> Vec<Device> {
    let of = |v: Option<&std::collections::VecDeque<f32>>| v.map(|x| x.iter().copied().collect::<Vec<_>>()).unwrap_or_default();
    let two = |v: Vec<String>| v.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ");
    let mut d = vec![
        Device { key: "cpu".into(), name: "CPU".into(), sub: two(vec![pct(s.cpu.total), s.cpu.mhz.map(ghz).unwrap_or_default(), s.cpu.temp.map(warm).unwrap_or_default()]), values: of(Some(&a.hist.cpu)), most: 100.0, color: accent },
        Device { key: "memory".into(), name: "Memory".into(), sub: format!("{} ({})", of1024(s.mem.used as f64, s.mem.total as f64), pct(100.0 * s.mem.used as f32 / s.mem.total.max(1) as f32)), values: of(Some(&a.hist.mem)), most: 100.0, color: k.memory },
    ];
    for (i, x) in s.disks.iter().enumerate() { d.push(Device { key: format!("disk:{}", x.name), name: format!("Disk {i}"), sub: two(vec![disk_kind(x), pct(x.active)]), values: of(a.hist.disk.get(&x.name)), most: 100.0, color: k.disk }); }
    for n in s.nets.iter().filter(|n| n.up) {
        let v: Vec<f32> = a.hist.net.get(&n.name).map(|h| h.0.iter().zip(&h.1).map(|(a, b)| a + b).collect()).unwrap_or_default();
        let most = v.iter().copied().fold(1.0f32, f32::max) * 1.2;
        let sub = if dev::own_net(&n.kind) { a.others.map(|n| plural(n, "device")).unwrap_or_else(|| "Connected".into()) } else { let mb = |b: u64| format!("{:.1}", b as f64 / 1e6); format!("Up {}  Down {} MB/s", mb(n.send), mb(n.recv)) };
        d.push(Device { key: format!("net:{}", n.name), name: n.kind.clone(), sub, values: v, most, color: k.net });
    }
    for g in &s.gpus { d.push(Device { key: format!("gpu:{}", g.index), name: format!("GPU {}", g.index), sub: match two(vec![g.busy.map(pct).unwrap_or_default(), g.temp.map(warm).unwrap_or_default()]) { s if s.is_empty() => g.name.clone(), s => s }, values: of(a.hist.gpu.get(&g.index)), most: 100.0, color: k.gpu }); }
    if let Some(b) = &s.battery { d.push(Device { key: "battery".into(), name: "Battery".into(), sub: two(vec![format!("{}%", b.percent), if b.hours > 0.0 { if b.status == "Charging" { format!("full in {}", hours(b.hours)) } else { format!("{} left", hours(b.hours)) } } else { b.status.clone() }]), values: of(Some(&a.hist.battery)), most: 100.0, color: k.battery }); }
    d
}

const EDGE: f32 = 26.0;
const GAP: f32 = 14.0;

fn performance(u: &mut Ui, a: &Tasks, r: Rect) -> Out {
    let (p, k) = (u.p, paint(u.p));
    let accent = p.primary_container;
    let Some(s) = a.sample.clone() else { u.text("Measuring…", r.x + r.w / 2.0, 120.0, 15.0, Weight::Regular, Align::Center, p.on_surface_variant); return Out::default() };
    let all = devices(a, &s, &k, accent);
    let now = all.iter().find(|d| d.key == a.device).or_else(|| all.iter().find(|d| kind_of(&d.key) == kind_of(&a.device))).unwrap_or(&all[0]);
    let kind = kind_of(&now.key);
    let side = if r.w < 900.0 { 96.0 } else { 290.0 };
    let (x, w) = (r.x + side + EDGE, r.w - side - EDGE * 2.0);
    let mut out = Out { room: r.h - TOP, ..Out::default() };
    u.clip = (TOP, r.y + r.h);
    let begin = TOP - a.scroll;
    let parts = if a.settings { dev::settings(a, &s, &k) } else { dev::overview(a, &s, &k, accent) };
    let mut y = begin + 6.0;
    for part in &parts { let h = draw_part(u, a, &s, part, x, y, w, now.color); y += h + GAP; }
    out.tall = y - begin + 8.0;
    cover(u, Rect::new(r.x + side, r.y, r.w - side, r.h), TOP);
    // The page's name, its two pages, and what it's about.
    let name = match kind { "disk" | "net" | "gpu" => if kind == "gpu" && s.gpus.len() == 1 { "GPU".to_string() } else { now.name.clone() }, _ => now.name.clone() };
    let tx = title(u, x, &name);
    let own = dev::own_net(&now.name);
    let after = if own { tx } else { u.tabs(tx, 18.0, &[("Overview", !a.settings, Do::Tab(false)), (dev::settings_name(kind), a.settings, Do::Tab(true))]) };
    let head = dev::headline(a, &s);
    let room = x + w - after - 12.0;
    if room > 90.0 { let t = u.fit(&head, 14.5, Weight::Regular, room); u.text(&t, x + w, 36.0, 14.5, Weight::Regular, Align::End, p.on_surface_variant); }
    // Every device at the left.
    u.clip = (0.0, r.y + r.h);
    u.c.rounded_rect(r.x, r.y, side, r.h, 0.0, p.surface);
    u.c.rounded_rect(r.x + side, r.y, 1.0, r.h, 0.0, p.outline_variant.with_alpha(0.6));
    let each = 68.0;
    let mut dy = 12.0 - a.side.min((all.len() as f32 * each + 24.0 - r.h).max(0.0));
    for d in &all {
        let b = Rect::new(r.x + 12.0, dy, side - 24.0, 64.0);
        if d.key == now.key { u.c.rounded_rect(b.x, b.y, b.w, b.h, 12.0, p.secondary_container); } else if u.hot(b) { u.c.rounded_rect(b.x, b.y, b.w, b.h, 12.0, p.on_surface.with_alpha(0.05)); }
        let g = if side < 100.0 { Rect::new(b.x + 4.0, b.y + 6.0, 64.0, 36.0) } else { Rect::new(b.x + 12.0, b.y + 10.0, 72.0, 44.0) };
        u.c.rounded_rect(g.x, g.y, g.w, g.h, 5.0, d.color.with_alpha(0.12));
        u.graph(g, &d.values, d.most, crate::MINUTE, d.color, true);
        u.c.rounded_rect_outline(g.x, g.y, g.w, g.h, 5.0, 1.0, d.color);
        if side < 100.0 { let t = u.fit(&d.name, 11.5, Weight::Medium, 70.0); u.text(&t, b.x + b.w / 2.0, b.y + 53.0, 11.5, Weight::Medium, Align::Center, p.on_surface); }
        else { u.bold(&d.name, b.x + 98.0, b.y + 23.0, 14.5, p.on_surface); let t = u.fit(&d.sub, 13.0, Weight::Regular, b.w - 106.0); u.plain(&t, b.x + 98.0, b.y + 42.0, 13.0, p.on_surface_variant); }
        u.hit(b, Do::Device(d.key.clone()));
        dy += each;
    }
    out
}

fn draw_part(u: &mut Ui, a: &Tasks, s: &Sample, part: &Part, x: f32, y: f32, w: f32, color: Color) -> f32 {
    let (p, k) = (u.p, paint(u.p));
    match part {
        Part::Words(t, bad) => { let l = Canvas::wrap(u.f, t, 14.0, Weight::Medium, w, 4); for (i, t) in l.iter().enumerate() { u.bold(t, x, y + 10.0 + i as f32 * 19.0, 14.0, if *bad { k.bad } else { p.on_surface }); } l.len() as f32 * 19.0 + 4.0 }
        Part::Stats(all) => {
            let (mut cx, mut cy) = (x, y);
            for (name, v, more, c) in all {
                let wide = u.width(v, 25.0, Weight::Medium) + if more.is_empty() { 0.0 } else { u.width(more, 14.0, Weight::Regular) + 7.0 };
                let wide = wide.max(u.width(name, 14.0, Weight::Regular));
                if cx > x && cx + wide > x + w { cx = x; cy += 60.0; }
                u.plain(name, cx, cy + 10.0, 14.0, p.on_surface_variant);
                let n = u.bold(v, cx, cy + 37.0, 25.0, c.unwrap_or(p.on_surface));
                u.plain(more, cx + n + 6.0, cy + 41.0, 14.0, p.on_surface_variant);
                cx += wide + 42.0;
            }
            cy - y + 56.0
        }
        Part::Graph { name, right, values, dashed, most, color, h } => {
            u.plain(name, x, y + 8.0, 14.0, p.on_surface_variant);
            u.text(right, x + w, y + 8.0, 14.0, Weight::Regular, Align::End, p.on_surface_variant);
            let g = Rect::new(x, y + 22.0, w, *h);
            for i in 1..4 { u.c.rounded_rect(g.x, g.y + g.h * i as f32 / 4.0, g.w, 1.0, 0.0, p.outline_variant.with_alpha(0.35)); }
            for i in 1..6 { u.c.rounded_rect(g.x + g.w * i as f32 / 6.0, g.y, 1.0, g.h, 0.0, p.outline_variant.with_alpha(0.35)); }
            u.graph(g, values, *most, crate::MINUTE, *color, true);
            if !dashed.is_empty() { u.dashes(g, dashed, *most, crate::MINUTE, if *color == k.memory { k.packed } else { *color }); }
            u.c.rounded_rect_outline(g.x, g.y, g.w, g.h, 8.0, 1.5, *color);
            h + 26.0
        }
        Part::Cores => {
            let n = s.cpu.cores.len();
            if n < 2 { return 0.0; }
            let per = ((w + 6.0) / 58.0).floor().max(2.0) as usize;
            let (rows, cols) = (n.div_ceil(per), n.min(per));
            let bw = (w - (cols - 1) as f32 * 6.0) / cols as f32;
            for (i, v) in s.cpu.cores.iter().enumerate() {
                let (bx, by) = (x + (i % per) as f32 * (bw + 6.0), y + (i / per) as f32 * 54.0);
                u.c.rounded_rect(bx, by, bw, 48.0, 7.0, p.surface_container);
                let h = (48.0 * v.min(100.0) / 100.0).max(1.5);
                u.c.rounded_rect(bx, by + 48.0 - h, bw, h, if h > 14.0 { 7.0 } else { 1.0 }, color.with_alpha(0.5));
                let t = if i == 0 && bw > 74.0 { s.cpu.mhz.map(|m| format!("0, {}", ghz(m))).unwrap_or_else(|| "0".into()) } else { i.to_string() };
                u.plain(&t, bx + 7.0, by + 12.0, 12.0, p.on_surface_variant);
            }
            rows as f32 * 54.0 - 6.0
        }
        Part::Small => {
            let n = a.hist.cores.len().min(32);
            if n < 2 { return 0.0; }
            let per = (((w + 8.0) / 100.0).floor().max(2.0) as usize).min(n);
            let bw = (w - (per - 1) as f32 * 8.0) / per as f32;
            for (i, h) in a.hist.cores.iter().take(n).enumerate() {
                let g = Rect::new(x + (i % per) as f32 * (bw + 8.0), y + (i / per) as f32 * 52.0, bw, 44.0);
                let v: Vec<f32> = h.iter().copied().collect();
                u.c.rounded_rect(g.x, g.y, g.w, g.h, 5.0, color.with_alpha(0.08));
                u.graph(g, &v, 100.0, crate::MINUTE, color, true);
                u.c.rounded_rect_outline(g.x, g.y, g.w, g.h, 5.0, 1.0, color.with_alpha(0.6));
            }
            n.div_ceil(per) as f32 * 52.0 - 8.0
        }
        Part::Makeup => {
            let m = &s.mem;
            let zm = m.zram_used as f64;
            let parts = [("In use", (m.used as f64 - zm).max(0.0), k.memory, rgb(0x17131f)), ("", zm, k.packed, rgb(0x10201f)), ("Kept ready", m.cached as f64, k.ready, rgb(0x1b1820)), ("Free", m.free as f64, p.surface_container_highest, p.on_surface)];
            let sum: f64 = parts.iter().map(|q| q.1).sum::<f64>().max(1.0);
            u.plain("What it's used for", x, y + 8.0, 14.0, p.on_surface_variant);
            let mut bx = x;
            let last = parts.iter().rposition(|q| q.1 > 0.0).unwrap_or(0);
            for (i, (n, v, c, ink)) in parts.iter().enumerate().filter(|(_, q)| q.1 > 0.0) {
                let bw = (w as f64 * v / sum) as f32;
                let (l, r) = (if bx == x { 7.0 } else { 0.0 }, if i == last { 7.0 } else { 0.0 });
                u.c.corners_rect(bx, y + 24.0, bw, 28.0, [l, r, r, l], *c);
                let t = [format!("{n} {}", size1024(*v)), size1024(*v), bare(*v)].into_iter().map(|t| t.trim().to_string()).find(|t| u.width(t, 13.0, Weight::Medium) < bw - 10.0);
                if let Some(t) = t { u.text(&t, bx + bw / 2.0, y + 38.0, 13.0, Weight::Medium, Align::Center, *ink); }
                bx += bw;
            }
            let (mut kx, mut ky) = (x, y + 67.0);
            let packed = format!("Packed: {} in {}", size1024(m.zram_data as f64), bare(zm));
            for (i, (n, c)) in [("What programs hold", k.memory), (packed.as_str(), k.packed), ("Given back when it's needed", k.ready), ("Free", p.surface_container_highest)].iter().enumerate() {
                if i == 1 && zm <= 0.0 { continue; }
                let kw = u.width(n, 13.5, Weight::Regular) + 40.0;
                if kx > x && kx + kw - 22.0 > x + w { kx = x; ky += 20.0; }
                u.c.rounded_rect(kx, ky - 5.5, 11.0, 11.0, 3.0, *c);
                u.plain(n, kx + 18.0, ky, 13.5, p.on_surface_variant);
                kx += kw;
            }
            ky - y + 12.0
        }
        Part::Cards(cards) => {
            // Side by side where there's room for each.
            let least = if cards.len() == 3 { 250.0 } else { 390.0 };
            let across = if w >= least * cards.len() as f32 + GAP * (cards.len() - 1) as f32 { cards.len() } else { 1 };
            let cw = (w - GAP * (across - 1) as f32) / across as f32;
            let mut cy = y;
            for row in cards.chunks(across) {
                let h = row.iter().map(|c| u.card_h(c, cw)).fold(0.0, f32::max);
                for (i, c) in row.iter().enumerate() { u.card(c, x + i as f32 * (cw + GAP), cy, cw, h); }
                cy += h + GAP;
            }
            cy - y - GAP
        }
    }
}

// ------------------------------------------------------------------ Settings

fn settings(u: &mut Ui, a: &Tasks, r: Rect) -> Out {
    let (x, w) = (r.x + 24.0, (r.w - 48.0).min(900.0));
    u.clip = (TOP, r.y + r.h);
    let all = |l: &[(&str, &str)]| l.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
    let or = |k: &str, d: &str| { let v = a.pref(k); if v.is_empty() { d.to_string() } else { v } };
    let c = Card { blocks: vec![
        dev::line("Opens on", "The page that's shown first", Ctl::Drop("pref.first".into(), all(&[("processes", "Processes"), ("performance", "Performance"), ("startup", "Startup apps"), ("details", "Details"), ("services", "Services"), ("last", "The page from last time")]), or("first", "processes"))),
        dev::line("How often it looks", "", Ctl::Seg("pref.speed".into(), all(&[("high", "Twice a second"), ("normal", "Every second"), ("low", "Every 4 s"), ("paused", "Not at all")]), or("speed", "normal"))),
        dev::line("Names of the pages", "Beside their signs at the left", Ctl::Switch("pref.names".into(), a.pref("names") == "true", true)),
    ], ..Card::default() };
    let h = u.card_h(&c, w);
    u.card(&c, x, TOP - a.scroll, w, h);
    cover(u, r, TOP);
    title(u, x, "Settings");
    Out { tall: h + 20.0, room: r.h - TOP, rows: Vec::new() }
}

/// What was sorted by last, for each table.
pub fn sorted(kept: &Value, table: &str) -> (String, bool) { let s = &kept["sort"][table]; (s["by"].as_str().unwrap_or("").into(), s["desc"].as_bool().unwrap_or(false)) }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_always_have_room() {
        let keys = |w: f32| that_fit(w).iter().map(|c| c.key).collect::<Vec<_>>();
        assert_eq!(keys(1468.0).len(), 10, "every column in a wide window");
        for w in [1468.0, 950.0, 820.0, 700.0] { assert!(w - that_fit(w).iter().map(|c| c.w).sum::<f32>() >= 250.0, "{w}"); assert!(["name", "cpu", "mem", "disk", "gpu"].iter().all(|k| keys(w).contains(k)), "{w}"); }
    }

    #[test]
    fn services_in_plain_words() {
        assert_eq!(service_words("bluetooth.service", "x"), ("Bluetooth".into(), "Headphones, controllers, mice".into()));
        assert_eq!((service_words("sshd.service", "").0, service_words("cups.service", "").0), ("Remote terminal".into(), "Printing".into()));
        assert_eq!(service_words("cupsish.service", "Hearth OS updates"), ("cupsish".into(), "Brackhorn OS updates".into()));
    }

    #[test]
    fn how_much_is_a_lot() {
        assert_eq!((heat("cpu", 0.2), heat("cpu", 18.0), heat("cpu", 54.0), heat("disk", 84.0)), (0, 3, 5, 4));
        assert_eq!((power(18.0, 54.0, false).0, power(0.2, 0.0, false).0, power(90.0, 0.0, true).0), ("High", "Very low", "None"));
    }
}
