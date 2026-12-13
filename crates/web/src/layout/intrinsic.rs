//! Min-content / max-content widths (border boxes), cached per box.

use super::*;
use crate::css::style::WhiteSpace;

/// (min-content, max-content) border-box widths of `id`.
pub fn intrinsic(cx: &mut LayoutCtx, id: BoxId) -> (f32, f32) {
    if let Some(v) = cx.boxes[id].intrinsic {
        return v;
    }
    let _g = super::LpGuard::new(3);
    let v = compute(cx, id, 0);
    cx.boxes[id].intrinsic = Some(v);
    v
}

fn px_only(l: Len) -> Option<f32> {
    match l {
        Len::Val(px, pct) if pct == 0.0 => Some(px),
        _ => None,
    }
}

fn edges(cx: &mut LayoutCtx, id: BoxId) -> f32 {
    hbox_unknown(cx, id)
}

/// Left + right borders and paddings of `id` with percentages of an unknown width as 0, as the intrinsic sizes count
/// them. Only read: the box keeps the box model its layout resolved (before S2 this wrote it into the box, so a
/// shrink-to-fit box lost its percentage padding and margins whenever its intrinsic sizes were measured after them).
pub fn hbox_unknown(cx: &LayoutCtx, id: BoxId) -> f32 {
    let s = &cx.boxes[id].style;
    let mut v = 0.0;
    for i in [1, 3] {
        v += fmax(0.0, s.padding[i].resolve(0.0).unwrap_or(0.0)) + s.border(i);
    }
    v
}

fn margins_px(cx: &LayoutCtx, id: BoxId) -> f32 {
    let s = &cx.boxes[id].style;
    px_only(s.margin[1]).unwrap_or(0.0) + px_only(s.margin[3]).unwrap_or(0.0)
}

fn compute(cx: &mut LayoutCtx, id: BoxId, depth: u32) -> (f32, f32) {
    if depth > 200 {
        return (0.0, 0.0);
    }
    let hb = edges(cx, id);
    let s = cx.boxes[id].style.clone();
    // a definite width wins (box-sizing aware)
    let mut cell_w = None;
    if let Some(w) = px_only(s.width) {
        let bw = if s.box_border { fmax(w, hb) } else { w + hb };
        if !matches!(cx.boxes[id].kind, Kind::Cell) {
            return (bw, bw);
        }
        // a table cell's width is never below its content's minimum (CSS 2.1 17.5.2.2) and its max-width still caps
        // it: time.mk's `width: 1px; max-width: 410px` nowrap ellipsis cell took 1 px instead of 410 (web-render B4)
        cell_w = Some(bw - hb);
    }
    // V10: a query container has inline-size containment - its intrinsic width is that of an empty box
    if s.container_type != 0 && !matches!(cx.boxes[id].kind, Kind::Replaced(_)) {
        let w = cell_w.unwrap_or(0.0) + hb;
        let w = px_only(s.min_width).map(|m| fmax(w, if s.box_border { m } else { m + hb })).unwrap_or(w);
        return (w, w);
    }
    let kind = cx.boxes[id].kind.clone();
    let (mut mn, mut mx) = match kind {
        Kind::Replaced(_) => {
            // measured by a layout of its own: the box keeps what its real layout gives it
            let keep = {
                let b = &cx.boxes[id];
                (b.x, b.y, b.w, b.h, b.margin, b.border, b.padding, b.baseline, b.laid_out)
            };
            let mut own = Floats::default();
            block::layout_block_level(cx, id, block::Args { cb_x: 0.0, cb_w: 100_000.0, y: 0.0, cb_h: None, mode: block::WidthMode::Fill, forced_h: None }, &mut own);
            let w = cx.boxes[id].w;
            {
                let b = &mut cx.boxes[id];
                (b.x, b.y, b.w, b.h, b.margin, b.border, b.padding, b.baseline, b.laid_out) = keep;
            }
            let pct_w = s.width.has_pct() || s.max_width.has_pct();
            return if pct_w { (0.0, w) } else { (w, w) };
        }
        Kind::Table => {
            let (a, b) = table::table_intrinsic(cx, id);
            return (a, b);
        }
        Kind::Flex => {
            let kids = in_flow(cx, id);
            let row = s.flex_dir.is_row();
            let gap = px_only(s.col_gap).unwrap_or(0.0);
            let mut mn: f32 = 0.0;
            let mut mx: f32 = 0.0;
            let n = kids.len();
            for k in kids {
                let (a, b) = intrinsic_child(cx, k, depth);
                let m = margins_px(cx, k);
                if row {
                    if s.flex_wrap {
                        mn = fmax(mn, a + m);
                    } else {
                        mn += a + m;
                    }
                    mx += b + m;
                } else {
                    mn = fmax(mn, a + m);
                    mx = fmax(mx, b + m);
                }
            }
            if row && n > 1 {
                mx += gap * (n - 1) as f32;
                if !s.flex_wrap {
                    mn += gap * (n - 1) as f32;
                }
            }
            (mn, mx)
        }
        Kind::Grid => {
            let kids = in_flow(cx, id);
            let cols = match &s.grid_cols {
                crate::css::style::GridCols::Tracks(t) => t.len().max(1),
                _ => 1,
            };
            let gap = px_only(s.col_gap).unwrap_or(0.0);
            let mut col_max = alloc::vec![0.0f32; cols];
            let mut mn: f32 = 0.0;
            for (i, k) in kids.into_iter().enumerate() {
                let (a, b) = intrinsic_child(cx, k, depth);
                mn = fmax(mn, a);
                let c = i % cols;
                col_max[c] = fmax(col_max[c], b);
            }
            let mx = col_max.iter().sum::<f32>() + gap * (cols.saturating_sub(1)) as f32;
            (mn, mx)
        }
        _ => {
            if cx.boxes[id].inline_ctx {
                inline_intrinsic(cx, id, depth)
            } else {
                let kids = in_flow(cx, id);
                let mut mn: f32 = 0.0;
                let mut mx: f32 = 0.0;
                let mut float_run: f32 = 0.0;
                let floats: Vec<BoxId> = cx.boxes[id].children.iter().copied().filter(|&k| cx.boxes[k].is_float()).collect();
                for f in floats {
                    let (a, b) = intrinsic_child(cx, f, depth);
                    let m = margins_px(cx, f);
                    mn = fmax(mn, a + m);
                    float_run += b + m;
                }
                for k in kids {
                    let (a, b) = intrinsic_child(cx, k, depth);
                    let m = margins_px(cx, k);
                    mn = fmax(mn, a + m);
                    mx = fmax(mx, b + m);
                }
                (mn, fmax(mx, float_run))
            }
        }
    };
    if let Some(w) = cell_w {
        mn = fmax(mn, w);
        mx = mn;
    }
    if let Some(v) = px_only(s.min_width) {
        let v = if s.box_border { v - hb } else { v };
        mn = fmax(mn, v);
        mx = fmax(mx, v);
    }
    if let Some(v) = px_only(s.max_width) {
        let v = if s.box_border { fmax(0.0, v - hb) } else { v };
        mx = fmin(mx, v);
        mn = fmin(mn, v);
    }
    (mn + hb, fmax(mn, mx) + hb)
}

fn intrinsic_child(cx: &mut LayoutCtx, k: BoxId, depth: u32) -> (f32, f32) {
    if let Some(v) = cx.boxes[k].intrinsic {
        return v;
    }
    let v = compute(cx, k, depth + 1);
    cx.boxes[k].intrinsic = Some(v);
    v
}

fn in_flow(cx: &LayoutCtx, id: BoxId) -> Vec<BoxId> {
    cx.boxes[id].children.iter().copied().filter(|&k| !cx.boxes[k].is_abs() && !cx.boxes[k].is_float()).collect()
}

/// Inline content: min = widest unbreakable piece, max = longest line.
fn inline_intrinsic(cx: &mut LayoutCtx, id: BoxId, depth: u32) -> (f32, f32) {
    let mut mn: f32 = 0.0;
    let mut mx: f32 = 0.0;
    let mut line: f32 = 0.0;
    let mut word: f32 = 0.0;
    walk_inline(cx, id, depth, &mut mn, &mut mx, &mut line, &mut word);
    mn = fmax(mn, word);
    mx = fmax(mx, line);
    (mn, mx)
}

fn walk_inline(cx: &mut LayoutCtx, id: BoxId, depth: u32, mn: &mut f32, mx: &mut f32, line: &mut f32, word: &mut f32) {
    let kids = cx.boxes[id].children.clone();
    for k in kids {
        if cx.boxes[k].is_abs() {
            continue;
        }
        if cx.boxes[k].is_float() {
            let (a, b) = intrinsic_child(cx, k, depth);
            *mn = fmax(*mn, a);
            *line += b;
            continue;
        }
        match cx.boxes[k].kind.clone() {
            Kind::Text(t) => {
                let st = cx.boxes[k].style.clone();
                let nowrap = !st.white_space.wraps();
                let pre = st.white_space.preserves_newlines();
                // measured like the line builder (inline.rs `Collector::text`): word by word
                // plus spaces. One measure of the whole string rounds differently and came
                // out a pixel short, so a shrink-to-fit `nowrap` label with `text-overflow:
                // ellipsis` lost its end ("Log in" -> "Log...", Facebook login 10-03)
                let space_w = inline::text_width(cx, " ", &st) + st.word_spacing;
                if nowrap && !pre {
                    let collapsed = crate::dom::collapse_ws(&t);
                    let mut w: f32 = 0.0;
                    let mut after_space = false;
                    let mut prev: Option<char> = None;
                    for part in collapsed.split(' ') {
                        if after_space {
                            w += space_w;
                        }
                        after_space = true;
                        if !part.is_empty() {
                            // (kerning across the space, as the line builder counts it: V7)
                            if let (Some(lc), Some(fc)) = (prev, part.chars().next()) {
                                w += inline::kern_px(cx, &st, lc, ' ') + inline::kern_px(cx, &st, ' ', fc);
                            }
                            w += inline::word_width(cx, part, &st);
                            prev = part.chars().next_back();
                        } else {
                            prev = None;
                        }
                    }
                    *word += w;
                    *line += w;
                    continue;
                }
                let lines_iter: Vec<&str> = if pre { t.split('\n').collect() } else { alloc::vec![t.as_str()] };
                for (li, seg) in lines_iter.iter().enumerate() {
                    if li > 0 {
                        *mx = fmax(*mx, *line);
                        *mn = fmax(*mn, *word);
                        *line = 0.0;
                        *word = 0.0;
                    }
                    if st.white_space == WhiteSpace::Pre {
                        let w = inline::word_width(cx, seg, &st);
                        *line += w;
                        *word += w;
                        continue;
                    }
                    let starts_space = seg.starts_with(css_ws);
                    if starts_space {
                        *mn = fmax(*mn, *word);
                        *word = 0.0;
                        if *line > 0.0 {
                            *line += space_w;
                        }
                    }
                    let mut first = true;
                    let mut prev_last: Option<char> = None;
                    for w in seg.split(css_ws).filter(|w| !w.is_empty()) {
                        if !first {
                            *mn = fmax(*mn, *word);
                            *word = 0.0;
                            *line += space_w;
                            // (kerning across the space, as the line builder counts it: V7)
                            if let (Some(lc), Some(fc)) = (prev_last, w.chars().next()) {
                                *line += inline::kern_px(cx, &st, lc, ' ') + inline::kern_px(cx, &st, ' ', fc);
                            }
                        }
                        first = false;
                        prev_last = w.chars().next_back();
                        // soft hyphens (not with `hyphens: none`) and zero-width spaces: the pieces are the
                        // unbreakable parts (a hyphen after a piece that breaks at a soft hyphen; V7)
                        let brk = |c: char| c == '\u{200b}' || (c == '\u{ad}' && st.hyphens != 1);
                        if w.contains(brk) || inline::hyphen_parts(w).len() > 1 {
                            let hy = inline::word_width(cx, "-", &st);
                            let mut rest = w;
                            loop {
                                let (piece, sep) = match rest.find(brk) {
                                    Some(p) => (&rest[..p], rest[p..].chars().next()),
                                    None => (rest, None),
                                };
                                // (the hyphens inside a piece break too)
                                let parts = inline::hyphen_parts(piece);
                                let last = parts.len() - 1;
                                let mut prev_part: Option<char> = None;
                                for (k, part) in parts.into_iter().enumerate() {
                                    let mut pw = inline::word_width(cx, part, &st);
                                    // (kerning between the parts, as the line builder counts it)
                                    if let (Some(lc), Some(fc)) = (prev_part, part.chars().next()) {
                                        pw += inline::kern_px(cx, &st, lc, fc);
                                    }
                                    prev_part = part.chars().next_back();
                                    *line += pw;
                                    *word += pw;
                                    if k < last {
                                        *mn = fmax(*mn, *word);
                                        *word = 0.0;
                                    }
                                }
                                let Some(sep) = sep else { break };
                                if sep == '\u{ad}' {
                                    *word += hy;
                                }
                                *mn = fmax(*mn, *word);
                                *word = 0.0;
                                rest = &rest[piece.len() + sep.len_utf8()..];
                            }
                            continue;
                        }
                        let full = inline::word_width(cx, w, &st);
                        // breaking anywhere shrinks min-content only, never max-content
                        let ww = if st.break_anywhere { fmin(full, st.font_size * 2.0) } else { full };
                        *word += ww;
                        *line += full;
                    }
                    if seg.ends_with(css_ws) && !seg.trim_matches(css_ws).is_empty() {
                        *mn = fmax(*mn, *word);
                        *word = 0.0;
                        *line += space_w;
                    }
                }
            }
            Kind::Break => {
                *mx = fmax(*mx, *line);
                *mn = fmax(*mn, *word);
                *line = 0.0;
                *word = 0.0;
            }
            Kind::Inline => {
                let e = edges(cx, k) + margins_px(cx, k);
                *line += e;
                *word += e;
                walk_inline(cx, k, depth + 1, mn, mx, line, word);
            }
            _ => {
                let (a, b) = intrinsic_child(cx, k, depth);
                let m = margins_px(cx, k);
                *mn = fmax(*mn, *word);
                *word = 0.0;
                *mn = fmax(*mn, a + m);
                *line += b + m;
            }
        }
    }
}

/// CSS white space (collapsible, a line may break there). NOT the no-break space: Rust's
/// `char::is_whitespace` counts U+00A0, which made `a&nbsp;b` breakable and a lone `&nbsp;`
/// zero wide in shrink-to-fit / flex sizing.
fn css_ws(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0c')
}
