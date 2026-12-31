//! A picture of a page that's longer than its window: it's scrolled bit by bit, pictured each time, and put together where the pictures overlap.

use image::RgbaImage;

/// It stops after this many pictures, or this many rows.
pub const MOST: usize = 60;
const TALLEST: u32 = 40_000;

/// A row of the picture as one number, so rows can be told apart quickly.
fn rows(img: &RgbaImage) -> Vec<u64> {
    let stride = img.width() as usize * 4;
    // (the right edge is left out: a scrollbar moves there)
    let upto = stride - (stride / 24).next_multiple_of(4).min(96).min(stride - 4);
    img.as_raw().chunks_exact(stride).map(|r| r[..upto].iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))).collect()
}

/// How far the page moved between two pictures of it: rows at the top and bottom that stay where they are, and the way in between.
/// None when nothing moved or the pictures don't fit each other.
fn moved(a: &[u64], b: &[u64]) -> Option<(usize, usize, usize)> {
    let n = a.len().min(b.len());
    let top = (0..n).take_while(|i| a[*i] == b[*i]).count();
    if top == n { return None; }
    let bottom = (0..n - top).take_while(|i| a[n - 1 - i] == b[n - 1 - i]).count();
    // What's there on every row, like an empty background, says nothing about how far it moved.
    let mut seen = std::collections::HashMap::new();
    for h in &a[..n] { *seen.entry(*h).or_insert(0usize) += 1; }
    let tells = |h: u64| seen.get(&h).is_none_or(|c| *c < 12);
    let mid = n - top - bottom;
    let mut best: Option<(usize, usize)> = None;
    for by in 1..mid.saturating_sub(3) {
        let (mut same, mut all) = (0usize, 0usize);
        for y in top..n - bottom - by {
            if !tells(b[y]) && !tells(a[y + by]) { continue; }
            all += 1;
            same += usize::from(a[y + by] == b[y]);
        }
        if all >= 4 && same * 10 >= all * 8 && best.is_none_or(|(s, _)| same > s) { best = Some((same, by)); }
    }
    best.map(|(_, by)| (top, bottom, by))
}

pub fn same(a: &RgbaImage, b: &RgbaImage) -> bool { a.dimensions() == b.dimensions() && rows(a) == rows(b) }

/// One picture of them all.
pub fn join(all: &[RgbaImage]) -> Option<RgbaImage> {
    let first = all.first()?;
    let (w, h) = first.dimensions();
    let stride = w as usize * 4;
    let mut out: Vec<u8> = first.as_raw().clone();
    let mut last = rows(first);
    let mut foot = 0usize;
    for img in &all[1..] {
        if img.dimensions() != (w, h) { break; }
        let now = rows(img);
        let Some((top, bottom, by)) = moved(&last, &now) else { if last == now { continue; } else { break; } };
        // The part at the bottom that stays goes on at the end again.
        let keep = out.len() - bottom.max(foot) * stride;
        out.truncate(keep);
        let raw = img.as_raw();
        let end = h as usize - bottom;
        let from = (end - by).max(top) - bottom.max(foot).saturating_sub(bottom);
        out.extend_from_slice(&raw[from * stride..]);
        foot = bottom;
        last = now;
        if out.len() / stride > TALLEST as usize { break; }
    }
    let tall = (out.len() / stride) as u32;
    RgbaImage::from_raw(w, tall, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    /// A page where every row is different, but for empty ones.
    fn page(tall: u32) -> RgbaImage { RgbaImage::from_fn(40, tall, |x, y| if y % 7 < 3 { Rgba([250, 250, 250, 255]) } else { Rgba([(y * 13 % 251) as u8, (y / 3 % 256) as u8, (x * 5) as u8, 255]) }) }

    fn view(page: &RgbaImage, at: u32, head: u32, foot: u32) -> RgbaImage {
        RgbaImage::from_fn(40, 100, |x, y| if y < head { Rgba([1, 2, y as u8, 255]) } else if y >= 100 - foot { Rgba([9, 8, y as u8, 255]) } else { *page.get_pixel(x, at + y - head) })
    }

    #[test]
    fn a_long_page_is_whole_again() {
        let p = page(400);
        for (head, foot) in [(0, 0), (12, 0), (12, 9)] {
            let see = 100 - head - foot;
            let mut at: Vec<u32> = (0..).map(|i| i * 41).take_while(|a| a + see < 400).collect();
            at.push(400 - see);
            let shots: Vec<_> = at.iter().map(|a| view(&p, *a, head, foot)).collect();
            let all = join(&shots).unwrap();
            assert_eq!(all.height(), 400 + head + foot, "with {head} and {foot}");
            for y in 0..400 { assert_eq!(all.get_pixel(3, head + y), p.get_pixel(3, y), "row {y} with {head} and {foot}"); }
            if foot > 0 { assert_eq!(all.get_pixel(0, all.height() - 1).0[..3], [9, 8, 99]); }
        }
    }

    #[test]
    fn what_does_not_fit_is_left_out() {
        let p = page(400);
        let one = view(&p, 0, 0, 0);
        assert_eq!(join(&[one.clone(), one.clone()]).unwrap(), one);
        let other = RgbaImage::from_fn(40, 100, |x, y| Rgba([x as u8, 200, (y * 2) as u8, 255]));
        assert_eq!(join(&[one.clone(), other]).unwrap(), one);
        assert!(same(&one, &one) && join(&[]).is_none());
    }
}
