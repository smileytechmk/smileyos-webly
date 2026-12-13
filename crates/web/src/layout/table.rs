//! Tables: automatic (and fixed) column widths, colspan/rowspan, border
//! spacing, vertical alignment in cells, captions.

use super::block::{box_model, layout_block_level, shift_subtree, specified_height, Args, WidthMode};
use super::*;
use crate::css::style::{Display, VAlign};

struct Grid {
    /// (cell box, row, col, colspan, rowspan)
    cells: Vec<(BoxId, usize, usize, usize, usize)>,
    rows: Vec<BoxId>,
    ncols: usize,
    captions: Vec<BoxId>,
    groups: Vec<(BoxId, usize, usize)>,
}

fn build_grid(cx: &LayoutCtx, id: BoxId) -> Grid {
    let mut heads = Vec::new();
    let mut bodies = Vec::new();
    let mut foots = Vec::new();
    let mut captions = Vec::new();
    for &k in &cx.boxes[id].children {
        match cx.boxes[k].kind {
            Kind::Caption => captions.push(k),
            Kind::RowGroup => match cx.boxes[k].style.display {
                Display::TableHeaderGroup => heads.push(k),
                Display::TableFooterGroup => foots.push(k),
                _ => bodies.push(k),
            },
            _ => {}
        }
    }
    let mut rows = Vec::new();
    let mut groups = Vec::new();
    for g in heads.into_iter().chain(bodies).chain(foots) {
        let start = rows.len();
        for &r in &cx.boxes[g].children {
            if matches!(cx.boxes[r].kind, Kind::Row) {
                rows.push(r);
            }
        }
        groups.push((g, start, rows.len()));
    }
    let mut occupied: Vec<Vec<bool>> = Vec::new();
    let mut cells = Vec::new();
    let mut ncols = 0;
    for (ri, &r) in rows.iter().enumerate() {
        if occupied.len() <= ri {
            occupied.resize(ri + 1, Vec::new());
        }
        let mut col = 0;
        for &c in &cx.boxes[r].children {
            if !matches!(cx.boxes[c].kind, Kind::Cell) {
                continue;
            }
            while occupied[ri].get(col).copied().unwrap_or(false) {
                col += 1;
            }
            let cs = cx.boxes[c].colspan as usize;
            let rs = (cx.boxes[c].rowspan as usize).min(rows.len() - ri).max(1);
            for rr in ri..ri + rs {
                if occupied.len() <= rr {
                    occupied.resize(rr + 1, Vec::new());
                }
                if occupied[rr].len() < col + cs {
                    occupied[rr].resize(col + cs, false);
                }
                for cc in col..col + cs {
                    occupied[rr][cc] = true;
                }
            }
            cells.push((c, ri, col, cs, rs));
            col += cs;
            ncols = ncols.max(col);
        }
    }
    Grid { cells, rows, ncols, captions, groups }
}

fn spacing(cx: &LayoutCtx, id: BoxId) -> f32 {
    let s = &cx.boxes[id].style;
    if s.border_collapse {
        0.0
    } else {
        s.border_spacing
    }
}

fn column_bounds(cx: &mut LayoutCtx, g: &Grid, sp: f32) -> (Vec<f32>, Vec<f32>, Vec<Option<f32>>) {
    let n = g.ncols.max(1);
    let mut mins = alloc::vec![0.0f32; n];
    let mut maxs = alloc::vec![0.0f32; n];
    let mut pcts: Vec<Option<f32>> = alloc::vec![None; n];
    let mut spanning = Vec::new();
    for &(c, _, col, cs, _) in &g.cells {
        box_model(cx, c, 0.0);
        let (mn, mx) = intrinsic::intrinsic(cx, c);
        if let Len::Val(_, p) = cx.boxes[c].style.width {
            if p > 0.0 && cs == 1 {
                pcts[col] = Some(pcts[col].map(|v| fmax(v, p)).unwrap_or(p));
            }
        }
        if cs == 1 {
            mins[col] = fmax(mins[col], mn);
            maxs[col] = fmax(maxs[col], mx);
        } else {
            spanning.push((col, cs, mn, mx));
        }
    }
    for (col, cs, mn, mx) in spanning {
        let end = (col + cs).min(n);
        let cur_min: f32 = mins[col..end].iter().sum::<f32>() + sp * (cs - 1) as f32;
        let cur_max: f32 = maxs[col..end].iter().sum::<f32>() + sp * (cs - 1) as f32;
        let k = (end - col) as f32;
        if mn > cur_min {
            let add = (mn - cur_min) / k;
            for v in &mut mins[col..end] {
                *v += add;
            }
        }
        if mx > cur_max {
            let add = (mx - cur_max) / k;
            for v in &mut maxs[col..end] {
                *v += add;
            }
        }
    }
    for i in 0..n {
        if maxs[i] < mins[i] {
            maxs[i] = mins[i];
        }
    }
    (mins, maxs, pcts)
}

/// Columns with a cell of a set width in px (spanning only that column).
fn fixed_columns(cx: &LayoutCtx, g: &Grid, n: usize) -> Vec<bool> {
    let mut f = alloc::vec![false; n];
    for &(c, _, col, cs, _) in &g.cells {
        if cs == 1 && col < n {
            if let Len::Val(_, p) = cx.boxes[c].style.width {
                if p == 0.0 && !cx.boxes[c].style.width.is_auto() {
                    f[col] = true;
                }
            }
        }
    }
    f
}

pub fn table_intrinsic(cx: &mut LayoutCtx, id: BoxId) -> (f32, f32) {
    let g = build_grid(cx, id);
    let sp = spacing(cx, id);
    let (mins, maxs, _) = column_bounds(cx, &g, sp);
    let hb = intrinsic::hbox_unknown(cx, id);
    let n = g.ncols as f32;
    let extra = sp * (n + 1.0) + hb;
    let mut mn = mins.iter().sum::<f32>() + extra;
    let mut mx = maxs.iter().sum::<f32>() + extra;
    if let Len::Val(px, pct) = cx.boxes[id].style.width {
        if pct == 0.0 {
            let w = if cx.boxes[id].style.box_border { px } else { px + hb };
            mn = fmax(mn, w);
            mx = fmax(mn, w);
        }
    }
    (mn, mx)
}

pub fn layout_table(cx: &mut LayoutCtx, id: BoxId, a: Args, _floats: &mut Floats) {
    let _g = super::LpGuard::new(8);
    let g = build_grid(cx, id);
    let sp = spacing(cx, id);
    let s = cx.boxes[id].style.clone();
    let (ml, mr, hb, vb) = {
        let b = &cx.boxes[id];
        (b.margin[3], b.margin[1], b.hbox(), b.vbox())
    };
    let (mins, maxs, pcts) = column_bounds(cx, &g, sp);
    let n = g.ncols;
    let nf = n as f32;
    let spacing_total = sp * (nf + 1.0);
    let sum_min: f32 = mins.iter().sum();
    let sum_max: f32 = maxs.iter().sum();
    let avail = fmax(0.0, a.cb_w - ml - mr);
    let spec = match a.mode {
        WidthMode::Exact(w) => Some(w),
        _ => s.width.resolve(a.cb_w).map(|w| if s.box_border { w } else { w + hb }),
    };
    let tw = match spec {
        Some(w) => fmax(w, sum_min + spacing_total + hb),
        None => {
            let want = sum_max + spacing_total + hb;
            let lo = sum_min + spacing_total + hb;
            match a.mode {
                WidthMode::Shrink => fmax(lo, fmin(want, avail)),
                _ => fmax(lo, fmin(want, avail)),
            }
        }
    };
    let inner = fmax(0.0, tw - hb - spacing_total);
    let mut widths = alloc::vec![0.0f32; n];
    if s.table_fixed && spec.is_some() && n > 0 {
        // fixed layout: first row's specified widths, rest shared equally
        let mut given = alloc::vec![None; n];
        for &(c, r, col, cs, _) in &g.cells {
            if r == 0 && cs == 1 {
                if let Some(w) = cx.boxes[c].style.width.resolve(inner) {
                    given[col] = Some(w + cx.boxes[c].hbox());
                }
            }
        }
        let used: f32 = given.iter().flatten().sum();
        let free_cols = given.iter().filter(|g| g.is_none()).count();
        let each = if free_cols > 0 { fmax(0.0, inner - used) / free_cols as f32 } else { 0.0 };
        for i in 0..n {
            widths[i] = given[i].unwrap_or(each);
        }
    } else if n > 0 {
        // percentage columns first
        let mut fixed_pct = 0.0;
        for i in 0..n {
            if let Some(p) = pcts[i] {
                widths[i] = fmax(mins[i], p * inner);
                fixed_pct += widths[i];
            }
        }
        let rest: Vec<usize> = (0..n).filter(|&i| pcts[i].is_none()).collect();
        let r_min: f32 = rest.iter().map(|&i| mins[i]).sum();
        let r_max: f32 = rest.iter().map(|&i| maxs[i]).sum();
        let r_avail = fmax(0.0, inner - fixed_pct);
        if r_avail >= r_max {
            let extra = r_avail - r_max;
            // the free width goes to the columns of no set width first (a cell with `width: 1px` keeps its size and the
            // other columns grow, as in browsers); only when every column has one do they all grow
            let fixed = fixed_columns(cx, &g, n);
            let auto: Vec<usize> = rest.iter().copied().filter(|&i| !fixed[i]).collect();
            let grow: &[usize] = if auto.is_empty() { &rest } else { &auto };
            let g_max: f32 = grow.iter().map(|&i| maxs[i]).sum();
            let grow_base: f32 = if g_max > 0.0 { g_max } else { grow.len() as f32 };
            for &i in &rest {
                widths[i] = maxs[i];
            }
            if spec.is_some() {
                for &i in grow {
                    let share = if g_max > 0.0 { maxs[i] / grow_base } else { 1.0 / grow_base };
                    widths[i] += extra * share;
                }
            }
            if spec.is_none() && !rest.is_empty() {
                // auto-width table: columns at max-content, table shrinks to them
            }
        } else if r_avail >= r_min && r_max > r_min {
            let k = (r_avail - r_min) / (r_max - r_min);
            for &i in &rest {
                widths[i] = mins[i] + (maxs[i] - mins[i]) * k;
            }
        } else {
            for &i in &rest {
                widths[i] = mins[i];
            }
        }
        let _ = sum_max;
    }
    let used_w: f32 = widths.iter().sum::<f32>() + spacing_total + hb;
    let tw = if spec.is_some() { tw } else { fmax(used_w, sum_min + spacing_total + hb) };
    // table position (auto margins center it)
    let mut x = a.cb_x + ml;
    if s.margin[3].is_auto() && s.margin[1].is_auto() {
        x = a.cb_x + fmax(0.0, (a.cb_w - tw) / 2.0);
    } else if s.margin[3].is_auto() {
        x = a.cb_x + fmax(0.0, a.cb_w - tw - mr);
    }
    {
        let b = &mut cx.boxes[id];
        b.x = x;
        b.y = a.y;
        b.w = tw;
    }
    let (cx0, cy0) = (cx.boxes[id].content_x(), cx.boxes[id].content_y());
    let mut y = cy0;
    // captions on top
    let top_caps: Vec<BoxId> = g.captions.iter().copied().filter(|&c| !cx.boxes[c].style.caption_bottom).collect();
    for cap in top_caps {
        let cw = cx.boxes[id].content_w();
        let mut fl = Floats::default();
        layout_block_level(cx, cap, Args { cb_x: cx0, cb_w: cw, y, cb_h: None, mode: WidthMode::Fill, forced_h: None }, &mut fl);
        y += cx.boxes[cap].h + cx.boxes[cap].margin[0] + cx.boxes[cap].margin[2];
    }
    let mut col_x = alloc::vec![0.0f32; n + 1];
    col_x[0] = sp;
    for i in 0..n {
        col_x[i + 1] = col_x[i] + widths[i] + sp;
    }
    let nrows = g.rows.len();
    let mut row_h = alloc::vec![0.0f32; nrows];
    for (ri, &r) in g.rows.iter().enumerate() {
        box_model(cx, r, 0.0);
        if let Some(h) = specified_height(cx, r, None) {
            row_h[ri] = h;
        }
    }
    // lay out cells at their widths
    for &(c, ri, col, cs, rs) in &g.cells {
        let w = col_x[(col + cs).min(n)] - col_x[col] - sp;
        let mut fl = Floats::default();
        layout_block_level(cx, c, Args { cb_x: 0.0, cb_w: w, y: 0.0, cb_h: None, mode: WidthMode::Exact(w), forced_h: None }, &mut fl);
        if rs == 1 {
            row_h[ri] = fmax(row_h[ri], cx.boxes[c].h);
        }
    }
    for &(c, ri, _, _, rs) in &g.cells {
        if rs > 1 {
            let end = (ri + rs).min(nrows);
            let have: f32 = row_h[ri..end].iter().sum::<f32>() + sp * (rs - 1) as f32;
            let need = cx.boxes[c].h;
            if need > have && end > ri {
                row_h[end - 1] += need - have;
            }
        }
    }
    y += sp;
    let mut row_y = alloc::vec![0.0f32; nrows + 1];
    row_y[0] = y;
    for i in 0..nrows {
        row_y[i + 1] = row_y[i] + row_h[i] + sp;
    }
    // place rows, cells
    let cw_inner = fmax(0.0, tw - hb);
    for (ri, &r) in g.rows.iter().enumerate() {
        let b = &mut cx.boxes[r];
        b.x = cx0;
        b.y = row_y[ri];
        b.w = cw_inner;
        b.h = row_h[ri];
        b.laid_out = true;
    }
    for &(gb, s0, e0) in &g.groups {
        let b = &mut cx.boxes[gb];
        b.x = cx0;
        b.w = cw_inner;
        if s0 < e0 {
            b.y = row_y[s0];
            b.h = row_y[e0] - row_y[s0] - sp;
        } else {
            b.y = y;
            b.h = 0.0;
        }
        b.laid_out = true;
    }
    for &(c, ri, col, _cs, rs) in &g.cells {
        let end = (ri + rs).min(nrows);
        let full_h = row_y[end] - row_y[ri] - sp;
        let content_h = cx.boxes[c].h;
        let va = cx.boxes[c].style.vertical_align;
        let off = match va {
            VAlign::Middle => fmax(0.0, (full_h - content_h) / 2.0),
            VAlign::Bottom => fmax(0.0, full_h - content_h),
            _ => 0.0,
        };
        let tx = cx0 + col_x[col];
        let ty = row_y[ri];
        let (ox, oy) = (cx.boxes[c].x, cx.boxes[c].y);
        shift_subtree(cx, c, tx - ox, ty - oy);
        // stretch the cell box to the row, content stays offset
        if off > 0.0 {
            let kids = cx.boxes[c].children.clone();
            for k in kids {
                shift_subtree(cx, k, 0.0, off);
            }
            let lines = core::mem::take(&mut cx.boxes[c].lines);
            let mut lines = lines;
            for l in lines.iter_mut() {
                l.y += off;
                l.baseline += off;
                for r in l.runs.iter_mut() {
                    r.y += off;
                }
                for d in l.decos.iter_mut() {
                    d.y += off;
                }
            }
            cx.boxes[c].lines = lines;
            // the content moved without the cell: S2 copies it from where it was laid out
            if let Some(r) = cx.boxes[c].rec.as_mut() {
                r.cy0 += off;
            }
        }
        cx.boxes[c].h = full_h;
    }
    let mut rows_bottom = if nrows > 0 { row_y[nrows] } else { y };
    // caption-side: bottom
    let bottom_caps: Vec<BoxId> = g.captions.iter().copied().filter(|&c| cx.boxes[c].style.caption_bottom).collect();
    for cap in bottom_caps {
        let cw = cx.boxes[id].content_w();
        let mut fl = Floats::default();
        layout_block_level(cx, cap, Args { cb_x: cx0, cb_w: cw, y: rows_bottom, cb_h: None, mode: WidthMode::Fill, forced_h: None }, &mut fl);
        rows_bottom += cx.boxes[cap].h + cx.boxes[cap].margin[0] + cx.boxes[cap].margin[2];
    }
    let mut h = rows_bottom - cy0 + vb;
    if let Some(sh) = specified_height(cx, id, a.cb_h) {
        h = fmax(h, sh);
    }
    cx.boxes[id].h = h;
    cx.boxes[id].laid_out = true;
    let bl = block::first_or_last_baseline(cx, id, true).unwrap_or(h);
    cx.boxes[id].baseline = bl;
}
