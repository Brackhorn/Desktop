//! Brackhorn Notepad: a plain text editor with tabs, colored code, line numbers, finding, undo, and protection against
//! losing what isn't saved. `brackhorn-notepad [FILE]...`.

mod buffer;
mod code;
mod drafts;
mod spell;

use buffer::{Buffer, Kind};
use code::Piece;
use drafts::{Draft, Look};
use brackhorn_app::{Align, App, AppPalette, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, Canvas, Color, Ctx, Editor, Fonts, KeyEvent, Keysym, Pointer, Symbol, Weight, find::{self, FindHit}, tabs::TabHit};
use std::{borrow::Cow, collections::HashMap, io::Write, ops::Range, os::unix::{ffi::{OsStrExt, OsStringExt}}, path::{Path, PathBuf}, process::{Command, Stdio}, sync::Arc, time::{Duration, Instant}};

const STATUS: f32 = 32.0;
const PAD_X: f32 = 16.0;
const PAD_Y: f32 = 14.0;
const SCROLLBAR: f32 = 12.0;
const TAB: &str = "    ";
const MAX_FILE: u64 = 4 * 1024 * 1024;
/// A line longer than this always wraps, and a text longer than this has no colors.
const LONG_LINE: usize = 4000;
const LONG_TEXT: usize = 1024 * 1024;
/// The toolbar's height, and each of its rows' when it needs two.
const BAR: f32 = 52.0;
const FOR_THE_SYSTEM: &str = "--save-for-the-system";

/// What to do once a file is saved.
#[derive(Clone, Copy, PartialEq)]
enum After { Stay, CloseTab, Close }

/// Replaces the toolbar while the app needs an answer.
enum Prompt {
    None,
    Unsaved(After),
    SaveAs { field: Editor, then: After },
    Replace { path: PathBuf, then: After },
}

#[derive(Clone, Copy, PartialEq)]
enum Hit { New, Open, Save, SaveAs, Undo, Redo, Lang, Numbers, Wrap, Find, InFind(FindHit), Pick(usize), Accept, DontSave, Cancel, Browse, ThrowAway, SaveLeft, Word(usize) }

#[derive(Clone, Copy, PartialEq)]
enum Drag { None, Select, Scrollbar(f32) }

#[derive(Clone, Copy, PartialEq)]
enum Style { Quiet, On, Primary, Raised }

struct Button { x: f32, y: f32, w: f32, hit: Hit, label: &'static str, style: Style, can: bool }

/// One file, or one that has no name yet.
struct Doc {
    id: u64,
    buffer: Buffer,
    path: Option<PathBuf>,
    saved: String,
    modified: bool,
    crlf: bool,
    bom: bool,
    lang: usize,
    /// The language was chosen by hand.
    lang_chosen: bool,
    pieces: Vec<(Range<usize>, Piece)>,
    rows: Vec<Range<usize>>,
    rows_width: f32,
    rows_stale: bool,
    /// The widest row, when they don't wrap.
    widest: f32,
    lines: usize,
    scroll: f32,
    across: f32,
    /// Keeps the column steady while moving through shorter lines.
    desired_x: Option<f32>,
    /// It wasn't saved when the PC stopped, and nobody has said what to do with it.
    left: bool,
    /// It changed since it was last kept.
    unkept: bool,
}

struct Find { words: Editor, found: Vec<Range<usize>>, at: usize, typing: bool }

/// What a word that isn't in the dictionary might be, beside it.
struct Instead { word: Range<usize>, is: Vec<String>, x: f32, y: f32 }

const INSTEAD_W: f32 = 250.0;
const INSTEAD_ROW: f32 = 32.0;

struct Notepad {
    spell: Option<spell::Spell>,
    spell_at: Option<Instant>,
    spell_was: Option<std::time::SystemTime>,
    instead: Option<Instead>,
    palette: AppPalette,
    fonts: Arc<Fonts>,
    mono: Arc<Fonts>,
    docs: Vec<Doc>,
    on: usize,
    last_id: u64,
    look: Look,
    folder: PathBuf,
    /// How wide each letter is, in the page's font and in the one for code.
    advances: [HashMap<char, f32>; 2],
    find: Option<Find>,
    langs_open: bool,
    prompt: Prompt,
    picking: bool,
    keeping: bool,
    hover: Option<Hit>,
    drag: Drag,
    last_click: Option<(Instant, usize)>,
    message: Option<(String, bool)>,
    initial: Vec<PathBuf>,
}

fn display(text: &str) -> Cow<'_, str> {
    if text.contains('\t') { Cow::Owned(text.replace('\t', TAB)) } else { Cow::Borrowed(text) }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

fn documents() -> PathBuf {
    let dir = home().join("Documents");
    if dir.is_dir() { dir } else { home() }
}

fn expand(text: &str) -> PathBuf {
    let text = text.trim();
    if text == "~" { return home(); }
    if let Some(rest) = text.strip_prefix("~/") { return home().join(rest); }
    documents().join(text)
}

/// Runs the system file chooser; blocks, so call it off the UI thread.
fn pick(title: &str, accept: &str, directory: bool, folder: &Path) -> Result<Option<PathBuf>, String> {
    let filters = if directory {
        serde_json::json!([])
    } else {
        serde_json::json!([["Text files", [[1, "text/*"]]], ["All files", [[0, "*"]]]])
    };
    let request = serde_json::json!({
        "title": title, "accept_label": accept, "multiple": false, "directory": directory,
        "folder": folder.as_os_str().as_bytes(), "filters": filters, "filter": 0,
    });
    let output = Command::new("brackhorn-picker").arg("--request").arg(request.to_string()).output()
        .map_err(|e| format!("Could not open the file chooser: {e}"))?;
    if !output.status.success() { return Ok(None); }
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
    let Some(bytes) = value["paths"].get(0).and_then(|p| p.as_array()) else { return Ok(None) };
    let bytes: Option<Vec<u8>> = bytes.iter().map(|v| v.as_u64().and_then(|n| u8::try_from(n).ok())).collect();
    Ok(Some(PathBuf::from(std::ffi::OsString::from_vec(bytes.ok_or("Invalid filename")?))))
}

fn view_h(h: f32, top: f32) -> f32 { (h - top - STATUS).max(22.0) }

/// A small page in front of a tab's name.
fn page(c: &mut Canvas, x: f32, y: f32, size: f32, color: Color) {
    let u = size / 18.0;
    c.rounded_rect_outline(x - 5.0 * u, y - 6.5 * u, 10.0 * u, 13.0 * u, 2.0 * u, 1.3 * u, color);
    for (dy, w) in [(-1.5, 5.0), (1.5, 5.0)] { c.line(x - 2.5 * u, y + dy * u, x + (w - 2.5) * u, y + dy * u, 1.2 * u, color); }
}

impl Doc {
    fn new(id: u64, text: String, path: Option<PathBuf>, crlf: bool, bom: bool) -> Doc {
        let lang = code::of(path.as_deref(), &text);
        Doc {
            id, saved: text.clone(), buffer: Buffer::new(text), path, modified: false, crlf, bom, lang, lang_chosen: false, pieces: Vec::new(), rows: vec![0..0], rows_width: 0.0,
            rows_stale: true, widest: 0.0, lines: 1, scroll: 0.0, across: 0.0, desired_x: None, left: false, unkept: false,
        }
    }

    fn name(&self) -> String {
        let name = self.path.as_ref().and_then(|p| p.file_name()).map_or_else(|| "Untitled".into(), |n| n.to_string_lossy().into_owned());
        name.strip_suffix(".txt").filter(|n| !n.is_empty()).map_or(name.clone(), str::to_string)
    }

    fn is_code(&self) -> bool { self.lang != 0 }
    fn empty(&self) -> bool { self.path.is_none() && !self.modified && self.buffer.text.is_empty() }
}

impl Notepad {
    fn new(initial: Vec<PathBuf>) -> Self {
        let folder = drafts::folder();
        Self {
            spell: None, spell_at: None, spell_was: None, instead: None,
            palette: AppPalette::load(), fonts: brackhorn_app::fonts(), mono: Fonts::mono(), docs: vec![Doc::new(1, String::new(), None, false, false)], on: 0, last_id: 1,
            look: Look::load(&folder), folder, advances: [HashMap::new(), HashMap::new()], find: None, langs_open: false, prompt: Prompt::None,
            picking: false, keeping: false, hover: None, drag: Drag::None, last_click: None, message: None, initial,
        }
    }

    /// Spelling as Settings has it now: looked at now and then, and read again only when it changed.
    fn tend_spelling(&mut self, ctx: &Ctx<Self>) {
        if self.spell_at.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) { return; }
        let (first, changed) = (self.spell_at.is_none(), spell::changed());
        self.spell_at = Some(Instant::now());
        if !first && changed == self.spell_was { return; }
        self.spell_was = changed;
        let sender = ctx.sender();
        std::thread::spawn(move || {
            let wanted = spell::wanted();
            let spell = if wanted.on { spell::load(&wanted) } else { None };
            let _ = sender.send(Box::new(move |app: &mut Notepad, ctx: &mut Ctx<Notepad>| { app.spell = spell; app.instead = None; ctx.redraw(); }));
        });
    }

    /// The word there that isn't in the dictionary.
    fn wrong_word(&self, pos: usize) -> Option<Range<usize>> {
        let doc = &self.docs[self.on];
        let spell = self.spell.as_ref().filter(|_| !doc.is_code())?;
        let r = doc.rows[self.row_of(pos)].clone();
        spell::words(&doc.buffer.text[r.clone()]).into_iter().map(|w| r.start + w.start..r.start + w.end).find(|w| pos >= w.start && pos <= w.end).filter(|w| !spell.right(&doc.buffer.text[w.clone()]))
    }

    fn instead_at(&self, w: f32, h: f32) -> Option<find::Place> {
        let i = self.instead.as_ref()?;
        let tall = (i.is.len().max(1) + 1) as f32 * INSTEAD_ROW + 13.0;
        Some((i.x.min(w - INSTEAD_W - 6.0).max(6.0), if i.y + tall > h - STATUS { (i.y - tall - self.line()).max(6.0) } else { i.y }, INSTEAD_W, tall))
    }

    fn doc_name(&self) -> String { self.docs[self.on].name() }

    fn window_title(&self) -> String {
        format!("{}{} - Notepad", if self.docs[self.on].modified { "*" } else { "" }, self.doc_name())
    }

    // Tabs.

    fn add(&mut self, mut doc: Doc, ctx: &mut Ctx<Self>) {
        self.last_id += 1;
        doc.id = self.last_id;
        if self.docs[self.on].empty() { self.docs[self.on] = doc; } else { self.docs.insert(self.on + 1, doc); self.on += 1; }
        self.show(self.on, ctx);
    }

    fn show(&mut self, i: usize, ctx: &mut Ctx<Self>) {
        self.on = i.min(self.docs.len() - 1);
        self.prompt = Prompt::None;
        self.message = None;
        self.langs_open = false;
        self.drag = Drag::None;
        self.look_again(false, ctx);
        ctx.set_title(self.window_title());
        ctx.redraw();
    }

    fn step(&mut self, by: isize, ctx: &mut Ctx<Self>) {
        let n = self.docs.len() as isize;
        if n > 1 { self.show((self.on as isize + by).rem_euclid(n) as usize, ctx); }
    }

    /// Closes the tab that shows, whatever is in it.
    fn drop_tab(&mut self, ctx: &mut Ctx<Self>) {
        let doc = self.docs.remove(self.on);
        drafts::forget(&self.folder, doc.id);
        if self.docs.is_empty() {
            self.docs.push(Doc::new(0, String::new(), None, false, false));
            self.on = 0;
            ctx.close();
            return;
        }
        self.show(self.on.min(self.docs.len() - 1), ctx);
    }

    // What isn't saved is kept, a moment after the last change to it.

    fn draft(doc: &Doc) -> Draft {
        Draft { path: doc.path.clone(), text: doc.buffer.text.clone(), crlf: doc.crlf, bom: doc.bom, lang: doc.lang_chosen.then(|| code::LANGS[doc.lang].name.to_string()) }
    }

    fn keep_soon(&mut self, ctx: &mut Ctx<Self>) {
        self.docs[self.on].unkept = true;
        if self.keeping { return; }
        self.keeping = true;
        ctx.after(Duration::from_millis(1000), |app: &mut Notepad, _| app.keep_now());
    }

    fn keep_now(&mut self) {
        self.keeping = false;
        for doc in self.docs.iter_mut().filter(|d| d.unkept) {
            doc.unkept = false;
            if doc.modified { drafts::keep(&self.folder, doc.id, &Self::draft(doc)); } else { drafts::forget(&self.folder, doc.id); }
        }
    }

    /// Everything that wasn't saved when it ended is back, each in its tab.
    fn take_back(&mut self, ctx: &mut Ctx<Self>) {
        for d in drafts::left(&self.folder) {
            let on_disk = d.path.as_ref().and_then(|p| std::fs::read(p).ok()).and_then(|b| buffer::decode(b).ok()).map_or_else(String::new, |f| f.text);
            // (it got saved after all)
            if on_disk == d.text { continue; }
            let mut doc = Doc::new(0, on_disk, d.path, d.crlf, d.bom);
            doc.buffer = Buffer::new(d.text);
            if let Some(i) = d.lang.and_then(|n| code::LANGS.iter().position(|l| l.name == n)) { doc.lang = i; doc.lang_chosen = true; } else { doc.lang = code::of(doc.path.as_deref(), &doc.buffer.text); }
            doc.modified = true;
            doc.left = true;
            doc.unkept = true;
            self.add(doc, ctx);
        }
        self.keep_now();
        drafts::taken_is_kept();
    }

    fn left(&self) -> Option<usize> { self.docs.iter().position(|d| d.left) }

    fn throw_away(&mut self, ctx: &mut Ctx<Self>) {
        let Some(i) = self.left() else { return };
        let was = self.docs[self.on].id;
        self.on = i;
        match self.docs[i].path.clone().filter(|p| p.exists()) {
            Some(path) => {
                drafts::forget(&self.folder, self.docs[i].id);
                self.docs[i] = Doc::new(self.docs[i].id, String::new(), None, false, false);
                self.open(path, ctx);
            }
            None if self.docs.len() == 1 => { drafts::forget(&self.folder, self.docs[0].id); self.docs[0] = Doc::new(self.docs[0].id, String::new(), None, false, false); }
            None => self.drop_tab(ctx),
        }
        if let Some(back) = self.docs.iter().position(|d| d.id == was) { self.on = back; }
        self.show(self.on, ctx);
    }

    // Layout.

    fn kind(&self) -> usize { usize::from(self.docs[self.on].is_code()) }
    fn size(&self) -> f32 { if self.docs[self.on].is_code() { 16.0 } else { 14.0 } }
    fn line(&self) -> f32 { if self.docs[self.on].is_code() { 27.0 } else { 23.0 } }
    fn face(&self) -> &Arc<Fonts> { if self.docs[self.on].is_code() { &self.mono } else { &self.fonts } }
    fn numbers(&self) -> bool { self.look.numbers[self.kind()] }

    fn gutter(&self) -> f32 {
        if !self.numbers() { return PAD_X; }
        let digits = self.docs[self.on].lines.to_string().len().max(2) as f32;
        digits * 9.6 + 34.0
    }

    /// The toolbar needs a second row when both halves don't fit beside each other.
    fn two_rows(&self, w: f32) -> bool { w < 880.0 }
    fn top(&self, w: f32) -> f32 { if self.two_rows(w) { BAR * 2.0 - 8.0 } else { BAR } }
    fn text_max(&self, w: f32) -> f32 { (w - self.gutter() - PAD_X - SCROLLBAR).max(40.0) }

    fn sync(&mut self, w: f32) {
        if self.docs[self.on].rows_stale { self.docs[self.on].lines = self.docs[self.on].buffer.text.matches('\n').count() + 1; }
        let max = self.text_max(w);
        let (kind, size) = (self.kind(), self.size());
        let wraps = self.look.wrap[kind] || self.docs[self.on].buffer.text.split('\n').any(|l| l.len() > LONG_LINE);
        let max = if wraps { max } else { f32::INFINITY };
        let doc = &mut self.docs[self.on];
        if !doc.rows_stale && (doc.rows_width == max || (doc.rows_width - max).abs() < 0.5) { return; }
        let face = if kind == 1 { &self.mono } else { &self.fonts };
        let advances = &mut self.advances[kind];
        let measure = |s: &str| Canvas::text_width(face, s, size, Weight::Regular);
        let mut width = |ch: char| *advances.entry(ch).or_insert_with(|| if ch == '\t' { measure(TAB) } else { measure(ch.encode_utf8(&mut [0; 4])) });
        doc.rows = buffer::wrap(&doc.buffer.text, max, &mut width);
        doc.widest = if wraps { 0.0 } else { doc.buffer.text.split('\n').map(|l| l.chars().map(&mut width).sum::<f32>()).fold(0.0, f32::max) };
        if doc.rows_stale { doc.pieces = if doc.buffer.text.len() > LONG_TEXT { Vec::new() } else { code::pieces(&code::LANGS[doc.lang], &doc.buffer.text) }; }
        doc.rows_width = max;
        doc.rows_stale = false;
    }

    fn row_of(&self, pos: usize) -> usize {
        self.docs[self.on].rows.partition_point(|r| r.start <= pos).saturating_sub(1)
    }

    fn width_of(&self, text: &str) -> f32 {
        Canvas::text_width(self.face(), &display(text), self.size(), Weight::Regular)
    }

    fn caret_x(&self, pos: usize) -> f32 {
        self.width_of(&self.docs[self.on].buffer.text[self.docs[self.on].rows[self.row_of(pos)].start..pos])
    }

    /// The position a wrapped row can show its caret at last: its very end is
    /// the start of the next row.
    fn row_end(&self, row: usize) -> usize {
        let r = &self.docs[self.on].rows[row];
        let soft = self.docs[self.on].rows.get(row + 1).is_some_and(|next| next.start == r.end);
        if soft { buffer::prev_char(&self.docs[self.on].buffer.text, r.end).max(r.start) } else { r.end }
    }

    fn offset_at(&self, row: usize, x: f32) -> usize {
        let r = self.docs[self.on].rows[row].clone();
        let line = &self.docs[self.on].buffer.text[r.clone()];
        let (mut best, mut best_distance) = (r.start, x.abs());
        for (i, ch) in line.char_indices() {
            let end = i + ch.len_utf8();
            let width = self.width_of(&line[..end]);
            if (width - x).abs() < best_distance {
                best = r.start + end;
                best_distance = (width - x).abs();
            }
            if width > x { break; }
        }
        best.min(self.row_end(row))
    }

    fn max_scroll(&self, w: f32, h: f32) -> f32 {
        (self.docs[self.on].rows.len() as f32 * self.line() + PAD_Y * 2.0 - view_h(h, self.top(w))).max(0.0)
    }

    fn set_scroll(&mut self, value: f32, w: f32, h: f32) {
        self.docs[self.on].scroll = value.clamp(0.0, self.max_scroll(w, h));
    }

    fn set_across(&mut self, value: f32, w: f32) {
        self.docs[self.on].across = value.clamp(0.0, (self.docs[self.on].widest + 40.0 - self.text_max(w)).max(0.0));
    }

    fn reveal(&mut self, ctx: &mut Ctx<Self>) {
        self.sync(ctx.width);
        let (line, view) = (self.line(), view_h(ctx.height, self.top(ctx.width)));
        let top = self.row_of(self.docs[self.on].buffer.cursor) as f32 * line;
        let bottom = top + line + PAD_Y * 2.0;
        let mut scroll = self.docs[self.on].scroll;
        if top < scroll { scroll = top; }
        if bottom > scroll + view { scroll = bottom - view; }
        self.set_scroll(scroll, ctx.width, ctx.height);
        let (x, room) = (self.caret_x(self.docs[self.on].buffer.cursor), self.text_max(ctx.width));
        let mut across = self.docs[self.on].across;
        if x < across + 20.0 { across = x - 60.0; }
        if x > across + room - 20.0 { across = x - room + 60.0; }
        self.set_across(across, ctx.width);
        ctx.redraw();
    }

    fn thumb(&self, w: f32, h: f32) -> Option<(f32, f32)> {
        let max = self.max_scroll(w, h);
        if max <= 0.0 { return None; }
        let (top, view) = (self.top(w), view_h(h, self.top(w)));
        let thumb = (view * view / (view + max)).max(32.0);
        Some((top + self.docs[self.on].scroll / max * (view - thumb), thumb))
    }

    fn drag_scrollbar(&mut self, y: f32, grab: f32, w: f32, h: f32) {
        let Some((_, thumb)) = self.thumb(w, h) else { return };
        let top = self.top(w);
        let room = (view_h(h, top) - thumb).max(1.0);
        self.set_scroll((y - grab - top) / room * self.max_scroll(w, h), w, h);
    }

    fn pointer_pos(&self, x: f32, y: f32, w: f32) -> usize {
        let doc = &self.docs[self.on];
        let row = ((y - self.top(w) + doc.scroll - PAD_Y) / self.line()).floor().clamp(0.0, (doc.rows.len() - 1) as f32) as usize;
        self.offset_at(row, x - self.gutter() + doc.across)
    }

    fn button_w(&self, label: &str) -> f32 { Canvas::text_width(&self.fonts, label, 13.0, Weight::Medium) + 26.0 }

    /// Where the find box is; without it there's only its round button.
    fn find_at(&self, w: f32) -> find::Place {
        let y = if self.two_rows(w) { BAR } else { 8.0 };
        let right = w - 14.0;
        if self.find.is_none() { return (right - 36.0, y, 36.0, 36.0); }
        let room = if self.two_rows(w) { right - 8.0 - self.right_w() - 8.0 } else { 270.0 };
        let wide = room.clamp(150.0, 270.0);
        (right - wide, y, wide, 36.0)
    }

    fn right_w(&self) -> f32 { self.button_w(code::LANGS[self.docs[self.on].lang].name) + 14.0 + self.button_w("Line numbers") + self.button_w("Wrap") + 12.0 }

    fn buttons(&self, w: f32) -> Vec<Button> {
        let quiet = |x: f32, w: f32, hit: Hit, label: &'static str| Button { x, y: 10.0, w, hit, label, style: Style::Quiet, can: true };
        let items: &[(Hit, &'static str, bool)] = match self.prompt {
            Prompt::None => {
                let mut all = Vec::new();
                let mut x = 12.0;
                for (hit, label) in [(Hit::New, "New"), (Hit::Open, "Open"), (Hit::Save, "Save"), (Hit::SaveAs, "Save as")] {
                    let w = self.button_w(label);
                    all.push(quiet(x, w, hit, label));
                    x += w + 4.0;
                }
                let buffer = &self.docs[self.on].buffer;
                for (hit, can) in [(Hit::Undo, buffer.can_undo()), (Hit::Redo, buffer.can_redo())] {
                    all.push(Button { can, ..quiet(x, 38.0, hit, "") });
                    x += 42.0;
                }
                let two = self.two_rows(w);
                let find = self.find_at(w);
                let y = if two { BAR + 2.0 } else { 10.0 };
                let mut x = if two { 12.0 } else { find.0 - 8.0 - self.right_w() };
                let lang = code::LANGS[self.docs[self.on].lang].name;
                for (hit, label, extra, on) in [(Hit::Lang, lang, 14.0, self.langs_open), (Hit::Numbers, "Line numbers", 0.0, self.numbers()), (Hit::Wrap, "Wrap", 0.0, self.look.wrap[self.kind()])] {
                    let w = self.button_w(label) + extra;
                    all.push(Button { y, style: if on { Style::On } else { Style::Quiet }, ..quiet(x, w, hit, label) });
                    x += w + 4.0;
                }
                if self.find.is_none() { all.push(Button { y, ..quiet(find.0, 36.0, Hit::Find, "") }); }
                return all;
            }
            Prompt::Unsaved(_) => &[(Hit::Cancel, "Cancel", false), (Hit::DontSave, "Don't save", false), (Hit::Accept, "Save", true)],
            Prompt::SaveAs { .. } => &[(Hit::Cancel, "Cancel", false), (Hit::Accept, "Save", true), (Hit::Browse, "Browse", false)],
            Prompt::Replace { .. } => &[(Hit::Cancel, "Cancel", false), (Hit::Accept, "Replace", true)],
        };
        let mut right = w - 10.0;
        items.iter().map(|&(hit, label, primary)| {
            let w = self.button_w(label);
            right -= w;
            let button = Button { style: if primary { Style::Primary } else { Style::Quiet }, ..quiet(right, w, hit, label) };
            right -= 6.0;
            button
        }).collect()
    }

    /// The card about what wasn't saved: where it is, and its two buttons.
    fn card(&self, w: f32, h: f32) -> Option<(find::Place, [Button; 2])> {
        self.left()?;
        let wide = 560.0_f32.min(w - 24.0);
        let tall = if wide < 500.0 { 122.0 } else { 88.0 };
        let (x, y) = ((w - wide - if w > 900.0 { 120.0 } else { 12.0 }).max(12.0), h - STATUS - tall - if h > 500.0 { 50.0 } else { 10.0 });
        let by = if wide < 500.0 { y + tall - 46.0 } else { y + tall / 2.0 - 18.0 };
        let (save, throw) = (self.button_w("Save") + 12.0, self.button_w("Throw it away") + 12.0);
        let make = |x: f32, w: f32, hit: Hit, label: &'static str, style: Style| Button { x, y: by, w, hit, label, style, can: true };
        Some(((x, y, wide, tall), [make(x + wide - 20.0 - save, save, Hit::SaveLeft, "Save", Style::Primary), make(x + wide - 32.0 - save - throw, throw, Hit::ThrowAway, "Throw it away", Style::Raised)]))
    }

    /// The list of languages, in two columns.
    fn langs_at(&self, w: f32) -> find::Place {
        let x = self.buttons(w).iter().find(|b| b.hit == Hit::Lang).map_or(12.0, |b| b.x);
        let rows = code::LANGS.len().div_ceil(2) as f32;
        (x.min(w - 312.0).max(4.0), self.top(w) - 6.0, 300.0, rows * 28.0 + 12.0)
    }

    fn hit(&self, x: f32, y: f32, w: f32, h: f32) -> Option<Hit> {
        let within = |b: &Button, tall: f32| b.can && x >= b.x && x < b.x + b.w && y >= b.y && y < b.y + tall;
        if self.langs_open && matches!(self.prompt, Prompt::None) {
            let (lx, ly, lw, lh) = self.langs_at(w);
            if x >= lx && x < lx + lw && y >= ly && y < ly + lh {
                let (column, row) = (usize::from(x >= lx + lw / 2.0), ((y - ly - 6.0) / 28.0).floor());
                let i = column * code::LANGS.len().div_ceil(2) + row.max(0.0) as usize;
                return (row >= 0.0 && row < code::LANGS.len().div_ceil(2) as f32 && i < code::LANGS.len()).then_some(Hit::Pick(i));
            }
        }
        if let (Some((ix, iy, iw, ih)), Some(i)) = (self.instead_at(w, h), &self.instead) && x >= ix && x < ix + iw && y >= iy && y < iy + ih {
            let k = ((y - iy - 6.0) / INSTEAD_ROW).max(0.0) as usize;
            return Some(Hit::Word(if k >= i.is.len().max(1) { i.is.len() } else if i.is.is_empty() { usize::MAX } else { k }));
        }
        if let Some((_, buttons)) = self.card(w, h) && let Some(b) = buttons.iter().find(|b| within(b, 36.0)) { return Some(b.hit); }
        if self.find.is_some() && matches!(self.prompt, Prompt::None) && let Some(hit) = find::hit(self.find_at(w), x, y) { return Some(Hit::InFind(hit)); }
        self.buttons(w).into_iter().find(|b| within(b, 32.0)).map(|b| b.hit)
    }

    // Finding.

    /// Looks for the words again: from the caret on when they're new.
    fn look_again(&mut self, new: bool, ctx: &mut Ctx<Self>) {
        let (text, from) = (&self.docs[self.on].buffer.text, self.docs[self.on].buffer.selection().start);
        let Some(f) = &mut self.find else { return };
        f.found = code::find(text, &f.words.text);
        if new { f.at = f.found.iter().position(|r| r.start >= from).unwrap_or(0); }
        f.at = f.at.min(f.found.len().saturating_sub(1));
        if new { self.show_found(0, ctx); }
        ctx.redraw();
    }

    fn show_found(&mut self, by: isize, ctx: &mut Ctx<Self>) {
        let Some(f) = &mut self.find else { return };
        let n = f.found.len() as isize;
        if n == 0 { return; }
        f.at = (f.at as isize + by).rem_euclid(n) as usize;
        let r = f.found[f.at].clone();
        self.docs[self.on].buffer.select(r);
        self.reveal(ctx);
    }

    fn open_find(&mut self, ctx: &mut Ctx<Self>) {
        let chosen = self.docs[self.on].buffer.selected();
        let words = if !chosen.is_empty() && chosen.len() < 100 && !chosen.contains('\n') { chosen.to_string() } else { self.find.take().map_or_else(String::new, |f| f.words.text) };
        self.find = Some(Find { words: Editor::new(words), found: Vec::new(), at: 0, typing: true });
        self.look_again(true, ctx);
    }

    fn find_key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let m = ctx.modifiers;
        let Some(f) = &mut self.find else { return };
        ctx.redraw();
        match e.keysym {
            Keysym::Escape => self.find = None,
            Keysym::Return | Keysym::KP_Enter | Keysym::F3 => self.show_found(if m.shift { -1 } else { 1 }, ctx),
            Keysym::Down => self.show_found(1, ctx),
            Keysym::Up => self.show_found(-1, ctx),
            Keysym::v | Keysym::V if m.ctrl => ctx.request_paste(),
            Keysym::c | Keysym::C if m.ctrl => ctx.copy_text(f.words.selected_text().to_string()),
            key => {
                let before = f.words.text.clone();
                let typed = e.utf8.as_deref().filter(|t| !m.ctrl && !m.alt && !t.is_empty() && !t.chars().any(char::is_control));
                match typed { Some(text) => f.words.insert(text), None => f.words.key(key, m.ctrl, m.shift) }
                if f.words.text != before { self.look_again(true, ctx); }
            }
        }
    }

    // Editing.

    fn changed(&mut self, ctx: &mut Ctx<Self>) {
        self.instead = None;
        self.docs[self.on].rows_stale = true;
        if !self.docs[self.on].lang_chosen && self.docs[self.on].path.is_none() { self.docs[self.on].lang = code::of(None, &self.docs[self.on].buffer.text); }
        self.docs[self.on].modified = self.docs[self.on].buffer.text != self.docs[self.on].saved;
        self.message = None;
        self.docs[self.on].desired_x = None;
        self.keep_soon(ctx);
        self.look_again(false, ctx);
        self.reveal(ctx);
        ctx.set_title(self.window_title());
    }

    fn move_caret(&mut self, key: Keysym, ctrl: bool, shift: bool, ctx: &mut Ctx<Self>) {
        self.sync(ctx.width);
        let pos = self.docs[self.on].buffer.cursor;
        let row = self.row_of(pos);
        let page = ((view_h(ctx.height, self.top(ctx.width)) / self.line()) as isize - 1).max(1);
        let vertical = match key {
            Keysym::Up => Some(-1),
            Keysym::Down => Some(1),
            Keysym::Page_Up => Some(-page),
            Keysym::Page_Down => Some(page),
            _ => None,
        };
        let target = if let Some(delta) = vertical {
            let x = self.docs[self.on].desired_x.unwrap_or_else(|| self.caret_x(pos));
            self.docs[self.on].desired_x = Some(x);
            let wanted = row as isize + delta;
            if wanted < 0 { 0 } else if wanted as usize >= self.docs[self.on].rows.len() { self.docs[self.on].buffer.text.len() } else { self.offset_at(wanted as usize, x) }
        } else {
            self.docs[self.on].desired_x = None;
            let text = &self.docs[self.on].buffer.text;
            let collapse = !shift && !ctrl && self.docs[self.on].buffer.has_selection();
            match key {
                Keysym::Left if collapse => self.docs[self.on].buffer.selection().start,
                Keysym::Right if collapse => self.docs[self.on].buffer.selection().end,
                Keysym::Left if ctrl => buffer::prev_word(text, pos),
                Keysym::Right if ctrl => buffer::next_word(text, pos),
                Keysym::Left => buffer::prev_char(text, pos),
                Keysym::Right => buffer::next_char(text, pos),
                Keysym::Home if ctrl => 0,
                Keysym::End if ctrl => text.len(),
                Keysym::Home => self.docs[self.on].rows[row].start,
                _ => self.row_end(row),
            }
        };
        self.docs[self.on].buffer.set_cursor(target, shift);
        self.reveal(ctx);
    }

    // Files and prompts.

    fn open(&mut self, path: PathBuf, ctx: &mut Ctx<Self>) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if let Some(i) = self.docs.iter().position(|d| d.path.as_ref() == Some(&path)) { return self.show(i, ctx); }
        let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let read = (|| -> Result<buffer::Decoded, String> {
            let size = std::fs::metadata(&path).map_err(|e| e.to_string())?.len();
            if size > MAX_FILE { return Err("it's larger than 4 MB".into()); }
            let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
            buffer::decode(bytes).map_err(str::to_string)
        })();
        match read {
            Ok(file) => self.add(Doc::new(0, file.text, Some(path), file.crlf, file.bom), ctx),
            Err(error) => {
                self.message = Some((format!("Could not open {name}: {error}"), true));
                ctx.redraw();
            }
        }
    }

    /// Runs `after` now, or asks first if that would lose changes.
    fn attempt(&mut self, after: After, ctx: &mut Ctx<Self>) {
        // (closing the window asks about each file that isn't saved, showing it)
        if after == After::Close && let Some(i) = self.docs.iter().position(|d| d.modified) { self.show(i, ctx); }
        if self.docs[self.on].modified { self.prompt = Prompt::Unsaved(after); ctx.redraw(); } else { self.proceed(after, ctx); }
    }

    fn proceed(&mut self, after: After, ctx: &mut Ctx<Self>) {
        match after {
            After::Stay => {}
            After::CloseTab => self.drop_tab(ctx),
            After::Close if self.docs.iter().any(|d| d.modified) => self.attempt(After::Close, ctx),
            After::Close => {
                for d in &self.docs { drafts::forget(&self.folder, d.id); }
                ctx.close();
            }
        }
    }

    fn start_folder(&self) -> PathBuf {
        self.docs[self.on].path.as_ref().and_then(|p| p.parent()).map_or_else(documents, Path::to_path_buf)
    }

    fn pick_open(&mut self, ctx: &mut Ctx<Self>) {
        if self.picking { return; }
        self.picking = true;
        let (folder, sender) = (self.start_folder(), ctx.sender());
        std::thread::spawn(move || {
            let result = pick("Open file", "Open", false, &folder);
            let _ = sender.send(Box::new(move |app: &mut Notepad, ctx: &mut Ctx<Notepad>| {
                app.picking = false;
                match result {
                    Ok(Some(path)) => app.open(path, ctx),
                    Ok(None) => {}
                    Err(error) => app.message = Some((error, true)),
                }
                ctx.redraw();
            }));
        });
    }

    fn browse_folder(&mut self, ctx: &mut Ctx<Self>) {
        if self.picking { return; }
        self.picking = true;
        let (folder, sender) = (self.start_folder(), ctx.sender());
        std::thread::spawn(move || {
            let result = pick("Choose a folder", "Choose", true, &folder);
            let _ = sender.send(Box::new(move |app: &mut Notepad, ctx: &mut Ctx<Notepad>| {
                app.picking = false;
                match result {
                    Ok(Some(dir)) => {
                        if let Prompt::SaveAs { field, .. } = &mut app.prompt {
                            let name = expand(&field.text).file_name().map_or_else(|| "Untitled.txt".into(), |n| n.to_os_string());
                            *field = Editor::at_end(dir.join(name).to_string_lossy().into_owned());
                        }
                    }
                    Ok(None) => {}
                    Err(error) => app.message = Some((error, true)),
                }
                ctx.redraw();
            }));
        });
    }

    fn begin_save_as(&mut self, then: After, ctx: &mut Ctx<Self>) {
        let path = self.docs[self.on].path.clone().unwrap_or_else(|| documents().join("Untitled.txt"));
        self.prompt = Prompt::SaveAs { field: Editor::at_end(path.to_string_lossy().into_owned()), then };
        ctx.redraw();
    }

    fn save(&mut self, then: After, ctx: &mut Ctx<Self>) {
        match self.docs[self.on].path.clone() {
            Some(path) => self.write_to(path, then, ctx),
            None => self.begin_save_as(then, ctx),
        }
    }

    fn write_to(&mut self, path: PathBuf, then: After, ctx: &mut Ctx<Self>) {
        self.prompt = Prompt::None;
        let data = buffer::encode(&self.docs[self.on].buffer.text, self.docs[self.on].crlf, self.docs[self.on].bom);
        match buffer::write_atomic(&path, &data) {
            Ok(()) => {
                let text = self.docs[self.on].buffer.text.clone();
                self.is_saved(self.on, path, text, ctx);
                self.proceed(then, ctx);
            }
            Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied && path.parent().is_some_and(Path::is_dir) => self.save_for_the_system(path, data, then, ctx),
            Err(error) => {
                // Stay open with the path ready to correct, so nothing is lost.
                self.message = Some((format!("Could not save: {error}"), true));
                self.prompt = Prompt::SaveAs { field: Editor::at_end(path.to_string_lossy().into_owned()), then };
                ctx.redraw();
            }
        }
    }

    fn is_saved(&mut self, i: usize, path: PathBuf, text: String, ctx: &mut Ctx<Self>) {
        let doc = &mut self.docs[i];
        doc.modified = doc.buffer.text != text;
        doc.saved = text;
        doc.path = Some(path);
        doc.left = false;
        if !doc.lang_chosen {
            let lang = code::of(doc.path.as_deref(), &doc.buffer.text);
            if lang != doc.lang { doc.lang = lang; doc.rows_stale = true; }
        }
        doc.unkept = true;
        self.keep_now();
        self.message = Some(("Saved".into(), false));
        ctx.set_title(self.window_title());
        ctx.redraw();
    }

    /// The desktop asks for the password; it's never seen here.
    fn save_for_the_system(&mut self, path: PathBuf, data: Vec<u8>, then: After, ctx: &mut Ctx<Self>) {
        let (id, text, sender) = (self.docs[self.on].id, self.docs[self.on].buffer.text.clone(), ctx.sender());
        self.message = Some((format!("{} belongs to the system: waiting for your password", path.display()), false));
        ctx.redraw();
        std::thread::spawn(move || {
            let result = (|| -> Result<(), String> {
                let me = std::env::current_exe().map_err(|e| e.to_string())?;
                let mut child = Command::new("pkexec").arg(me).arg(FOR_THE_SYSTEM).arg(&path).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().map_err(|e| format!("couldn't ask for the password: {e}"))?;
                if let Some(mut to) = child.stdin.take() { let _ = to.write_all(&data); }
                let out = child.wait_with_output().map_err(|e| e.to_string())?;
                match out.status.code() {
                    Some(0) => Ok(()),
                    Some(126) => Err("no password was given".into()),
                    Some(127) => Err("this account can't change files of the system".into()),
                    _ => Err(String::from_utf8_lossy(&out.stderr).lines().last().unwrap_or("it didn't work").to_string()),
                }
            })();
            let _ = sender.send(Box::new(move |app: &mut Notepad, ctx: &mut Ctx<Notepad>| {
                let Some(i) = app.docs.iter().position(|d| d.id == id) else { return };
                match result {
                    Ok(()) => { app.is_saved(i, path, text, ctx); if app.on == i { app.proceed(then, ctx); } }
                    Err(why) => app.message = Some((format!("Not saved: {why}"), true)),
                }
                ctx.redraw();
            }));
        });
    }

    fn accept_prompt(&mut self, ctx: &mut Ctx<Self>) {
        match std::mem::replace(&mut self.prompt, Prompt::None) {
            Prompt::None => {}
            Prompt::Unsaved(then) => self.save(then, ctx),
            Prompt::Replace { path, then } => self.write_to(path, then, ctx),
            Prompt::SaveAs { field, then } => {
                let path = expand(&field.text);
                if field.text.trim().is_empty() || path.is_dir() {
                    self.message = Some(("Enter a file name".into(), true));
                    self.prompt = Prompt::SaveAs { field, then };
                } else if path.exists() && self.docs[self.on].path.as_ref() != Some(&path) {
                    self.prompt = Prompt::Replace { path, then };
                } else {
                    self.write_to(path, then, ctx);
                }
            }
        }
        ctx.redraw();
    }

    fn activate(&mut self, hit: Hit, ctx: &mut Ctx<Self>) {
        match hit {
            Hit::New => self.add_empty(ctx),
            Hit::Open => self.pick_open(ctx),
            Hit::Undo => if self.docs[self.on].buffer.undo() { self.changed(ctx) },
            Hit::Redo => if self.docs[self.on].buffer.redo() { self.changed(ctx) },
            Hit::Lang => self.langs_open = !self.langs_open,
            Hit::Pick(i) => {
                let doc = &mut self.docs[self.on];
                (doc.lang, doc.lang_chosen, doc.rows_stale, doc.across) = (i, true, true, 0.0);
                self.langs_open = false;
                self.reveal(ctx);
            }
            Hit::Numbers => { let k = self.kind(); self.look.numbers[k] = !self.look.numbers[k]; self.look.save(&self.folder); self.reveal(ctx); }
            Hit::Wrap => { let k = self.kind(); self.look.wrap[k] = !self.look.wrap[k]; self.look.save(&self.folder); self.docs[self.on].across = 0.0; self.reveal(ctx); }
            Hit::Find => self.open_find(ctx),
            Hit::InFind(FindHit::Text) => if let Some(f) = &mut self.find { f.typing = true },
            Hit::InFind(FindHit::Up) => self.show_found(-1, ctx),
            Hit::InFind(FindHit::Down) => self.show_found(1, ctx),
            Hit::InFind(FindHit::Close) => self.find = None,
            Hit::Word(usize::MAX) => {}
            Hit::Word(k) => if let Some(i) = self.instead.take() {
                let was = self.docs[self.on].buffer.text.get(i.word.clone()).unwrap_or_default().to_string();
                match i.is.get(k) {
                    Some(word) => {
                        let b = &mut self.docs[self.on].buffer;
                        b.select(i.word);
                        b.replace_selection(word, Kind::Other);
                        self.changed(ctx);
                    }
                    None => if let Some(Err(why)) = self.spell.as_mut().map(|s| s.add(&was)) { self.message = Some((format!("The word wasn't kept: {why}"), true)); },
                }
            },
            Hit::ThrowAway => self.throw_away(ctx),
            Hit::SaveLeft => if let Some(i) = self.left() { self.show(i, ctx); self.docs[i].left = false; self.save(After::Stay, ctx); },
            Hit::Save => self.save(After::Stay, ctx),
            Hit::SaveAs => self.begin_save_as(After::Stay, ctx),
            Hit::Accept => self.accept_prompt(ctx),
            Hit::Browse => self.browse_folder(ctx),
            Hit::Cancel => self.prompt = Prompt::None,
            Hit::DontSave => {
                if let Prompt::Unsaved(then) = std::mem::replace(&mut self.prompt, Prompt::None) {
                    // It's thrown away: without it the rest can go on.
                    if then == After::Close && self.docs.len() > 1 { self.drop_tab(ctx); } else if then == After::Close { self.docs[self.on].modified = false; }
                    self.proceed(then, ctx);
                }
            }
        }
        ctx.redraw();
    }

    fn add_empty(&mut self, ctx: &mut Ctx<Self>) {
        self.last_id += 1;
        let doc = Doc::new(self.last_id, String::new(), None, false, false);
        self.docs.insert(self.on + 1, doc);
        self.show(self.on + 1, ctx);
    }

    fn prompt_key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        let m = ctx.modifiers;
        match e.keysym {
            Keysym::Escape => self.prompt = Prompt::None,
            Keysym::Return | Keysym::KP_Enter => self.accept_prompt(ctx),
            key => {
                if let Prompt::SaveAs { field, .. } = &mut self.prompt {
                    match key {
                        Keysym::c | Keysym::C if m.ctrl => ctx.copy_text(field.selected_text().to_string()),
                        Keysym::x | Keysym::X if m.ctrl => { ctx.copy_text(field.selected_text().to_string()); field.insert(""); }
                        Keysym::v | Keysym::V if m.ctrl => ctx.request_paste(),
                        Keysym::a | Keysym::A | Keysym::BackSpace | Keysym::Delete | Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End if m.ctrl || !matches!(key, Keysym::a | Keysym::A) => field.key(key, m.ctrl, m.shift),
                        _ if !m.ctrl => if let Some(text) = e.utf8.as_deref() { field.insert(text) },
                        _ => {}
                    }
                }
            }
        }
        ctx.redraw();
    }

    fn draw_button(&self, c: &mut Canvas, b: &Button, tall: f32) {
        let p = &self.palette;
        let hovered = self.hover == Some(b.hit);
        let (bg, fg) = match b.style {
            Style::Primary => { let (bg, fg) = p.accent_fill(); (if hovered { bg.layer(fg, 0.1) } else { bg }, fg) }
            Style::On => (p.secondary_container, p.on_secondary_container),
            Style::Raised => (p.surface_container_highest, p.on_surface),
            Style::Quiet => (p.surface_container_highest.with_alpha(if hovered { 1.0 } else { 0.0 }), p.on_surface),
        };
        c.rounded_rect(b.x, b.y, b.w, tall, tall / 2.0, bg);
        let (cx, cy) = (b.x + b.w / 2.0, b.y + tall / 2.0);
        let fg = fg.with_alpha(if b.can { 1.0 } else { 0.35 });
        match b.hit {
            Hit::Undo => c.symbol(Symbol::Undo, cx, cy, 16.0, fg),
            Hit::Redo => c.symbol(Symbol::Redo, cx, cy, 16.0, fg),
            Hit::Find => c.symbol(Symbol::Search, cx, cy, 16.0, fg),
            Hit::Lang => {
                c.text(&self.fonts, b.label, b.x + 13.0, cy, 13.0, Weight::Medium, Align::Start, fg);
                c.symbol(Symbol::ChevronDown, b.x + b.w - 17.0, cy, 11.0, fg);
            }
            _ => { c.text(&self.fonts, b.label, cx, cy, 13.0, Weight::Medium, Align::Center, fg); }
        }
    }
}

impl App for Notepad {
    fn palette_changed(&mut self, palette: AppPalette) { self.palette = palette; }
    fn app_id(&self) -> &'static str { "brackhorn-notepad" }
    fn title(&self) -> String { self.window_title() }
    fn initial_size(&self) -> (u32, u32) { (980, 660) }
    fn initial_size_within(&self, room: Option<(u32, u32)>, _: f32) -> (u32, u32) { let r = room.unwrap_or((980, 660)); (r.0.min(980), r.1.min(660)) }
    fn min_size(&self) -> (u32, u32) { (500, 420) }
    fn tabs(&self) -> Option<(Vec<String>, usize)> { Some((self.docs.iter().map(|d| format!("{}{}", if d.modified { "• " } else { "" }, d.name())).collect(), self.on)) }
    fn tab_icon(&self) -> Option<brackhorn_app::TabIcon> { Some(page) }
    fn tab_step(&mut self, by: isize, ctx: &mut Ctx<Self>) { self.step(by, ctx); }

    fn tab_pressed(&mut self, hit: TabHit, button: u32, ctx: &mut Ctx<Self>) {
        match (hit, button) {
            (TabHit::Tab(i), BTN_LEFT) => self.show(i, ctx),
            (TabHit::Close(i), BTN_LEFT) | (TabHit::Tab(i) | TabHit::Close(i), BTN_MIDDLE) => { self.show(i, ctx); self.attempt(After::CloseTab, ctx); }
            (TabHit::New, BTN_LEFT) => self.add_empty(ctx),
            _ => {}
        }
    }

    fn started(&mut self, ctx: &mut Ctx<Self>) {
        self.take_back(ctx);
        for path in std::mem::take(&mut self.initial) {
            let path = std::path::absolute(&path).unwrap_or(path);
            if path.exists() {
                self.open(path, ctx);
            } else {
                self.add(Doc::new(0, String::new(), Some(path), false, false), ctx);
                self.message = Some(("New file".into(), false));
            }
        }
    }

    fn close_requested(&mut self, ctx: &mut Ctx<Self>) -> bool {
        self.attempt(After::Close, ctx);
        false
    }

    fn draw(&mut self, c: &mut Canvas, ctx: &Ctx<Self>) {
        self.tend_spelling(ctx);
        self.sync(ctx.width);
        let (w, h) = (ctx.width, ctx.height);
        let (scroll, across) = (self.docs[self.on].scroll, self.docs[self.on].across);
        self.set_scroll(scroll, w, h);
        self.set_across(across, w);
        let p = self.palette.clone();
        let fonts = self.fonts.clone();
        let f = &*fonts;
        let (top, line, size, gutter) = (self.top(w), self.line(), self.size(), self.gutter());
        let doc = &self.docs[self.on];
        let face = self.face().clone();
        c.rounded_rect(0.0, 0.0, w, h, 0.0, p.surface);
        if matches!(self.prompt, Prompt::None) { brackhorn_app::text_goes(0.0, top, w - SCROLLBAR, view_h(h, top)); }
        let dark = p.surface.r + p.surface.g + p.surface.b < 1.5;
        let color = |piece: Piece| {
            let (r, g, b) = match (piece, dark) {
                (Piece::Comment, _) => return p.on_surface_variant.with_alpha(0.75),
                (Piece::Word, true) => (0xf0, 0xa3, 0x5e), (Piece::Word, false) => (0xa8, 0x4a, 0x00),
                (Piece::Name | Piece::Number, true) => (0x7f, 0xb4, 0xf0), (Piece::Name | Piece::Number, false) => (0x1b, 0x5a, 0xa6),
                (Piece::Text, true) => (0x9c, 0xcf, 0x7a), (Piece::Text, false) => (0x35, 0x70, 0x1a),
            };
            Color::from_u8(r, g, b)
        };

        // Text. Bars are drawn afterwards and cover partly scrolled rows.
        let selection = doc.buffer.selection();
        let caret_row = self.row_of(doc.buffer.cursor);
        let first = (((doc.scroll - PAD_Y) / line).floor().max(0.0)) as usize;
        let last = ((((doc.scroll + view_h(h, top)) / line).ceil() as usize) + 1).min(doc.rows.len());
        let left = gutter - doc.across;
        let text = &doc.buffer.text;
        let mut number = text[..doc.rows[first.min(doc.rows.len() - 1)].start].matches('\n').count();
        let y_of = |row: usize| top + PAD_Y - doc.scroll + row as f32 * line;
        if self.numbers() && !doc.buffer.has_selection() { c.rounded_rect(0.0, y_of(caret_row), w, line, 0.0, p.surface_container); }
        for row in first..last {
            let r = doc.rows[row].clone();
            let y = y_of(row);
            let mid = y + line / 2.0;
            let x_of = |at: usize| left + self.width_of(&text[r.start..at]);
            let band = |c: &mut Canvas, a: usize, b: usize, color: Color| {
                let (a, b) = (a.clamp(r.start, r.end), b.clamp(r.start, r.end));
                if a < b { let x = x_of(a); c.rounded_rect(x, y, x_of(b) - x, line, 0.0, color); }
            };
            if let Some(find) = &self.find {
                let from = find.found.partition_point(|m| m.end <= r.start);
                for m in find.found[from..].iter().take_while(|m| m.start < r.end) { band(c, m.start, m.end, p.primary_container.with_alpha(0.32)); }
            }
            let current = self.find.as_ref().and_then(|f| f.found.get(f.at)).filter(|m| **m == selection);
            band(c, selection.start, selection.end, if current.is_some() { p.primary_container } else { p.secondary_container });
            // The row in runs of one color each.
            let mut at = r.start;
            let from = doc.pieces.partition_point(|(m, _)| m.end <= r.start);
            let mut runs = Vec::new();
            for (m, piece) in doc.pieces[from..].iter().take_while(|(m, _)| m.start < r.end) {
                let (a, b) = (m.start.max(r.start), m.end.min(r.end));
                if at < a { runs.push((at..a, p.on_surface)); }
                runs.push((a..b, color(*piece)));
                at = b;
            }
            if at < r.end { runs.push((at..r.end, p.on_surface)); }
            let on = if current.is_some() { p.on_primary_container } else { p.on_secondary_container };
            for (run, fg) in runs {
                let (a, b) = (selection.start.clamp(run.start, run.end), selection.end.clamp(run.start, run.end));
                let parts = if a < b { vec![(run.start..a, fg), (a..b, on), (b..run.end, fg)] } else { vec![(run, fg)] };
                for (part, fg) in parts.into_iter().filter(|(part, _)| !part.is_empty()) {
                    let x = x_of(part.start);
                    if x > w { break; }
                    c.text(&face, &display(&text[part]), x, mid, size, Weight::Regular, Align::Start, fg);
                }
            }
            if let Some(spell) = self.spell.as_ref().filter(|_| !doc.is_code()) {
                for word in spell::words(&text[r.clone()]) {
                    let (a, b) = (r.start + word.start, r.start + word.end);
                    // (the one that's being written isn't finished)
                    if b == doc.buffer.cursor || spell.right(&text[a..b]) { continue; }
                    let (mut x, end, base) = (x_of(a), x_of(b), y + line - 4.5);
                    let mut up = false;
                    while x < end { let to = (x + 2.5).min(end); c.line(x, base + if up { 1.3 } else { -1.3 }, to, base + if up { -1.3 } else { 1.3 }, 1.2, p.error); up = !up; x = to; }
                }
            }
            if row == caret_row && matches!(self.prompt, Prompt::None) && !self.find.as_ref().is_some_and(|f| f.typing) {
                c.rounded_rect(left + self.caret_x(doc.buffer.cursor) - 0.75, y + 3.0, 1.5, line - 6.0, 0.0, p.primary);
            }
        }
        if self.numbers() {
            c.rounded_rect(0.0, top, gutter - 8.0, view_h(h, top), 0.0, p.surface);
            if !doc.buffer.has_selection() { c.rounded_rect(0.0, y_of(caret_row), gutter - 8.0, line, 0.0, p.surface_container); }
            for row in first..last {
                // (only where a line begins: what wrapped has no number of its own)
                let begins = row == 0 || text.as_bytes().get(doc.rows[row].start.wrapping_sub(1)) == Some(&b'\n');
                if begins {
                    if row > first { number += 1; }
                    c.text(&self.mono, &(number + 1).to_string(), gutter - 18.0, y_of(row) + line / 2.0, size.min(16.0), Weight::Regular, Align::End, if row == caret_row { p.on_surface } else { p.on_surface_variant.with_alpha(0.7) });
                }
            }
        }
        if let Some((y, thumb)) = self.thumb(w, h) {
            let active = matches!(self.drag, Drag::Scrollbar(_));
            c.rounded_rect(w - 9.0, y + 2.0, 6.0, thumb - 4.0, 3.0, p.on_surface.with_alpha(if active { 0.5 } else { 0.3 }));
        }

        // Toolbar, or the question that replaces it.
        c.rounded_rect(0.0, 0.0, w, top, 0.0, p.surface_container);
        c.rounded_rect(0.0, top - 1.0, w, 1.0, 0.0, p.outline_variant);
        let buttons = self.buttons(w);
        let first_x = buttons.iter().map(|b| b.x).fold(w, f32::min);
        match &self.prompt {
            Prompt::None => {}
            Prompt::SaveAs { field, .. } => field.draw(c, f, &p, 10.0, (first_x - 18.0).max(40.0)),
            Prompt::Unsaved(_) | Prompt::Replace { .. } => {
                let question = if let Prompt::Replace { path, .. } = &self.prompt {
                    format!("Replace {}?", path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned()))
                } else {
                    format!("Save changes to {}?", self.doc_name())
                };
                let question = Canvas::ellipsize(f, &question, 13.0, Weight::Medium, (first_x - 30.0).max(0.0));
                c.text(f, &question, 16.0, 26.0, 13.0, Weight::Medium, Align::Start, p.on_surface);
            }
        }
        for b in &buttons { self.draw_button(c, b, 32.0); }
        if let Some(find) = self.find.as_ref().filter(|_| matches!(self.prompt, Prompt::None)) {
            let hover = match self.hover { Some(Hit::InFind(h)) if h != FindHit::Text => Some(h), _ => None };
            let said = find::count(&find.words.text, find.at, find.found.len(), code::MOST);
            find::draw(c, f, &p, self.find_at(w), &find.words, &said, find.typing, hover);
        }

        // Status bar.
        let status_y = h - STATUS;
        c.rounded_rect(0.0, status_y, w, STATUS, 0.0, p.surface_container);
        let mid = status_y + STATUS / 2.0;
        let before = &text[..doc.buffer.cursor];
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let position = format!("Ln {}, Col {}", before.matches('\n').count() + 1, before[line_start..].chars().count() + 1);
        c.text(f, &position, 18.0, mid, 12.5, Weight::Regular, Align::Start, p.on_surface_variant);
        let count = text.chars().count();
        let count = format!("{count} character{} · {}", if count == 1 { "" } else { "s" }, code::LANGS[doc.lang].name);
        let count_w = c.text(f, &count, w - 18.0, mid, 12.5, Weight::Regular, Align::End, p.on_surface_variant);
        if let Some((message, error)) = &self.message {
            let x = 18.0 + Canvas::text_width(f, &position, 12.5, Weight::Regular) + 20.0;
            let shown = Canvas::ellipsize(f, message, 12.5, Weight::Regular, (w - x - count_w - 38.0).max(0.0));
            c.text(f, &shown, x, mid, 12.5, Weight::Regular, Align::Start, if *error { p.error } else { p.on_surface_variant });
        }

        if let (Some(((x, y, cw, ch), buttons)), Some(i)) = (self.card(w, h), self.left()) {
            c.shadow(x, y, cw, ch, 14.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
            c.rounded_rect(x, y, cw, ch, 14.0, p.surface_container);
            c.rounded_rect_outline(x, y, cw, ch, 14.0, 1.0, p.outline_variant);
            let room = if cw < 500.0 { cw - 40.0 } else { buttons[1].x - x - 34.0 };
            c.text(f, &Canvas::ellipsize(f, &format!("{} is as you left it", self.docs[i].name()), 15.0, Weight::Medium, room), x + 20.0, y + 25.0, 15.0, Weight::Medium, Align::Start, p.on_surface);
            for (n, l) in Canvas::wrap(f, "It wasn't saved when Notepad or the PC stopped. It's here again.", 13.0, Weight::Regular, room, 2).iter().enumerate() {
                c.text(f, l, x + 20.0, y + 46.0 + n as f32 * 17.0, 13.0, Weight::Regular, Align::Start, p.on_surface_variant);
            }
            for b in &buttons { self.draw_button(c, b, 36.0); }
        }
        if let (Some((x, y, iw, ih)), Some(i)) = (self.instead_at(w, h), &self.instead) {
            c.shadow(x, y, iw, ih, 10.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
            c.rounded_rect(x, y, iw, ih, 10.0, p.surface_container);
            c.rounded_rect_outline(x, y, iw, ih, 10.0, 1.0, p.outline_variant);
            let n = i.is.len();
            for k in 0..n.max(1) + 1 {
                let last = k == n.max(1);
                let ry = y + 6.0 + k as f32 * INSTEAD_ROW + if last { 1.0 } else { 0.0 };
                let hit = if last { Hit::Word(n) } else { Hit::Word(k) };
                if last { c.rounded_rect(x + 10.0, ry - 1.0, iw - 20.0, 1.0, 0.0, p.outline_variant); }
                if self.hover == Some(hit) && (last || n > 0) { c.rounded_rect(x + 6.0, ry, iw - 12.0, INSTEAD_ROW, 7.0, p.surface_container_highest); }
                let (words, weight, color) = if last { ("Add to my words", Weight::Regular, p.on_surface) } else if n == 0 { ("Nothing like it", Weight::Regular, p.on_surface_variant) } else { (i.is[k].as_str(), Weight::Medium, p.on_surface) };
                c.text(f, &Canvas::ellipsize(f, words, 14.0, weight, iw - 36.0), x + 18.0, ry + INSTEAD_ROW / 2.0, 14.0, weight, Align::Start, color);
            }
        }
        if self.langs_open && matches!(self.prompt, Prompt::None) {
            let (x, y, lw, lh) = self.langs_at(w);
            c.shadow(x, y, lw, lh, 10.0, 8.0, Color::rgba(0.0, 0.0, 0.0, 1.0));
            c.rounded_rect(x, y, lw, lh, 10.0, p.surface_container);
            c.rounded_rect_outline(x, y, lw, lh, 10.0, 1.0, p.outline_variant);
            let rows = code::LANGS.len().div_ceil(2);
            for (i, l) in code::LANGS.iter().enumerate() {
                let (lx, ly) = (x + 6.0 + (i / rows) as f32 * (lw / 2.0 - 3.0), y + 6.0 + (i % rows) as f32 * 28.0);
                let chosen = i == doc.lang;
                if chosen { c.rounded_rect(lx, ly, lw / 2.0 - 9.0, 28.0, 7.0, p.secondary_container); } else if self.hover == Some(Hit::Pick(i)) { c.rounded_rect(lx, ly, lw / 2.0 - 9.0, 28.0, 7.0, p.surface_container_highest); }
                c.text(f, l.name, lx + 12.0, ly + 14.0, 13.0, if chosen { Weight::Medium } else { Weight::Regular }, Align::Start, if chosen { p.on_secondary_container } else { p.on_surface });
            }
        }
    }

    fn key(&mut self, e: &KeyEvent, ctx: &mut Ctx<Self>) {
        if !matches!(self.prompt, Prompt::None) { return self.prompt_key(e, ctx); }
        let (ctrl, shift) = (ctx.modifiers.ctrl, ctx.modifiers.shift);
        if self.instead.take().is_some() { ctx.redraw(); if e.keysym == Keysym::Escape { return; } }
        if self.langs_open && e.keysym == Keysym::Escape { self.langs_open = false; return ctx.redraw(); }
        match e.keysym {
            Keysym::f | Keysym::F if ctrl => return self.open_find(ctx),
            Keysym::Tab | Keysym::Page_Down if ctrl => return self.step(1, ctx),
            Keysym::ISO_Left_Tab | Keysym::Page_Up if ctrl => return self.step(-1, ctx),
            Keysym::n | Keysym::N | Keysym::t | Keysym::T if ctrl => return self.add_empty(ctx),
            Keysym::w | Keysym::W if ctrl => return self.attempt(After::CloseTab, ctx),
            Keysym::o | Keysym::O if ctrl => return self.pick_open(ctx),
            Keysym::s | Keysym::S if ctrl && shift => return self.begin_save_as(After::Stay, ctx),
            Keysym::s | Keysym::S if ctrl => return self.save(After::Stay, ctx),
            _ => {}
        }
        if self.find.as_ref().is_some_and(|f| f.typing) { return self.find_key(e, ctx); }
        match e.keysym {
            Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down | Keysym::Home | Keysym::End | Keysym::Page_Up | Keysym::Page_Down => self.move_caret(e.keysym, ctrl, shift, ctx),
            Keysym::BackSpace => { self.docs[self.on].buffer.backspace(ctrl); self.changed(ctx); }
            Keysym::Delete => { self.docs[self.on].buffer.delete_forward(ctrl); self.changed(ctx); }
            Keysym::Return | Keysym::KP_Enter if !ctrl => {
                // In code a new line begins under the one before it.
                let b = &self.docs[self.on].buffer;
                let from = b.selection().start;
                let start = b.text[..from].rfind('\n').map_or(0, |i| i + 1);
                let room: String = if self.docs[self.on].is_code() { b.text[start..from].chars().take_while(|c| matches!(c, ' ' | '\t')).collect() } else { String::new() };
                self.docs[self.on].buffer.replace_selection(&format!("\n{room}"), Kind::Other);
                self.changed(ctx);
            }
            Keysym::Tab if !ctrl => { self.docs[self.on].buffer.replace_selection("\t", Kind::Other); self.changed(ctx); }
            Keysym::Escape if self.find.is_some() => { self.find = None; ctx.redraw(); }
            Keysym::F3 => self.show_found(if shift { -1 } else { 1 }, ctx),
            Keysym::a | Keysym::A if ctrl => { let b = &mut self.docs[self.on].buffer; b.select(0..b.text.len()); ctx.redraw(); }
            Keysym::c | Keysym::C if ctrl => if self.docs[self.on].buffer.has_selection() { ctx.copy_text(self.docs[self.on].buffer.selected().to_string()) },
            Keysym::x | Keysym::X if ctrl => if self.docs[self.on].buffer.has_selection() {
                ctx.copy_text(self.docs[self.on].buffer.selected().to_string());
                self.docs[self.on].buffer.replace_selection("", Kind::Other);
                self.changed(ctx);
            },
            Keysym::v | Keysym::V if ctrl => ctx.request_paste(),
            Keysym::z | Keysym::Z if ctrl => {
                let done = if shift { self.docs[self.on].buffer.redo() } else { self.docs[self.on].buffer.undo() };
                if done { self.changed(ctx); }
            }
            Keysym::y | Keysym::Y if ctrl => if self.docs[self.on].buffer.redo() { self.changed(ctx) },
            _ if ctrl || ctx.modifiers.alt => {}
            _ => if let Some(text) = e.utf8.as_deref() && !text.is_empty() && !text.chars().any(char::is_control) {
                self.docs[self.on].buffer.replace_selection(text, Kind::Typing);
                self.changed(ctx);
            },
        }
    }

    fn pointer(&mut self, ev: Pointer, ctx: &mut Ctx<Self>) {
        let (w, h) = (ctx.width, ctx.height);
        match ev {
            Pointer::Motion { x, y } => match self.drag {
                Drag::Select => {
                    let to = self.pointer_pos(x, y, w);
                    self.docs[self.on].buffer.set_cursor(to, true);
                    self.reveal(ctx);
                }
                Drag::Scrollbar(grab) => {
                    self.drag_scrollbar(y, grab, w, h);
                    ctx.redraw();
                }
                Drag::None => {
                    let hover = self.hit(x, y, w, h);
                    if hover != self.hover {
                        self.hover = hover;
                        ctx.redraw();
                    }
                }
            },
            Pointer::Leave => {
                self.hover = None;
                ctx.redraw();
            }
            Pointer::Press { x, y, button: BTN_LEFT } => {
                let hit = self.hit(x, y, w, h);
                if let Some(hit) = hit { return self.activate(hit, ctx); }
                if self.instead.take().is_some() { return ctx.redraw(); }
                if self.langs_open { self.langs_open = false; return ctx.redraw(); }
                if y < self.top(w) || self.card(w, h).is_some_and(|((cx, cy, cw, ch), _)| x >= cx && x < cx + cw && y >= cy && y < cy + ch) { return; }
                if let Some(f) = &mut self.find { f.typing = false; }
                if !matches!(self.prompt, Prompt::None) || y >= h - STATUS { return; }
                self.sync(w);
                if x >= w - SCROLLBAR && let Some((thumb_y, thumb)) = self.thumb(w, h) {
                    let grab = if (thumb_y..thumb_y + thumb).contains(&y) { y - thumb_y } else { thumb / 2.0 };
                    self.drag = Drag::Scrollbar(grab);
                    self.drag_scrollbar(y, grab, w, h);
                    ctx.redraw();
                    return;
                }
                let pos = self.pointer_pos(x, y, w);
                let double = self.last_click.is_some_and(|(at, last)| last == pos && at.elapsed() < Duration::from_millis(400));
                self.docs[self.on].desired_x = None;
                if double {
                    let b = &mut self.docs[self.on].buffer;
                    b.select(buffer::word_at(&b.text, pos));
                    self.last_click = None;
                } else {
                    self.docs[self.on].buffer.set_cursor(pos, ctx.modifiers.shift);
                    self.drag = Drag::Select;
                    self.last_click = Some((Instant::now(), pos));
                }
                ctx.redraw();
            }
            Pointer::Press { x, y, button: BTN_RIGHT } => {
                self.instead = None;
                ctx.redraw();
                if self.hit(x, y, w, h).is_some() || y < self.top(w) || y >= h - STATUS || !matches!(self.prompt, Prompt::None) { return; }
                self.sync(w);
                let pos = self.pointer_pos(x, y, w);
                let Some(word) = self.wrong_word(pos) else { return };
                let is = self.spell.as_ref().map(|s| s.instead(&self.docs[self.on].buffer.text[word.clone()])).unwrap_or_default();
                let row = self.row_of(word.start);
                let below = self.top(w) + PAD_Y - self.docs[self.on].scroll + (row + 1) as f32 * self.line();
                let left = self.gutter() - self.docs[self.on].across + self.caret_x(word.start);
                self.docs[self.on].buffer.select(word.clone());
                self.instead = Some(Instead { word, is, x: left, y: below });
            }
            Pointer::Release { .. } => {
                self.drag = Drag::None;
                ctx.redraw();
            }
            Pointer::Scroll { dx, dy, discrete, .. } => {
                let delta = if discrete != 0 { discrete as f32 * self.line() * 3.0 } else { dy };
                self.instead = None;
                self.sync(w);
                let (down, along) = if ctx.modifiers.shift { (0.0, delta) } else { (delta, dx) };
                self.set_scroll(self.docs[self.on].scroll + down, w, h);
                self.set_across(self.docs[self.on].across + along, w);
                ctx.redraw();
            }
            _ => {}
        }
    }

    fn paste(&mut self, text: String, ctx: &mut Ctx<Self>) {
        if let Prompt::SaveAs { field, .. } = &mut self.prompt {
            field.insert(&text);
            ctx.redraw();
        } else if let Some(f) = self.find.as_mut().filter(|f| f.typing) {
            f.words.insert(&text);
            self.look_again(true, ctx);
        } else if matches!(self.prompt, Prompt::None) {
            self.docs[self.on].buffer.replace_selection(&buffer::clean_paste(&text), Kind::Other);
            self.changed(ctx);
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    // (as the administrator, once the desktop has the password: only this, and no window)
    if args.first().is_some_and(|a| a == FOR_THE_SYSTEM) {
        let mut data = Vec::new();
        let done = std::io::Read::read_to_end(&mut std::io::stdin(), &mut data).map_err(|e| e.to_string())
            .and_then(|_| drafts::save_for_the_system(Path::new(args.get(1).ok_or("It needs a file")?), &data));
        if let Err(why) = done { eprintln!("{why}"); std::process::exit(1); }
        return;
    }
    brackhorn_app::run(Notepad::new(args.into_iter().map(PathBuf::from).collect()));
}
