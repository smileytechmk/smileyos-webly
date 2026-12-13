use alloc::{string::String, vec::Vec};
use smiley_web::{
    dom::{NodeId, NONE},
    layout, render,
};
/// Find in page: a highlight rect carries this radius, a dark copy of the matched text
/// (on light-coloured text) this node, so both can be taken out of the list again.
const MARK_TAG: i32 = -7331;
const MARK_NODE: NodeId = u32::MAX - 1;
const FIND_MAX: usize = 999;

#[derive(Clone)]
pub struct FindHit {
    /// index of the text item (display list without marks)
    pub item: usize,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub px: u16,
    pub bold: bool,
    pub text: String,
    pub light: bool,
}

#[derive(Default)]
pub struct PageFind {
    pub query: String,
    /// matches in reading order (top to bottom, left to right)
    pub hits: Vec<FindHit>,
    pub cur: usize,
    /// layout_gen the marks were put into (0 = none yet)
    pub gen: u32,
}

pub fn is_mark(it: &layout::paint::Item) -> bool {
    match it {
        layout::paint::Item::Rect { radius, .. } => *radius == MARK_TAG,
        layout::paint::Item::Text { node, .. } => *node == MARK_NODE,
        _ => false,
    }
}

pub fn strip_marks(items: &mut Vec<layout::paint::Item>) -> usize {
    let n = items.len();
    items.retain(|it| !is_mark(it));
    n - items.len()
}

/// Case-insensitive fold (Latin + Cyrillic).
pub fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Byte ranges of `needle` (folded chars) in `hay`, case-insensitive, not overlapping.
pub fn find_ci(hay: &str, needle: &[char], out: &mut Vec<(usize, usize)>) {
    let n = needle.len();
    if n == 0 {
        return;
    }
    let hc: Vec<(usize, char)> = hay.char_indices().map(|(i, c)| (i, fold(c))).collect();
    let mut i = 0;
    while i + n <= hc.len() {
        if (0..n).all(|k| hc[i + k].1 == needle[k]) {
            let end = if i + n < hc.len() {
                hc[i + n].0
            } else {
                hay.len()
            };
            out.push((hc[i].0, end));
            i += n;
        } else {
            i += 1;
        }
    }
}

/// The query as folded chars (None = nothing to look for).
pub fn find_needle(q: &str) -> Option<Vec<char>> {
    if q.trim().is_empty() {
        return None;
    }
    Some(q.chars().map(fold).collect())
}

pub fn collect_hits(items: &[layout::paint::Item], q: &[char]) -> Vec<FindHit> {
    let mut hits = Vec::new();
    let mut ranges = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let layout::paint::Item::Text {
            x,
            y,
            text,
            px,
            bold,
            color,
            node,
            ..
        } = it
        else {
            continue;
        };
        if *node == MARK_NODE || color.a < 40 {
            continue;
        }
        let norm = render::normalize_text(text);
        let s = norm.as_deref().unwrap_or(text);
        ranges.clear();
        find_ci(s, q, &mut ranges);
        if ranges.is_empty() {
            continue;
        }
        let pxu = (*px as usize).max(1);
        let wt = if *bold {
            smiley_web::paint::Weight::Bold
        } else {
            smiley_web::paint::Weight::Regular
        };
        let light = color.r as u32 + color.g as u32 + color.b as u32 > 480;
        for &(a, b) in ranges.iter() {
            let x0 =
                (smiley_web::paint::host().measure_text_prop_w)(s[..a].as_bytes(), pxu, wt) as i32;
            let x1 =
                (smiley_web::paint::host().measure_text_prop_w)(s[..b].as_bytes(), pxu, wt) as i32;
            hits.push(FindHit {
                item: i,
                x: x + x0,
                y: *y,
                w: (x1 - x0).max(2),
                h: (*px as i32 * 5) / 4,
                px: *px,
                bold: *bold,
                text: String::from(&s[a..b]),
                light,
            });
            if hits.len() >= FIND_MAX {
                return hits;
            }
        }
    }
    hits
}

/// Puts a highlight rect under every match (orange = current) and, on light text, a dark
/// copy of the matched letters on top (yellow behind white text is unreadable).
pub fn put_marks(items: &mut Vec<layout::paint::Item>, hits: &[FindHit], cur: usize) {
    use layout::paint::Item;
    use smiley_web::css::values::Color as WColor;
    strip_marks(items);
    if hits.is_empty() {
        return;
    }
    let mut order: Vec<usize> = (0..hits.len()).collect();
    order.sort_by_key(|&k| (hits[k].item, hits[k].x));
    let old = core::mem::take(items);
    let mut out = Vec::with_capacity(old.len() + hits.len() * 2);
    let mut o = 0;
    for (i, it) in old.into_iter().enumerate() {
        let start = o;
        while o < order.len() && hits[order[o]].item == i {
            o += 1;
        }
        if start == o {
            out.push(it);
            continue;
        }
        for &k in &order[start..o] {
            let h = &hits[k];
            let color = if k == cur {
                WColor::rgb(0xff, 0x96, 0x32)
            } else {
                WColor::rgb(0xff, 0xe0, 0x57)
            };
            out.push(Item::Rect {
                x: h.x - 1,
                y: h.y - 1,
                w: h.w + 2,
                h: h.h + 2,
                color,
                radius: MARK_TAG,
            });
        }
        out.push(it);
        for &k in &order[start..o] {
            let h = &hits[k];
            if h.light {
                out.push(Item::Text {
                    x: h.x,
                    y: h.y,
                    w: h.w,
                    text: alloc::sync::Arc::from(h.text.as_str()),
                    px: h.px,
                    bold: h.bold,
                    italic: false,
                    mono: false,
                    color: WColor::rgb(0x14, 0x14, 0x14),
                    underline: false,
                    strike: false,
                    node: MARK_NODE,
                    link: NONE,
                    fx: Default::default(),
                });
            }
        }
    }
    *items = out;
}
