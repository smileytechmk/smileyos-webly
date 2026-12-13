//! CSS grid (columns from grid-template-columns incl. repeat()/fr/minmax and
//! auto-fill, auto placement with column spans, rows sized by content).

use super::block::{box_model, layout_block_level, shift_subtree, Args, WidthMode};
use super::*;
use crate::css::style::{Align, GridCols, GridLine, Justify, Track};

pub fn layout_grid(cx: &mut LayoutCtx, id: BoxId, cb_h: Option<f32>) -> f32 {
    let _g = super::LpGuard::new(8);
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
    let cgap = resolve(st.col_gap, cw);
    let rgap = resolve(st.row_gap, cb_h.unwrap_or(0.0));
    let areas = st.grid_areas.clone();
    let mut tracks: Vec<Track> = match &st.grid_cols {
        GridCols::None => Vec::new(),
        GridCols::AutoFill(min) => {
            let n = (((cw + cgap) / (min + cgap)) as usize).max(1).min(64);
            alloc::vec![Track::Fr(1.0); n]
        }
        GridCols::Tracks(t) => t.clone(),
    };
    let area_cols = areas.as_ref().map(|a| a.cols as usize).unwrap_or(0);
    while tracks.len() < area_cols {
        tracks.push(Track::Auto);
    }
    if tracks.is_empty() {
        // no explicit columns: one column as wide as the box
        tracks.push(Track::Fr(1.0));
    }
    let explicit_cols = tracks.len();
    let mut row_tracks: Vec<Track> = match &st.grid_rows {
        GridCols::Tracks(t) => t.clone(),
        _ => Vec::new(),
    };
    let area_rows = areas.as_ref().map(|a| a.rows as usize).unwrap_or(0);
    while row_tracks.len() < area_rows {
        row_tracks.push(st.grid_auto_rows.clone());
    }
    let explicit_rows = row_tracks.len();
    // placement requests: (start, span) per axis, start None = auto
    let line_of = |n: i32, explicit: usize| -> Option<usize> {
        if n > 0 {
            Some((n - 1) as usize)
        } else if n < 0 {
            Some((explicit as i32 + 1 + n).max(0) as usize)
        } else {
            None
        }
    };
    let axis = |lines: (GridLine, GridLine), explicit: usize| -> (Option<usize>, usize) {
        let (s, n) = match lines {
            (GridLine::Line(a), GridLine::Line(b)) => match (line_of(a, explicit), line_of(b, explicit)) {
                (Some(x), Some(y)) if y > x => (Some(x), y - x),
                (Some(x), Some(y)) if y < x => (Some(y), x - y),
                (Some(x), _) => (Some(x), 1),
                _ => (None, 1),
            },
            (GridLine::Line(a), GridLine::Span(n)) => (line_of(a, explicit), n as usize),
            (GridLine::Line(a), GridLine::Auto) => (line_of(a, explicit), 1),
            (GridLine::Span(n), GridLine::Line(b)) => match line_of(b, explicit) {
                Some(y) => (Some(y.saturating_sub(n as usize)), n as usize),
                None => (None, n as usize),
            },
            (GridLine::Span(n), _) | (GridLine::Auto, GridLine::Span(n)) => (None, n as usize),
            (GridLine::Auto, GridLine::Line(b)) => match line_of(b, explicit) {
                Some(y) => (Some(y.saturating_sub(1)), 1),
                None => (None, 1),
            },
            _ => (None, 1),
        };
        (s.map(|v| v.min(255)), n.clamp(1, 64))
    };
    struct Req {
        id: BoxId,
        r: Option<usize>,
        rs: usize,
        c: Option<usize>,
        cs: usize,
    }
    let mut reqs: Vec<Req> = Vec::with_capacity(kids.len());
    for &k in &kids {
        let s = &cx.boxes[k].style;
        let named = match (&s.grid_area, &areas) {
            (Some(n), Some(a)) => a.find(n),
            _ => None,
        };
        let (r, rs, c, cs) = match named {
            Some((r0, c0, r1, c1)) => (Some(r0), r1 - r0, Some(c0), c1 - c0),
            None => {
                let (r, rs) = axis(s.grid_row, explicit_rows);
                let (c, cs) = axis(s.grid_col, explicit_cols);
                (r, rs, c, cs)
            }
        };
        reqs.push(Req { id: k, r, rs, c, cs });
    }
    let mut ncols = explicit_cols;
    for q in &reqs {
        ncols = ncols.max(q.c.map(|c| c + q.cs).unwrap_or(q.cs));
    }
    let ncols = ncols.min(128);
    // occupancy (rows grow on demand)
    let mut occ: Vec<Vec<bool>> = Vec::new();
    fn grow(occ: &mut Vec<Vec<bool>>, rows: usize, ncols: usize) {
        while occ.len() < rows.min(4096) {
            occ.push(alloc::vec![false; ncols]);
        }
    }
    fn fits(occ: &mut Vec<Vec<bool>>, r: usize, c: usize, rs: usize, cs: usize, ncols: usize) -> bool {
        if c + cs > ncols {
            return false;
        }
        grow(occ, r + rs, ncols);
        (r..(r + rs).min(occ.len())).all(|y| (c..c + cs).all(|x| !occ[y][x]))
    }
    fn mark(occ: &mut Vec<Vec<bool>>, r: usize, c: usize, rs: usize, cs: usize, ncols: usize) {
        grow(occ, r + rs, ncols);
        for y in r..(r + rs).min(occ.len()) {
            for x in c..(c + cs).min(ncols) {
                occ[y][x] = true;
            }
        }
    }
    struct Placed {
        id: BoxId,
        row: usize,
        col: usize,
        rspan: usize,
        span: usize,
    }
    let mut placed: Vec<Placed> = Vec::with_capacity(reqs.len());
    let mut done = alloc::vec![false; reqs.len()];
    // 1. fully placed items, 2. items locked to a row
    for (i, q) in reqs.iter().enumerate() {
        if let (Some(r), Some(c)) = (q.r, q.c) {
            let cs = q.cs.min(ncols - c.min(ncols - 1));
            let c = c.min(ncols - 1);
            mark(&mut occ, r, c, q.rs, cs, ncols);
            placed.push(Placed { id: q.id, row: r, col: c, rspan: q.rs, span: cs });
            done[i] = true;
        }
    }
    for (i, q) in reqs.iter().enumerate() {
        if done[i] || q.r.is_none() || st.grid_flow_col {
            continue;
        }
        let r = q.r.unwrap();
        let cs = q.cs.min(ncols);
        let c = (0..=ncols - cs).find(|&c| fits(&mut occ, r, c, q.rs, cs, ncols)).unwrap_or(0);
        mark(&mut occ, r, c, q.rs, cs, ncols);
        placed.push(Placed { id: q.id, row: r, col: c, rspan: q.rs, span: cs });
        done[i] = true;
    }
    // 3. auto placement (sparse: the cursor never goes back; dense: from the start)
    let flow_rows = explicit_rows.max(1);
    let (mut cr, mut cc) = (0usize, 0usize);
    for (i, q) in reqs.iter().enumerate() {
        if done[i] {
            continue;
        }
        let cs = q.cs.min(ncols);
        let rs = q.rs;
        if st.grid_dense {
            cr = 0;
            cc = 0;
        }
        let mut guard = 0;
        if st.grid_flow_col {
            // column flow: fill down the explicit rows, then the next column (columns grow)
            let mut col = q.c.unwrap_or(cc);
            let mut row = if q.c.is_some() { 0 } else { cr };
            let ncols_now = ncols;
            loop {
                guard += 1;
                if row + rs > flow_rows.max(rs) {
                    col += 1;
                    row = 0;
                }
                if col + cs > ncols_now || guard > 20000 {
                    // past the last column: put it in a new row under everything
                    row = occ.len();
                    col = 0;
                    break;
                }
                if fits(&mut occ, row, col, rs, cs, ncols) {
                    break;
                }
                row += 1;
            }
            mark(&mut occ, row, col, rs, cs, ncols);
            placed.push(Placed { id: q.id, row, col, rspan: rs, span: cs });
            cr = row + rs;
            cc = col;
            continue;
        }
        match q.c {
            Some(c) => {
                let c = c.min(ncols - cs);
                if c < cc {
                    cr += 1;
                }
                let mut r = cr;
                while !fits(&mut occ, r, c, rs, cs, ncols) && guard < 4096 {
                    r += 1;
                    guard += 1;
                }
                mark(&mut occ, r, c, rs, cs, ncols);
                placed.push(Placed { id: q.id, row: r, col: c, rspan: rs, span: cs });
                cr = r;
                cc = c + cs;
            }
            None => loop {
                guard += 1;
                if cc + cs > ncols {
                    cr += 1;
                    cc = 0;
                }
                if fits(&mut occ, cr, cc, rs, cs, ncols) || guard > 20000 {
                    mark(&mut occ, cr, cc, rs, cs, ncols);
                    placed.push(Placed { id: q.id, row: cr, col: cc, rspan: rs, span: cs });
                    cc += cs;
                    break;
                }
                cc += 1;
            },
        }
    }
    while tracks.len() < ncols {
        tracks.push(Track::Auto);
    }
    // column widths
    let ncols = tracks.len();
    let gaps = cgap * (ncols.saturating_sub(1)) as f32;
    let mut widths = alloc::vec![0.0f32; ncols];
    let mut fr_total = 0.0;
    let mut fixed = 0.0;
    let mut auto_cols: Vec<usize> = Vec::new();
    let mut auto_min = alloc::vec![0.0f32; ncols];
    let mut clamp_cols: Vec<usize> = Vec::new();
    for (i, t) in tracks.iter().enumerate() {
        match t {
            Track::Len(l) => {
                widths[i] = l.resolve(cw).unwrap_or(0.0);
                fixed += widths[i];
            }
            Track::Fr(f) => fr_total += f,
            Track::MinMax(_, f) => fr_total += f,
            Track::Clamp(mn, _) => {
                widths[i] = mn.resolve(cw).unwrap_or(0.0);
                fixed += widths[i];
                clamp_cols.push(i);
            }
            Track::Auto | Track::MinContent => auto_cols.push(i),
        }
    }
    for &ci in &auto_cols {
        let (mut m, mut mn): (f32, f32) = (0.0, 0.0);
        for p in placed.iter().filter(|p| p.col == ci && p.span == 1) {
            box_model(cx, p.id, cw);
            let mm = cx.boxes[p.id].margin[1] + cx.boxes[p.id].margin[3];
            let (a, b) = intrinsic::intrinsic(cx, p.id);
            m = fmax(m, b + mm);
            mn = fmax(mn, a + mm);
        }
        if matches!(tracks[ci], Track::MinContent) {
            m = mn;
        }
        widths[ci] = m;
        auto_min[ci] = mn;
        fixed += m;
    }
    let mut remaining = cw - fixed - gaps;
    // minmax(min, length) columns grow towards their max with the free space first
    for &i in &clamp_cols {
        if remaining <= 0.0 {
            break;
        }
        if let Track::Clamp(_, mx) = &tracks[i] {
            let top = mx.resolve(cw).unwrap_or(widths[i]);
            let add = fmin(fmax(0.0, top - widths[i]), remaining);
            widths[i] += add;
            remaining -= add;
        }
    }
    if remaining < 0.0 && !auto_cols.is_empty() {
        // too wide: shrink the auto columns towards their min-content widths
        let room: f32 = auto_cols.iter().map(|&i| widths[i] - auto_min[i]).sum();
        if room > 0.0 {
            let k = fmin(1.0, -remaining / room);
            for &i in &auto_cols {
                let d = (widths[i] - auto_min[i]) * k;
                widths[i] -= d;
                remaining += d;
            }
        }
        if fr_total == 0.0 {
            remaining = fmax(0.0, remaining);
        }
    }
    if fr_total > 0.0 {
        let per = fmax(0.0, remaining) / fr_total;
        for (i, t) in tracks.iter().enumerate() {
            match t {
                Track::Fr(f) => widths[i] = per * f,
                Track::MinMax(min, f) => widths[i] = fmax(per * f, min.resolve(cw).unwrap_or(0.0)),
                _ => {}
            }
        }
    } else if remaining > 0.5 && auto_cols.iter().any(|&i| matches!(tracks[i], Track::Auto)) && matches!(st.justify, Justify::Normal | Justify::Stretch) {
        // free space goes to the auto columns (justify-content: normal stretches them)
        let stretch: Vec<usize> = auto_cols.iter().copied().filter(|&i| matches!(tracks[i], Track::Auto)).collect();
        let add = remaining / stretch.len() as f32;
        for &i in &stretch {
            widths[i] += add;
        }
    }
    let mut col_x = alloc::vec![0.0f32; ncols + 1];
    for i in 0..ncols {
        col_x[i + 1] = col_x[i] + widths[i] + cgap;
    }
    // rows: explicit sizes, then content heights (single-row items first, spanning ones
    // put what is missing into their last content-sized row), fr rows share the free height
    let nrows = placed.iter().map(|p| p.row + p.rspan).max().unwrap_or(0).max(explicit_rows);
    let row_track = |i: usize| -> Track { row_tracks.get(i).cloned().unwrap_or_else(|| st.grid_auto_rows.clone()) };
    let mut row_h = alloc::vec![0.0f32; nrows];
    let mut row_fixed = alloc::vec![false; nrows];
    for i in 0..nrows {
        if let Track::Len(l) = row_track(i) {
            if let Some(v) = l.resolve(cb_h.unwrap_or(0.0)) {
                if l.is_definite() && (cb_h.is_some() || !matches!(l, Len::Val(_, pc) if pc != 0.0)) {
                    row_h[i] = v;
                    row_fixed[i] = true;
                }
            }
        }
    }
    let mut outer_h = alloc::vec![0.0f32; placed.len()];
    for (pi, p) in placed.iter().enumerate() {
        let w = col_x[p.col + p.span] - col_x[p.col] - cgap;
        let k = p.id;
        box_model(cx, k, cw);
        let (ml, mr) = (cx.boxes[k].margin[3], cx.boxes[k].margin[1]);
        let s = cx.boxes[k].style.clone();
        let mode = if s.width.is_auto() && !matches!(cx.boxes[k].kind, Kind::Replaced(_)) {
            WidthMode::Exact(fmax(0.0, w - ml - mr))
        } else {
            WidthMode::Fill
        };
        let mut fl = Floats::default();
        layout_block_level(cx, k, Args { cb_x: 0.0, cb_w: w, y: 0.0, cb_h: None, mode, forced_h: None }, &mut fl);
        let b = &cx.boxes[k];
        outer_h[pi] = b.h + b.margin[0] + b.margin[2];
        if p.rspan == 1 && !row_fixed[p.row] {
            row_h[p.row] = fmax(row_h[p.row], outer_h[pi]);
        }
    }
    for (pi, p) in placed.iter().enumerate() {
        if p.rspan <= 1 {
            continue;
        }
        let end = (p.row + p.rspan).min(nrows);
        let have: f32 = (p.row..end).map(|r| row_h[r]).sum::<f32>() + rgap * (end - p.row).saturating_sub(1) as f32;
        let need = outer_h[pi] - have;
        if need > 0.5 {
            let target = (p.row..end).rev().find(|&r| !row_fixed[r] && !matches!(row_track(r), Track::Fr(_) | Track::MinMax(..))).or_else(|| (p.row..end).rev().find(|&r| !row_fixed[r]));
            if let Some(r) = target {
                row_h[r] += need;
            }
        }
    }
    // fr rows: share the box's definite height (else they stay content-sized)
    let frs: Vec<(usize, f32)> = (0..nrows).filter_map(|i| match row_track(i) {
        Track::Fr(f) => Some((i, f)),
        Track::MinMax(_, f) => Some((i, f)),
        _ => None,
    }).collect();
    if let (Some(h), false) = (cb_h, frs.is_empty()) {
        let used: f32 = (0..nrows).filter(|i| !frs.iter().any(|f| f.0 == *i)).map(|i| row_h[i]).sum::<f32>() + rgap * nrows.saturating_sub(1) as f32;
        let total_fr: f32 = frs.iter().map(|f| f.1).sum();
        if total_fr > 0.0 {
            let per = fmax(0.0, h - used) / total_fr;
            for &(i, f) in &frs {
                row_h[i] = fmax(row_h[i], per * f);
            }
        }
    }
    let mut row_y = alloc::vec![0.0f32; nrows + 1];
    for i in 0..nrows {
        row_y[i + 1] = row_y[i] + row_h[i] + rgap;
    }
    for p in &placed {
        let k = p.id;
        let s = cx.boxes[k].style.clone();
        let a = match s.align_self {
            Align::Auto | Align::Normal => match st.align_items {
                Align::Normal => Align::Stretch,
                a => a,
            },
            a => a,
        };
        let end = (p.row + p.rspan).min(nrows);
        let cell_h = row_y[end] - row_y[p.row] - rgap;
        let (mt, mb, ml) = (cx.boxes[k].margin[0], cx.boxes[k].margin[2], cx.boxes[k].margin[3]);
        if a == Align::Stretch && s.height.is_auto() && !matches!(cx.boxes[k].kind, Kind::Replaced(_)) {
            let target = fmax(0.0, cell_h - mt - mb);
            if (target - cx.boxes[k].h) > 0.5 {
                let w = cx.boxes[k].w;
                let mut fl = Floats::default();
                layout_block_level(cx, k, Args { cb_x: 0.0, cb_w: w, y: 0.0, cb_h: Some(target), mode: WidthMode::Exact(w), forced_h: Some(target) }, &mut fl);
            }
        }
        let bh = cx.boxes[k].h;
        let free = cell_h - bh - mt - mb;
        let dy = match a {
            Align::Center => free / 2.0,
            Align::End => free,
            _ => 0.0,
        };
        let cell_w = col_x[p.col + p.span] - col_x[p.col] - cgap;
        let bw = cx.boxes[k].w;
        // the margin box is what is aligned in the cell (bbc.com: `width: 100%; max-width: calc(100% - 32px);
        // margin-inline: 16px` under `justify-items: center` = flush with its margins)
        let mr = cx.boxes[k].margin[1];
        let free_w = cell_w - bw - ml - mr;
        let j = match s.justify_self {
            Align::Auto | Align::Normal => st.justify_items,
            a => a,
        };
        let dx = match j {
            Align::Center => fmax(0.0, free_w / 2.0),
            Align::End => fmax(0.0, free_w),
            _ => 0.0,
        };
        let tx = x0 + col_x[p.col] + ml + dx;
        let ty = y0 + row_y[p.row] + mt + dy;
        let (ox, oy) = (cx.boxes[k].x, cx.boxes[k].y);
        shift_subtree(cx, k, tx - ox, ty - oy);
    }
    let total = if nrows > 0 { row_y[nrows] - rgap } else { 0.0 };
    fmax(total, cb_h.unwrap_or(0.0))
}
