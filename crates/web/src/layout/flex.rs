//! Flexbox (single- and multi-line, row and column, grow/shrink, gaps,
//! justify-content, align-items/self, auto margins).

use super::block::{box_model, layout_block_level, shift_subtree, specified_height, specified_width, Args, WidthMode};
use super::*;
use crate::css::style::{Align, Justify, Overflow};

struct Item {
    id: BoxId,
    base: f32,
    hypo: f32,
    min: f32,
    max: f32,
    main: f32,
    cross: f32,
    frozen: bool,
    grow: f32,
    shrink: f32,
    mm: f32, // main-axis margins
}

fn align_of(parent: &ComputedStyle, item: &ComputedStyle) -> Align {
    match item.align_self {
        Align::Auto => match parent.align_items {
            Align::Normal => Align::Stretch,
            a => a,
        },
        Align::Normal => Align::Stretch,
        a => a,
    }
}

fn resolve_flex(items: &mut [Item], avail: f32, gap_total: f32) {
    let used: f32 = items.iter().map(|i| i.hypo + i.mm).sum::<f32>() + gap_total;
    let growing = used < avail;
    for it in items.iter_mut() {
        it.main = it.hypo;
        it.frozen = if growing { it.grow == 0.0 } else { it.shrink == 0.0 };
    }
    for _ in 0..4 {
        let frozen_sum: f32 = items.iter().filter(|i| i.frozen).map(|i| i.main + i.mm).sum();
        let open_sum: f32 = items.iter().filter(|i| !i.frozen).map(|i| i.base + i.mm).sum();
        let free = avail - gap_total - frozen_sum - open_sum;
        let mut violated = false;
        if growing {
            let total: f32 = items.iter().filter(|i| !i.frozen).map(|i| i.grow).sum();
            if total <= 0.0 {
                break;
            }
            // flex factors below 1 in total only take their share of the space
            let share = if total < 1.0 { free * total } else { free };
            for it in items.iter_mut().filter(|i| !i.frozen) {
                let target = it.base + share * it.grow / total;
                let clamped = fmin(fmax(target, it.min), it.max);
                if (clamped - target).abs_gt(0.01) {
                    it.frozen = true;
                    violated = true;
                }
                it.main = clamped;
            }
        } else {
            let total: f32 = items.iter().filter(|i| !i.frozen).map(|i| i.shrink * i.base).sum();
            if total <= 0.0 {
                break;
            }
            for it in items.iter_mut().filter(|i| !i.frozen) {
                let target = it.base + free * (it.shrink * it.base) / total;
                let clamped = fmin(fmax(target, it.min), it.max);
                if (clamped - target).abs_gt(0.01) {
                    it.frozen = true;
                    violated = true;
                }
                it.main = clamped;
            }
        }
        if !violated {
            break;
        }
    }
}

trait AbsGt {
    fn abs_gt(self, v: f32) -> bool;
}

impl AbsGt for f32 {
    fn abs_gt(self, v: f32) -> bool {
        self > v || self < -v
    }
}

fn distribute(j: Justify, free: f32, n: usize) -> (f32, f32) {
    // (offset before first item, extra gap between items)
    if n == 0 {
        return (0.0, 0.0);
    }
    match j {
        Justify::End => (free, 0.0),
        Justify::Center => (free / 2.0, 0.0),
        Justify::SpaceBetween => {
            if n > 1 && free > 0.0 {
                (0.0, free / (n - 1) as f32)
            } else {
                (0.0, 0.0)
            }
        }
        Justify::SpaceAround => {
            if free > 0.0 {
                let g = free / n as f32;
                (g / 2.0, g)
            } else {
                (free / 2.0, 0.0)
            }
        }
        Justify::SpaceEvenly => {
            if free > 0.0 {
                let g = free / (n + 1) as f32;
                (g, g)
            } else {
                (free / 2.0, 0.0)
            }
        }
        _ => (0.0, 0.0),
    }
}

pub fn layout_flex(cx: &mut LayoutCtx, id: BoxId, cb_h: Option<f32>) -> f32 {
    layout_flex_limited(cx, id, cb_h, None)
}

/// `layout_flex` for a container whose height is auto (`cb_h` None) with the content-box
/// height range its `min-height` / `max-height` allow (`limits`): a column container flexes
/// its items into its content height clamped to that range (the "sticky footer": `min-height:
/// 100vh` + a `flex-grow: 1` main part), a single-line row container clamps its line's height
/// to it (items stretch to the min-height).
pub fn layout_flex_limited(cx: &mut LayoutCtx, id: BoxId, cb_h: Option<f32>, limits: Option<(f32, f32)>) -> f32 {
    let _g = super::LpGuard::new(5);
    let st = cx.boxes[id].style.clone();
    let (x0, y0, cw) = {
        let b = &cx.boxes[id];
        (b.content_x(), b.content_y(), b.content_w())
    };
    let mut kids: Vec<BoxId> = Vec::new();
    for &k in &cx.boxes[id].children.clone() {
        if cx.boxes[k].is_abs() {
            cx.boxes[k].static_pos = (x0, y0);
            cx.pending_abs.push(k);
            cx.boxes[k].queued = true;
        } else {
            kids.push(k);
        }
    }
    kids.sort_by_key(|&k| cx.boxes[k].style.order);
    if st.flex_dir.is_reverse() {
        kids.reverse();
    }
    let col_gap = resolve(st.col_gap, cw);
    let row_gap = resolve(st.row_gap, cb_h.unwrap_or(0.0));
    let limits = if cb_h.is_some() { None } else { limits };
    if st.flex_dir.is_row() {
        layout_row(cx, id, &st, kids, x0, y0, cw, cb_h, col_gap, row_gap, limits)
    } else {
        layout_column(cx, id, &st, kids, x0, y0, cw, cb_h, row_gap, limits)
    }
}

#[allow(clippy::too_many_arguments)]
fn layout_row(cx: &mut LayoutCtx, _id: BoxId, st: &ComputedStyle, kids: Vec<BoxId>, x0: f32, y0: f32, cw: f32, cb_h: Option<f32>, gap: f32, row_gap: f32, limits: Option<(f32, f32)>) -> f32 {
    let mut items: Vec<Item> = Vec::new();
    for k in kids {
        box_model(cx, k, cw);
        let s = cx.boxes[k].style.clone();
        let hb = cx.boxes[k].hbox();
        let mm = cx.boxes[k].margin[1] + cx.boxes[k].margin[3];
        let conv = |v: f32| if s.box_border { fmax(v, hb) } else { v + hb };
        let base = match s.flex_basis.resolve(cw) {
            Some(b) => conv(b),
            None => match specified_width(cx, k, cw) {
                Some(w) => w,
                None => intrinsic::intrinsic(cx, k).1,
            },
        };
        let min = match s.min_width {
            Len::Auto => {
                if !matches!(s.overflow_x, Overflow::Visible) {
                    hb
                } else {
                    let mc = intrinsic::intrinsic(cx, k).0;
                    match specified_width(cx, k, cw) {
                        Some(w) => fmin(mc, w),
                        None => mc,
                    }
                }
            }
            l => conv(l.resolve(cw).unwrap_or(0.0)),
        };
        let max = match s.max_width.resolve(cw) {
            Some(v) => conv(v),
            None => f32::MAX,
        };
        let hypo = fmin(fmax(base, min), max);
        items.push(Item { id: k, base, hypo, min, max, main: hypo, cross: 0.0, frozen: false, grow: s.flex_grow, shrink: s.flex_shrink, mm });
    }
    // lines
    let mut lines: Vec<Vec<usize>> = Vec::new();
    if st.flex_wrap {
        let mut cur: Vec<usize> = Vec::new();
        let mut used = 0.0;
        for (i, it) in items.iter().enumerate() {
            let w = it.hypo + it.mm;
            if !cur.is_empty() && used + gap + w > cw + 0.5 {
                lines.push(core::mem::take(&mut cur));
                used = 0.0;
            }
            used += if cur.is_empty() { w } else { gap + w };
            cur.push(i);
        }
        if !cur.is_empty() {
            lines.push(cur);
        }
    } else {
        lines.push((0..items.len()).collect());
    }
    let single_line = lines.len() == 1;
    // pass 1: main sizes and natural cross size of every line
    let mut crosses: Vec<f32> = Vec::with_capacity(lines.len());
    for line in lines.iter() {
        let gaps = gap * line.len().saturating_sub(1) as f32;
        {
            let mut sub: Vec<Item> = line.iter().map(|&i| clone_item(&items[i])).collect();
            resolve_flex(&mut sub, cw, gaps);
            for (k, &i) in line.iter().enumerate() {
                items[i].main = sub[k].main;
            }
        }
        let mut line_cross: f32 = 0.0;
        for &i in line {
            let k = items[i].id;
            let w = items[i].main;
            let mut fl = Floats::default();
            let child_cb_h = if single_line { cb_h } else { None };
            layout_block_level(cx, k, Args { cb_x: 0.0, cb_w: cw, y: 0.0, cb_h: child_cb_h, mode: WidthMode::Exact(w), forced_h: None }, &mut fl);
            let b = &cx.boxes[k];
            items[i].cross = b.h + b.margin[0] + b.margin[2];
            line_cross = fmax(line_cross, items[i].cross);
        }
        crosses.push(line_cross);
    }
    // align-content: distribute free cross space between lines
    let n = lines.len();
    let gaps_total = row_gap * n.saturating_sub(1) as f32;
    let mut first_off = 0.0;
    let mut between = 0.0;
    if let Some(h) = cb_h {
        let free = h - crosses.iter().sum::<f32>() - gaps_total;
        if single_line {
            // one line in a container with a definite height: the line IS that height, also when
            // the content is taller (the items overflow, the container does not grow)
            crosses[0] = fmax(0.0, h);
        } else if free > 0.0 {
            match st.align_content {
                Justify::Normal | Justify::Stretch => {
                    let add = free / n as f32;
                    for c in crosses.iter_mut() {
                        *c += add;
                    }
                }
                Justify::Center => first_off = free / 2.0,
                Justify::End => first_off = free,
                Justify::SpaceBetween => {
                    if n > 1 {
                        between = free / (n - 1) as f32;
                    }
                }
                Justify::SpaceAround => {
                    between = free / n as f32;
                    first_off = between / 2.0;
                }
                Justify::SpaceEvenly => {
                    between = free / (n + 1) as f32;
                    first_off = between;
                }
                _ => {}
            }
        }
    }
    // a single line in a container whose height is auto takes the container's min / max height
    // (CSS Flexbox 9.4 step 8)
    if let (None, Some((mn, mx)), true) = (cb_h, limits, single_line) {
        if let Some(c) = crosses.first_mut() {
            *c = fmin(fmax(*c, mn), mx);
        }
    }
    let mut y = y0 + first_off;
    for (li, line) in lines.iter().enumerate() {
        if li > 0 {
            y += row_gap + between;
        }
        let gaps = gap * line.len().saturating_sub(1) as f32;
        let line_cross = crosses[li];
        // stretch
        for &i in line {
            let k = items[i].id;
            let s = cx.boxes[k].style.clone();
            let a = align_of(st, &s);
            if a == Align::Stretch && s.height.is_auto() && !s.margin[0].is_auto() && !s.margin[2].is_auto() {
                let (mt, mb) = (cx.boxes[k].margin[0], cx.boxes[k].margin[2]);
                let target = fmax(0.0, line_cross - mt - mb);
                if (target - cx.boxes[k].h).abs_gt(0.5) {
                    let mut fl = Floats::default();
                    let w = items[i].main;
                    layout_block_level(cx, k, Args { cb_x: 0.0, cb_w: cw, y: 0.0, cb_h: Some(target), mode: WidthMode::Exact(w), forced_h: Some(target) }, &mut fl);
                }
                items[i].cross = line_cross;
            }
        }
        // main axis placement
        let used: f32 = line.iter().map(|&i| items[i].main + items[i].mm).sum::<f32>() + gaps;
        let free = cw - used;
        let auto_margins: usize = line.iter().map(|&i| {
            let s = &cx.boxes[items[i].id].style;
            s.margin[1].is_auto() as usize + s.margin[3].is_auto() as usize
        }).sum();
        let (mut x, extra) = if auto_margins > 0 && free > 0.0 { (0.0, 0.0) } else { distribute(st.justify, free, line.len()) };
        let per_auto = if auto_margins > 0 && free > 0.0 { free / auto_margins as f32 } else { 0.0 };
        x += x0;
        for (n, &i) in line.iter().enumerate() {
            let k = items[i].id;
            if n > 0 {
                x += gap + extra;
            }
            let s = cx.boxes[k].style.clone();
            if s.margin[3].is_auto() {
                x += per_auto;
            }
            let (ml, mr, mt, mb) = {
                let b = &cx.boxes[k];
                (b.margin[3], b.margin[1], b.margin[0], b.margin[2])
            };
            let bh = cx.boxes[k].h;
            let a = align_of(st, &s);
            let cross_free = line_cross - bh - mt - mb;
            let ty = if s.margin[0].is_auto() && s.margin[2].is_auto() {
                y + fmax(0.0, cross_free) / 2.0
            } else if s.margin[0].is_auto() {
                y + fmax(0.0, cross_free)
            } else {
                y + mt + match a {
                    Align::Center => cross_free / 2.0,
                    Align::End => cross_free,
                    _ => 0.0,
                }
            };
            let tx = x + ml;
            let (ox, oy) = (cx.boxes[k].x, cx.boxes[k].y);
            shift_subtree(cx, k, tx - ox, ty - oy);
            x += ml + items[i].main + mr;
            if s.margin[1].is_auto() {
                x += per_auto;
            }
        }
        y += line_cross;
    }
    y - y0
}

fn clone_item(i: &Item) -> Item {
    Item { id: i.id, base: i.base, hypo: i.hypo, min: i.min, max: i.max, main: i.main, cross: i.cross, frozen: false, grow: i.grow, shrink: i.shrink, mm: i.mm }
}


#[allow(clippy::too_many_arguments)]
fn layout_column(cx: &mut LayoutCtx, _id: BoxId, st: &ComputedStyle, kids: Vec<BoxId>, x0: f32, y0: f32, cw: f32, cb_h: Option<f32>, gap: f32, limits: Option<(f32, f32)>) -> f32 {
    let mut items: Vec<Item> = Vec::new();
    for k in &kids {
        let k = *k;
        box_model(cx, k, cw);
        let s = cx.boxes[k].style.clone();
        let (ml, mr) = (cx.boxes[k].margin[3], cx.boxes[k].margin[1]);
        let a = align_of(st, &s);
        let stretch = a == Align::Stretch && s.width.is_auto() && !s.margin[1].is_auto() && !s.margin[3].is_auto();
        let mode = if stretch {
            WidthMode::Exact(fmax(0.0, cw - ml - mr))
        } else if specified_width(cx, k, cw).is_some() {
            WidthMode::Fill
        } else {
            WidthMode::Shrink
        };
        let mut fl = Floats::default();
        layout_block_level(cx, k, Args { cb_x: 0.0, cb_w: cw, y: 0.0, cb_h: None, mode, forced_h: None }, &mut fl);
        let vb = cx.boxes[k].vbox();
        let conv = |v: f32| if s.box_border { fmax(v, vb) } else { v + vb };
        let content_h = cx.boxes[k].h;
        let base = match s.flex_basis.resolve(cb_h.unwrap_or(0.0)) {
            Some(b) if !s.flex_basis.has_pct() || cb_h.is_some() => conv(b),
            _ => specified_height(cx, k, cb_h).unwrap_or(content_h),
        };
        let min = match s.min_height {
            Len::Auto => {
                // the automatic minimum (CSS Flexbox 4.5): the content, or the set height when that is smaller - not
                // the basis (`flex: 1 1 0%` items kept 0 px: the chart lay over its text, web-render B3)
                if matches!(s.overflow_y, Overflow::Visible) {
                    match specified_height(cx, k, cb_h) {
                        Some(h) => fmin(content_h, h),
                        None => content_h,
                    }
                } else {
                    vb
                }
            }
            l => conv(l.resolve(cb_h.unwrap_or(0.0)).unwrap_or(0.0)),
        };
        let max = s.max_height.resolve(cb_h.unwrap_or(f32::MAX)).map(conv).unwrap_or(f32::MAX);
        let hypo = fmin(fmax(base, min), max);
        let mm = cx.boxes[k].margin[0] + cx.boxes[k].margin[2];
        items.push(Item { id: k, base, hypo, min, max, main: hypo, cross: cx.boxes[k].w, frozen: false, grow: s.flex_grow, shrink: s.flex_shrink, mm });
    }
    let gaps = gap * items.len().saturating_sub(1) as f32;
    let content = items.iter().map(|i| i.hypo + i.mm).sum::<f32>() + gaps;
    // height auto: the content, clamped to the container's min / max height (9.2 step 4)
    let avail = match (cb_h, limits) {
        (Some(h), _) => h,
        (None, Some((mn, mx))) => fmin(fmax(content, mn), mx),
        (None, None) => content,
    };
    if cb_h.is_some() || (avail - content).abs_gt(0.5) {
        resolve_flex(&mut items, avail, gaps);
    }
    // re-lay out items whose height changed
    for it in items.iter_mut() {
        let k = it.id;
        if (it.main - cx.boxes[k].h).abs_gt(0.5) {
            let w = cx.boxes[k].w;
            let mut fl = Floats::default();
            layout_block_level(cx, k, Args { cb_x: 0.0, cb_w: cw, y: 0.0, cb_h: Some(it.main), mode: WidthMode::Exact(w), forced_h: Some(it.main) }, &mut fl);
        }
        it.main = cx.boxes[k].h;
    }
    let used: f32 = items.iter().map(|i| i.main + i.mm).sum::<f32>() + gaps;
    let free = avail - used;
    let (mut y, extra) = distribute(st.justify, free, items.len());
    y += y0;
    for (n, it) in items.iter().enumerate() {
        let k = it.id;
        if n > 0 {
            y += gap + extra;
        }
        let s = cx.boxes[k].style.clone();
        let (ml, mr, mt, mb) = {
            let b = &cx.boxes[k];
            (b.margin[3], b.margin[1], b.margin[0], b.margin[2])
        };
        let bw = cx.boxes[k].w;
        let a = align_of(st, &s);
        let cross_free = cw - bw - ml - mr;
        let tx = if s.margin[3].is_auto() && s.margin[1].is_auto() {
            x0 + fmax(0.0, cross_free) / 2.0
        } else if s.margin[3].is_auto() {
            x0 + fmax(0.0, cross_free)
        } else {
            x0 + ml + match a {
                Align::Center => cross_free / 2.0,
                Align::End => cross_free,
                _ => 0.0,
            }
        };
        let ty = y + mt;
        let (ox, oy) = (cx.boxes[k].x, cx.boxes[k].y);
        shift_subtree(cx, k, tx - ox, ty - oy);
        y += mt + it.main + mb;
    }
    let floor = match (cb_h, limits) {
        (Some(h), _) => h,
        (None, Some((mn, _))) => fmin(avail, fmax(mn, 0.0)),
        _ => 0.0,
    };
    fmax(y - y0, floor)
}
