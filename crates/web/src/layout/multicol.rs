//! CSS multi-column layout (`column-count` / `column-width` / `columns`): the content is laid
//! out once in a single column of the used column width, then cut between block boxes into
//! balanced columns (block boxes are not split; plain wrapper blocks such as the `<ul>` of a
//! link list or the `<ol>` of a reference list are looked through).

use super::block::{self, shift_subtree};
use super::*;

pub fn active(s: &ComputedStyle) -> bool {
    s.col_count > 1 || s.col_width > 0.0
}

/// Lays out the block children of `id` in columns; `None` = only one column fits (the caller
/// lays the content out normally).
pub fn layout_multicol(cx: &mut LayoutCtx, id: BoxId, x0: f32, w: f32, y0: f32, cb_h: Option<f32>) -> Option<f32> {
    let s = cx.boxes[id].style.clone();
    let gap = if s.col_gap_set { fmax(0.0, s.col_gap.resolve(w).unwrap_or(0.0)) } else { s.font_size }; // normal = 1em
    let mut n = if s.col_count > 0 { s.col_count as usize } else { usize::MAX };
    if s.col_width > 0.0 {
        let fit = fmax(1.0, (w + gap) / (s.col_width + gap)) as usize; // as usize truncates
        n = n.min(fit);
    }
    if n == usize::MAX || n <= 1 {
        cx.boxes[id].cols = None;
        return None;
    }
    let cw = fmax(1.0, (w - gap * (n - 1) as f32) / n as f32);
    let mut own = Floats::default();
    let h1 = block::layout_flow(cx, id, x0, cw, y0, &mut own, cb_h);
    let mut units: Vec<(BoxId, f32, f32)> = Vec::new();
    let mut wrappers: Vec<BoxId> = Vec::new();
    collect(cx, id, &mut units, &mut wrappers, 0);
    if units.len() < 2 {
        cx.boxes[id].cols = Some((1, cw, gap, h1));
        return Some(h1);
    }
    // smallest column height that fits everything into n columns
    let tallest = units.iter().map(|u| u.2 - u.1).fold(0.0f32, fmax);
    let total = fmax(h1, units.last().map(|u| u.2 - y0).unwrap_or(0.0));
    let (mut lo, mut hi) = (fmax(tallest, total / n as f32), fmax(total, tallest));
    for _ in 0..24 {
        if hi - lo < 1.0 {
            break;
        }
        let mid = (lo + hi) / 2.0;
        if split(&units, y0, mid, n).1 <= mid + 0.5 {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let (cols, _) = split(&units, y0, hi, n);
    let mut col_top = alloc::vec![f32::MAX; n];
    for (i, u) in units.iter().enumerate() {
        let c = cols[i];
        if c == 0 {
            col_top[0] = y0;
        } else if col_top[c] == f32::MAX {
            col_top[c] = u.1;
        }
    }
    let mut used_h = 0.0f32;
    let mut used_cols = 1;
    for (i, u) in units.iter().enumerate() {
        let c = cols[i];
        let dy = y0 - col_top[c];
        if c > 0 {
            shift_subtree(cx, u.0, c as f32 * (cw + gap), dy);
            used_cols = used_cols.max(c + 1);
            // a piece inside a wrapper moved without it: the wrapper's content is not what its layout gave (S2)
            let mut p = cx.boxes[u.0].parent;
            while p != id && p < cx.boxes.len() {
                cx.boxes[p].rec = None;
                p = cx.boxes[p].parent;
            }
        }
        used_h = fmax(used_h, u.2 + dy - y0);
    }
    // wrappers (the <ul> etc.) end with the tallest column
    for wid in wrappers {
        let b = &mut cx.boxes[wid];
        b.h = fmax(0.0, y0 + used_h - b.y);
    }
    let used_h = fmax(used_h, 0.0);
    cx.boxes[id].cols = Some((used_cols as u16, cw, gap, used_h));
    Some(used_h)
}

/// Column index per unit for column height `target`, and the tallest column.
fn split(units: &[(BoxId, f32, f32)], y0: f32, target: f32, n: usize) -> (Vec<usize>, f32) {
    let mut cols = Vec::with_capacity(units.len());
    let mut c = 0;
    let mut top = y0;
    let mut any = false;
    let mut tallest = 0.0f32;
    for u in units {
        if any && u.2 - top > target + 0.5 && c + 1 < n {
            c += 1;
            top = u.1;
        }
        any = true;
        tallest = fmax(tallest, u.2 - top);
        cols.push(c);
    }
    (cols, tallest)
}

/// Block-level pieces that may go to different columns, in order.
fn collect(cx: &LayoutCtx, id: BoxId, units: &mut Vec<(BoxId, f32, f32)>, wrappers: &mut Vec<BoxId>, depth: u32) {
    for &k in &cx.boxes[id].children {
        let b = &cx.boxes[k];
        if b.is_abs() || !b.laid_out {
            continue;
        }
        let wrapper = depth < 4
            && matches!(b.kind, Kind::Block)
            && !b.inline_ctx
            && !b.style.establishes_bfc()
            && b.border[0] + b.border[2] + b.padding[0] + b.padding[2] < 0.5
            && b.style.bg_color.is_transparent()
            && b.children.iter().filter(|&&c| !cx.boxes[c].is_abs()).count() > 1;
        if wrapper {
            wrappers.push(k);
            collect(cx, k, units, wrappers, depth + 1);
        } else {
            units.push((k, b.y, b.y + b.h));
        }
    }
}
