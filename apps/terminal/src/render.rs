//! CPU rendering of the terminal grid into an ARGB8888 buffer.

use std::collections::HashMap;

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use alacritty_terminal::{
    term::{
        Term,
        cell::Flags,
        color::Colors,
    },
    vte::ansi::{Color, CursorShape, NamedColor, Rgb},
};

use brackhorn_ui::glyph::Hinter;

use crate::{
    PAD_X, PAD_Y,
    colors::{Palette, mix},
    text::Link,
};
use alacritty_terminal::term::search::Match;

/// A line is this much of the letters' own size, so there's room between lines.
const LEADING: f32 = 1.6;

/// What's marked in the text.
#[derive(Default)]
pub struct Marks<'a> {
    pub links: &'a [Link],
    pub found: &'a [Match],
    /// The one of `found` that up and down are at.
    pub at: Option<&'a Match>,
}

static REGULAR: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Bold.ttf");

struct Glyph {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    coverage: Vec<u8>,
}

pub struct Renderer {
    regular: FontRef<'static>,
    bold: FontRef<'static>,
    /// Regular, then bold.
    hinters: [Hinter; 2],
    size: f32,
    scale: f32,
    cell_w: f32,
    cell_h: f32,
    ascent: f32,
    cache: HashMap<(char, bool), Option<Glyph>>,
}

impl Renderer {
    pub fn new(size: f32) -> Renderer {
        let regular = FontRef::try_from_slice(REGULAR).expect("embedded font");
        let bold = FontRef::try_from_slice(BOLD).expect("embedded font");
        let mut r = Renderer {
            regular,
            bold,
            hinters: [Hinter::new(REGULAR, 0), Hinter::new(BOLD, 0)],
            size,
            scale: 1.0,
            cell_w: 0.0,
            cell_h: 0.0,
            ascent: 0.0,
            cache: HashMap::new(),
        };
        r.set_scale(1.0);
        r
    }

    pub fn set_size(&mut self, size: f32) {
        self.size = size;
        self.set_scale(self.scale);
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.scale = scale;
        let px = self.size * scale;
        let f = self.regular.as_scaled(PxScale::from(px));
        // Snap cells to whole device pixels so the grid stays crisp.
        self.cell_w = f.h_advance(self.regular.glyph_id('M')).round();
        self.cell_h = (self.size * LEADING * scale).round().max(1.0);
        self.ascent = ((self.cell_h - (f.ascent() - f.descent())) / 2.0 + f.ascent()).round();
        self.cache.clear();
    }

    /// Cell size in logical pixels.
    pub fn cell_size_logical(&self) -> (f32, f32) {
        (self.cell_w / self.scale, self.cell_h / self.scale)
    }

    fn glyph(&mut self, c: char, bold: bool) -> Option<&Glyph> {
        let px = self.size * self.scale;
        let ascent = self.ascent;
        let font = if bold { &self.bold } else { &self.regular };
        let hinter = &mut self.hinters[bold as usize];
        self.cache
            .entry((c, bold))
            .or_insert_with(|| {
                let id = font.glyph_id(c);
                if id.0 == 0 && c != ' ' {
                    // Fall back to the other weight before giving up.
                    return None;
                }
                if let Some(mask) = hinter.rasterize(id.0, brackhorn_ui::glyph::em_size(font, px), 0.0) {
                    return Some(Glyph {
                        left: mask.left,
                        top: mask.top + ascent as i32,
                        width: mask.width,
                        height: mask.height,
                        coverage: mask.coverage,
                    });
                }
                let glyph = id.with_scale_and_position(PxScale::from(px), point(0.0, ascent));
                let outlined = font.outline_glyph(glyph)?;
                let b = outlined.px_bounds();
                let (w, h) = (b.width().ceil() as u32, b.height().ceil() as u32);
                let mut coverage = vec![0u8; (w * h) as usize];
                outlined.draw(|x, y, c| {
                    if x < w && y < h {
                        coverage[(y * w + x) as usize] = (c.clamp(0.0, 1.0) * 255.0) as u8;
                    }
                });
                Some(Glyph {
                    left: b.min.x.floor() as i32,
                    top: b.min.y.floor() as i32,
                    width: w,
                    height: h,
                    coverage,
                })
            })
            .as_ref()
    }

    #[allow(clippy::too_many_arguments)]
    /// Draws one part with its corner at `corner`, in pixels. `lit` is false while a blinking cursor is away.
    pub fn draw<T: alacritty_terminal::event::EventListener>(&mut self, buf: &mut [u8], pw: u32, ph: u32, corner: (i32, i32), scale: f32, term: &Term<T>, palette: &Palette, focused: bool, lit: bool, marks: &Marks) {
        if (scale - self.scale).abs() > f32::EPSILON {
            self.set_scale(scale);
        }
        let content = term.renderable_content();
        let colors = content.colors;
        let (left, top) = (corner.0 + (PAD_X as f32 * scale) as i32, corner.1 + (PAD_Y as f32 * scale) as i32);
        let ascent = self.ascent as i32;
        let (cw, ch) = (self.cell_w as i32, self.cell_h as i32);
        let offset = content.display_offset as i32;
        let selection = content.selection;
        let cursor = content.cursor;

        let resolve = |c: Color, bold: bool| -> Rgb {
            match c {
                Color::Spec(rgb) => rgb,
                Color::Indexed(i) => {
                    let i = if bold && i < 8 { i + 8 } else { i };
                    colors[i as usize].unwrap_or_else(|| palette.indexed(i))
                }
                Color::Named(n) => named(n, colors, palette, bold),
            }
        };

        let mut glyphs: Vec<(i32, i32, char, bool, Rgb)> = Vec::new();
        for indexed in content.display_iter {
            let cell = &indexed.cell;
            let line = indexed.point.line.0 + offset;
            let col = indexed.point.column.0 as i32;
            let x = left + col * cw;
            let y = top + line * ch;
            if cell.flags.contains(Flags::WIDE_CHAR_SPACER) {
                continue;
            }
            let bold = cell.flags.contains(Flags::BOLD);
            let mut fg = resolve(cell.fg, bold);
            let mut bg = resolve(cell.bg, false);
            if cell.flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            if cell.flags.contains(Flags::DIM) {
                fg = mix(fg, bg, 0.4);
            }
            let selected = selection.is_some_and(|s| s.contains(indexed.point));
            let link = cell.hyperlink().is_some() || marks.links.iter().any(|l| l.at.contains(&indexed.point));
            if link {
                fg = palette.cursor;
            }
            if marks.at.is_some_and(|m| m.contains(&indexed.point)) {
                (bg, fg) = (palette.selection, palette.on_selection);
            } else if marks.found.iter().any(|m| m.contains(&indexed.point)) {
                bg = mix(palette.background, palette.selection, 0.35);
            }
            if selected {
                bg = palette.selection;
                fg = palette.on_selection;
            }
            let width = if cell.flags.contains(Flags::WIDE_CHAR) { cw * 2 } else { cw };
            if bg != palette.background || selected {
                rect(buf, pw, ph, x, y, width, ch, bg);
            }
            if link || cell.flags.contains(Flags::UNDERLINE) || cell.flags.contains(Flags::DOUBLE_UNDERLINE) {
                rect(buf, pw, ph, x, y + ascent + (2.0 * scale) as i32, width, scale.ceil() as i32, fg);
            }
            if cell.flags.contains(Flags::STRIKEOUT) {
                rect(buf, pw, ph, x, y + ch / 2, width, scale.ceil() as i32, fg);
            }
            if cell.c != ' ' && cell.c != '\t' && !cell.flags.contains(Flags::HIDDEN) {
                glyphs.push((x, y, cell.c, bold, fg));
            }
        }

        // Cursor.
        let cline = cursor.point.line.0 + offset;
        if cline >= 0 && lit && cursor.shape != CursorShape::Hidden {
            let x = left + cursor.point.column.0 as i32 * cw;
            let y = top + cline * ch;
            let thick = (1.5 * scale).round().max(1.0) as i32;
            if !focused && cursor.shape == CursorShape::Beam {
                rect(buf, pw, ph, x, y + ch / 8, thick, ch * 3 / 4, mix(palette.foreground, palette.background, 0.5));
            } else if !focused {
                outline(buf, pw, ph, x, y, cw, ch, thick / 2 + 1, palette.cursor);
            } else {
                match cursor.shape {
                    CursorShape::Beam => rect(buf, pw, ph, x, y + ch / 8, thick, ch * 3 / 4, palette.foreground),
                    CursorShape::Underline => rect(buf, pw, ph, x, y + ch - thick, cw, thick, palette.cursor),
                    CursorShape::HollowBlock => outline(buf, pw, ph, x, y, cw, ch, thick / 2 + 1, palette.cursor),
                    _ => {
                        rect(buf, pw, ph, x, y, cw, ch, palette.cursor);
                        // Draw the glyph under a block cursor in the background colour.
                        for g in glyphs.iter_mut() {
                            if g.0 == x && g.1 == y {
                                g.4 = palette.background;
                            }
                        }
                    }
                }
            }
        }

        for (x, y, c, bold, color) in glyphs {
            if block_element(buf, pw, ph, x, y, cw, ch, c, color) || box_line(buf, pw, ph, x, y, cw, ch, c, color) {
                continue;
            }
            let glyph = if self.glyph(c, bold).is_some() {
                self.glyph(c, bold)
            } else {
                self.glyph(c, !bold)
            };
            if let Some(g) = glyph {
                blit(buf, pw, ph, x + g.left, y + g.top, g, color);
            }
        }
    }
}

fn named(n: NamedColor, colors: &Colors, palette: &Palette, bold: bool) -> Rgb {
    let idx = n as usize;
    if let Some(c) = colors[idx] {
        return c;
    }
    match n {
        NamedColor::Foreground | NamedColor::BrightForeground => palette.foreground,
        NamedColor::Background => palette.background,
        NamedColor::Cursor => palette.cursor,
        NamedColor::DimForeground => mix(palette.foreground, palette.background, 0.4),
        _ if idx < 16 => palette.ansi[if bold && idx < 8 { idx + 8 } else { idx }],
        _ if (NamedColor::DimBlack as usize..=NamedColor::DimWhite as usize).contains(&idx) => {
            let base = idx - NamedColor::DimBlack as usize;
            mix(palette.ansi[base], palette.background, 0.35)
        }
        _ => palette.foreground,
    }
}

/// `alpha` is how solid it is, out of 255.
pub fn fill(buf: &mut [u8], c: Rgb, alpha: u8) {
    let of = |v: u8| (v as u32 * alpha as u32 / 255) as u8;
    let px = [of(c.b), of(c.g), of(c.r), alpha];
    for chunk in buf.chunks_exact_mut(4) {
        chunk.copy_from_slice(&px);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn rect(buf: &mut [u8], pw: u32, ph: u32, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x + w).min(pw as i32), (y + h).min(ph as i32));
    let px = [c.b, c.g, c.r, 0xff];
    for yy in y0..y1 {
        let row = (yy as u32 * pw) as usize * 4;
        for xx in x0..x1 {
            let i = row + xx as usize * 4;
            buf[i..i + 4].copy_from_slice(&px);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn outline(buf: &mut [u8], pw: u32, ph: u32, x: i32, y: i32, w: i32, h: i32, t: i32, c: Rgb) {
    rect(buf, pw, ph, x, y, w, t, c);
    rect(buf, pw, ph, x, y + h - t, w, t, c);
    rect(buf, pw, ph, x, y, t, h, c);
    rect(buf, pw, ph, x + w - t, y, t, h, c);
}

/// Draws U+2580..=U+259F from the cell grid rather than the font. Font outlines
/// don't land on whole pixels, which leaves faint lines between adjoining blocks.
#[allow(clippy::too_many_arguments)]
fn block_element(buf: &mut [u8], pw: u32, ph: u32, x: i32, y: i32, w: i32, h: i32, c: char, color: Rgb) -> bool {
    const UL: u8 = 1;
    const UR: u8 = 2;
    const LL: u8 = 4;
    const LR: u8 = 8;
    let code = c as u32;
    if !(0x2580..=0x259F).contains(&code) {
        return false;
    }
    // Rectangle edges in eighths of the cell.
    let mut fill = |left: i32, top: i32, right: i32, bottom: i32| {
        let (x0, x1) = ((w * left + 4) / 8, (w * right + 4) / 8);
        let (y0, y1) = ((h * top + 4) / 8, (h * bottom + 4) / 8);
        rect(buf, pw, ph, x + x0, y + y0, x1 - x0, y1 - y0, color);
    };
    match code {
        0x2580 => fill(0, 0, 8, 4),
        0x2581..=0x2588 => fill(0, 8 - (code - 0x2580) as i32, 8, 8),
        0x2589..=0x258F => fill(0, 0, (0x2590 - code) as i32, 8),
        0x2590 => fill(4, 0, 8, 8),
        0x2591..=0x2593 => shade(buf, pw, ph, x, y, w, h, color, (code - 0x2590) * 64),
        0x2594 => fill(0, 0, 8, 1),
        0x2595 => fill(7, 0, 8, 8),
        _ => {
            let quadrants = [LL, LR, UL, UL | LL | LR, UL | LR, UL | UR | LL, UL | UR | LR, UR, UR | LL, UR | LL | LR];
            let set = quadrants[(code - 0x2596) as usize];
            if set & UL != 0 { fill(0, 0, 4, 4); }
            if set & UR != 0 { fill(4, 0, 8, 4); }
            if set & LL != 0 { fill(0, 4, 4, 8); }
            if set & LR != 0 { fill(4, 4, 8, 8); }
        }
    }
    true
}

/// Draws the lines tables and frames are made of from the cell grid, so they meet from line to line. The rarer mixed ones come from the font.
#[allow(clippy::too_many_arguments)]
fn box_line(buf: &mut [u8], pw: u32, ph: u32, x: i32, y: i32, w: i32, h: i32, c: char, color: Rgb) -> bool {
    const L: u8 = 1;
    const R: u8 = 2;
    const U: u8 = 4;
    const D: u8 = 8;
    const ARMS: [u8; 11] = [L | R, U | D, R | D, L | D, R | U, L | U, U | D | R, U | D | L, L | R | D, L | R | U, L | R | U | D];
    let find = |set: &str| set.chars().position(|s| s == c);
    let thin = (h / 16).max(1);
    let (arms, thick, twice) = if let Some(i) = find("─│┌┐└┘├┤┬┴┼╭╮╰╯") {
        (ARMS.get(i).copied().unwrap_or_else(|| ARMS[i - 9]), thin, false)
    } else if let Some(i) = find("━┃┏┓┗┛┣┫┳┻╋") {
        (ARMS[i], thin * 2 + 1, false)
    } else if let Some(i) = find("═║╔╗╚╝╠╣╦╩╬") {
        (ARMS[i], thin, true)
    } else {
        return false;
    };
    let (cx, cy) = (x + (w - thick) / 2, y + (h - thick) / 2);
    if let Some(i) = find("╭╮╰╯") {
        // A quarter of a circle, then straight to the edge above or below.
        let r = w as f32 / 2.0;
        let (mx, my) = (cx as f32 + thick as f32 / 2.0, cy as f32 + thick as f32 / 2.0);
        let (ox, oy) = (if i % 2 == 0 { mx + r } else { mx - r }, if i < 2 { my + r } else { my - r });
        for yy in y..y + h {
            for xx in x..x + w {
                let (dx, dy) = (xx as f32 + 0.5 - ox, yy as f32 + 0.5 - oy);
                if (dx < 0.0) != (i % 2 == 0) || (dy < 0.0) != (i < 2) { continue; }
                let a = (thick as f32 / 2.0 + 0.5 - (dx.hypot(dy) - r).abs()).clamp(0.0, 1.0);
                if a > 0.0 { shade(buf, pw, ph, xx, yy, 1, 1, color, (a * 256.0) as u32); }
            }
        }
        let bend = oy.round() as i32;
        if i < 2 { rect(buf, pw, ph, cx, bend, thick, y + h - bend, color); } else { rect(buf, pw, ph, cx, y, thick, bend - y, color); }
        return true;
    }
    let apart = if twice { thin + 1 } else { 0 };
    for off in if twice { vec![-apart, apart] } else { vec![0] } {
        let (x0, x1) = (if arms & L != 0 { x } else { cx - apart }, if arms & R != 0 { x + w } else { cx + thick + apart });
        let (y0, y1) = (if arms & U != 0 { y } else { cy - apart }, if arms & D != 0 { y + h } else { cy + thick + apart });
        if arms & (L | R) != 0 { rect(buf, pw, ph, x0, cy + off, x1 - x0, thick, color); }
        if arms & (U | D) != 0 { rect(buf, pw, ph, cx + off, y0, thick, y1 - y0, color); }
    }
    true
}

/// Blends `c` over a rectangle; `alpha` is out of 256.
#[allow(clippy::too_many_arguments)]
fn shade(buf: &mut [u8], pw: u32, ph: u32, x: i32, y: i32, w: i32, h: i32, c: Rgb, alpha: u32) {
    for yy in y.max(0)..(y + h).min(ph as i32) {
        for xx in x.max(0)..(x + w).min(pw as i32) {
            let i = ((yy as u32 * pw + xx as u32) * 4) as usize;
            for (offset, src) in [c.b, c.g, c.r].into_iter().enumerate() {
                buf[i + offset] = ((src as u32 * alpha + buf[i + offset] as u32 * (256 - alpha)) / 256) as u8;
            }
            buf[i + 3] = ((255 * alpha + buf[i + 3] as u32 * (256 - alpha)) / 256) as u8;
        }
    }
}

fn blit(buf: &mut [u8], pw: u32, ph: u32, x: i32, y: i32, g: &Glyph, c: Rgb) {
    for gy in 0..g.height as i32 {
        let yy = y + gy;
        if yy < 0 || yy >= ph as i32 {
            continue;
        }
        for gx in 0..g.width as i32 {
            let xx = x + gx;
            if xx < 0 || xx >= pw as i32 {
                continue;
            }
            let a = g.coverage[(gy as u32 * g.width + gx as u32) as usize] as u32;
            if a == 0 {
                continue;
            }
            let i = ((yy as u32 * pw + xx as u32) * 4) as usize;
            let blend = |dst: u8, src: u8| ((src as u32 * a + dst as u32 * (255 - a)) / 255) as u8;
            buf[i] = blend(buf[i], c.b);
            buf[i + 1] = blend(buf[i + 1], c.g);
            buf[i + 2] = blend(buf[i + 2], c.r);
            // (where what's behind shows, a letter is as solid as ever)
            buf[i + 3] = blend(buf[i + 3], 255);
        }
    }
}

#[cfg(test)]
mod tests {
    use alacritty_terminal::{
        event::VoidListener,
        term::{Config, Term},
        vte::ansi::Processor,
    };

    use super::*;
    use crate::GridSize;

    /// A picture made of solid blocks: the cells must touch with no seam between them.
    #[test]
    fn block_elements_tile_without_seams() {
        for scale in [1u32, 2, 3] {
            let mut renderer = Renderer::new(crate::FONT_SIZE);
            renderer.set_scale(scale as f32);
            let mut term = Term::new(Config::default(), &GridSize { cols: 20, lines: 5 }, VoidListener);
            let mut parser: Processor = Processor::new();
            parser.advance(&mut term, "\x1b[38;2;215;119;87m ▐▛███▜▌\r\n▝▜█████▛▘\r\n  ▘▘ ▝▝\r\n".as_bytes());

            let (cw, ch) = (renderer.cell_w as u32, renderer.cell_h as u32);
            let (left, top) = (crate::PAD_X * scale, crate::PAD_Y * scale);
            let (pw, ph) = (left * 2 + cw * 20, top * 2 + ch * 5);
            let mut buf = vec![0u8; (pw * ph * 4) as usize];
            let palette = Palette::load();
            fill(&mut buf, palette.background, 255);
            renderer.draw(&mut buf, pw, ph, (0, 0), scale as f32, &term, &palette, true, true, &Marks::default());

            if let Some(dir) = std::env::var_os("BRACKHORN_TERMINAL_TEST_DUMP") {
                let mut ppm = format!("P6\n{pw} {ph}\n255\n").into_bytes();
                for px in buf.chunks_exact(4) {
                    ppm.extend_from_slice(&[px[2], px[1], px[0]]);
                }
                std::fs::write(std::path::Path::new(&dir).join(format!("logo-{scale}x.ppm")), ppm).unwrap();
            }

            // Columns 3..=5 of rows 0..=1 are all full blocks.
            let mut wrong = 0;
            for y in top..top + ch * 2 {
                for x in left + cw * 3..left + cw * 6 {
                    let i = ((y * pw + x) * 4) as usize;
                    if buf[i..i + 3] != [87, 119, 215] {
                        wrong += 1;
                    }
                }
            }
            assert_eq!(wrong, 0, "{wrong} seam pixels at scale {scale}");
        }
    }

    /// A frame drawn with lines has no gaps from one line to the next, square or round.
    #[test]
    fn frames_meet() {
        for (scale, frame) in [(1u32, "┌─┐\r\n│ │\r\n└─┘"), (2, "╭─╮\r\n│ │\r\n╰─╯"), (1, "┏━┓\r\n┃ ┃\r\n┗━┛")] {
            let mut renderer = Renderer::new(crate::FONT_SIZE);
            renderer.set_scale(scale as f32);
            let mut term = Term::new(Config::default(), &GridSize { cols: 20, lines: 5 }, VoidListener);
            let mut parser: Processor = Processor::new();
            parser.advance(&mut term, format!("\x1b[38;2;255;255;255m{frame}").as_bytes());
            let (cw, ch) = (renderer.cell_w as u32, renderer.cell_h as u32);
            let (left, top) = (crate::PAD_X * scale, crate::PAD_Y * scale);
            let (pw, ph) = (left * 2 + cw * 20, top * 2 + ch * 5);
            let mut buf = vec![0u8; (pw * ph * 4) as usize];
            renderer.draw(&mut buf, pw, ph, (0, 0), scale as f32, &term, &Palette::load(), true, true, &Marks::default());
            for y in top + ch / 2 + cw..top + ch * 2 + ch / 2 - cw {
                let lit = (left..left + cw).any(|x| buf[((y * pw + x) * 4) as usize] > 200);
                assert!(lit, "a gap at {y} of {frame:?}");
            }
        }
    }

    /// See-through is only for the empty room: letters stay solid, and no color is brighter than its alpha allows.
    #[test]
    fn letters_stay_solid_on_a_see_through_page() {
        let mut renderer = Renderer::new(crate::FONT_SIZE);
        let mut term = Term::new(Config::default(), &GridSize { cols: 20, lines: 2 }, VoidListener);
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, "██ M".as_bytes());
        let (pw, ph) = (crate::PAD_X * 2 + renderer.cell_w as u32 * 20, crate::PAD_Y * 2 + renderer.cell_h as u32 * 2);
        let mut buf = vec![0u8; (pw * ph * 4) as usize];
        let palette = Palette::look(2);
        fill(&mut buf, palette.background, 128);
        renderer.draw(&mut buf, pw, ph, (0, 0), 1.0, &term, &palette, true, false, &Marks::default());
        assert_eq!(buf[3], 128);
        let block = ((crate::PAD_Y + 5) * pw + crate::PAD_X + 5) as usize * 4;
        assert_eq!(buf[block + 3], 255);
        assert!(buf.chunks_exact(4).all(|p| p[..3].iter().all(|v| *v <= p[3])));
    }
}
