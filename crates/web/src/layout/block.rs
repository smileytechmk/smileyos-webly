//! Block formatting: widths/heights, margin collapsing, floats, replaced
//! elements, absolute positioning.

use super::*;
use crate::css::style::{Clear, Float, Position};
use crate::dom::NodeData;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum WidthMode {
    /// Fill the containing block (normal block-level boxes).
    Fill,
    /// Shrink-to-fit (floats, inline-blocks, abs boxes with auto width).
    Shrink,
    /// Border-box width decided by the parent algorithm (flex, grid, table).
    Exact(f32),
}

#[derive(Clone, Copy, Debug)]
pub struct Args {
    pub cb_x: f32,
    pub cb_w: f32,
    pub y: f32,
    /// Definite height of the containing block (for % heights).
    pub cb_h: Option<f32>,
    pub mode: WidthMode,
    /// Border-box height decided by the parent algorithm.
    pub forced_h: Option<f32>,
}

pub fn collapse(a: f32, b: f32) -> f32 {
    if a >= 0.0 && b >= 0.0 {
        fmax(a, b)
    } else if a < 0.0 && b < 0.0 {
        fmin(a, b)
    } else {
        a + b
    }
}

/// Resolves margins / borders / paddings against the containing block width.
pub fn box_model(cx: &mut LayoutCtx, id: BoxId, cb_w: f32) {
    let s = cx.boxes[id].style.clone();
    let b = &mut cx.boxes[id];
    for i in 0..4 {
        b.margin[i] = s.margin[i].resolve(cb_w).unwrap_or(0.0);
        b.padding[i] = fmax(0.0, s.padding[i].resolve(cb_w).unwrap_or(0.0));
        b.border[i] = s.border(i);
    }
    if matches!(b.kind, Kind::Inline) {
        // vertical margins of inline boxes do not take space
        b.margin[0] = 0.0;
        b.margin[2] = 0.0;
    }
}

/// Specified border-box width, if definite.
pub fn specified_width(cx: &LayoutCtx, id: BoxId, cb_w: f32) -> Option<f32> {
    let b = &cx.boxes[id];
    let s = &b.style;
    let w = s.width.resolve(cb_w)?;
    Some(if s.box_border { fmax(w, b.hbox()) } else { w + b.hbox() })
}

pub fn specified_height(cx: &LayoutCtx, id: BoxId, cb_h: Option<f32>) -> Option<f32> {
    let b = &cx.boxes[id];
    let s = &b.style;
    let h = match s.height {
        Len::Val(px, pct) => {
            if pct != 0.0 {
                px + pct * cb_h?
            } else {
                px
            }
        }
        _ => return None,
    };
    Some(if s.box_border { fmax(h, b.vbox()) } else { h + b.vbox() })
}

fn clamp_w(cx: &LayoutCtx, id: BoxId, w: f32, cb_w: f32) -> f32 {
    let b = &cx.boxes[id];
    let s = &b.style;
    let conv = |v: f32| if s.box_border { v } else { v + b.hbox() };
    let mut w = w;
    if let Some(mx) = s.max_width.resolve(cb_w) {
        w = fmin(w, conv(mx));
    }
    if let Some(mn) = s.min_width.resolve(cb_w) {
        w = fmax(w, conv(mn));
    }
    fmax(w, b.hbox())
}

fn clamp_h(cx: &LayoutCtx, id: BoxId, h: f32, cb_h: Option<f32>) -> f32 {
    let b = &cx.boxes[id];
    let s = &b.style;
    let conv = |v: f32| if s.box_border { v } else { v + b.vbox() };
    let res = |l: Len| -> Option<f32> {
        match l {
            Len::Val(px, pct) => {
                if pct != 0.0 {
                    Some(px + pct * cb_h?)
                } else {
                    Some(px)
                }
            }
            _ => None,
        }
    };
    let mut h = h;
    if let Some(mx) = res(s.max_height) {
        h = fmin(h, conv(mx));
    }
    if let Some(mn) = res(s.min_height) {
        h = fmax(h, conv(mn));
    }
    fmax(h, b.vbox())
}

/// The content-box height range (min, max) that `min-height` / `max-height` allow a box whose
/// `height` is auto: a flex container sizes its items into it (CSS Flexbox 9.2 step 4: the
/// container's main size is its content clamped by min / max; 9.4 step 8 for the cross size).
fn auto_height_limits(cx: &LayoutCtx, id: BoxId, cb_h: Option<f32>) -> (f32, f32) {
    let b = &cx.boxes[id];
    let s = &b.style;
    let vb = b.vbox();
    let res = |l: Len| -> Option<f32> {
        match l {
            Len::Val(px, pct) => {
                if pct != 0.0 {
                    Some(px + pct * cb_h?)
                } else {
                    Some(px)
                }
            }
            _ => None,
        }
    };
    let content = |v: f32| if s.box_border { fmax(0.0, v - vb) } else { fmax(0.0, v) };
    let mn = res(s.min_height).map(content).unwrap_or(0.0);
    let mx = res(s.max_height).map(content).unwrap_or(f32::MAX);
    (mn, fmax(mn, mx))
}

pub fn shrink_to_fit(cx: &mut LayoutCtx, id: BoxId, avail: f32) -> f32 {
    let (mn, mx) = intrinsic::intrinsic(cx, id);
    // the intrinsic sizes count percentage paddings as 0; this box's own ones are resolved by now
    let extra = cx.boxes[id].hbox() - intrinsic::hbox_unknown(cx, id);
    fmin(fmax(mn + extra, avail), mx + extra)
}

/// Border-box size of a replaced element.
fn replaced_size(cx: &mut LayoutCtx, id: BoxId, rk: ReplacedKind, cb_w: f32, cb_h: Option<f32>) -> (f32, f32) {
    let s = cx.boxes[id].style.clone();
    let node = cx.boxes[id].node;
    let hb = cx.boxes[id].hbox();
    let vb = cx.boxes[id].vbox();
    let doc = cx.doc;
    let line = cx.line_height(&s);
    let attr_num = |name: &str| -> Option<f32> {
        if node == NONE {
            return None;
        }
        doc.attr(node, name).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok()).filter(|v| *v > 0.0)
    };
    let natural: Option<(f32, f32)> = match rk {
        ReplacedKind::Image => {
            let attrs = match (attr_num("width"), attr_num("height")) {
                (Some(w), Some(h)) => Some((w, h)),
                _ => None,
            };
            // CSS width + height both definite: the picture's size cannot change the box,
            // so layout does not wait for (or re-run when) it arrives
            let css_sized = s.width.resolve(cb_w).is_some() && (matches!(s.height, Len::Val(_, p) if p == 0.0) || (matches!(s.height, Len::Val(..)) && cb_h.is_some()));
            let src = cx.boxes[id].src.clone();
            let from_img = match src.as_deref() {
                Some(u) if css_sized => {
                    cx.images.prefetch(u);
                    None
                }
                // width/height attributes give the ratio until the picture is here
                Some(u) if attrs.is_some() => cx.images.natural_size_known(u),
                Some(u) => {
                    cx.boxes[id].waits_img = true;
                    cx.images.natural_size(u)
                }
                None => None,
            }
            .map(|(w, h)| (w as f32, h as f32));
            from_img.or(attrs)
        }
        ReplacedKind::Svg => {
            let vb_ratio = if node != NONE {
                doc.attr(node, "viewbox").and_then(|v| {
                    let n: Vec<f32> = v.split(|c: char| c == ' ' || c == ',').filter_map(|x| x.trim().parse().ok()).collect();
                    if n.len() == 4 && n[2] > 0.0 && n[3] > 0.0 {
                        Some((n[2], n[3]))
                    } else {
                        None
                    }
                })
            } else {
                None
            };
            match (attr_num("width"), attr_num("height"), vb_ratio) {
                (Some(w), Some(h), _) => Some((w, h)),
                (Some(w), None, Some((vw, vh))) => Some((w, w * vh / vw)),
                (None, Some(h), Some((vw, vh))) => Some((h * vw / vh, h)),
                (None, None, Some((vw, vh))) => {
                    // unsized icon svg: use the font size, keep the ratio
                    let hh = s.font_size;
                    Some((hh * vw / vh, hh))
                }
                _ => Some((s.font_size, s.font_size)),
            }
        }
        // an audio player is a bar, everything else frame-like is 300 x 150 unless it says
        ReplacedKind::Frame if cx.doc.is_tag(cx.boxes[id].node, "audio") => Some((attr_num("width").unwrap_or(300.0), 54.0)),
        ReplacedKind::Frame => Some((attr_num("width").unwrap_or(300.0), attr_num("height").unwrap_or(150.0))),
        // V8: the sizes Chrome gives controls without CSS sizes (Blink's `LayoutTextControl`, menu list, file input)
        ReplacedKind::TextInput | ReplacedKind::Password => {
            let size = attr_num("size").unwrap_or(20.0);
            Some((field_width(cx, &s, size, true), line))
        }
        ReplacedKind::Checkbox | ReplacedKind::Radio => Some((13.0, 13.0)),
        ReplacedKind::Range => Some((129.0, 16.0)),
        ReplacedKind::TextArea => {
            let cols = attr_num("cols").unwrap_or(20.0);
            let rows = attr_num("rows").unwrap_or(2.0);
            Some((field_width(cx, &s, cols, false), rows * line))
        }
        ReplacedKind::Select => {
            // the widest option's text (whole pixels) + room for the arrow; as tall as the font (its line gap and
            // `line-height` do not count) + 1 px above and below
            let mut widest: f32 = 0.0;
            if node != NONE {
                for d in doc.descendants(node) {
                    if doc.is_tag(d, "option") {
                        let t = crate::dom::collapse_ws(&doc.text_content(d));
                        widest = fmax(widest, inline::text_width(cx, &t, &s));
                    }
                }
            }
            let m = cx.font_metrics(&s);
            let native = !s.appearance_none;
            Some((ceilf(widest - 0.01) + if native { 20.0 } else { 0.0 }, m.ascent + m.descent + if native { 2.0 } else { 0.0 }))
        }
        ReplacedKind::SubmitButton => {
            let label = field_label(cx, id);
            Some((inline::text_width(cx, &label, &s), line))
        }
        // a file input: 34 digit widths wide, as tall as its button
        ReplacedKind::File => {
            // (text is measured at quarter pixels: 13.333 px as 13.25; Chrome's width is from the exact size)
            let q = super::paint::size4(s.font_size) as f32 / 4.0;
            let zero = inline::text_width(cx, "0", &s) * if q > 0.0 { s.font_size / q } else { 1.0 };
            Some((ceilf(34.0 * zero - 0.01), file_button(cx, &s).3))
        }
        ReplacedKind::Color => Some((44.0, 23.0)),
        ReplacedKind::Progress => Some((10.0 * s.font_size, s.font_size)),
        ReplacedKind::Meter => Some((5.0 * s.font_size, s.font_size)),
        ReplacedKind::Hr | ReplacedKind::Other => Some((100.0, s.font_size)),
    };
    // only pictures keep their natural ratio: a form control made wider (width: 300px) must
    // not get taller (every search box grew / its text shrank inside the padding)
    let has_ratio = matches!(rk, ReplacedKind::Image | ReplacedKind::Svg);
    let ratio = natural.filter(|_| has_ratio).and_then(|(w, h)| if w > 0.0 && h > 0.0 { Some(w / h) } else { None }).or(s.aspect_ratio);
    let spec_w = s.width.resolve(cb_w).map(|w| if s.box_border { fmax(0.0, w - hb) } else { w });
    let spec_h = match s.height {
        Len::Val(px, pct) => {
            if pct != 0.0 {
                cb_h.map(|c| px + pct * c)
            } else {
                Some(px)
            }
        }
        _ => None,
    }
    .map(|h| if s.box_border { fmax(0.0, h - vb) } else { h });
    let (mut w, mut h) = match (spec_w, spec_h) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, ratio.map(|r| w / r).unwrap_or(natural.map(|n| n.1).unwrap_or(0.0))),
        (None, Some(h)) => (ratio.map(|r| h * r).unwrap_or(natural.map(|n| n.0).unwrap_or(0.0)), h),
        (None, None) => natural.unwrap_or((0.0, 0.0)),
    };
    // max-width: 100% on images is everywhere; keep the ratio when it bites
    let conv = |v: f32| if s.box_border { fmax(0.0, v - hb) } else { v };
    if let Some(mx) = s.max_width.resolve(cb_w) {
        let mx = conv(mx);
        if w > mx {
            if spec_h.is_none() {
                if let Some(r) = ratio {
                    h = mx / r;
                }
            }
            w = mx;
        }
    }
    if let Some(mn) = s.min_width.resolve(cb_w) {
        w = fmax(w, conv(mn));
    }
    if let Some(mh) = s.max_height.resolve(cb_h.unwrap_or(f32::MAX)) {
        let mh = if s.box_border { fmax(0.0, mh - vb) } else { mh };
        if h > mh {
            if spec_w.is_none() {
                if let Some(r) = ratio {
                    w = mh * r;
                }
            }
            h = mh;
        }
    }
    (w + hb, h + vb)
}

/// The whole number at or above `v`.
pub(crate) fn ceilf(v: f32) -> f32 {
    let f = crate::css::values::floorf(v);
    if f < v { f + 1.0 } else { f }
}

/// The content width Chrome gives a text field of `n` characters (V8, Blink's `LayoutTextControl`): `n` average
/// character widths of its face, plus for one line the face's bounding box width less one average (IE's extra
/// room), for a text area the scroll bar (15 px); whole pixels. Chrome's average is the face's own when its
/// fraction is under a half and the next whole pixel from a half up (what its sizes come out as); a face without
/// an average counts the width of "0" and adds nothing.
pub(crate) fn field_width(cx: &LayoutCtx, s: &ComputedStyle, n: f32, single_line: bool) -> f32 {
    let px = s.font_size;
    let (avg, bbox) = cx.measure.char_widths(super::font_key(s)).unwrap_or((1187.0 / 2048.0, 3780.0 / 2048.0));
    let n = fmax(1.0, n);
    let w = if avg > 0.0 {
        let a = avg * px;
        let a = if a - crate::css::values::floorf(a) >= 0.5 { ceilf(a) } else { a };
        let extra = if single_line { crate::css::values::round_i(bbox * px) as f32 - a } else { 15.0 };
        n * a + extra
    } else {
        n * inline::text_width(cx, "0", s) + if single_line { 0.0 } else { 15.0 }
    };
    ceilf(w - 0.001)
}

/// A file input's button (V8): (padding left + right + border, padding top + border, the button's width, its
/// height) - from `::file-selector-button` when the page styles it, else Chrome's button (padding 1px 6px, border
/// 2px; text in the input's font).
pub(crate) fn file_button(cx: &LayoutCtx, s: &ComputedStyle) -> (f32, f32, f32, f32) {
    let label_w = inline::text_width(cx, "Choose File", s);
    let line = cx.line_height(s);
    match s.file_button.as_deref() {
        Some(b) => {
            let res = |l: &Len| l.resolve(0.0).unwrap_or(0.0);
            let bw = |i: usize| if b.border_style[i] == crate::css::style::BorderStyle::None { 0.0 } else { b.border_width[i] };
            let (pl, pr, pt, pb) = (res(&b.padding[3]), res(&b.padding[1]), res(&b.padding[0]), res(&b.padding[2]));
            let lw = inline::text_width(cx, "Choose File", b);
            let h = cx.line_height(b) + pt + pb + bw(0) + bw(2);
            (pl + pr + bw(1) + bw(3), pt + bw(0), lw + pl + pr + bw(1) + bw(3), h)
        }
        None => (16.0, 3.0, label_w + 16.0, line + 6.0),
    }
}

/// Label text of a button-like input.
pub fn field_label(cx: &LayoutCtx, id: BoxId) -> String {
    let node = cx.boxes[id].node;
    if node == NONE {
        return String::new();
    }
    let doc = cx.doc;
    if let Some(v) = doc.element(node).and_then(|e| e.value.clone()) {
        return v;
    }
    if let Some(v) = doc.attr(node, "value") {
        return String::from(v);
    }
    let ty = doc.attr(node, "type").unwrap_or("submit").to_ascii_lowercase();
    String::from(match ty.as_str() {
        "reset" => "Reset",
        "button" => "",
        _ => "Submit",
    })
}

/// Lays out a block-level box (any kind) at `a.y` inside the containing block.
pub fn layout_block_level(cx: &mut LayoutCtx, id: BoxId, a: Args, floats: &mut Floats) {
    super::lp_count(9);
    cx.steps += 1;
    box_model(cx, id, a.cb_w);
    let s = cx.boxes[id].style.clone();
    let kind = cx.boxes[id].kind.clone();
    let (ml, mr) = (cx.boxes[id].margin[3], cx.boxes[id].margin[1]);
    if let Kind::Table = kind {
        // tables are BFC roots too: lay out in the band beside floats
        let mut a = a;
        if !floats.is_empty() && a.mode == WidthMode::Fill {
            let (l, r) = floats.band(a.y, 1.0, a.cb_x, a.cb_x + a.cb_w);
            if l > a.cb_x || r < a.cb_x + a.cb_w {
                a.cb_x = l;
                a.cb_w = fmax(0.0, r - l);
            }
        }
        table::layout_table(cx, id, a, floats);
        return;
    }
    let mut x = a.cb_x + ml;
    let mut w;
    let mut avail = a.cb_w - ml - mr;
    // block formatting context roots avoid floats
    let bfc = s.establishes_bfc() || matches!(kind, Kind::Replaced(_));
    if bfc && !floats.is_empty() && a.mode == WidthMode::Fill {
        let (l, r) = floats.band(a.y, 1.0, a.cb_x, a.cb_x + a.cb_w);
        if l > a.cb_x || r < a.cb_x + a.cb_w {
            x = fmax(x, l + ml);
            avail = fmax(0.0, r - x - mr);
        }
    }
    if let Kind::Replaced(rk) = kind {
        let (rw, rh) = match a.mode {
            WidthMode::Exact(ew) => {
                let (_, h0) = replaced_size(cx, id, rk, a.cb_w, a.cb_h);
                (ew, a.forced_h.unwrap_or(h0))
            }
            _ => {
                let (w0, h0) = replaced_size(cx, id, rk, a.cb_w, a.cb_h);
                (w0, a.forced_h.unwrap_or(h0))
            }
        };
        w = rw;
        if a.mode == WidthMode::Fill {
            // block-level replaced: auto margins center it
            let lauto = s.margin[3].is_auto();
            let rauto = s.margin[1].is_auto();
            if lauto && rauto {
                x = a.cb_x + fmax(0.0, (a.cb_w - w) / 2.0);
            } else if lauto {
                x = a.cb_x + fmax(0.0, a.cb_w - w - mr);
            }
        }
        let b = &mut cx.boxes[id];
        b.x = x;
        b.y = a.y;
        b.w = w;
        b.h = rh;
        b.baseline = rh;
        b.laid_out = true;
        return;
    }
    let spec_w = specified_width(cx, id, a.cb_w);
    w = match a.mode {
        WidthMode::Exact(ew) => ew,
        WidthMode::Fill => spec_w.unwrap_or(avail),
        WidthMode::Shrink => match spec_w {
            Some(sw) => sw,
            None => shrink_to_fit(cx, id, avail),
        },
    };
    if !matches!(a.mode, WidthMode::Exact(_)) {
        w = clamp_w(cx, id, w, a.cb_w);
    }
    if a.mode == WidthMode::Fill && spec_w.is_some() || (a.mode == WidthMode::Fill && w < avail - 0.5) {
        let lauto = s.margin[3].is_auto();
        let rauto = s.margin[1].is_auto();
        let free = a.cb_w - w - ml - mr;
        if lauto && rauto {
            x = a.cb_x + fmax(0.0, free / 2.0);
            let m = fmax(0.0, free / 2.0);
            cx.boxes[id].margin[3] = m;
            cx.boxes[id].margin[1] = m;
        } else if lauto {
            x = a.cb_x + fmax(0.0, free) + ml;
            cx.boxes[id].margin[3] = fmax(0.0, free);
        }
    }
    {
        let b = &mut cx.boxes[id];
        b.x = x;
        b.y = a.y;
        b.w = w;
    }
    let own_h = a.forced_h.or_else(|| specified_height(cx, id, a.cb_h));
    let vb = cx.boxes[id].vbox();
    // `aspect-ratio` with an auto height: the height from the width is definite for the children's percentages
    // (bitesize's `aspect-ratio: 1` cards: a `height: 100%` picture inside), the content may still make it taller
    let ratio_h = match (own_h, s.aspect_ratio) {
        (None, Some(r)) if r > 0.0 && w > 0.0 => {
            let hb = cx.boxes[id].hbox();
            Some(if s.box_border { w / r } else { fmax(0.0, w - hb) / r + vb })
        }
        _ => None,
    };
    let child_cb_h = own_h.or(ratio_h).map(|h| fmax(0.0, h - vb));
    let iso = bfc || a.mode != WidthMode::Fill;
    // a flex container whose height is auto still sizes its items into its min / max height
    let lim = if iso && own_h.is_none() && matches!(cx.boxes[id].kind, Kind::Flex) { Some(auto_height_limits(cx, id, a.cb_h)) } else { None };
    // S2: content laid out with nothing from outside (its own formatting context, or no float reaching it) is
    // kept for the next pass, and taken from the last one when its subtree did not change
    let free = iso || floats.bottom(true, true) <= a.y + 0.001;
    let key = super::reuse::Key { cw: cx.boxes[id].content_w(), cb_h: child_cb_h, lim, iso, esc_top: cx.boxes[id].top_escaped };
    let taken = if free { super::reuse::take(cx, id, &key) } else { None };
    let content_h = if let Some(h) = taken {
        h
    } else if iso {
        let mut own = Floats::default();
        let ch = if let Some(lim) = lim { flex::layout_flex_limited(cx, id, None, Some(lim)) } else { layout_content(cx, id, &mut own, child_cb_h) };
        let cy = cx.boxes[id].content_y();
        let fb = own.bottom(true, true);
        let mut h = if fb > f32::MIN { fmax(ch, fb - cy) } else { ch };
        // `-webkit-line-clamp` (V7): the height of the first lines, the last of them ending in "..." (kept with
        // the content, so a reused subtree is not clamped twice)
        if s.line_clamp > 0 && s.box_vertical {
            if let Some(bottom) = clamp_lines(cx, id, s.line_clamp as usize) {
                h = fmax(0.0, bottom - cy);
            }
        }
        super::reuse::keep(cx, id, key, h);
        h
    } else {
        let h = layout_content(cx, id, floats, child_cb_h);
        if free {
            super::reuse::keep(cx, id, key, h);
        } else {
            // floats reached it: what it holds now is not what a key could give again
            cx.boxes[id].rec = None;
        }
        h
    };
    let mut h = match own_h {
        Some(h) => h,
        None => {
            let auto = content_h + vb;
            match ratio_h {
                // (its minimum height is its content's unless it scrolls: CSS Sizing 4 `min-height: auto`)
                Some(rh) if s.overflow_y == crate::css::style::Overflow::Visible => fmax(rh, auto),
                Some(rh) => rh,
                None => auto,
            }
        }
    };
    if a.forced_h.is_none() {
        h = clamp_h(cx, id, h, a.cb_h);
    }
    cx.boxes[id].h = h;
    cx.boxes[id].laid_out = true;
    let bl = first_or_last_baseline(cx, id, false).unwrap_or(h);
    cx.boxes[id].baseline = bl;
}

/// A line clamp of `n` lines in box `id` (V7): the lines are counted in its own inline content or through its
/// in-flow block children in order; when more comes after line `n`, that line ends in an ellipsis. The bottom of
/// line `n` (None = `n` lines or fewer).
fn clamp_lines(cx: &mut LayoutCtx, id: BoxId, n: usize) -> Option<f32> {
    // (box, line) of every line in order, until one past the `n`th
    fn walk(cx: &LayoutCtx, b: BoxId, out: &mut Vec<(BoxId, usize)>, want: usize) {
        if out.len() > want {
            return;
        }
        let bx = &cx.boxes[b];
        if !bx.lines.is_empty() {
            for li in 0..bx.lines.len() {
                out.push((b, li));
                if out.len() > want {
                    return;
                }
            }
            return;
        }
        for &k in &bx.children {
            let kb = &cx.boxes[k];
            if kb.is_abs() || kb.is_float() || !kb.laid_out || !kb.is_block_level() {
                continue;
            }
            walk(cx, k, out, want);
        }
    }
    let mut found: Vec<(BoxId, usize)> = Vec::new();
    walk(cx, id, &mut found, n);
    if found.len() <= n {
        return None;
    }
    let (b, li) = found[n - 1];
    let right = cx.boxes[b].content_x() + cx.boxes[b].content_w();
    let mut line = core::mem::take(&mut cx.boxes[b].lines[li]);
    super::inline::clamp_ellipsis(cx, &mut line, right);
    let bottom = line.y + line.h;
    cx.boxes[b].lines[li] = line;
    // the boxes between keep their bottom padding and border under the line
    let mut extra = 0.0;
    let mut k = b;
    while k != id && k != usize::MAX {
        let kb = &cx.boxes[k];
        extra += kb.padding[2] + kb.border[2];
        k = kb.parent;
    }
    Some(bottom + extra)
}

/// Baseline of the first / last line inside `id`, relative to its border top.
pub fn first_or_last_baseline(cx: &LayoutCtx, id: BoxId, first: bool) -> Option<f32> {
    let b = &cx.boxes[id];
    if !b.lines.is_empty() {
        let l = if first { b.lines.first() } else { b.lines.last() }?;
        return Some(l.baseline - b.y);
    }
    let kids: Vec<BoxId> = if first { b.children.clone() } else { b.children.iter().rev().copied().collect() };
    for k in kids {
        let kb = &cx.boxes[k];
        if kb.is_abs() || kb.is_float() || !kb.laid_out {
            continue;
        }
        if let Some(bl) = first_or_last_baseline(cx, k, first) {
            return Some(kb.y + bl - b.y);
        }
    }
    None
}

/// Lays out the content of a laid-out-width box; returns content height.
pub fn layout_content(cx: &mut LayoutCtx, id: BoxId, floats: &mut Floats, cb_h: Option<f32>) -> f32 {
    super::lp_count(10);
    let kind = cx.boxes[id].kind.clone();
    match kind {
        Kind::Flex => flex::layout_flex(cx, id, cb_h),
        Kind::Grid => grid::layout_grid(cx, id, cb_h),
        Kind::Table => 0.0,
        Kind::Replaced(_) | Kind::Text(_) | Kind::Break => 0.0,
        _ => {
            let (x0, w, y0) = {
                let b = &cx.boxes[id];
                (b.content_x(), b.content_w(), b.content_y())
            };
            if cx.boxes[id].inline_ctx {
                inline::layout_lines(cx, id, x0, w, y0, floats).height
            } else if super::multicol::active(&cx.boxes[id].style) {
                match super::multicol::layout_multicol(cx, id, x0, w, y0, cb_h) {
                    Some(h) => h,
                    None => layout_flow(cx, id, x0, w, y0, floats, cb_h),
                }
            } else {
                layout_flow(cx, id, x0, w, y0, floats, cb_h)
            }
        }
    }
}

/// Box `id` lets the margin of its first (`top`) / last in-flow child go through its edge (CSS 2.1 8.3.1): a block
/// container in the flow, not a formatting context of its own, no border or padding on that side (and for the
/// bottom, an auto height without a minimum).
pub(crate) fn margins_pass(cx: &LayoutCtx, id: BoxId, top: bool) -> bool {
    let b = &cx.boxes[id];
    let s = &b.style;
    if !matches!(b.kind, Kind::Block) || b.inline_ctx || b.atomic || id == 0 || s.establishes_bfc() || super::multicol::active(s) {
        return false;
    }
    // a flex or grid item is a formatting context of its own (its last child's margin stays inside it)
    if b.parent != usize::MAX && matches!(cx.boxes[b.parent].kind, Kind::Flex | Kind::Grid) {
        return false;
    }
    if top {
        b.border[0] <= 0.0 && b.padding[0] <= 0.0
    } else {
        b.border[2] <= 0.0 && b.padding[2] <= 0.0 && matches!(s.height, Len::Auto) && s.min_height.resolve(0.0).map(|v| v <= 0.0).unwrap_or(true)
    }
}

/// The top margins that collapse with box `k`'s own (box model done against `cb_w`): those of its first in-flow
/// child, of that one's first child, ... as long as each lets them through.
fn top_chain(cx: &mut LayoutCtx, k: BoxId, cb_w: f32) -> f32 {
    let mut esc = 0.0f32;
    let mut cur = k;
    let mut w = cb_w;
    for _ in 0..32 {
        if !margins_pass(cx, cur, true) {
            break;
        }
        // the content width the children see (an estimate for `%` margins: the width an auto block fills)
        let cw = {
            let b = &cx.boxes[cur];
            let bw = specified_width(cx, cur, w).unwrap_or(w - b.margin[1] - b.margin[3]);
            fmax(0.0, bw - b.hbox())
        };
        // the first in-flow child; empty ones before it let their margins through (all of them collapse together)
        let kids = cx.boxes[cur].children.clone();
        let mut next = None;
        for c in kids {
            if cx.boxes[c].is_abs() || cx.boxes[c].is_float() {
                continue;
            }
            if !cx.boxes[c].is_block_level() || cx.boxes[c].style.clear != Clear::None {
                break;
            }
            box_model(cx, c, cw);
            esc = collapse(esc, cx.boxes[c].margin[0]);
            if empty_block(cx, c, cw, 0) {
                esc = collapse(esc, cx.boxes[c].margin[2]);
                continue;
            }
            next = Some(c);
            break;
        }
        let Some(c) = next else { break };
        cur = c;
        w = cw;
    }
    esc
}

/// A block that will be empty and lets margins collapse through it (CSS 2.1 8.3.1), told before it is laid out:
/// no border or padding on top or bottom, no height or minimum height, not a formatting context of its own, no text,
/// only children that are empty the same way (or out of the flow).
pub(crate) fn empty_block(cx: &mut LayoutCtx, id: BoxId, cb_w: f32, depth: u32) -> bool {
    if depth > 12 {
        return false;
    }
    {
        let b = &cx.boxes[id];
        let s = &b.style;
        if !matches!(b.kind, Kind::Block) || b.atomic || s.establishes_bfc() || super::multicol::active(s) {
            return false;
        }
        if !matches!(s.height, Len::Auto) && s.height.resolve(0.0).map(|v| v > 0.0).unwrap_or(true) {
            return false;
        }
        if s.min_height.resolve(0.0).map(|v| v > 0.0).unwrap_or(true) && !matches!(s.min_height, Len::Auto) {
            return false;
        }
        if s.display == crate::css::style::Display::ListItem {
            return false;
        }
    }
    box_model(cx, id, cb_w);
    let b = &cx.boxes[id];
    if b.border[0] + b.border[2] + b.padding[0] + b.padding[2] > 0.0 {
        return false;
    }
    let cw = fmax(0.0, cb_w - b.margin[1] - b.margin[3] - b.hbox());
    let kids = b.children.clone();
    for c in kids {
        let cb = &cx.boxes[c];
        if cb.is_abs() || cb.is_float() {
            continue;
        }
        match &cb.kind {
            Kind::Text(t) if t.chars().all(|ch| matches!(ch, ' ' | '\n' | '\t' | '\r' | '\u{c}')) && !cb.style.white_space.preserves_spaces() => continue,
            Kind::Block => {
                if !empty_block(cx, c, cw, depth + 1) {
                    return false;
                }
            }
            _ => return false,
        }
    }
    true
}

pub(crate) fn layout_flow(cx: &mut LayoutCtx, id: BoxId, x0: f32, w: f32, y0: f32, floats: &mut Floats, cb_h: Option<f32>) -> f32 {
    let kids = cx.boxes[id].children.clone();
    let mut y = y0;
    let mut prev_mb = 0.0f32;
    let mut any = false;
    // the first in-flow child's top margin went out through this box's top (its parent counted it)
    let mut first_out = cx.boxes[id].top_escaped;
    for k in kids {
        if cx.boxes[k].is_abs() {
            cx.boxes[k].static_pos = (x0, y + prev_mb);
            cx.pending_abs.push(k);
            cx.boxes[k].queued = true;
            continue;
        }
        if cx.boxes[k].is_float() {
            place_float(cx, k, x0, w, y + if any { prev_mb } else { 0.0 }, floats);
            continue;
        }
        box_model(cx, k, w);
        let clear = cx.boxes[k].style.clear;
        // its own top margin with those of its first children that go through it; the first child of a box
        // whose margins went out on top sits at the top of the content box
        let pass = margins_pass(cx, k, true) && clear == Clear::None;
        let mt = if first_out && clear == Clear::None {
            0.0
        } else if pass {
            let chain = top_chain(cx, k, w);
            collapse(cx.boxes[k].margin[0], chain)
        } else {
            cx.boxes[k].margin[0]
        };
        // empty children before the first one with content: their margins went out with ours too
        // (`top_chain` walked through them the same way)
        let went_out = first_out && clear == Clear::None && cx.boxes[k].is_block_level() && empty_block(cx, k, w, 0);
        first_out = went_out;
        cx.boxes[k].top_escaped = pass;
        let mut child_y = y + collapse(prev_mb, mt);
        // clearance: the box goes below the floats (and an empty one then holds this box open to there)
        let mut cleared = false;
        if clear != Clear::None {
            let fb = floats.bottom(matches!(clear, Clear::Left | Clear::Both), matches!(clear, Clear::Right | Clear::Both));
            if fb > child_y {
                child_y = fb;
                cleared = true;
            }
        }
        if !floats.is_empty() {
            child_y = bfc_below_floats(cx, k, x0, w, child_y, floats);
        }
        layout_block_level(cx, k, Args { cb_x: x0, cb_w: w, y: child_y, cb_h, mode: WidthMode::Fill, forced_h: None }, floats);
        let (h, vb, mb, through) = {
            let b = &cx.boxes[k];
            // (with the bottom margin of its last child that went through its bottom)
            // an empty block lets its margins collapse through it (CSS 2.1 8.3.1): no lines, no height, no
            // border or padding, not a formatting context of its own; children that are themselves empty (or out
            // of the flow) do not stop it
            let through = b.lines.is_empty()
                && matches!(b.kind, Kind::Block)
                && !b.style.establishes_bfc()
                && (b.children.is_empty() || b.children.iter().all(|&c| cx.boxes[c].is_abs() || cx.boxes[c].is_float() || (cx.boxes[c].h <= 0.01 && cx.boxes[c].is_block_level())));
            (b.h, b.vbox(), collapse(b.margin[2], b.esc_mb), through)
        };
        if h <= 0.01 && vb <= 0.01 && through && !cleared && went_out {
            // (counted above this box)
            continue;
        }
        if h <= 0.01 && vb <= 0.01 && through && !cleared {
            // empty block: its margins collapse through
            prev_mb = collapse(collapse(prev_mb, mt), mb);
            continue;
        }
        any = true;
        y = child_y + h;
        prev_mb = mb;
    }
    // only empty children whose margins collapsed through them and went out through this box's top: nothing
    // is left inside it (and nothing goes out at the bottom again)
    if !any && cx.boxes[id].top_escaped {
        cx.boxes[id].esc_mb = 0.0;
        return 0.0;
    }
    // the last child's bottom margin goes out through this box's bottom (its parent collapses it with ours)
    if margins_pass(cx, id, false) {
        cx.boxes[id].esc_mb = prev_mb;
        return fmax(0.0, y - y0);
    }
    // else it stays inside (a formatting context, a bottom border or padding), also the collapsed-through
    // margins of empty children (CSS 2.1 10.6.3)
    cx.boxes[id].esc_mb = 0.0;
    fmax(0.0, y + prev_mb - y0)
}

/// A BFC root (table, overflow box, flex/grid...) that does not fit beside the floats at
/// `y` moves down until it fits (or below all floats). Only boxes with a known minimum width
/// (tables, a specified width) move; others shrink into the band.
fn bfc_below_floats(cx: &mut LayoutCtx, k: BoxId, x0: f32, w: f32, y: f32, floats: &Floats) -> f32 {
    let st = cx.boxes[k].style.clone();
    let is_table = matches!(cx.boxes[k].kind, Kind::Table);
    if !is_table && !st.establishes_bfc() {
        return y;
    }
    let (ml, mr) = (cx.boxes[k].margin[3], cx.boxes[k].margin[1]);
    let need = if is_table {
        let mn = intrinsic::intrinsic(cx, k).0;
        let spec = st.width.resolve(w).map(|v| if st.box_border { v } else { v + cx.boxes[k].hbox() }).unwrap_or(0.0);
        fmax(mn, spec)
    } else {
        match specified_width(cx, k, w) {
            Some(v) => v,
            None => return y,
        }
    } + ml + mr;
    let mut y = y;
    for _ in 0..64 {
        let (l, r) = floats.band(y, 1.0, x0, x0 + w);
        if (l <= x0 && r >= x0 + w) || r - l + 0.5 >= need {
            break;
        }
        match floats.next_edge(y) {
            Some(e) => y = e,
            None => break,
        }
    }
    y
}

/// Places a float at or below `y` inside [x0, x0 + w).
pub fn place_float(cx: &mut LayoutCtx, id: BoxId, x0: f32, w: f32, y: f32, floats: &mut Floats) {
    layout_float(cx, id, x0, w, y);
    position_float(cx, id, x0, w, y, floats);
}

/// Lays out a float's content (not yet placed); returns its margin-box width.
pub fn layout_float(cx: &mut LayoutCtx, id: BoxId, x0: f32, w: f32, y: f32) -> f32 {
    let mut own = Floats::default();
    let mode = if matches!(cx.boxes[id].kind, Kind::Replaced(_)) { WidthMode::Fill } else { WidthMode::Shrink };
    layout_block_level(cx, id, Args { cb_x: x0, cb_w: w, y, cb_h: None, mode, forced_h: None }, &mut own);
    let b = &cx.boxes[id];
    b.w + b.margin[1] + b.margin[3]
}

/// Places a laid-out float as high as `y` allows, beside the floats already there.
pub fn position_float(cx: &mut LayoutCtx, id: BoxId, x0: f32, w: f32, y: f32, floats: &mut Floats) {
    let (bw, bh, ml, mr, mt, mb, side, clear) = {
        let b = &cx.boxes[id];
        (b.w, b.h, b.margin[3], b.margin[1], b.margin[0], b.margin[2], b.style.float, b.style.clear)
    };
    let mbw = bw + ml + mr;
    let mbh = bh + mt + mb;
    let mut fy = y;
    if clear != Clear::None {
        let fb = floats.bottom(matches!(clear, Clear::Left | Clear::Both), matches!(clear, Clear::Right | Clear::Both));
        if fb > fy {
            fy = fb;
        }
    }
    let mut guard = 0;
    loop {
        let (l, r) = floats.band(fy, mbh, x0, x0 + w);
        if r - l >= mbw - 0.5 || guard > 64 {
            break;
        }
        match floats.next_edge(fy) {
            Some(n) => fy = n,
            None => break,
        }
        guard += 1;
    }
    let (l, r) = floats.band(fy, mbh, x0, x0 + w);
    let fx = if side == Float::Right { fmax(l, r - mbw) } else { l };
    let (ox, oy) = (cx.boxes[id].x, cx.boxes[id].y);
    shift_subtree(cx, id, fx + ml - ox, fy + mt - oy);
    if side == Float::Right {
        floats.right.push((fy, fy + mbh, fx));
    } else {
        floats.left.push((fy, fy + mbh, fx + mbw));
    }
}

/// Sizes an atomic inline (inline-block, image, form control) at a provisional
/// position; the line box moves it into place afterwards.
pub fn layout_atomic(cx: &mut LayoutCtx, id: BoxId, avail_w: f32) {
    let mut own = Floats::default();
    let mode = if matches!(cx.boxes[id].kind, Kind::Replaced(_)) { WidthMode::Fill } else { WidthMode::Shrink };
    layout_block_level(cx, id, Args { cb_x: 0.0, cb_w: avail_w, y: 0.0, cb_h: None, mode, forced_h: None }, &mut own);
    // replaced elements sit on the baseline with their bottom edge
    let is_replaced = matches!(cx.boxes[id].kind, Kind::Replaced(_));
    let (text_asc, text_desc) = if is_replaced { cx.text_metrics(&cx.boxes[id].style) } else { (0.0, 0.0) };
    let font = if is_replaced { cx.font_metrics(&cx.boxes[id].style) } else { FontM { ascent: 0.0, descent: 0.0, normal: 0.0, exact: false } };
    let file_top = if matches!(cx.boxes[id].kind, Kind::Replaced(ReplacedKind::File)) { file_button(cx, &cx.boxes[id].style.clone()).1 } else { 0.0 };
    let b = &mut cx.boxes[id];
    if is_replaced {
        let rk = match b.kind {
            Kind::Replaced(r) => r,
            _ => ReplacedKind::Other,
        };
        let top = b.border[0] + b.padding[0];
        let ch = b.content_h();
        // text-like controls: baseline on their text, the line centred in the content box (Chrome's inner editor)
        b.baseline = match rk {
            ReplacedKind::TextInput | ReplacedKind::Password | ReplacedKind::SubmitButton => top + (ch - (text_asc + text_desc)) / 2.0 + text_asc,
            ReplacedKind::Select => top + (ch - (font.ascent + font.descent)) / 2.0 + font.ascent,
            ReplacedKind::File => top + file_top + text_asc,
            _ => b.h,
        };
    } else if !matches!(b.style.overflow_x, crate::css::style::Overflow::Visible) {
        b.baseline = b.h;
    }
}

pub fn shift_subtree(cx: &mut LayoutCtx, id: BoxId, dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    let mut stack = alloc::vec![id];
    while let Some(b) = stack.pop() {
        let bx = &mut cx.boxes[b];
        bx.x += dx;
        bx.y += dy;
        bx.static_pos.0 += dx;
        bx.static_pos.1 += dy;
        if let Some(r) = bx.rec.as_mut() {
            r.cx0 += dx;
            r.cy0 += dy;
        }
        for l in bx.lines.iter_mut() {
            l.y += dy;
            l.baseline += dy;
            for r in l.runs.iter_mut() {
                r.x += dx;
                r.y += dy;
            }
            for d in l.decos.iter_mut() {
                d.x += dx;
                d.y += dy;
            }
        }
        stack.extend(bx.children.iter().copied());
    }
}

pub fn subtree_bottom(cx: &LayoutCtx, id: BoxId) -> f32 {
    let mut m = 0.0f32;
    let mut stack = alloc::vec![id];
    while let Some(b) = stack.pop() {
        let bx = &cx.boxes[b];
        if bx.style.position == Position::Fixed || bx.style.transform_hidden {
            continue;
        }
        if !bx.laid_out && !matches!(bx.kind, Kind::Inline | Kind::Text(_) | Kind::Break) {
            continue;
        }
        if bx.laid_out {
            m = fmax(m, bx.y + bx.h);
        }
        if let Some(l) = bx.lines.last() {
            m = fmax(m, l.y + l.h);
        }
        // hidden overflow clips descendants
        if bx.laid_out && b != id && cx.clips_overflow(b) && !matches!(bx.kind, Kind::Text(_)) {
            continue;
        }
        stack.extend(bx.children.iter().copied());
    }
    m
}

fn containing_block(cx: &LayoutCtx, id: BoxId) -> (f32, f32, f32, f32) {
    if cx.boxes[id].style.position == Position::Fixed {
        return (0.0, 0.0, cx.vw, cx.vh);
    }
    let mut p = cx.boxes[id].parent;
    while p != usize::MAX {
        let b = &cx.boxes[p];
        if b.style.position != Position::Static && b.laid_out {
            return (b.x + b.border[3], b.y + b.border[0], fmax(0.0, b.w - b.border[1] - b.border[3]), fmax(0.0, b.h - b.border[0] - b.border[2]));
        }
        if b.parent == usize::MAX {
            break;
        }
        p = b.parent;
    }
    (0.0, 0.0, cx.vw, cx.vh)
}

pub fn layout_abs_all(cx: &mut LayoutCtx) {
    let _g = super::LpGuard::new(7);
    // A box laid out more than once (flex measures its items first) queues its absolute
    // children again each time: only the last queued static position is current, and
    // each one is laid out once.
    let mut done = alloc::vec![false; cx.boxes.len()];
    let mut i = 0;
    while i < cx.pending_abs.len() {
        let id = cx.pending_abs[i];
        i += 1;
        if i > 20_000 {
            break;
        }
        if id >= done.len() {
            done.resize(id + 1, false);
        }
        if done[id] {
            continue;
        }
        done[id] = true;
        layout_abs(cx, id);
    }
    cx.pending_abs.clear();
}

fn layout_abs(cx: &mut LayoutCtx, id: BoxId) {
    let (cbx, cby, cbw, cbh) = containing_block(cx, id);
    box_model(cx, id, cbw);
    let s = cx.boxes[id].style.clone();
    let ins = |i: usize, base: f32| s.inset[i].resolve(base);
    let (l, r, t, bt) = (ins(3, cbw), ins(1, cbw), ins(0, cbh), ins(2, cbh));
    let (ml, mr, mt, mb) = {
        let b = &cx.boxes[id];
        (b.margin[3], b.margin[1], b.margin[0], b.margin[2])
    };
    let is_replaced = matches!(cx.boxes[id].kind, Kind::Replaced(_));
    let spec_w = specified_width(cx, id, cbw);
    let width = if is_replaced {
        None
    } else {
        Some(match spec_w {
            Some(w) => clamp_w(cx, id, w, cbw),
            None => match (l, r) {
                (Some(l), Some(r)) => clamp_w(cx, id, fmax(0.0, cbw - l - r - ml - mr), cbw),
                _ => {
                    let avail = fmax(0.0, cbw - l.unwrap_or(0.0) - r.unwrap_or(0.0) - ml - mr);
                    let w = shrink_to_fit(cx, id, avail);
                    clamp_w(cx, id, w, cbw)
                }
            },
        })
    };
    let spec_h = specified_height(cx, id, Some(cbh));
    // its min / max height apply to a height it is given too (Apple's bar: `height: 48px; max-height: 44px`)
    let forced_h = match (spec_h, t, bt) {
        (Some(h), _, _) => Some(clamp_h(cx, id, h, Some(cbh))),
        (None, Some(t), Some(b)) if !is_replaced => Some(clamp_h(cx, id, fmax(0.0, cbh - t - b - mt - mb), Some(cbh))),
        _ => None,
    };
    let mut own = Floats::default();
    let mode = match width {
        Some(w) => WidthMode::Exact(w),
        None => WidthMode::Fill,
    };
    layout_block_level(cx, id, Args { cb_x: 0.0, cb_w: cbw, y: 0.0, cb_h: Some(cbh), mode, forced_h }, &mut own);
    let (bw, bh) = (cx.boxes[id].w, cx.boxes[id].h);
    let (sx, sy) = cx.boxes[id].static_pos;
    let x = match (l, r) {
        (Some(l), _) => cbx + l + ml,
        (None, Some(r)) => cbx + cbw - r - mr - bw,
        _ => sx + ml,
    };
    let lauto = s.margin[3].is_auto() && s.margin[1].is_auto() && l.is_some() && r.is_some();
    let x = if lauto { cbx + l.unwrap() + fmax(0.0, (cbw - l.unwrap() - r.unwrap() - bw) / 2.0) } else { x };
    // `top` and `bottom` set with both vertical margins auto: the box sits in the middle (CSS 2.1 10.6.4: equal
    // margins, negative ones too)
    let tauto = s.margin[0].is_auto() && s.margin[2].is_auto() && t.is_some() && bt.is_some();
    let y = match (t, bt) {
        (Some(t), Some(b)) if tauto => cby + t + (cbh - t - b - bh) / 2.0,
        (Some(t), _) => cby + t + mt,
        (None, Some(b)) => cby + cbh - b - mb - bh,
        _ => sy + mt,
    };
    let (ox, oy) = (cx.boxes[id].x, cx.boxes[id].y);
    shift_subtree(cx, id, x - ox, y - oy);
    // shift_subtree moves static positions too; the box's own one is where it would sit in
    // its parent's flow and must not move with the box (a second layout would double it)
    cx.boxes[id].static_pos = (sx, sy);
}

pub fn layout_root(cx: &mut LayoutCtx, root: BoxId, vw: f32, vh: f32) {
    let mut floats = Floats::default();
    // the root and body fill the viewport height for percentage heights
    layout_block_level(cx, root, Args { cb_x: 0.0, cb_w: vw, y: 0.0, cb_h: Some(vh), mode: WidthMode::Fill, forced_h: None }, &mut floats);
    let fb = floats.bottom(true, true);
    if fb > cx.boxes[root].y + cx.boxes[root].h {
        let r = &mut cx.boxes[root];
        r.h = fb - r.y;
    }
    layout_abs_all(cx);
    let _ = text_of;
}

/// Plain text of a node (helper for widgets).
pub fn text_of(doc: &Document, n: NodeId) -> String {
    match &doc.node(n).data {
        NodeData::Text(t) => t.clone(),
        _ => doc.text_content(n),
    }
}
