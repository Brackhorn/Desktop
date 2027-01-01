//! What the home server on this PC is doing, across the whole screen.
//!
//! It only draws: hearth-server-screen says what's going on, and passes on a controller's buttons. It dims after 5 minutes, and any key,
//! the mouse or a controller wakes it. `--away` (nobody's here) goes again when somebody touches something; that and `--by-itself` don't
//! come up at all when nothing is turned on.

// (the same line icons as Settings has)
#[path = "../../settings/src/icon.rs"]
#[allow(dead_code)]
mod icon;

use std::{io::{BufRead, BufReader}, process::{Command, Stdio}, sync::Arc, time::{Duration, Instant}};

use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, Canvas, Color, Ctx, Fonts, KeyEvent, Keysym, Pointer, Symbol, Weight, desk};
use chrono::Local;
use serde_json::Value;
use tiny_skia::{IntSize, Pixmap};

const HELPER: &str = "/usr/share/nimbus/desktop/shell/hearth-server-screen";
const DIMS_AFTER: Duration = Duration::from_secs(300);
/// The mouse has to go this far to count: a desk that shakes isn't somebody.
const MOVED: f32 = 12.0;
const TEXT: Color = Color::rgba(0.93, 0.93, 0.94, 1.0);
const SOFT: Color = Color::rgba(0.68, 0.68, 0.70, 1.0);
const BOX: Color = Color::rgba(0.118, 0.118, 0.125, 0.90);
const EDGE: Color = Color::rgba(1.0, 1.0, 1.0, 0.09);
const LINE: Color = Color::rgba(1.0, 1.0, 1.0, 0.07);
const BUTTON: Color = Color::rgba(0.265, 0.265, 0.285, 1.0);
const WRONG: Color = Color::rgba(1.0, 0.45, 0.40, 1.0);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Press { Back, Game, Pause, Dim }
const PRESSES: [Press; 4] = [Press::Back, Press::Game, Press::Pause, Press::Dim];

struct Screen {
    palette: AppPalette,
    fonts: Arc<Fonts>,
    said: Option<Value>,
    /// Why there's nothing to show, when the helper doesn't run.
    silent: bool,
    behind: Option<Pixmap>,
    wallpaper: Option<Arc<image::RgbImage>>,
    buttons: Vec<(Press, [f32; 4])>,
    /// Which button the keys or a controller are on.
    on: Option<usize>,
    over: Option<Press>,
    used: Instant,
    dim: bool,
    mouse: Option<(f32, f32)>,
    /// Game Mode was pressed once, and this is when.
    sure: Option<Instant>,
    /// Everything is being paused, or coming back.
    busy: bool,
    wrong: String,
    away: bool,
    game: bool,
}

/// How big things are, and how many boxes stand side by side, on a screen this big.
fn fit(w: f32, h: f32) -> (f32, usize) {
    if w >= h * 1.15 { ((w / 1920.0).min(h / 1080.0), 4) } else { ((w / 1000.0).min(h / 1500.0), 2) }
}

fn helper(what: &str) -> Command {
    let mut c = Command::new("python3");
    c.arg(std::env::var("BRACKHORN_SERVER_SCREEN_HELPER").unwrap_or_else(|_| HELPER.into())).arg(what).stdin(Stdio::null());
    c
}

fn there(name: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
}

/// The picture the desktop has behind it.
fn wallpaper() -> Option<image::RgbImage> {
    let now = desk::now();
    let chosen = now.as_ref().and_then(|d| d["look"]["wallpaper"].as_str()).unwrap_or("").to_string();
    [chosen.as_str(), "/usr/share/brackhorn/wallpaper.jpg"].iter().filter(|p| !p.is_empty()).find_map(|p| image::ImageReader::open(p).ok()?.with_guessed_format().ok()?.decode().ok()).map(|i| i.to_rgb8())
}

/// It fills the whole screen, soft and dark enough to read on, and darker towards the edges.
fn background(picture: Option<&image::RgbImage>, w: u32, h: u32) -> Option<Pixmap> {
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    // (made small and then big again: soft, and quick on a 4K screen)
    let (sw, sh) = ((w / 3).max(1), (h / 3).max(1));
    let small = picture.map(|p| image::imageops::resize(&image::DynamicImage::ImageRgb8(p.clone()).resize_to_fill(sw, sh, image::imageops::FilterType::Triangle).to_rgb8(), w, h, image::imageops::FilterType::Triangle));
    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = (x as f32 / w as f32 * 2.0 - 1.0, y as f32 / h as f32 * 2.0 - 1.0);
            let light = (0.62 - 0.30 * (dx * dx * 0.6 + dy * dy).min(1.4)).max(0.14);
            let p = small.as_ref().map_or([26, 24, 28], |s| s.get_pixel(x, y).0);
            data.extend(p.map(|v| (v as f32 * light) as u8));
            data.push(255);
        }
    }
    Pixmap::from_vec(data, IntSize::from_wh(w, h)?)
}

impl Screen {
    fn is_on(&self) -> bool { self.said.as_ref().is_some_and(|s| s["on"] == true) }
    fn held(&self) -> bool { self.said.as_ref().is_some_and(|s| s["held"] == true) }

    fn able(&self, p: Press) -> bool {
        match p { Press::Game => self.game, Press::Pause => !self.busy && (self.is_on() || self.held()), _ => true }
    }

    fn says(&self, p: Press) -> &'static str {
        match p {
            Press::Back => "Back to the desktop",
            Press::Game => if self.sure.is_some() { "Yes, go to Game Mode" } else { "Game Mode" },
            Press::Pause => if self.busy { "One moment" } else if !self.is_on() && self.held() { "Start it again" } else { "Pause everything" },
            Press::Dim => "Dim the screen",
        }
    }

    /// The line at the bottom right.
    fn hint(&self) -> &str {
        if !self.wrong.is_empty() { &self.wrong } else if self.sure.is_some() { "Apps that are open close first. Press it again to go." }
            else { "Dims by itself after 5 minutes. Any key, mouse or controller wakes it." }
    }

    /// Somebody's here. True when that was all it meant: the screen was dim, or only came because nobody was here.
    fn woke(&mut self, ctx: &mut Ctx<Self>) -> bool {
        self.used = Instant::now();
        if self.away { ctx.close(); return true; }
        if std::mem::take(&mut self.dim) { ctx.redraw(); return true; }
        false
    }

    fn press(&mut self, p: Press, ctx: &mut Ctx<Self>) {
        if !self.able(p) { return; }
        self.wrong.clear();
        if p != Press::Game { self.sure = None; }
        match p {
            Press::Back => ctx.close(),
            Press::Dim => self.dim = true,
            Press::Game if self.sure.is_none() => {
                let at = Instant::now();
                self.sure = Some(at);
                ctx.after(Duration::from_secs(8), move |s: &mut Self, ctx| if s.sure == Some(at) { s.sure = None; ctx.redraw(); });
            }
            Press::Game => match Command::new("nimbus-mode").arg("game").stdin(Stdio::null()).spawn() {
                Ok(_) => ctx.close(),
                Err(_) => { self.sure = None; self.wrong = "Game Mode didn't start. Try it from the start menu.".into(); }
            },
            Press::Pause => {
                self.busy = true;
                let (what, to) = (if self.is_on() { "pause" } else { "go-on" }, ctx.sender());
                std::thread::spawn(move || {
                    let said = helper(what).output().ok().and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok());
                    let wrong = said.as_ref().map_or("The home server didn't answer.".to_string(), |v| v["error"].as_str().unwrap_or("").to_string());
                    let now = helper("once").output().ok().and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok());
                    let _ = to.send(Box::new(move |s: &mut Screen, ctx: &mut Ctx<Screen>| {
                        s.busy = false;
                        s.wrong = wrong;
                        if now.is_some() { s.said = now; }
                        ctx.redraw();
                    }));
                });
            }
        }
        ctx.redraw();
    }

    fn step(&mut self, by: isize, ctx: &mut Ctx<Self>) {
        let n = PRESSES.len() as isize;
        let mut at = self.on.map_or(if by > 0 { -1 } else { n }, |i| i as isize);
        for _ in 0..n {
            at = (at + by).rem_euclid(n);
            if self.able(PRESSES[at as usize]) { break; }
        }
        self.on = Some(at as usize);
        ctx.redraw();
    }

    /// A controller's button, as the helper names it.
    fn pad(&mut self, what: &str, ctx: &mut Ctx<Self>) {
        if self.woke(ctx) { return; }
        match what {
            "left" => self.step(-1, ctx),
            "right" => self.step(1, ctx),
            "ok" => match self.on { Some(i) => self.press(PRESSES[i], ctx), None => self.step(1, ctx) },
            "back" => self.press(Press::Back, ctx),
            _ => {}
        }
    }

    fn heard(&mut self, said: Value, ctx: &mut Ctx<Self>) {
        if let Some(what) = said["pad"].as_str() { let what = what.to_string(); return self.pad(&what, ctx); }
        self.silent = false;
        if self.said.as_ref() != Some(&said) { self.said = Some(said); ctx.redraw(); }
    }

    fn draw_box(&self, c: &mut Canvas, k: f32, [x, y, w, h]: [f32; 4], b: &Value) {
        let f = &self.fonts;
        let word = |n: &str| b[n].as_str().unwrap_or("");
        let ok = b["ok"] != false;
        panel(c, k, [x, y, w, h]);
        let accent = self.palette.accent_fill().0;
        let inner = w - 52.0 * k;
        icon::draw(c, word("icon"), x + 37.0 * k, y + 36.0 * k, 24.0 * k, if ok { accent } else { WRONG });
        c.text(f, &Canvas::ellipsize(f, word("name"), 18.0 * k, Weight::Regular, inner - 36.0 * k), x + 62.0 * k, y + 36.0 * k, 18.0 * k, Weight::Regular, Align::Start, TEXT);
        c.text(f, &Canvas::ellipsize(f, word("big"), 31.0 * k, Weight::Medium, inner), x + 26.0 * k, y + 80.0 * k, 31.0 * k, Weight::Medium, Align::Start, if ok { TEXT } else { WRONG });
        c.text(f, &Canvas::ellipsize(f, word("sub"), 17.0 * k, Weight::Regular, inner), x + 26.0 * k, y + 114.0 * k, 17.0 * k, Weight::Regular, Align::Start, SOFT);
    }
}

fn panel(c: &mut Canvas, k: f32, [x, y, w, h]: [f32; 4]) {
    c.rounded_rect(x, y, w, h, 16.0 * k, BOX);
    c.rounded_rect_outline(x, y, w, h, 16.0 * k, 1.0, EDGE);
}

impl App for Screen {
    fn app_id(&self) -> &'static str { "brackhorn-server-screen" }
    fn title(&self) -> String { "Server screen".into() }
    fn initial_size(&self) -> (u32, u32) { (1280, 720) }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        let (w, h) = (ctx.width, ctx.height);
        let (pw, ph) = c.physical_size();
        if self.behind.as_ref().is_none_or(|b| (b.width() as i32, b.height() as i32) != (pw, ph)) { self.behind = background(self.wallpaper.as_deref(), pw as u32, ph as u32); }
        c.clear(Color::rgba(0.05, 0.05, 0.06, 1.0));
        if let Some(b) = &self.behind { c.blit(b, 0, 0); }
        let (k, across) = fit(w, h);
        let f = self.fonts.clone();
        let accent = self.palette.accent_fill();
        let (left, right) = (70.0 * k, w - 70.0 * k);
        let word = |n: &str| self.said.as_ref().and_then(|s| s[n].as_str()).unwrap_or("").to_string();

        // The name, how it's going, and the time.
        let now = Local::now();
        let (time, day) = (now.format("%-I:%M %p").to_string(), now.format("%A, %B %-d").to_string());
        let big = 54.0 * k;
        let clock = Canvas::text_width(&f, &time, big, Weight::Medium);
        c.symbol(Symbol::Start, left + 28.0 * k, 90.0 * k, 56.0 * k, accent.0);
        let room = right - clock - 40.0 * k - (left + 78.0 * k);
        c.text(&f, &Canvas::ellipsize(&f, "Home server", 31.0 * k, Weight::Medium, room), left + 78.0 * k, 81.0 * k, 31.0 * k, Weight::Medium, Align::Start, TEXT);
        let how = if self.silent { "It can't say how it's going right now.".into() } else if self.said.is_none() { "One moment".to_string() } else { word("sub") };
        let fine = self.said.as_ref().is_none_or(|s| s["ok"] != false);
        c.text(&f, &Canvas::ellipsize(&f, &how, 18.0 * k, Weight::Regular, room), left + 78.0 * k, 110.0 * k, 18.0 * k, Weight::Regular, Align::Start, if fine { SOFT } else { WRONG });
        c.text(&f, &time, right, 78.0 * k, big, Weight::Medium, Align::End, TEXT);
        c.text(&f, &day, right, 122.0 * k, 18.0 * k, Weight::Regular, Align::End, SOFT);

        // A box for each thing that's on.
        let list = |n: &str| self.said.as_ref().and_then(|s| s[n].as_array()).cloned().unwrap_or_default();
        let boxes = list("boxes");
        let gap = 20.0 * k;
        let (bw, bh) = ((right - left - gap * (across - 1) as f32) / across as f32, 148.0 * k);
        let mut y = 186.0 * k;
        for (i, b) in boxes.iter().enumerate() {
            self.draw_box(c, k, [left + (i % across) as f32 * (bw + gap), y + (i / across) as f32 * (bh + gap), bw, bh], b);
        }
        if boxes.is_empty() && self.said.is_some() {
            panel(c, k, [left, y, right - left, bh]);
            c.text(&f, if self.held() { "Everything is paused. Start it again below." } else { "Nothing is turned on. Settings, Home server is where that's done." }, w / 2.0, y + bh / 2.0, 20.0 * k, Weight::Regular, Align::Center, SOFT);
        }
        let rows = boxes.len().div_ceil(across).max(1) as f32;
        y += rows * (bh + gap) + 36.0 * k;

        // This PC, and what happened lately.
        let side = if across == 4 { (right - left - gap) / 2.0 } else { right - left };
        let tall = 288.0 * k;
        let (lx, ly) = if across == 4 { (left + side + gap, y) } else { (left, y + tall + gap) };
        if self.said.is_some() {
            panel(c, k, [left, y, side, tall]);
            let x = left + 28.0 * k;
            c.text(&f, "This PC", x, y + 38.0 * k, 20.0 * k, Weight::Medium, Align::Start, TEXT);
            for (i, l) in list("lines").iter().take(5).enumerate() {
                let cy = y + (81.0 + 42.0 * i as f32) * k;
                c.text(&f, l["name"].as_str().unwrap_or(""), x, cy, 18.0 * k, Weight::Regular, Align::Start, TEXT);
                let (bx, br) = (x + 134.0 * k, left + side - 164.0 * k);
                let at = l["at"].as_f64().unwrap_or(0.0).clamp(0.0, 1.0) as f32;
                c.rounded_rect(bx, cy - 4.0 * k, br - bx, 8.0 * k, 4.0 * k, Color::rgba(0.30, 0.30, 0.32, 1.0));
                c.rounded_rect(bx, cy - 4.0 * k, ((br - bx) * at).max(8.0 * k), 8.0 * k, 4.0 * k, if at >= 0.95 { WRONG } else { accent.0 });
                c.text(&f, l["says"].as_str().unwrap_or(""), left + side - 28.0 * k, cy, 18.0 * k, Weight::Regular, Align::End, TEXT);
            }
            panel(c, k, [lx, ly, side, tall]);
            let x = lx + 28.0 * k;
            c.text(&f, "Lately", x, ly + 38.0 * k, 20.0 * k, Weight::Medium, Align::Start, TEXT);
            let lately = list("lately");
            if lately.is_empty() { c.text(&f, "Nothing yet. What happens from now on shows here.", x, ly + 82.0 * k, 18.0 * k, Weight::Regular, Align::Start, SOFT); }
            for (i, l) in lately.iter().take(5).enumerate() {
                let cy = ly + (82.0 + 40.0 * i as f32) * k;
                c.rounded_rect(x, cy - 20.0 * k, side - 56.0 * k, 1.0, 0.0, LINE);
                c.text(&f, l["at"].as_str().unwrap_or(""), x, cy, 18.0 * k, Weight::Regular, Align::Start, SOFT);
                c.text(&f, &Canvas::ellipsize(&f, l["text"].as_str().unwrap_or(""), 18.0 * k, Weight::Regular, side - 170.0 * k), x + 110.0 * k, cy, 18.0 * k, Weight::Regular, Align::Start, TEXT);
            }
        }

        // What can be done from here.
        self.buttons.clear();
        let (mut x, bh, by) = (left, 38.0 * k, h - 84.0 * k);
        let ready = self.fonts.clone();
        for (i, p) in PRESSES.into_iter().enumerate() {
            let says = self.says(p);
            let wide = Canvas::text_width(&ready, says, 16.0 * k, Weight::Medium) + 40.0 * k;
            let (able, main) = (self.able(p), p == Press::Back || p == Press::Game && self.sure.is_some());
            let mut under = if main { accent.0 } else { BUTTON };
            let mut ink = if main { accent.1 } else { TEXT };
            if !able { under.a *= 0.4; ink.a *= 0.4; }
            c.rounded_rect(x, by, wide, bh, bh / 2.0, under);
            if able && self.over == Some(p) { c.rounded_rect(x, by, wide, bh, bh / 2.0, Color::rgba(1.0, 1.0, 1.0, 0.10)); }
            if self.on == Some(i) { c.rounded_rect_outline(x - 4.0 * k, by - 4.0 * k, wide + 8.0 * k, bh + 8.0 * k, bh / 2.0 + 4.0 * k, 2.0, TEXT); }
            c.text(&ready, says, x + wide / 2.0, by + bh / 2.0, 16.0 * k, Weight::Medium, Align::Center, ink);
            self.buttons.push((p, [x, by, wide, bh]));
            x += wide + 14.0 * k;
        }
        // (beside the buttons where there's room, above them where there isn't)
        let (hint, size) = (self.hint().to_string(), 17.0 * k);
        let beside = Canvas::text_width(&f, &hint, size, Weight::Regular) < right - x - 20.0 * k;
        let ink = if self.wrong.is_empty() { SOFT } else { WRONG };
        if beside { c.text(&f, &hint, right, by + bh / 2.0, size, Weight::Regular, Align::End, ink); }
        else { c.text(&f, &Canvas::ellipsize(&f, &hint, size, Weight::Regular, right - left), left, by - 26.0 * k, size, Weight::Regular, Align::Start, ink); }

        if self.dim { c.rounded_rect(0.0, 0.0, w, h, 0.0, Color::rgba(0.0, 0.0, 0.0, 0.84)); }
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        if self.woke(ctx) { return; }
        match e.keysym {
            Keysym::Left | Keysym::Up | Keysym::ISO_Left_Tab => self.step(-1, ctx),
            Keysym::Right | Keysym::Down => self.step(1, ctx),
            Keysym::Tab => self.step(if ctx.modifiers.shift { -1 } else { 1 }, ctx),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => if let Some(i) = self.on { self.press(PRESSES[i], ctx) },
            Keysym::Escape => self.press(Press::Back, ctx),
            _ => {}
        }
    }

    fn pointer(&mut self, event: Pointer, ctx: &mut Ctx<Self>) {
        let at = |x: f32, y: f32, s: &Self| s.buttons.iter().find(|(_, r)| x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]).map(|b| b.0);
        match event {
            Pointer::Motion { x, y } => {
                let from = *self.mouse.get_or_insert((x, y));
                if (self.dim || self.away) && (x - from.0).hypot(y - from.1) < MOVED { return; }
                self.mouse = Some((x, y));
                if self.woke(ctx) { return; }
                let over = at(x, y, self);
                if over != self.over { self.over = over; ctx.redraw(); }
            }
            Pointer::Press { x, y, button } => {
                if self.woke(ctx) { return; }
                if button == BTN_LEFT && let Some(p) = at(x, y, self) { self.on = None; self.press(p, ctx); }
            }
            Pointer::Scroll { .. } => { self.woke(ctx); }
            Pointer::Leave => { self.mouse = None; if self.over.take().is_some() { ctx.redraw(); } }
            _ => {}
        }
    }

    fn started(&mut self, ctx: &mut Ctx<Self>) {
        ctx.set_fullscreen(true);
        let to = ctx.sender();
        std::thread::spawn(move || {
            if let Some(p) = wallpaper() { let _ = to.send(Box::new(move |s: &mut Screen, ctx: &mut Ctx<Screen>| { s.wallpaper = Some(Arc::new(p)); s.behind = None; ctx.redraw(); })); }
        });
        let to = ctx.sender();
        std::thread::spawn(move || loop {
            if let Ok(mut child) = helper("watch").stdout(Stdio::piped()).spawn() {
                for l in child.stdout.take().into_iter().flat_map(|o| BufReader::new(o).lines().map_while(Result::ok)) {
                    let Ok(said) = serde_json::from_str::<Value>(&l) else { continue };
                    if to.send(Box::new(move |s: &mut Screen, ctx: &mut Ctx<Screen>| s.heard(said, ctx))).is_err() { let _ = child.kill(); return; }
                }
                let _ = child.wait();
            }
            // (it ended, or isn't there: said, and tried again)
            if to.send(Box::new(|s: &mut Screen, ctx: &mut Ctx<Screen>| { s.silent = true; ctx.redraw(); })).is_err() { return; }
            std::thread::sleep(Duration::from_secs(10));
        });
        minute(ctx);
    }

    fn palette_changed(&mut self, p: AppPalette) { self.palette = p; }
}

/// The clock, and the time to dim: looked at when the minute turns, and no more often than that.
fn minute(ctx: &mut Ctx<Screen>) {
    let left = 60_050 - (Local::now().timestamp_millis().rem_euclid(60_000)) as u64;
    ctx.after(Duration::from_millis(left), |s, ctx| {
        if s.used.elapsed() >= DIMS_AFTER { s.dim = true; }
        ctx.redraw();
        minute(ctx);
    });
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (away, alone) = (args.iter().any(|a| a == "--away"), args.iter().any(|a| a == "--by-itself"));
    if away || alone {
        let on = helper("once").output().ok().and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok()).is_some_and(|v| v["on"] == true);
        if !on { return; }
    }
    brackhorn_app::run(screen(away));
}

fn screen(away: bool) -> Screen {
    Screen { palette: AppPalette::load(), fonts: brackhorn_app::fonts(), said: None, silent: false, behind: None, wallpaper: None, buttons: Vec::new(), on: None, over: None,
        used: Instant::now(), dim: false, mouse: None, sure: None, busy: false, wrong: String::new(), away, game: there("nimbus-mode") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_fits_on_every_screen() {
        for (w, h) in [(1280.0, 800.0), (1920.0, 1080.0), (3440.0, 1440.0), (1024.0, 768.0), (1080.0, 1920.0), (800.0, 1280.0), (1280.0, 1024.0)] {
            let (k, across) = fit(w, h);
            let rows = 8usize.div_ceil(across) as f32;
            let panels = if across == 4 { 288.0 } else { 288.0 * 2.0 + 20.0 };
            let end = (186.0 + rows * 168.0 + 36.0 + panels) * k;
            assert!(end < h - 84.0 * k, "{w}x{h}: the boxes end at {end}");
        }
    }

    #[test]
    fn only_what_can_be_done_can_be_pressed() {
        let mut s = screen(false);
        s.game = false;
        assert!(!s.able(Press::Game) && !s.able(Press::Pause), "nothing was heard yet");
        s.said = Some(serde_json::json!({ "on": true }));
        assert!(s.able(Press::Pause) && s.says(Press::Pause) == "Pause everything");
        s.said = Some(serde_json::json!({ "on": false, "held": true }));
        assert_eq!(s.says(Press::Pause), "Start it again");
        s.busy = true;
        assert!(!s.able(Press::Pause));
    }

    #[test]
    fn every_box_has_its_picture() {
        for name in ["movie", "ai", "moon", "apps", "game", "lock", "down", "folder", "server", "music"] { assert_ne!(icon::words(name), icon::words("there is none like this"), "{name}"); }
    }
}
