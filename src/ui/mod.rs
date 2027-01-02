//! The built-in shell: top bar, launcher, window switcher, power menu, OSD,
//! notifications and server-side title bars, all drawn with tiny-skia into
//! memory buffers the compositor composites like any other surface.

pub mod apps;
pub mod default_apps;
pub mod greeter;
mod bar;
pub use bar::{BarItem, Slide, bar_rect, thickness, without};
pub use brackhorn_ui::canvas;
pub mod icons;
pub(crate) mod game_icons;
mod tray_glyphs;
pub mod launcher;
mod eleven;
pub mod notify;
pub mod overlays;
pub mod polkit;
pub mod settings;
pub mod wallpaper;

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                solid::{SolidColorBuffer, SolidColorRenderElement},
            },
            gles::GlesRenderer,
        },
    },
    utils::{Logical, Point, Rectangle, Scale, Size, Transform},
};

use crate::config::Edge;
use self::{
    apps::App,
    canvas::{Canvas, Fonts},
    icons::IconLoader,
    launcher::Launcher,
    notify::Notification,
};
use crate::{
    config::Config,
    render::BrackhornElement,
    theme::{Palette, Theme},
};

/// Height reserved for the top bar, in logical pixels.
pub const BAR_HEIGHT: i32 = 44;
/// Small, normal or big (`config::Size`).
static BAR_SIZE: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
pub(super) fn set_bar_size(size: crate::config::Size) { BAR_SIZE.store(size as u8, std::sync::atomic::Ordering::Relaxed); }
fn of_size(all: [i32; 3]) -> i32 { all[BAR_SIZE.load(std::sync::atomic::Ordering::Relaxed).min(2) as usize] }
/// How tall it is along the top or bottom, and how wide down a side.
pub fn bar_height() -> i32 { if ELEVEN.load(std::sync::atomic::Ordering::Relaxed) { of_size([46, 56, 64]) } else { of_size([36, BAR_HEIGHT, 56]) } }
/// The bar is the taller one of the look like Windows 11's.
static ELEVEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn bar_width() -> i32 { of_size([58, BAR_WIDTH, 84]) }
/// A bar down a side of the screen is as wide as the date.
pub const BAR_WIDTH: i32 = 68;

pub use launcher::Spot;

/// What the pointer is over inside the shell UI.
#[derive(Debug, Clone, PartialEq)]
pub enum Hit {
    LauncherButton,
    Search,
    TaskView,
    Workspace(usize),
    Task(usize),
    Volume,
    Network,
    Bluetooth,
    /// What programs said lately.
    Bell,
    /// A tray app, by its place in `tray_items`.
    Tray(usize),
    Clock,
    Status,
    PowerButton,
    BarEmpty,
    /// Something in the start menu that can be pressed.
    Start(Spot),
    /// The start menu where there's nothing to press.
    LauncherSearch,
    LauncherBackdrop,
    /// The weather, and the signs that open the quick panel (Eleven's bar).
    Sky,
    Quick,
    PowerItem(PowerAction),
    PowerBackdrop,
    Notification(u32),
    /// The button on a notice.
    NotificationButton(u32),
    SwitcherItem(usize),
    Setting(settings::SetHit),
    /// A pinned app on the taskbar that isn't running, by app index.
    Pinned(usize),
    MenuItem(usize),
    /// A line of the menu that opened beside another.
    MenuMore(usize),
    MenuBackdrop,
    VolumeMute,
    /// Position along the volume slider, 0..1.
    VolumeSlider(f32),
    VolumeFlyout,
    VolumeBackdrop,
    /// On the panel that's open (`flyouts`), which knows what's where on it.
    Fly,
    /// Among all the windows shown at once (`overview`).
    Overview,
    /// The on-screen keyboard's button.
    Keyboard,
    /// The arrow in front of the little icons there's no room for.
    TrayMore,
    /// How busy the PC is.
    Meters,
    /// The bar's very end, which shows the desktop.
    DeskEnd,
    /// Something of the desktop's own that takes presses itself (the keyboard, the magnifier).
    Aside,
}

/// What a context menu entry does.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuAction {
    Launch(usize),
    PinTaskbar(String),
    UnpinTaskbar(String),
    CloseWindows(Vec<usize>),
    /// An entry of a tray app's own menu.
    Tray { bus: String, path: String, id: i32, enabled: bool, shows_window: bool },
    Do(crate::menus::Doing),
}

#[derive(Debug, Clone)]
pub struct ContextMenu {
    /// Logical position (relative to the output) of the corner the menu grows from.
    pub anchor: Point<i32, Logical>,
    /// Grow upwards (taskbar) instead of downwards.
    pub up: bool,
    pub title: String,
    pub rows: Vec<MenuRow>,
    pub opened: Instant,
    /// Which line's own menu is open beside it.
    pub more: Option<usize>,
    /// The line the arrow keys are at. (Not the pointer's: that stays where the pointer is.)
    pub keyed: Option<Hit>,
    /// What it belongs to, to make its lines again when something changes.
    pub of: Option<Hit>,
    size: (i32, i32),
    more_size: (i32, i32),
    /// An app's own menu: the app hears when it's gone.
    closing: Option<std::sync::Arc<crate::tray::Closing>>,
}

/// A line of a menu; one without words is a line drawn across.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuRow {
    pub label: String,
    pub action: Option<MenuAction>,
    pub tick: Option<bool>,
    pub keys: String,
    pub more: Vec<MenuRow>,
    pub danger: bool,
    pub can: bool,
}

impl MenuRow {
    pub fn new(label: impl Into<String>, action: MenuAction) -> Self {
        let can = !matches!(action, MenuAction::Tray { enabled: false, .. });
        Self { label: label.into(), action: Some(action), tick: None, keys: String::new(), more: Vec::new(), danger: false, can }
    }
    pub fn heading(label: &str) -> Self { Self { label: label.into(), action: None, tick: None, keys: String::new(), more: Vec::new(), danger: false, can: false } }
    pub fn rule() -> Self { Self::heading("") }
    pub fn more(label: &str, more: Vec<MenuRow>) -> Self { Self { more, can: true, ..Self::heading(label) } }
    pub fn tick(self, on: bool) -> Self { Self { tick: Some(on), ..self } }
    pub fn keys(self, keys: impl Into<String>) -> Self { Self { keys: keys.into(), ..self } }
    pub fn danger(self) -> Self { Self { danger: true, ..self } }
    pub fn can(self, can: bool) -> Self { Self { can, ..self } }
    pub fn usable(&self) -> bool { self.can && (self.action.is_some() || !self.more.is_empty()) }
    pub fn height(&self) -> i32 { if self.label.is_empty() { 13 } else if self.action.is_none() && self.more.is_empty() { 28 } else { 34 } }
}

/// Above and below the lines of a menu.
const MENU_PAD: i32 = 6;
const MENU_TITLE: i32 = 34;

/// Which line is at `y` of a menu's own height.
pub(super) fn row_at(rows: &[MenuRow], title: bool, y: f64) -> Option<usize> {
    let mut at = (MENU_PAD + if title { MENU_TITLE } else { 0 }) as f64;
    for (i, r) in rows.iter().enumerate() {
        let h = r.height() as f64;
        if y >= at && y < at + h { return Some(i); }
        at += h;
    }
    None
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn a_line_is_found_where_its_drawn_and_only_what_works_is_pressed() {
        let rows = [MenuRow::heading("Play on"), MenuRow::new("Speakers", MenuAction::Launch(0)), MenuRow::rule(), MenuRow::new("Gone", MenuAction::Launch(1)).can(false), MenuRow::more("More", vec![MenuRow::rule()])];
        assert_eq!(row_at(&rows, false, 5.0), None);
        assert_eq!(row_at(&rows, false, 6.0), Some(0));
        assert_eq!(row_at(&rows, false, 34.0), Some(1));
        assert_eq!(row_at(&rows, false, 68.0), Some(2));
        assert_eq!(row_at(&rows, false, 81.0), Some(3));
        assert_eq!(row_at(&rows, true, 68.0), Some(1));
        assert_eq!(rows.iter().map(MenuRow::usable).collect::<Vec<_>>(), [false, true, false, false, true]);
    }
}

impl Ui {
    pub fn battery_now(&self) -> Option<(u8, bool)> { self.battery }

    /// Kept for the bell: an app's newer word about the same thing takes the older one's place.
    pub fn keep_note(&mut self, n: Notification) {
        self.notes.retain(|x| x.id != n.id);
        self.notes.insert(0, n);
        self.notes.truncate(60);
        self.notes_seen = false;
    }

    pub fn open_tray_menu(&mut self, menu: crate::tray::TrayMenu) {
        let crate::tray::TrayMenu { bus, path, title, items, anchor } = menu;
        fn lines(items: Vec<crate::tray::TrayMenuItem>, bus: &str, path: &str, inside: bool) -> Vec<MenuRow> {
            let mut rows = Vec::new();
            for item in items {
                if item.label.is_empty() { rows.push(MenuRow::rule()); continue; }
                if !item.more.is_empty() {
                    let more = lines(item.more, bus, path, true);
                    // (a menu opens one more beside it, and what's deeper is listed in that under its name)
                    if inside { rows.push(MenuRow::heading(&item.label)); rows.extend(more); } else { rows.push(MenuRow::more(&item.label, more).can(item.enabled)); }
                    continue;
                }
                let action = MenuAction::Tray { bus: bus.into(), path: path.into(), id: item.id, enabled: item.enabled, shows_window: item.shows_window() };
                let row = MenuRow::new(item.label, action);
                rows.push(match item.tick { Some(on) => row.tick(on), None => row });
            }
            rows
        }
        let rows = lines(items, &bus, &path, false);
        let up = self.edge == Edge::Bottom;
        self.show_menu(anchor.into(), up, title, rows, None);
        if let Some(m) = &mut self.context_menu { m.closing = Some(std::sync::Arc::new(crate::tray::Closing { bus, path })); }
    }

    /// How wide and tall a menu with these lines is.
    fn menu_size(&self, title: &str, rows: &[MenuRow]) -> (i32, i32) {
        use canvas::{Canvas, Weight};
        let wide = |t: &str, size: f32| if t.is_empty() { 0.0 } else { Canvas::text_width(&self.fonts, t, size, Weight::Regular) };
        let most = rows.iter().map(|r| 40.0 + wide(&r.label, 14.0) + if r.tick.is_some() { 24.0 } else { 0.0 } + if !r.keys.is_empty() { wide(&r.keys, 12.5) + 28.0 } else if !r.more.is_empty() { 30.0 } else { 0.0 })
            .fold(wide(title, 12.0) + 40.0, f32::max);
        let high: i32 = rows.iter().map(MenuRow::height).sum();
        ((most.ceil() as i32).clamp(200, 380), high + MENU_PAD * 2 + if title.is_empty() { 0 } else { MENU_TITLE })
    }

    pub fn show_menu(&mut self, anchor: Point<i32, Logical>, up: bool, title: String, rows: Vec<MenuRow>, of: Option<Hit>) {
        let size = self.menu_size(&title, &rows);
        self.context_menu = Some(ContextMenu { anchor, up, title, rows, opened: Instant::now(), more: None, keyed: None, of, size, more_size: (0, 0), closing: None });
        self.dirty = true;
    }

    /// The same menu with its lines as they are now.
    pub fn renew_menu(&mut self, rows: Vec<MenuRow>) {
        let Some(title) = self.context_menu.as_ref().filter(|m| m.rows != rows).map(|m| m.title.clone()) else { return };
        let size = self.menu_size(&title, &rows);
        if let Some(m) = &mut self.context_menu {
            (m.rows, m.size) = (rows, size);
            m.more = m.more.filter(|i| m.rows.get(*i).is_some_and(|r| !r.more.is_empty()));
        }
        self.measure_more();
        self.dirty = true;
    }

    /// The pointer went to another line: what's behind it opens, what was behind another closes.
    pub fn menu_hover(&mut self) {
        let Some(m) = &mut self.context_menu else { return };
        if matches!(self.hover, Some(Hit::MenuItem(_) | Hit::MenuMore(_))) { m.keyed = None; }
        let Some(Hit::MenuItem(i)) = self.hover else { return };
        let more = m.rows.get(i).is_some_and(|r| !r.more.is_empty()).then_some(i);
        if m.more != more { m.more = more; self.dirty = true; self.measure_more(); }
    }

    pub(crate) fn measure_more(&mut self) {
        let Some(rows) = self.context_menu.as_ref().and_then(|m| m.rows.get(m.more?)).map(|r| r.more.clone()) else { return };
        let size = self.menu_size("", &rows);
        if let Some(m) = &mut self.context_menu { m.more_size = size; }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerAction {
    GameMode,
    Lock,
    Suspend,
    Logout,
    Reboot,
    Shutdown,
}

impl PowerAction {
    pub fn label(self) -> &'static str {
        match self {
            PowerAction::GameMode => "Game Mode",
            PowerAction::Lock => "Lock",
            PowerAction::Suspend => "Suspend",
            PowerAction::Logout => "Log out",
            PowerAction::Reboot => "Restart",
            PowerAction::Shutdown => "Shut down",
        }
    }
}

/// A window as the bar and switcher see it.
#[derive(Debug, Clone)]
pub struct TaskInfo {
    pub id: usize,
    pub app_id: String,
    pub title: String,
    pub focused: bool,
    pub minimized: bool,
    /// On the screen that's asked about.
    pub here: bool,
    pub urgent: bool,
}

/// Compositor state the UI needs to draw, gathered once per frame.
pub struct UiInfo {
    pub workspaces: usize,
    pub active_ws: usize,
    pub occupied: Vec<bool>,
    pub tasks: Vec<TaskInfo>,
    pub hdr: Option<bool>,
    pub vrr: Option<bool>,
    pub fullscreen: bool,
    /// This screen has a bar.
    pub bar: bool,
    pub settings: Option<settings::SettingsView>,
}

/// Something drawn with the screen's own dots (a `Canvas` at the screen's scale), put on the screen by where and how big it is there.
/// Everything drawn that way goes through here: told only how big it is, the renderer takes that many dots off its corner and blows them up,
/// which is right at 100 % and nowhere else (the owner, Jan 2, 2027: the bar's panels at 150 %).
pub struct Picture { buffer: MemoryRenderBuffer, px: (i32, i32) }

impl Picture {
    pub fn new(c: &Canvas) -> Picture {
        let px = c.physical_size();
        Picture { buffer: MemoryRenderBuffer::from_slice(c.pixmap.data(), Fourcc::Abgr8888, px, 1, Transform::Normal, None), px }
    }

    /// All of it: what part of the picture is shown, in its own dots.
    fn whole(&self) -> Rectangle<f64, Logical> { Rectangle::from_size((self.px.0 as f64, self.px.1 as f64).into()) }

    pub fn at(&self, renderer: &mut GlesRenderer, loc: Point<f64, Logical>, size: Size<f64, Logical>, alpha: Option<f32>, scale: impl Into<Scale<f64>>) -> Option<BrackhornElement> {
        // (on a whole dot: between two it's blurred)
        let loc = loc.to_physical(scale.into()).to_i32_round::<i32>().to_f64();
        MemoryRenderBufferRenderElement::from_buffer(renderer, loc, &self.buffer, alpha, Some(self.whole()), Some(size.to_i32_round()), Kind::Unspecified).ok().map(BrackhornElement::Memory)
    }
}

/// A cached rasterised piece of UI.
struct Layer {
    buffer: MemoryRenderBuffer,
    /// Logical rect relative to the output.
    rect: Rectangle<i32, Logical>,
    key: u64,
    px: (i32, i32),
}

impl Layer {
    fn from_canvas(canvas: &Canvas, rect: Rectangle<i32, Logical>, key: u64) -> Layer {
        let px = canvas.physical_size();
        Layer {
            buffer: MemoryRenderBuffer::from_slice(
                canvas.pixmap.data(),
                Fourcc::Abgr8888,
                px,
                1,
                Transform::Normal,
                None,
            ),
            rect,
            key,
            px,
        }
    }

    fn element(
        &self,
        renderer: &mut GlesRenderer,
        origin: Point<i32, Logical>,
        scale: f64,
        alpha: f32,
        offset: Point<f64, Logical>,
    ) -> Option<BrackhornElement> {
        let loc = (self.rect.loc + origin).to_f64() + offset;
        // Buffer scale is 1, so the source rect is the buffer's pixel size.
        let src = Rectangle::from_size((self.px.0 as f64, self.px.1 as f64).into());
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            // A whole-pixel origin keeps the on-screen size equal to the pixmap.
            loc.to_physical(scale).to_i32_round::<i32>().to_f64(),
            &self.buffer,
            Some(alpha),
            Some(src),
            Some(self.rect.size),
            Kind::Unspecified,
        )
        .ok()
        .map(BrackhornElement::Memory)
    }
}

pub struct Ui {
    pub fonts: Arc<Fonts>,
    pub icons: IconLoader,
    pub apps: Vec<App>,
    window_icons: HashMap<String, String>,
    pub palette: Palette,
    pub radius: f32,
    dirty: bool,
    bar: HashMap<String, Layer>,
    overlays: HashMap<String, Vec<Layer>>,
    titlebars: HashMap<usize, Layer>,
    /// GPU strips for each window's outline (top, bottom, left, right).
    window_outlines: HashMap<usize, [SolidColorBuffer; 4]>,
    titlebar_seams: HashMap<usize, SolidColorBuffer>,
    pub launcher: Launcher,
    /// The start menu as it's set, and what plays for its music tile.
    pub start: crate::start::Start,
    pub start_song: Option<launcher::Song>,
    frost: eleven::Frost,
    wallpaper: Option<Arc<image::RgbaImage>>,
    sky: Option<crate::start::Weather>,
    sky_at: Option<Instant>,
    pub switcher: Option<Switcher>,
    /// Every window is shown at once (`overview`).
    pub overview: bool,
    /// A finger was on the screen: the on-screen keyboard has its place on the bar.
    pub touched: bool,
    pub power_menu: Option<Instant>,
    pub osd: Option<Osd>,
    pub notifications: Vec<Notification>,
    /// What came lately, the newest first, until it's read or cleared.
    pub notes: Vec<Notification>,
    pub notes_seen: bool,
    /// Where Settings was last dragged to (kept while the session runs).
    pub settings_offset: (i32, i32),
    /// Close animations: when the panel was dismissed.
    volume_anim: Tween,
    /// Last known (volume 0..1, muted).
    pub volume: Option<(f32, bool)>,
    pub microphone: Option<(f32, bool)>,
    pub audio_output_name: String,
    pub audio_input_name: String,
    pub microphone_level: u16,
    pub microphone_monitor: crate::audio::MonitorStatus,
    /// Desktop-file ids pinned to the start menu before it had groups.
    pub pinned: Vec<String>,
    /// Desktop-file ids pinned to the taskbar.
    pub taskbar_pins: Vec<String>,
    pub context_menu: Option<ContextMenu>,
    /// Volume flyout: when it opened, and when it auto-closes (for volume keys).
    pub volume_flyout: Option<(Instant, Option<Instant>)>,
    pub volume_drag: bool,
    /// The side of the screen the bar is on, and whether it's away until it's wanted.
    pub edge: Edge,
    pub bar_hide: bool,
    pub badges: crate::badges::Badges,
    /// An app's icon that's held, and where the others stand.
    pub slide: Option<Slide>,
    order: Vec<String>,
    /// When each app was last looked at: what it said before that is read.
    looked: HashMap<String, chrono::DateTime<chrono::Local>>,
    /// The bar as it's set.
    pub bar_is: crate::config::Bar,
    /// How busy the processor is and how much memory is in use, as they're said on the bar.
    meters: (String, String),
    meters_before: (u64, u64),
    meters_at: Instant,
    /// The screen a hidden bar has come out on.
    bar_out: Option<Rectangle<i32, Logical>>,
    bar_slide: Tween,
    bar_left: Option<Instant>,
    /// Somebody looks again soon.
    pub bar_timer: bool,
    /// How solid the bar and the menus are (1 is entirely).
    pub solid: f32,
    pub settings: Option<settings::SettingsState>,
    warmed_scale: Option<u32>,
    snap_preview: Option<Rectangle<i32, Logical>>,
    scrim: SolidColorBuffer,
    snap_fill: [SolidColorBuffer; 7],
    pub hover: Option<Hit>,
    /// Title bar hover: (window id, button index) so the bar can highlight it.
    pub titlebar_hover: Option<(usize, u8)>,
    clock_text: String,
    /// (percent, charger connected)
    battery: Option<(u8, bool)>,
    battery_watch: BatteryWatch,
    pub network: crate::tray::NetworkLink,
    pub tray_items: Vec<crate::tray::TrayItem>,
    /// Bumped when the tray apps change, so the taskbar knows to redraw.
    pub tray_generation: u64,
    /// Rendered tray glyphs, keyed by (tray_generation, pixel size, colour). Building them
    /// is slow (SVG render, halo scan, 4× supersampling) and the taskbar asks for them on
    /// every pointer motion over it.
    tray_icon_cache: Vec<((u64, u32, [u32; 4]), Vec<Option<resvg::tiny_skia::Pixmap>>)>,
    last_tick: Instant,
    last_apps_scan: Instant,
    apps_scan: Option<std::sync::mpsc::Receiver<Vec<App>>>,
    ws_anim: Option<(usize, usize, Instant)>,
}

pub struct Switcher {
    pub windows: Vec<smithay::desktop::Window>,
    pub index: usize,
}

pub struct Osd {
    pub symbol: canvas::Symbol,
    pub text: String,
    pub value: Option<f32>,
    pub until: Instant,
}

impl Ui {
    pub fn new(config: &Config, theme: &Theme) -> Ui {
        let fonts = Fonts::load(config.appearance.font.as_deref());
        let apps = apps::discover();
        let taskbar_pins = config.taskbar.clone().unwrap_or_else(|| default_taskbar(&apps));
        Ui {
            fonts,
            icons: IconLoader::new(config.appearance.icon_theme.as_deref()),
            apps,
            window_icons: HashMap::new(),
            palette: theme.palette.clone(),
            radius: theme.radius,
            dirty: true,
            bar: HashMap::new(),
            overlays: HashMap::new(),
            titlebars: HashMap::new(),
            window_outlines: HashMap::new(),
            titlebar_seams: HashMap::new(),
            launcher: Launcher::default(),
            start: config.start.clone(),
            start_song: None,
            frost: Default::default(),
            wallpaper: theme.wallpaper.clone(),
            sky: None,
            sky_at: None,
            switcher: None,
            overview: false,
            touched: false,
            power_menu: None,
            osd: None,
            notifications: Vec::new(),
            notes: Vec::new(),
            notes_seen: true,
            settings_offset: (0, 0),
            volume_anim: Tween::default(),
            volume: None,
            microphone: None,
            audio_output_name: String::new(),
            audio_input_name: String::new(),
            microphone_level: 0,
            microphone_monitor: crate::audio::MonitorStatus::Off,
            pinned: config.pinned.clone(),
            taskbar_pins,
            context_menu: None,
            volume_flyout: None,
            volume_drag: false,
            edge: config.bar.edge,
            bar_hide: config.bar.hide,
            badges: Default::default(),
            slide: None,
            order: Vec::new(),
            looked: HashMap::new(),
            bar_is: { set_bar_size(config.bar.size); ELEVEN.store(config.start.look == crate::start::Look::Eleven && !bar::upright(config.bar.edge), std::sync::atomic::Ordering::Relaxed); config.bar.clone() },
            meters: Default::default(),
            meters_before: (0, 0),
            meters_at: Instant::now() - Duration::from_secs(60),
            bar_out: None,
            bar_slide: Tween::default(),
            bar_left: None,
            bar_timer: false,
            solid: solid_of(config.appearance.see_through),
            settings: None,
            warmed_scale: None,
            snap_preview: None,
            scrim: SolidColorBuffer::default(),
            snap_fill: std::array::from_fn(|_| SolidColorBuffer::default()),
            hover: None,
            titlebar_hover: None,
            clock_text: clock_text(config.bar.seconds),
            battery: None,
            battery_watch: BatteryWatch::start(read_battery),
            network: crate::tray::NetworkLink::None,
            tray_items: Vec::new(),
            tray_generation: 0,
            tray_icon_cache: Vec::new(),
            last_tick: Instant::now(),
            last_apps_scan: Instant::now(),
            apps_scan: None,
            ws_anim: None,
        }
    }

    /// Preloads the icons the shell is about to need at `scale`.
    pub fn warm_icons(&mut self, scale: f64) {
        if self.warmed_scale == Some((scale * 100.0) as u32) {
            return;
        }
        self.warmed_scale = Some((scale * 100.0) as u32);
        let mut wanted = Vec::new();
        for app in &self.apps {
            if let Some(icon) = &app.icon {
                for size in [24.0, 40.0, 18.0] {
                    wanted.push((icon.clone(), (size * scale as f32).round() as u32));
                }
            }
        }
        wanted.push(("application-x-executable".into(), (24.0 * scale as f32).round() as u32));
        self.icons.warm(wanted);
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Any shell UI on screen or animating.
    pub fn shell_busy(&self) -> bool {
        self.launcher.visible()
            || self.switcher.is_some()
            || self.power_menu.is_some()
            || self.context_menu.is_some()
            || self.settings.is_some()
            || self.volume_flyout.is_some()
            || self.volume_anim.value() > 0.001
            || self.osd.is_some()
            || !self.notifications.is_empty()
    }

    /// Whether a shell transition still needs another compositor frame.
    /// Flyouts use `Tween::value()` directly while drawing, so they must be
    /// reported here as well as animations sampled through `anim_t()`.
    pub fn animations_running(&self) -> bool {
        self.volume_anim.animating()
            || self.bar_slide.animating()
            || self.launcher.animating()
    }

    pub fn close_all(&mut self) {
        self.launcher.close();
        self.switcher = None;
        self.power_menu = None;
        self.context_menu = None;
        self.volume_flyout = None;
        self.volume_drag = false;
        self.dirty = true;
    }

    pub fn close_settings(&mut self) {
        self.settings = None;
        self.dirty = true;
    }

    /// Whether a modal overlay currently takes keyboard input.
    pub fn is_modal(&self) -> bool {
        self.launcher.is_open() || self.power_menu.is_some()
    }

    /// Replaces the palette after a theme change and drops every cached drawing.
    pub fn set_theme(&mut self, theme: &Theme) {
        self.palette = theme.palette.clone();
        self.set_frost(theme.wallpaper.as_ref());
        self.radius = theme.radius;
        self.bar.clear();
        self.overlays.clear();
        self.titlebars.clear();
        self.dirty = true;
    }

    /// The bar's place or how see-through things are has changed: everything of ours is drawn again.
    pub fn set_bar(&mut self, bar: &crate::config::Bar, see_through: u32) {
        (self.edge, self.bar_hide, self.solid, self.bar_is) = (bar.edge, bar.hide, solid_of(see_through), bar.clone());
        set_bar_size(bar.size);
        ELEVEN.store(self.eleven(), std::sync::atomic::Ordering::Relaxed);
        self.clock_text = clock_text(bar.seconds);
        self.look_at_meters();
        self.bar_out = None;
        self.bar_slide = Tween::default();
        self.bar.clear();
        self.overlays.clear();
        self.dirty = true;
    }

    pub fn set_see_through(&mut self, percent: u32) {
        self.solid = solid_of(percent);
        self.bar.clear();
        self.overlays.clear();
        self.dirty = true;
    }

    /// Whether the bar is there to be used on this screen.
    pub fn bar_there(&self, output: Rectangle<i32, Logical>) -> bool {
        !self.bar_hide || (self.bar_out == Some(output) && self.bar_slide.target() > 0.5)
    }

    /// A hidden bar comes out where the pointer touches its side of the screen or a menu of it is open, and goes a moment after. How long until
    /// it's worth looking again.
    pub fn tend_bar(&mut self, output: Rectangle<i32, Logical>, at: Point<f64, Logical>, fullscreen: bool) -> Option<Duration> {
        const STAYS: Duration = Duration::from_millis(400);
        if !self.bar_hide { return None; }
        let there = self.bar_there(output);
        let rect = bar::bar_rect(output, self.edge);
        // The strip that calls it is two dots of the screen's own edge.
        let zone = if there { rect } else { bar::edge_strip(output, self.edge) };
        let mut zone = zone.to_f64();
        zone.loc += output.loc.to_f64();
        let menus = self.launcher.is_open() || self.power_menu.is_some() || self.volume_flyout.is_some() || self.context_menu.is_some();
        if !fullscreen && (menus || zone.contains(at)) {
            self.bar_left = None;
            if !there {
                if self.bar_out != Some(output) { self.bar_slide = Tween::default(); }
                self.bar_out = Some(output);
                self.bar_slide.retarget(1.0, Duration::from_millis(160), Curve::FLUENT_DECELERATE);
                self.dirty = true;
            }
            return None;
        }
        // (on whichever screen it's out)
        if self.bar_slide.target() < 0.5 { return None; }
        let since = *self.bar_left.get_or_insert_with(Instant::now);
        let left = STAYS.saturating_sub(since.elapsed());
        if !left.is_zero() && !fullscreen { return Some(left); }
        self.bar_left = None;
        self.bar_slide.retarget(0.0, Duration::from_millis(160), Curve::FLUENT_ACCELERATE);
        self.dirty = true;
        None
    }

    pub fn workspace_changed(&mut self, from: usize, to: usize) {
        self.ws_anim = Some((from, to, Instant::now()));
        self.dirty = true;
    }

    pub fn set_snap_preview(&mut self, rect: Option<Rectangle<i32, Logical>>) {
        if self.snap_preview != rect {
            self.snap_preview = rect;
            self.dirty = true;
        }
    }

    /// Volume keys and knob: the same pill as brightness, with the current level.
    pub fn show_volume_osd(&mut self) {
        let (symbol, text, value) = self.volume_osd_content();
        self.show_osd(symbol, text, value);
    }

    /// Refreshes a volume pill that is already showing (e.g. when PipeWire
    /// reports the real level), without extending how long it stays up.
    pub fn update_volume_osd(&mut self) {
        let (symbol, text, value) = self.volume_osd_content();
        if let Some(osd) = self.osd.as_mut()
            && matches!(osd.symbol, canvas::Symbol::VolumeMute | canvas::Symbol::VolumeLevel(_))
            && (osd.symbol, &osd.text, osd.value) != (symbol, &text, value)
        {
            osd.symbol = symbol;
            osd.text = text;
            osd.value = value;
            self.dirty = true;
        }
    }

    fn volume_osd_content(&self) -> (canvas::Symbol, String, Option<f32>) {
        let symbol = bar::volume_symbol(self.volume);
        match self.volume {
            Some((_, true)) => (symbol, "Muted".into(), Some(0.0)),
            Some((v, false)) => (symbol, format!("{}%", (v * 100.0).round() as i32), Some(v.clamp(0.0, 1.0))),
            None => (symbol, "Volume".into(), None),
        }
    }

    pub fn show_osd(&mut self, symbol: canvas::Symbol, text: impl Into<String>, value: Option<f32>) {
        self.osd = Some(Osd {
            symbol,
            text: text.into(),
            value,
            until: Instant::now() + Duration::from_millis(1600),
        });
        self.dirty = true;
    }

    pub fn reload_apps(&mut self) {
        if self.apps_scan.is_some() { return; }
        let (send, receive) = std::sync::mpsc::channel();
        if std::thread::Builder::new().name("app-discovery".into()).spawn(move || {
            let _ = send.send(apps::discover());
        }).is_ok() {
            self.apps_scan = Some(receive);
        }
    }

    fn finish_apps_scan(&mut self) {
        let Some(receiver) = &self.apps_scan else { return };
        let apps = match receiver.try_recv() {
            Ok(apps) => apps,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => { self.apps_scan = None; return; }
        };
        self.apps_scan = None;
        let changed = apps.len() != self.apps.len()
            || apps.iter().zip(&self.apps).any(|(new, old)| {
                new.id != old.id
                    || new.name != old.name
                    || new.exec != old.exec
                    || new.icon != old.icon
            });
        if changed {
            self.apps = apps;
            self.sync_start();
            self.dirty = true;
        }
    }

    fn look_at_meters(&mut self) {
        if !self.bar_is.meters { return; }
        self.meters_at = Instant::now();
        let now = std::fs::read_to_string("/proc/stat").ok().and_then(|s| worked(&s)).unwrap_or(self.meters_before);
        let (all, busy) = (now.0.saturating_sub(self.meters_before.0), now.1.saturating_sub(self.meters_before.1));
        self.meters_before = now;
        let said = (format!("{}%", (busy * 100).checked_div(all).unwrap_or(0).min(100)), std::fs::read_to_string("/proc/meminfo").ok().and_then(|m| memory(&m)).unwrap_or_default());
        if said != self.meters { self.meters = said; self.dirty = true; }
    }

    /// Advances clocks, animations and timeouts. Returns true if a redraw is needed.
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let mut redraw = false;
        self.finish_apps_scan();
        if self.launcher.tend(&self.apps) { redraw = true; }
        // Flatpak writes exported desktop files asynchronously while an app
        // is installed. Periodic discovery makes the launcher notice them
        // without restarting Brackhorn, while avoiding a filesystem walk every
        // frame.
        if now.duration_since(self.last_apps_scan) >= Duration::from_secs(2) {
            self.last_apps_scan = now;
            self.reload_apps();
        }
        if now.duration_since(self.last_tick) >= Duration::from_secs(1) {
            self.last_tick = now;
            if self.bar_is.meters && now.duration_since(self.meters_at) >= Duration::from_secs(3) { self.look_at_meters(); }
            if self.eleven() && self.sky_at.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                self.sky_at = Some(now);
                let sky = crate::start::weather();
                if sky != self.sky { self.sky = sky; self.dirty = true; }
            }
            let text = clock_text(self.bar_is.seconds);
            if text != self.clock_text {
                self.clock_text = text;
                self.dirty = true;
            }
            // Checked every tick so plugging in shows up straight away.
            let battery = self.battery_watch.now();
            if battery != self.battery {
                self.battery = battery;
                self.dirty = true;
            }
        }
        if self
            .volume_flyout
            .is_some_and(|(_, until)| until.is_some_and(|u| now >= u))
            && !self.volume_drag
        {
            self.volume_flyout = None;
            self.dirty = true;
        }
        if self.osd.as_ref().is_some_and(|o| now >= o.until) {
            self.osd = None;
            self.dirty = true;
        }
        let before = self.notifications.len();
        self.notifications.retain(|n| n.until.is_none_or(|u| now < u));
        if self.notifications.len() != before {
            self.dirty = true;
        }
        if self.launcher.animating() {
            redraw = true;
        }
        if let Some((_, _, start)) = self.ws_anim {
            if now.duration_since(start) > WS_ANIM || !animations() {
                self.ws_anim = None;
            }
            redraw = true;
        }
        redraw || std::mem::take(&mut self.dirty)
    }

    /// The workspace slide offset (in output widths) for the outgoing and incoming spaces.
    pub fn workspace_transition(&self) -> Option<(usize, usize, f64)> {
        let (from, to, start) = self.ws_anim?;
        if !animations() || less_motion() {
            return None;
        }
        let t = anim_t(start, WS_ANIM);
        Some((from, to, Curve::STANDARD.at(t)))
    }

    /// The desktop entry a window's app id belongs to.
    pub fn app_for_app_id(&self, app_id: &str) -> Option<usize> {
        let id = app_id.to_lowercase();
        if id.is_empty() {
            return None;
        }
        // Proton games are X11 windows of class steam_app_<id>; Steam's
        // shortcut for the game launches steam://rungameid/<id>.
        if let Some(game) = game_icons::game_id(&id) {
            return self.apps.iter().position(|a| game_icons::shortcut_matches(&a.exec, game));
        }
        self.apps.iter().position(|a| {
            let aid = a.id.to_lowercase();
            aid == id
                || a.wm_class.as_deref() == Some(id.as_str())
                || aid.rsplit('.').next() == Some(id.as_str())
                || a.name.to_lowercase() == id
        })
    }

    pub fn app_by_id(&self, desktop_id: &str) -> Option<usize> {
        self.apps.iter().position(|a| a.id == desktop_id)
    }

    pub fn icon_for_app_id(&self, app_id: &str) -> Option<String> {
        if app_id.is_empty() {
            return None;
        }
        if let Some(icon) = self.window_icons.get(app_id) {
            return Some(icon.clone());
        }
        if let Some(i) = self.app_for_app_id(app_id)
            && let Some(icon) = self.apps[i].icon.clone()
        {
            return Some(icon);
        }
        // (one of ours that isn't in the menu has its picture all the same)
        if let Some(name) = icons::our_picture(app_id) { return Some(format!("brackhorn:{name}")); }
        Some(app_id.to_string())
    }

    pub(crate) fn register_window_icon(&mut self, app_id: String, path: String, images: Vec<(u32, resvg::tiny_skia::Pixmap)>) {
        self.icons.install(&path, images);
        if self.window_icons.get(&app_id) != Some(&path) {
            self.window_icons.insert(app_id, path);
            self.bar.clear();
            self.overlays.clear();
            self.titlebars.clear();
            self.mark_dirty();
        }
    }

    pub fn is_pinned_taskbar(&self, desktop_id: &str) -> bool {
        self.taskbar_pins.iter().any(|p| p == desktop_id)
    }
}

/// File manager, browser and Steam, whichever are installed.
fn default_taskbar(apps: &[App]) -> Vec<String> {
    let wanted = [
        &["brackhorn-files"][..],
        &["firefox", "chromium", "chrome", "brave"][..],
        &["steam"][..],
    ];
    wanted
        .iter()
        .filter_map(|group| {
            group.iter().find_map(|w| {
                apps.iter()
                    .find(|a| a.id.to_lowercase().contains(w))
                    .map(|a| a.id.clone())
            })
        })
        .collect()
}

/// The most that shows through is 60 %: the words on the bar stay readable on any wallpaper.
fn solid_of(see_through: u32) -> f32 { 1.0 - see_through.min(60) as f32 / 100.0 }

pub const WS_ANIM: Duration = Duration::from_millis(300);

static ANIMATIONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

static LESS_MOTION: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_less_motion(on: bool) {
    LESS_MOTION.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Fades only, and quicker.
pub fn less_motion() -> bool {
    LESS_MOTION.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_animations(on: bool) {
    ANIMATIONS.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn animations() -> bool {
    ANIMATIONS.load(std::sync::atomic::Ordering::Relaxed)
}

/// A value animating towards a target that can be re-aimed at any moment:
/// it always continues from where it is drawn now, so a second click
/// mid-animation reverses smoothly instead of jumping (as GNOME does).
#[derive(Debug, Clone, Copy)]
pub struct Tween {
    from: f64,
    to: f64,
    start: Instant,
    duration: Duration,
    curve: Curve,
}

impl Default for Tween {
    fn default() -> Self {
        Tween { from: 0.0, to: 0.0, start: Instant::now(), duration: Duration::ZERO, curve: Curve::STANDARD }
    }
}

impl Tween {
    pub fn value(&self) -> f64 {
        if self.duration.is_zero() {
            return self.to;
        }
        let t = anim_t(self.start, self.duration);
        self.from + (self.to - self.from) * self.curve.at(t)
    }

    pub fn target(&self) -> f64 {
        self.to
    }

    pub fn animating(&self) -> bool {
        (self.value() - self.to).abs() > 1e-4
    }

    /// Heads for `to` from the current value; a full 0→1 trip takes `full`,
    /// shorter remaining distances proportionally less (never under a third).
    pub fn retarget(&mut self, to: f64, full: Duration, curve: Curve) {
        if (to - self.to).abs() < 1e-9 {
            return;
        }
        let from = self.value();
        let distance = (to - from).abs().clamp(0.0, 1.0);
        self.from = from;
        self.to = to;
        self.start = Instant::now();
        self.duration = if animations() { full.mul_f64(distance.max(0.33)) } else { Duration::ZERO };
        self.curve = curve;
    }
}

/// The time the frame being built will reach the screen. Every animation in a
/// frame samples this one clock, so motion stays even however long the frame
/// takes to build.
static FRAME_CLOCK: std::sync::Mutex<Option<Instant>> = std::sync::Mutex::new(None);
/// Set when any animation sampled this frame is still running.
static ANIM_RUNNING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Starts a frame that will be presented at `target` (never goes backwards).
pub fn begin_frame(target: Instant) {
    if let Ok(mut clock) = FRAME_CLOCK.lock() {
        *clock = Some(clock.map_or(target, |prev| prev.max(target)));
    }
}

fn frame_now() -> Instant {
    FRAME_CLOCK.lock().ok().and_then(|c| *c).unwrap_or_else(Instant::now)
}

/// Whether an animation asked for another frame since the last call.
pub fn take_anim_running() -> bool {
    ANIM_RUNNING.swap(false, std::sync::atomic::Ordering::Relaxed)
}

/// Linear progress 0..1 of an animation that started at `start`; always 1 when
/// animations are switched off. Anything still in progress keeps frames coming.
pub fn anim_t(start: Instant, duration: Duration) -> f64 {
    if !animations() {
        return 1.0;
    }
    let duration = if less_motion() { duration.mul_f64(0.6) } else { duration };
    let t = (frame_now().saturating_duration_since(start).as_secs_f64() / duration.as_secs_f64()).min(1.0);
    if t < 1.0 {
        ANIM_RUNNING.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    t
}

/// A CSS-style cubic-bezier easing curve through (0,0), (x1,y1), (x2,y2), (1,1).
#[derive(Debug, Clone, Copy)]
pub struct Curve(pub f64, pub f64, pub f64, pub f64);

impl Curve {
    /// Material 3 motion tokens.
    pub const STANDARD: Curve = Curve(0.2, 0.0, 0.0, 1.0);
    pub const DECELERATE: Curve = Curve(0.0, 0.0, 0.0, 1.0);
    pub const ACCELERATE: Curve = Curve(0.3, 0.0, 1.0, 1.0);
    /// Windows 10 (Fluent) entrance: "fast out, slow in".
    pub const FLUENT_DECELERATE: Curve = Curve(0.1, 0.9, 0.2, 1.0);
    /// Windows 10 (Fluent) exit: "slow out, fast in".
    pub const FLUENT_ACCELERATE: Curve = Curve(0.7, 0.0, 1.0, 0.5);
    /// GNOME Shell's minimize/unminimize easing (Clutter EASE_OUT_EXPO).
    pub const EASE_OUT_EXPO: Curve = Curve(0.16, 1.0, 0.3, 1.0);
    pub const EMPHASIZED_DECELERATE: Curve = Curve(0.05, 0.7, 0.1, 1.0);
    pub const EMPHASIZED_ACCELERATE: Curve = Curve(0.3, 0.0, 0.8, 0.15);

    /// The eased value at linear progress `t`.
    pub fn at(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        if t == 0.0 || t == 1.0 {
            return t;
        }
        let Curve(x1, y1, x2, y2) = self;
        let bez = |a: f64, b: f64, s: f64| 3.0 * a * s * (1.0 - s).powi(2) + 3.0 * b * s * s * (1.0 - s) + s.powi(3);
        let dbez = |a: f64, b: f64, s: f64| 3.0 * a * (1.0 - s).powi(2) + 6.0 * (b - a) * s * (1.0 - s) + 3.0 * (1.0 - b) * s * s;
        // Solve x(s) = t with Newton's method, falling back to bisection.
        let mut s = t;
        for _ in 0..8 {
            let x = bez(x1, x2, s) - t;
            let d = dbez(x1, x2, s);
            if x.abs() < 1e-6 || d.abs() < 1e-6 {
                break;
            }
            s = (s - x / d).clamp(0.0, 1.0);
        }
        if (bez(x1, x2, s) - t).abs() > 1e-4 {
            let (mut lo, mut hi) = (0.0, 1.0);
            for _ in 0..30 {
                s = (lo + hi) / 2.0;
                if bez(x1, x2, s) < t { lo = s } else { hi = s }
            }
        }
        bez(y1, y2, s)
    }
}

/// Kept for call sites that just want "ease out".
pub fn emphasized_decelerate(t: f64) -> f64 {
    Curve::EMPHASIZED_DECELERATE.at(t)
}

/// "time|date", split by the taskbar into two lines.
fn clock_text(seconds: bool) -> String {
    let words = crate::config::hours("%-I:%M %p|%-m/%-d/%Y");
    chrono::Local::now().format(&if seconds { words.replacen("%M", "%M:%S", 1) } else { words }).to_string()
}

/// What /proc/stat counts: all the processors' time, and what of it was work.
fn worked(stat: &str) -> Option<(u64, u64)> {
    let n: Vec<u64> = stat.lines().next()?.strip_prefix("cpu ")?.split_whitespace().take(8).filter_map(|v| v.parse().ok()).collect();
    let all: u64 = n.iter().sum();
    (n.len() >= 5).then(|| (all, all - n[3] - n[4]))
}

/// The memory in use, in words.
fn memory(info: &str) -> Option<String> {
    let of = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)?.trim_start_matches(':').split_whitespace().next()?.parse::<f64>().ok());
    Some(format!("{:.1} GB", (of("MemTotal")? - of("MemAvailable")?) / 1_048_576.0))
}

#[cfg(test)]
mod meter_tests {
    use super::*;

    #[test]
    fn the_meters_say_what_the_system_says() {
        assert_eq!(worked("cpu  10 0 20 60 10 0 0 0 0 0\ncpu0 1 1 1 1"), Some((100, 30)));
        assert_eq!(worked("nothing"), None);
        assert_eq!(memory("MemTotal:       8388608 kB\nMemFree: 1 kB\nMemAvailable:   1887437 kB\n").as_deref(), Some("6.2 GB"));
    }
}

/// Reads the battery on a thread of its own. Many laptops' firmware takes its time over each answer (70 ms on the first one this ran on), and nothing may
/// wait for that here: the pointer and the keys stood still once a second.
pub struct BatteryWatch(std::sync::Arc<std::sync::Mutex<Option<(u8, bool)>>>);

impl BatteryWatch {
    fn start(read: impl Fn() -> Option<(u8, bool)> + Send + 'static) -> Self {
        let last = std::sync::Arc::new(std::sync::Mutex::new(None));
        let to = std::sync::Arc::downgrade(&last);
        let run = move || {
            loop {
                let found = read();
                let Some(to) = to.upgrade() else { return };
                if let Ok(mut to) = to.lock() { *to = found; }
                drop(to);
                std::thread::sleep(Duration::from_secs(1));
            }
        };
        if let Err(e) = std::thread::Builder::new().name("battery".into()).spawn(run) {
            tracing::warn!("the battery isn't shown: {e}");
        }
        Self(last)
    }

    /// What was read last, without waiting.
    fn now(&self) -> Option<(u8, bool)> {
        self.0.lock().ok().and_then(|b| *b)
    }
}

#[cfg(test)]
mod battery_tests {
    use super::*;

    #[test]
    fn a_slow_battery_holds_nothing_up() {
        let begun = Instant::now();
        let watch = BatteryWatch::start(|| {
            std::thread::sleep(Duration::from_millis(400));
            Some((57, false))
        });
        assert_eq!(watch.now(), None);
        assert!(begun.elapsed() < Duration::from_millis(200), "it waited for the battery");
        let found = (0..100).find_map(|_| { std::thread::sleep(Duration::from_millis(50)); watch.now() });
        assert_eq!(found, Some((57, false)));
    }
}

/// The laptop's own battery level and whether it is on a charger. Device batteries
/// (pens, mice: scope "Device") and absent ones are skipped.
fn read_battery() -> Option<(u8, bool)> {
    // (a PC without one, for the tests)
    if let Some(level) = std::env::var("BRACKHORN_TEST_BATTERY").ok().and_then(|v| v.parse().ok()) { return Some((level, false)); }
    let read = |path: &std::path::Path, name: &str| {
        std::fs::read_to_string(path.join(name)).map(|s| s.trim().to_string()).unwrap_or_default()
    };
    let mut entries: Vec<_> = std::fs::read_dir("/sys/class/power_supply").ok()?
        .flatten().map(|e| e.path()).collect();
    entries.sort();
    let mut battery = None;
    let mut ac_online = false;
    for path in &entries {
        let device_scope = read(path, "scope") == "Device";
        match read(path, "type").as_str() {
            "Battery" => {
                if battery.is_some() || device_scope || read(path, "present") == "0" {
                    continue;
                }
                if let Ok(level) = read(path, "capacity").parse::<u8>() {
                    battery = Some((level, read(path, "status")));
                }
            }
            "Mains" | "USB" if !device_scope => ac_online |= read(path, "online") == "1",
            _ => {}
        }
    }
    let (level, status) = battery?;
    Some((level, status == "Charging" || ac_online))
}

/// A rect as a hashable tuple.
fn rk(r: Rectangle<i32, Logical>) -> (i32, i32, i32, i32) {
    (r.loc.x, r.loc.y, r.size.w, r.size.h)
}

/// A cheap content hash for cache invalidation.
fn hash_of(parts: &impl std::hash::Hash) -> u64 {
    use std::hash::{DefaultHasher, Hasher};
    let mut h = DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

pub(crate) fn solid(
    buffer: &mut SolidColorBuffer,
    rect: Rectangle<i32, Logical>,
    scale: f64,
    color: crate::theme::Color,
) -> BrackhornElement {
    buffer.update(rect.size, color.to_array());
    BrackhornElement::Solid(SolidColorRenderElement::from_buffer(
        buffer,
        rect.loc.to_physical_precise_round(scale),
        scale,
        1.0,
        Kind::Unspecified,
    ))
}
