//! S2: lay out only what changed. Each pass pairs its new box tree with the last
//! pass's boxes; a box whose whole subtree is the same (same DOM nodes, kinds, texts, layout properties,
//! replaced inputs) and whose content is laid out with the same inputs (content width, definite height,
//! flex height limits, no outside floats) takes the last pass's results for its content, moved to where it
//! sits now, instead of laying it out again. Absolutely positioned boxes inside it are queued again (their
//! containing block may have changed); intrinsic widths of unchanged subtrees are taken as they were.

use super::*;

const NO: u32 = u32::MAX;

/// What a box's content was laid out with (the reuse key).
#[derive(Clone, Copy, Debug)]
pub struct Key {
    /// content-box width
    pub cw: f32,
    /// definite content height given to the children (`%` heights)
    pub cb_h: Option<f32>,
    /// min / max content height of a flex container with an auto height
    pub lim: Option<(f32, f32)>,
    /// laid out in a formatting context of its own (no outside floats)
    pub iso: bool,
    /// its first child's top margin went through its top edge (`LBox::top_escaped`)
    pub esc_top: bool,
}

fn near(a: f32, b: f32) -> bool {
    let d = a - b;
    d < 0.001 && d > -0.001
}

fn near_opt(a: Option<f32>, b: Option<f32>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => near(a, b),
        (None, None) => true,
        _ => false,
    }
}

impl Key {
    fn same(&self, o: &Key) -> bool {
        self.iso == o.iso
            && self.esc_top == o.esc_top
            && near(self.cw, o.cw)
            && near_opt(self.cb_h, o.cb_h)
            && match (self.lim, o.lim) {
                (Some(a), Some(b)) => near(a.0, b.0) && (a.1 == b.1 || near(a.1, b.1)),
                (None, None) => true,
                _ => false,
            }
    }
}

/// The last content layout of a box: its key, the content height it gave, and where the content box was
/// (moved along by `shift_subtree` and by a table cell's vertical alignment).
#[derive(Clone, Copy, Debug)]
pub struct Rec {
    pub key: Key,
    pub out: f32,
    pub cx0: f32,
    pub cy0: f32,
    /// the bottom margin that went through its bottom edge (`LBox::esc_mb`)
    pub esc: f32,
}

/// Counters of one pass (S1 render line).
#[derive(Clone, Copy, Default, Debug)]
pub struct Stats {
    /// subtrees taken from the last pass
    pub subtrees: u32,
    /// boxes in them
    pub boxes: u32,
    /// boxes of this pass's tree
    pub total: u32,
    /// boxes whose subtree was the same as the last pass's
    pub clean: u32,
}

pub struct Reuse<'p> {
    prev: &'p LayoutResult,
    /// new box -> old box
    pair: Vec<u32>,
    /// old box -> new box
    back: Vec<u32>,
    /// the new box and everything under it are the same as its old box
    clean: Vec<bool>,
    /// floats inside the box that join the formatting context the box is in
    floats_out: Vec<bool>,
    /// boxes copied in this pass (a box laid out twice - measured, then placed - is counted once)
    copied: Vec<bool>,
    pub stats: Stats,
}

fn tag(k: &Kind) -> u8 {
    match k {
        Kind::Block => 0,
        Kind::Inline => 1,
        Kind::Text(_) => 2,
        Kind::Break => 3,
        Kind::Replaced(_) => 4,
        Kind::Flex => 5,
        Kind::Grid => 6,
        Kind::Table => 7,
        Kind::RowGroup => 8,
        Kind::Row => 9,
        Kind::Cell => 10,
        Kind::Caption => 11,
    }
}

fn kind_eq(a: &Kind, b: &Kind) -> bool {
    match (a, b) {
        (Kind::Text(x), Kind::Text(y)) => x == y,
        (Kind::Replaced(x), Kind::Replaced(y)) => x == y,
        _ => tag(a) == tag(b),
    }
}

fn same_head(n: &LBox, o: &LBox) -> bool {
    n.node == o.node && n.generated == o.generated && tag(&n.kind) == tag(&o.kind)
}

fn box_eq(n: &LBox, o: &LBox) -> bool {
    n.node == o.node
        && kind_eq(&n.kind, &o.kind)
        && n.atomic == o.atomic
        && n.inline_ctx == o.inline_ctx
        && n.generated == o.generated
        && n.colspan == o.colspan
        && n.rowspan == o.rowspan
        && n.list_index == o.list_index
        && n.sig == o.sig
        && n.src == o.src
        && n.children.len() == o.children.len()
        && (Rc::ptr_eq(&n.style, &o.style) || (layout_eq(&n.style, &o.style) && paint_bits(&n.style) == paint_bits(&o.style)))
}

/// The paint properties layout reads: whether a background is there (a multi-column wrapper is looked through only
/// without one, an inline box with one keeps its line, an anonymous one gets its decoration).
fn paint_bits(s: &ComputedStyle) -> u8 {
    s.bg_color.is_transparent() as u8 | (s.bg_gradient.is_some() as u8) << 1 | (s.bg_image.is_some() as u8) << 2
}

/// A box whose content keeps its floats to itself (the floats under it do not reach its parent's lines).
fn holds_floats(b: &LBox) -> bool {
    match b.kind {
        // an inline box passes its floats on (`overflow` does not apply to it)
        Kind::Inline | Kind::Text(_) | Kind::Break => b.atomic,
        Kind::Block => b.atomic || b.is_float() || b.is_abs() || b.style.establishes_bfc(),
        _ => true,
    }
}

struct Fnv(u32);

impl Fnv {
    fn eat(&mut self, s: &[u8]) {
        for &c in s {
            self.0 ^= c as u32;
            self.0 = self.0.wrapping_mul(0x0100_0193);
        }
        self.0 ^= 0xff;
        self.0 = self.0.wrapping_mul(0x0100_0193);
    }
}

/// What a replaced box's size can depend on besides its style: the element's attributes (width / height /
/// viewBox / size / rows / value ...), its form state, a select's options and the picture's size if known.
/// Every pass signs its boxes, so the next pass can compare (the DOM has changed by then).
pub fn sign(cx: &mut LayoutCtx) {
    let doc = cx.doc;
    for i in 0..cx.boxes.len() {
        let b = &cx.boxes[i];
        let Kind::Replaced(rk) = b.kind else { continue };
        let mut h = Fnv(0x811c_9dc5);
        h.eat(&[rk as u8]);
        if b.node != NONE {
            if let Some(e) = doc.element(b.node) {
                for (k, v) in &e.attrs {
                    h.eat(k.as_bytes());
                    h.eat(v.as_bytes());
                }
                if let Some(v) = &e.value {
                    h.eat(b"\x01");
                    h.eat(v.as_bytes());
                }
                if let Some(c) = e.checked {
                    h.eat(&[2, c as u8]);
                }
            }
            if rk == ReplacedKind::Select {
                h.eat(doc.text_content(b.node).as_bytes());
            }
        }
        if let Some(u) = b.src.as_deref() {
            // the address too: a `<picture>` source picked by a media query changes with the window
            h.eat(u.as_bytes());
            // only a picture has a size to ask for: an inline `<svg>` keeps its markup in `src` (build.rs), and
            // asking for that made the host download "<defs>..</path>" as a picture address (11-08 .. 11-29)
            let size = if rk == ReplacedKind::Image { cx.images.natural_size_known(u) } else { None };
            match size {
                Some((w, ht)) => h.eat(&[3, w as u8, (w >> 8) as u8, (w >> 16) as u8, ht as u8, (ht >> 8) as u8, (ht >> 16) as u8]),
                None => h.eat(&[4]),
            }
        }
        cx.boxes[i].sig = h.0 | 1;
    }
}

impl<'p> Reuse<'p> {
    /// Pairs this pass's boxes (`cx.boxes`, built, not laid out) with `prev`'s, marks the unchanged subtrees
    /// and takes their intrinsic widths over.
    pub fn new(cx: &mut LayoutCtx, root: BoxId, prev: &'p LayoutResult) -> Option<Reuse<'p>> {
        let n = cx.boxes.len();
        if prev.boxes.is_empty() || prev.root >= prev.boxes.len() || root >= n || !same_head(&cx.boxes[root], &prev.boxes[prev.root]) {
            return None;
        }
        let mut pair = alloc::vec![NO; n];
        let mut back = alloc::vec![NO; prev.boxes.len()];
        // the paired boxes in preorder, and whether each one's children pair one to one in order
        let mut order: Vec<BoxId> = Vec::with_capacity(n);
        let mut exact = alloc::vec![false; n];
        let mut stack: Vec<(BoxId, usize)> = alloc::vec![(root, prev.root)];
        let mut found: Vec<(BoxId, usize)> = Vec::new();
        while let Some((nb, ob)) = stack.pop() {
            if nb >= n || ob >= prev.boxes.len() || pair[nb] != NO || back[ob] != NO {
                continue;
            }
            pair[nb] = ob as u32;
            back[ob] = nb as u32;
            order.push(nb);
            let nc = &cx.boxes[nb].children;
            let oc = &prev.boxes[ob].children;
            found.clear();
            if nc.len() == oc.len() && nc.iter().zip(oc.iter()).all(|(&a, &b)| a < n && b < prev.boxes.len() && same_head(&cx.boxes[a], &prev.boxes[b])) {
                exact[nb] = true;
                found.extend(nc.iter().copied().zip(oc.iter().copied()));
            } else {
                // children came or went: pair each new child with the next old one of the same node and kind
                let mut j = 0usize;
                for &a in nc.iter() {
                    if a >= n {
                        continue;
                    }
                    let end = core::cmp::min(oc.len(), j + 64);
                    if let Some(k) = (j..end).find(|&k| oc[k] < prev.boxes.len() && same_head(&cx.boxes[a], &prev.boxes[oc[k]])) {
                        found.push((a, oc[k]));
                        j = k + 1;
                    }
                }
            }
            stack.extend(found.iter().copied());
        }
        // children before their parents (the reverse of the preorder): a box is the same when it and its children
        // are; what it says goes up to its parent (a changed child, floats that reach the parent's lines)
        let mut clean = alloc::vec![false; n];
        let mut kid_changed = alloc::vec![false; n];
        let mut floats_out = alloc::vec![false; n];
        let mut stats = Stats { total: n as u32, ..Stats::default() };
        for &b in order.iter().rev() {
            let nb = &cx.boxes[b];
            let o = pair[b] as usize;
            let ob = &prev.boxes[o];
            let ok = exact[b] && !kid_changed[b] && box_eq(nb, ob);
            let up = nb.parent;
            if up < n {
                if !ok {
                    kid_changed[up] = true;
                }
                if nb.is_float() || (floats_out[b] && !holds_floats(nb)) {
                    floats_out[up] = true;
                }
            }
            if ok {
                clean[b] = true;
                stats.clean += 1;
                let intr = ob.intrinsic;
                cx.boxes[b].intrinsic = intr;
            }
        }
        Some(Reuse { prev, pair, back, clean, floats_out, copied: alloc::vec![false; n], stats })
    }
}

#[cfg(test)]
impl<'p> Reuse<'p> {
    pub fn debug(&self, b: BoxId) -> (u32, bool, bool) {
        (self.pair[b], self.clean[b], self.floats_out[b])
    }
}

/// Notes what `id`'s content was just laid out with (for the next pass).
pub fn keep(cx: &mut LayoutCtx, id: BoxId, key: Key, out: f32) {
    let b = &mut cx.boxes[id];
    let (cx0, cy0) = (b.content_x(), b.content_y());
    b.rec = Some(Rec { key, out, cx0, cy0, esc: b.esc_mb });
}

/// The last pass's content of `id` when its subtree and inputs did not change: copies it into this
/// pass's boxes (moved to the content box's new place) and gives the content height.
pub fn take(cx: &mut LayoutCtx, id: BoxId, key: &Key) -> Option<f32> {
    let LayoutCtx { reuse, boxes, pending_abs, images, .. } = cx;
    let r = reuse.as_mut()?;
    if id >= r.clean.len() || !r.clean[id] || (!key.iso && r.floats_out[id]) {
        return None;
    }
    let o = r.pair[id] as usize;
    let prev = r.prev;
    let ob = &prev.boxes[o];
    let rec = ob.rec?;
    if !rec.key.same(key) {
        return None;
    }
    let (ncx, ncy) = (boxes[id].content_x(), boxes[id].content_y());
    let (dx, dy) = (ncx - rec.cx0, ncy - rec.cy0);
    let back = &r.back;
    let map = |b: BoxId| -> BoxId {
        match back.get(b) {
            Some(&v) if v != NO => v as usize,
            _ => id,
        }
    };
    let moved_lines = |lines: &[inline::LineFrag]| -> Vec<inline::LineFrag> {
        lines
            .iter()
            .map(|l| inline::LineFrag {
                y: l.y + dy,
                h: l.h,
                baseline: l.baseline + dy,
                runs: l.runs.iter().map(|t| inline::TextRun { x: t.x + dx, y: t.y + dy, w: t.w, text: t.text.clone(), from: map(t.from), small: t.small }).collect(),
                decos: l.decos.iter().map(|d| inline::InlineDeco { from: map(d.from), x: d.x + dx, y: d.y + dy, w: d.w, h: d.h, first: d.first, last: d.last }).collect(),
                atomics: l.atomics.iter().map(|&a| map(a)).collect(),
            })
            .collect()
    };
    {
        let nb = &mut boxes[id];
        nb.lines = moved_lines(&ob.lines);
        nb.cols = ob.cols;
        nb.esc_mb = rec.esc;
        nb.rec = Some(Rec { key: *key, out: rec.out, cx0: ncx, cy0: ncy, esc: rec.esc });
    }
    let mut copied = 0u32;
    let mut stack: Vec<(BoxId, usize, bool)> = boxes[id].children.iter().copied().zip(ob.children.iter().copied()).map(|(a, b)| (a, b, false)).collect();
    let seen = &mut r.copied;
    while let Some((nb_id, ob_id, in_abs)) = stack.pop() {
        let ob = &prev.boxes[ob_id];
        if !seen[nb_id] {
            seen[nb_id] = true;
            copied += 1;
        }
        let abs;
        {
            let nb = &mut boxes[nb_id];
            nb.x = ob.x + dx;
            nb.y = ob.y + dy;
            nb.w = ob.w;
            nb.h = ob.h;
            nb.margin = ob.margin;
            nb.border = ob.border;
            nb.padding = ob.padding;
            nb.baseline = ob.baseline;
            nb.static_pos = (ob.static_pos.0 + dx, ob.static_pos.1 + dy);
            nb.lines = moved_lines(&ob.lines);
            nb.laid_out = ob.laid_out;
            nb.intrinsic = ob.intrinsic;
            nb.cols = ob.cols;
            nb.waits_img = ob.waits_img;
            nb.queued = ob.queued;
            nb.top_escaped = ob.top_escaped;
            nb.esc_mb = ob.esc_mb;
            nb.rec = ob.rec.map(|mut x| {
                x.cx0 += dx;
                x.cy0 += dy;
                x
            });
            abs = nb.is_abs();
        }
        // queued again (as the last pass's layout did): its containing block may have moved or changed size
        if abs && !in_abs && ob.queued {
            pending_abs.push(nb_id);
        }
        // a picture the last pass waited for and still waits for (the page relays out when it comes)
        if ob.waits_img {
            if let Some(u) = boxes[nb_id].src.as_deref() {
                let _ = images.natural_size(u);
            }
        }
        for (&a, &b) in boxes[nb_id].children.iter().zip(ob.children.iter()) {
            stack.push((a, b, in_abs || abs));
        }
    }
    r.stats.subtrees += 1;
    r.stats.boxes += copied;
    Some(rec.out)
}

/// Within 1/50 px (or both NaN).
pub fn near_px(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02 || (a.is_nan() && b.is_nan())
}

/// The first difference between two layouts of the same document and styles (`a` taken from a pass before, `b`
/// laid out from nothing), within 1/50 px; None = the same. The S2 fuzzer and `web-audit reuse` use it.
pub fn diff_layouts(doc: &Document, a: &LayoutResult, b: &LayoutResult) -> Option<String> {
    if a.boxes.len() != b.boxes.len() {
        return Some(alloc::format!("{} boxes vs {}", a.boxes.len(), b.boxes.len()));
    }
    let name = |i: usize| -> String {
        let n = a.boxes[i].node;
        if n == NONE {
            return alloc::format!("box {} (anon)", i);
        }
        let el = if doc.element(n).is_some() { n } else { doc.node(n).parent };
        let id = doc.element(el).map(|e| e.id.clone()).unwrap_or_default();
        alloc::format!("box {} <{}#{}> {:?}", i, if el != NONE { doc.tag(el) } else { "-" }, id, a.boxes[i].kind)
    };
    for i in 0..a.boxes.len() {
        let (x, y) = (&a.boxes[i], &b.boxes[i]);
        let g = |f: &str, p: f32, q: f32| -> Option<String> { if near_px(p, q) { None } else { Some(alloc::format!("{}: {} {} (reused) vs {} (full)", name(i), f, p, q)) } };
        // boxes not laid out (inline-level ones: their lines and decorations are compared below) are not painted:
        // what their x / y hold is whatever moves passed over them
        let placed = x.laid_out;
        for (f, p, q) in [("x", x.x, y.x), ("y", x.y, y.y), ("w", x.w, y.w), ("h", x.h, y.h), ("baseline", x.baseline, y.baseline)] {
            if !placed {
                break;
            }
            if let Some(e) = g(f, p, q) {
                return Some(e);
            }
        }
        // only an absolutely positioned box reads its static position
        if x.queued != y.queued {
            return Some(alloc::format!("{}: queued {} vs {}", name(i), x.queued, y.queued));
        }
        if x.is_abs() && x.queued {
            if let Some(e) = g("static x", x.static_pos.0, y.static_pos.0).or_else(|| g("static y", x.static_pos.1, y.static_pos.1)) {
                return Some(e);
            }
        }
        for k in 0..4 {
            if let Some(e) = g("margin", x.margin[k], y.margin[k]).or_else(|| g("padding", x.padding[k], y.padding[k])).or_else(|| g("border", x.border[k], y.border[k])) {
                return Some(e);
            }
        }
        if x.laid_out != y.laid_out {
            return Some(alloc::format!("{}: laid_out {} vs {}", name(i), x.laid_out, y.laid_out));
        }
        if x.lines.len() != y.lines.len() {
            return Some(alloc::format!("{}: {} lines vs {}", name(i), x.lines.len(), y.lines.len()));
        }
        for (l, m) in x.lines.iter().zip(y.lines.iter()) {
            if !near_px(l.y, m.y) || !near_px(l.h, m.h) || !near_px(l.baseline, m.baseline) || l.runs.len() != m.runs.len() || l.decos.len() != m.decos.len() || l.atomics != m.atomics {
                return Some(alloc::format!("{}: line {:?} vs {:?}", name(i), (l.y, l.h, l.baseline, l.runs.len(), &l.atomics), (m.y, m.h, m.baseline, m.runs.len(), &m.atomics)));
            }
            for (r, s) in l.runs.iter().zip(m.runs.iter()) {
                if !near_px(r.x, s.x) || !near_px(r.y, s.y) || !near_px(r.w, s.w) || r.text != s.text || r.from != s.from {
                    return Some(alloc::format!("{}: run {:?} vs {:?}", name(i), (r.x, r.y, r.w, &r.text, r.from), (s.x, s.y, s.w, &s.text, s.from)));
                }
            }
            for (r, s) in l.decos.iter().zip(m.decos.iter()) {
                if !near_px(r.x, s.x) || !near_px(r.y, s.y) || !near_px(r.w, s.w) || !near_px(r.h, s.h) || r.from != s.from {
                    return Some(alloc::format!("{}: deco {:?} vs {:?}", name(i), (r.x, r.y, r.w, r.h, r.from), (s.x, s.y, s.w, s.h, s.from)));
                }
            }
        }
        let cols_same = match (x.cols, y.cols) {
            (Some(p), Some(q)) => p.0 == q.0 && near_px(p.1, q.1) && near_px(p.2, q.2) && near_px(p.3, q.3),
            (None, None) => true,
            _ => false,
        };
        if !cols_same {
            return Some(alloc::format!("{}: cols {:?} vs {:?}", name(i), x.cols, y.cols));
        }
    }
    if !near_px(a.height, b.height) {
        return Some(alloc::format!("height {} vs {}", a.height, b.height));
    }
    if a.list.items.len() != b.list.items.len() {
        return Some(alloc::format!("{} items vs {}", a.list.items.len(), b.list.items.len()));
    }
    if a.rects.len() != b.rects.len() {
        return Some(alloc::format!("{} rects vs {}", a.rects.len(), b.rects.len()));
    }
    for (p, q) in a.rects.iter().zip(b.rects.iter()) {
        if p.0 != q.0 || !near_px(p.1, q.1) || !near_px(p.2, q.2) || !near_px(p.3, q.3) || !near_px(p.4, q.4) {
            return Some(alloc::format!("rect {:?} vs {:?}", p, q));
        }
    }
    None
}


use core::sync::atomic::{AtomicU32, Ordering};
static T_SUB: AtomicU32 = AtomicU32::new(0);
static T_BOX: AtomicU32 = AtomicU32::new(0);
static T_ALL: AtomicU32 = AtomicU32::new(0);
static T_CLEAN: AtomicU32 = AtomicU32::new(0);
static T_PASSES: AtomicU32 = AtomicU32::new(0);

// (tests run in parallel threads: each counts its own passes)
#[cfg(test)]
std::thread_local! {
    static T_TEST: core::cell::Cell<(u32, u32, u32, u32, u32)> = const { core::cell::Cell::new((0, 0, 0, 0, 0)) };
}

/// Adds a pass's counters.
pub(crate) fn add_totals(s: &Stats, compared: bool) {
    #[cfg(test)]
    T_TEST.with(|t| {
        let v = t.get();
        t.set((v.0 + s.subtrees, v.1 + s.boxes, v.2 + s.total, v.3 + s.clean, v.4 + compared as u32));
    });
    T_SUB.fetch_add(s.subtrees, Ordering::Relaxed);
    T_BOX.fetch_add(s.boxes, Ordering::Relaxed);
    T_ALL.fetch_add(s.total, Ordering::Relaxed);
    T_CLEAN.fetch_add(s.clean, Ordering::Relaxed);
    T_PASSES.fetch_add(compared as u32, Ordering::Relaxed);
}

/// (subtrees taken, boxes in them, boxes built, unchanged boxes, passes that compared) since the last call.
pub fn stats_take() -> (u32, u32, u32, u32, u32) {
    #[cfg(test)]
    return T_TEST.with(|t| t.replace((0, 0, 0, 0, 0)));
    #[allow(unreachable_code)]
    (T_SUB.swap(0, Ordering::Relaxed), T_BOX.swap(0, Ordering::Relaxed), T_ALL.swap(0, Ordering::Relaxed), T_CLEAN.swap(0, Ordering::Relaxed), T_PASSES.swap(0, Ordering::Relaxed))
}
