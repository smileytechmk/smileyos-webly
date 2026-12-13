//! Inline formatting: white-space processing, line breaking, vertical
//! alignment and inline decorations (backgrounds / borders of inline elements).

use super::*;
use crate::css::style::{TextAlign, TextTransform, VAlign, WhiteSpace};

/// A text run on a line (document coordinates, `y` = top of the glyph box).
#[derive(Clone, Debug)]
pub struct TextRun {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub text: Rc<str>,
    /// The Text box this run belongs to (style + DOM node).
    pub from: BoxId,
    /// small capitals made up from capitals at 70 % (`font-variant: small-caps`, V7)
    pub small: bool,
}

/// Background / border area of an inline element on one line.
#[derive(Clone, Debug)]
pub struct InlineDeco {
    pub from: BoxId,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub first: bool,
    pub last: bool,
}

#[derive(Clone, Debug, Default)]
pub struct LineFrag {
    pub y: f32,
    pub h: f32,
    pub baseline: f32,
    pub runs: Vec<TextRun>,
    pub decos: Vec<InlineDeco>,
    pub atomics: Vec<BoxId>,
}

#[derive(Clone, Debug)]
enum Atom {
    Word { text: String, w: f32, from: BoxId, small: bool },
    Space { w: f32, from: BoxId },
    /// a soft hyphen (`w` = the hyphen drawn when the line ends here) or a zero-width space (`zw`): a place the line
    /// may break, nothing drawn otherwise (V7)
    Shy { from: BoxId, w: f32, zw: bool },
    Open { b: BoxId, w: f32 },
    Close { b: BoxId, w: f32 },
    Atomic { b: BoxId, w: f32 },
    Break { from: BoxId },
    Float { b: BoxId },
    Abs { b: BoxId },
}

struct Collector<'a, 'b> {
    cx: &'a mut LayoutCtx<'b>,
    atoms: Vec<Atom>,
    last_space: bool,
    avail_w: f32,
}

fn transform(s: &str, t: TextTransform, cap_start: &mut bool) -> String {
    match t {
        TextTransform::None => String::from(s),
        TextTransform::Uppercase => s.to_uppercase(),
        TextTransform::Lowercase => s.to_lowercase(),
        TextTransform::Capitalize => {
            let mut out = String::with_capacity(s.len());
            for c in s.chars() {
                if *cap_start && c.is_alphabetic() {
                    out.extend(c.to_uppercase());
                    *cap_start = false;
                } else {
                    if c.is_whitespace() {
                        *cap_start = true;
                    }
                    out.push(c);
                }
            }
            out
        }
    }
}

/// Width of a word as it will be shown (text-transform and small capitals applied, soft hyphens left out).
pub(crate) fn word_width(cx: &LayoutCtx, s: &str, st: &ComputedStyle) -> f32 {
    let stripped;
    let s = if s.contains(['\u{ad}', '\u{200b}']) {
        stripped = s.replace(['\u{ad}', '\u{200b}'], "");
        stripped.as_str()
    } else {
        s
    };
    let shown;
    let s = match st.text_transform {
        TextTransform::None => s,
        t => {
            let mut cap = true;
            shown = transform(s, t, &mut cap);
            shown.as_str()
        }
    };
    if st.small_caps == 0 {
        return text_width(cx, s, st);
    }
    caps_pieces(s, st.small_caps).iter().map(|(t, small)| if *small { text_width_at(cx, t, st, small_px(st)) } else { text_width(cx, t, st) }).sum()
}

/// Kerning between `l` and `r` in style `st`'s face (V7).
pub(crate) fn kern_px(cx: &LayoutCtx, st: &ComputedStyle, l: char, r: char) -> f32 {
    if st.small_caps != 0 {
        // (small capitals are drawn in pieces: no kerning across them)
        return 0.0;
    }
    cx.measure.kern(font_key(st), l, r, st.font_size)
}

/// The size small capitals are drawn at (Chrome: 70 %).
pub(crate) fn small_px(st: &ComputedStyle) -> f32 {
    st.font_size * 0.7
}

/// `s` cut into pieces drawn at full size (false) and as small capitals (true; already in capitals): `small-caps`
/// makes lower-case letters small, `all-small-caps` every letter (`caps` = 1 / 2).
pub(crate) fn caps_pieces(s: &str, caps: u8) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for c in s.chars() {
        let small = c.is_alphabetic() && (caps == 2 || c.is_lowercase());
        let piece = match out.last_mut() {
            Some(p) if p.1 == small => p,
            _ => {
                out.push((String::new(), small));
                out.last_mut().unwrap()
            }
        };
        if small {
            piece.0.extend(c.to_uppercase());
        } else {
            piece.0.push(c);
        }
    }
    out
}

pub(crate) fn text_width(cx: &LayoutCtx, s: &str, st: &ComputedStyle) -> f32 {
    text_width_at(cx, s, st, st.font_size)
}

/// `text_width` at size `px` (small capitals).
pub(crate) fn text_width_at(cx: &LayoutCtx, s: &str, st: &ComputedStyle, px: f32) -> f32 {
    let _g = super::LpGuard::new(6);
    let w = cx.word_width(s, px, font_key(st));
    if st.letter_spacing == 0.0 {
        return w;
    }
    // letter-spacing: after every character, in the 1/16 px steps the painter draws
    // (paint::TextFx::spacing), so measured and drawn widths agree
    let sp = crate::css::values::round_i(crate::css::values::clampf(st.letter_spacing * 16.0, -2000.0, 8000.0)) as f32 / 16.0;
    fmax(0.0, w + sp * s.chars().count() as f32)
}

impl<'a, 'b> Collector<'a, 'b> {
    /// A word as it is shown (`t`: text-transform applied): the line may break after a hyphen in it, small
    /// capitals cut it into pieces (V7).
    fn word(&mut self, from: BoxId, t: String, st: &ComputedStyle) {
        if t.is_empty() {
            return;
        }
        let parts = hyphen_parts(&t);
        if parts.len() > 1 {
            for p in parts {
                self.word_piece(from, String::from(p), st);
            }
            return;
        }
        self.word_piece(from, t, st);
    }

    fn word_piece(&mut self, from: BoxId, t: String, st: &ComputedStyle) {
        if st.small_caps == 0 {
            let mut w = text_width(self.cx, &t, st);
            // kerning across a space and between the parts of a word (V7: Chrome shapes an element's text whole;
            // not across elements). The space or the part takes it.
            if let Some(first) = t.chars().next() {
                let n = self.atoms.len();
                match self.atoms.last() {
                    Some(Atom::Word { text: pt, from: pf, small: false, .. }) if *pf == from => {
                        if let Some(lc) = pt.chars().next_back() {
                            w += kern_px(self.cx, st, lc, first);
                        }
                    }
                    Some(Atom::Space { from: sf, .. }) if *sf == from && n >= 2 => {
                        let lc = match &self.atoms[n - 2] {
                            Atom::Word { text: pt, from: pf, small: false, .. } if *pf == from => pt.chars().next_back(),
                            _ => None,
                        };
                        if let Some(lc) = lc {
                            let k = kern_px(self.cx, st, lc, ' ') + kern_px(self.cx, st, ' ', first);
                            if let Some(Atom::Space { w: sw, .. }) = self.atoms.last_mut() {
                                *sw += k;
                            }
                        }
                    }
                    _ => {}
                }
            }
            self.atoms.push(Atom::Word { text: t, w, from, small: false });
            return;
        }
        for (piece, small) in caps_pieces(&t, st.small_caps) {
            let w = if small { text_width_at(self.cx, &piece, st, small_px(st)) } else { text_width(self.cx, &piece, st) };
            self.atoms.push(Atom::Word { text: piece, w, from, small });
        }
    }

    /// A soft hyphen (`zw` false) or a zero-width space: a break opportunity (a soft hyphen only without
    /// `hyphens: none`).
    fn shy(&mut self, from: BoxId, st: &ComputedStyle, zw: bool) {
        if zw {
            self.atoms.push(Atom::Shy { from, w: 0.0, zw: true });
        } else if st.hyphens != 1 {
            let w = text_width(self.cx, "-", st);
            self.atoms.push(Atom::Shy { from, w, zw: false });
        }
    }

    fn text(&mut self, from: BoxId, raw: &str) {
        let st = self.cx.boxes[from].style.clone();
        let ws = st.white_space;
        let mut cap = true;
        let space_w = text_width(self.cx, " ", &st) + st.word_spacing;
        if ws.preserves_spaces() {
            // pre / pre-wrap: keep every space, newlines are forced breaks
            for (li, line) in raw.split('\n').enumerate() {
                if li > 0 {
                    self.atoms.push(Atom::Break { from });
                }
                let line = line.trim_end_matches('\r');
                let expanded: String = if line.contains('\t') { line.replace('\t', "        ") } else { String::from(line) };
                if ws == WhiteSpace::Pre {
                    let plain = if expanded.contains(['\u{ad}', '\u{200b}']) { expanded.replace(['\u{ad}', '\u{200b}'], "") } else { expanded };
                    if !plain.is_empty() {
                        let t = transform(&plain, st.text_transform, &mut cap);
                        self.word(from, t, &st);
                    }
                } else {
                    // pre-wrap: words with preserved spaces as break points
                    let mut word = String::new();
                    for ch in expanded.chars() {
                        match ch {
                            ' ' | '\u{ad}' | '\u{200b}' => {
                                if !word.is_empty() {
                                    let t = transform(&word, st.text_transform, &mut cap);
                                    self.word(from, t, &st);
                                    word.clear();
                                }
                                match ch {
                                    ' ' => self.atoms.push(Atom::Space { w: space_w, from }),
                                    c => self.shy(from, &st, c == '\u{200b}'),
                                }
                            }
                            c => word.push(c),
                        }
                    }
                    if !word.is_empty() {
                        let t = transform(&word, st.text_transform, &mut cap);
                        self.word(from, t, &st);
                    }
                }
            }
            self.last_space = false;
            return;
        }
        let keep_nl = ws.preserves_newlines();
        let mut word = String::new();
        let flush_word = |this: &mut Self, word: &mut String, cap: &mut bool| {
            if word.is_empty() {
                return;
            }
            let t = if st.text_transform == TextTransform::None { core::mem::take(word) } else { transform(word, st.text_transform, cap) };
            this.word(from, t, &st);
            word.clear();
            this.last_space = false;
        };
        for ch in raw.chars() {
            match ch {
                '\n' if keep_nl => {
                    flush_word(self, &mut word, &mut cap);
                    self.atoms.push(Atom::Break { from });
                    self.last_space = true;
                }
                ' ' | '\n' | '\t' | '\r' | '\u{c}' => {
                    flush_word(self, &mut word, &mut cap);
                    if !self.last_space {
                        self.atoms.push(Atom::Space { w: space_w, from });
                        self.last_space = true;
                    }
                    cap = true;
                }
                '\u{ad}' | '\u{200b}' => {
                    // (a soft hyphen with `hyphens: none` keeps the word whole)
                    if ch == '\u{200b}' || st.hyphens != 1 {
                        let had = !word.is_empty();
                        flush_word(self, &mut word, &mut cap);
                        if had || ch == '\u{200b}' {
                            self.shy(from, &st, ch == '\u{200b}');
                        }
                    }
                }
                c => word.push(c),
            }
        }
        flush_word(self, &mut word, &mut cap);
    }

    fn walk(&mut self, id: BoxId) {
        let kids = self.cx.boxes[id].children.clone();
        for k in kids {
            self.item(k);
        }
    }

    fn item(&mut self, k: BoxId) {
        let (is_abs, is_float) = (self.cx.boxes[k].is_abs(), self.cx.boxes[k].is_float());
        if is_abs {
            self.atoms.push(Atom::Abs { b: k });
            return;
        }
        if is_float {
            self.atoms.push(Atom::Float { b: k });
            return;
        }
        match self.cx.boxes[k].kind.clone() {
            Kind::Text(t) => self.text(k, &t),
            Kind::Break => {
                self.atoms.push(Atom::Break { from: k });
                self.last_space = true;
            }
            Kind::Inline => {
                block::box_model(self.cx, k, self.avail_w);
                let b = &self.cx.boxes[k];
                let lw = b.margin[3] + b.border[3] + b.padding[3];
                let rw = b.margin[1] + b.border[1] + b.padding[1];
                self.atoms.push(Atom::Open { b: k, w: lw });
                self.walk(k);
                self.atoms.push(Atom::Close { b: k, w: rw });
            }
            _ => {
                // atomic inline: size it now at a provisional position
                block::layout_atomic(self.cx, k, self.avail_w);
                let b = &self.cx.boxes[k];
                let w = b.w + b.margin[1] + b.margin[3];
                self.atoms.push(Atom::Atomic { b: k, w });
                self.last_space = false;
            }
        }
    }
}

struct Pending {
    atoms: Vec<Atom>,
    width: f32,
    /// a Word or Atomic is on the line
    content: bool,
}

impl Pending {
    fn push(&mut self, a: Atom) {
        self.width += atom_w(&a);
        if matches!(a, Atom::Word { .. } | Atom::Atomic { .. }) {
            self.content = true;
        }
        self.atoms.push(a);
    }
}

pub struct InlineResult {
    pub height: f32,
    pub first_baseline: Option<f32>,
}

/// The room an inside list marker takes at the start of the first line: its text (or a bullet) and a space.
pub(crate) fn inside_marker_width(cx: &LayoutCtx, id: BoxId) -> f32 {
    let b = &cx.boxes[id];
    let s = &b.style;
    if !s.list_inside || s.display != crate::css::style::Display::ListItem || s.list_style == crate::css::style::ListStyle::None {
        return 0.0;
    }
    let px = if s.marker_size > 0.0 { s.marker_size } else { s.font_size };
    let face = super::font_key(s);
    let space = cx.word_width(" ", px, face);
    match s.list_style {
        // (Chrome's symbol markers: measured, 16.94 px at 16 px for a disclosure triangle, 22 px for a bullet)
        crate::css::style::ListStyle::DisclosureOpen | crate::css::style::ListStyle::DisclosureClosed => px * 1.0586,
        crate::css::style::ListStyle::Disc | crate::css::style::ListStyle::Circle | crate::css::style::ListStyle::Square => px * 1.375,
        _ => match super::marker_text(s, b.list_index.unwrap_or(1)) {
            Some(t) => cx.word_width(&t, px, face) + space,
            None => 0.0,
        },
    }
}

/// Lays out the inline content of block `id` inside [x0, x0 + w) starting at y.
pub fn layout_lines(cx: &mut LayoutCtx, id: BoxId, x0: f32, w: f32, y0: f32, floats: &mut Floats) -> InlineResult {
    let _g = super::LpGuard::new(4);
    let mut col = Collector { cx, atoms: Vec::new(), last_space: true, avail_w: w };
    col.walk(id);
    let mut atoms = core::mem::take(&mut col.atoms);
    let cx = col.cx;
    let st = cx.boxes[id].style.clone();
    let strut = cx.text_metrics(&st);
    // `list-style-position: inside` (V8): the marker and a space start the first line (Chrome: inline content)
    let indent = resolve(st.text_indent, w) + inside_marker_width(cx, id);
    let wraps = st.white_space.wraps();
    let est_h = cx.line_height(&st);
    let mut lines: Vec<LineFrag> = Vec::new();
    let mut y = y0;
    let mut cur = Pending { atoms: Vec::new(), width: 0.0, content: false };
    let mut open: Vec<BoxId> = Vec::new();
    let mut first_line = true;
    let mut first_baseline = None;
    let mut pending_floats: Vec<BoxId> = Vec::new();
    let (mut lx, mut rx) = floats.band(y, est_h, x0, x0 + w);
    // text-wrap: balance / pretty (V7): lines `b_from..b_to` are broken at the narrower width `bw` (and laid out
    // and aligned in the whole width); only without floats beside the text
    let plan = if wraps && st.wrap_style != 0 && lx <= x0 + 0.01 && rx >= x0 + w - 0.01 && floats.bottom(true, true) <= y0 + 0.01 {
        wrap_plan(&atoms, w, indent, st.white_space.preserves_spaces(), st.wrap_style)
    } else {
        WrapPlan::none()
    };
    let (bw, b_from, b_to) = (plan.bw, plan.from, plan.to);
    let mut fi = 0usize;
    let mut i = 0;
    let mut guard = 0u32;
    while i < atoms.len() {
        guard += 1;
        if guard > 400_000 {
            break;
        }
        let ind = if first_line { indent } else { 0.0 };
        match &atoms[i] {
            Atom::Float { b } => {
                let b = *b;
                let empty = cur.atoms.iter().all(|x| matches!(x, Atom::Space { .. } | Atom::Open { .. }));
                if empty {
                    block::place_float(cx, b, x0, w, y, floats);
                    let band = floats.band(y, est_h, x0, x0 + w);
                    lx = band.0;
                    rx = band.1;
                } else {
                    // like browsers: a float met in the middle of a line goes up beside it
                    // when it fits next to what the line already holds (the line moves over:
                    // Facebook's profile tabs float left of their "More" button); else under
                    // the line
                    let mbw = block::layout_float(cx, b, x0, w, y);
                    let clear = cx.boxes[b].style.clear != crate::css::style::Clear::None;
                    if !clear && pending_floats.is_empty() && cur.width + mbw <= (rx - lx) - ind + 0.01 {
                        block::position_float(cx, b, x0, w, y, floats);
                        let band = floats.band(y, est_h, x0, x0 + w);
                        lx = band.0;
                        rx = band.1;
                    } else {
                        pending_floats.push(b);
                    }
                }
                i += 1;
                continue;
            }
            Atom::Abs { b } => {
                let b = *b;
                cx.boxes[b].static_pos = (lx + ind + cur.width, y);
                cx.pending_abs.push(b);
            cx.boxes[b].queued = true;
                i += 1;
                continue;
            }
            Atom::Break { from } => {
                cur.push(Atom::Break { from: *from });
                flush(cx, id, &mut lines, &mut cur, &mut open, &mut y, lx, rx, &st, strut, ind, true, &mut first_baseline);
                first_line = false;
                for f in pending_floats.drain(..) {
                    block::place_float(cx, f, x0, w, y, floats);
                }
                let band = floats.band(y, est_h, x0, x0 + w);
                lx = band.0;
                rx = band.1;
                i += 1;
                continue;
            }
            _ => {}
        }
        let aw = atom_w(&atoms[i]);
        let is_space = matches!(atoms[i], Atom::Space { .. });
        let line_has_content = cur.content;
        if is_space && !line_has_content && !st.white_space.preserves_spaces() {
            i += 1;
            continue;
        }
        let avail = (rx - lx) - ind;
        let brk = if lines.len() >= b_from && lines.len() < b_to { fmin(rx - lx, bw) - ind } else { avail };
        while fi < plan.forced.len() && plan.forced[fi] < i {
            fi += 1;
        }
        let force = fi < plan.forced.len() && plan.forced[fi] == i;
        if !is_space && wraps && line_has_content && (cur.width + aw > brk + 0.01 || force) && can_break_before(&cur.atoms, &atoms[i]) {
            if force {
                fi += 1;
            }
            let carry = split_carry(&mut cur);
            flush(cx, id, &mut lines, &mut cur, &mut open, &mut y, lx, rx, &st, strut, ind, false, &mut first_baseline);
            first_line = false;
            for f in pending_floats.drain(..) {
                block::place_float(cx, f, x0, w, y, floats);
            }
            let band = floats.band(y, est_h, x0, x0 + w);
            lx = band.0;
            rx = band.1;
            for c in carry {
                cur.push(c);
            }
            continue; // retry this atom on the new line
        }
        if !is_space && !line_has_content && aw > avail - cur.width + 0.01 {
            // too wide for what is left: first try below the floats
            if (rx - lx) < w - 0.5 {
                if let Some(next) = floats.next_edge(y) {
                    y = next;
                    let band = floats.band(y, est_h, x0, x0 + w);
                    lx = band.0;
                    rx = band.1;
                    continue;
                }
            }
            // then break an over-long word
            if let Atom::Word { text, from, small, .. } = &atoms[i] {
                let (text, from, small) = (text.clone(), *from, *small);
                let (text, from) = (&text, &from);
                let bst = cx.boxes[*from].style.clone();
                let tw_of = |cx: &LayoutCtx, t: &str| if small { text_width_at(cx, t, &bst, small_px(&bst)) } else { text_width(cx, t, &bst) };
                if wraps && (bst.break_words || aw > w * 1.5) && text.chars().count() > 1 {
                    let room = fmax(avail - cur.width, 20.0);
                    let mut cut = 0;
                    let mut acc = 0.0;
                    for (bi, ch) in text.char_indices() {
                        let mut buf = [0u8; 4];
                        let cw = tw_of(cx, ch.encode_utf8(&mut buf));
                        if acc + cw > room && bi > 0 {
                            break;
                        }
                        acc += cw;
                        cut = bi + ch.len_utf8();
                    }
                    if cut > 0 && cut < text.len() {
                        let head = String::from(&text[..cut]);
                        let tail = String::from(&text[cut..]);
                        let hw = tw_of(cx, &head);
                        let tw = tw_of(cx, &tail);
                        cur.push(Atom::Word { text: head, w: hw, from: *from, small });
                        flush(cx, id, &mut lines, &mut cur, &mut open, &mut y, lx, rx, &st, strut, ind, false, &mut first_baseline);
                        first_line = false;
                        let band = floats.band(y, est_h, x0, x0 + w);
                        lx = band.0;
                        rx = band.1;
                        atoms[i] = Atom::Word { text: tail, w: tw, from: *from, small };
                        continue;
                    }
                }
            }
        }
        let a = core::mem::replace(&mut atoms[i], Atom::Abs { b: 0 });
        cur.push(a);
        i += 1;
    }
    let ind = if first_line { indent } else { 0.0 };
    flush(cx, id, &mut lines, &mut cur, &mut open, &mut y, lx, rx, &st, strut, ind, true, &mut first_baseline);
    for f in pending_floats.drain(..) {
        block::place_float(cx, f, x0, w, y, floats);
    }
    cx.boxes[id].lines = lines;
    InlineResult { height: y - y0, first_baseline }
}

fn atom_w(a: &Atom) -> f32 {
    match a {
        Atom::Word { w, .. } | Atom::Space { w, .. } | Atom::Open { w, .. } | Atom::Close { w, .. } | Atom::Atomic { w, .. } => *w,
        _ => 0.0,
    }
}

/// Is there a break opportunity between the current line and `next`?
fn can_break_before(line: &[Atom], next: &Atom) -> bool {
    can_break_at(line.iter().rev().find(|a| !matches!(a, Atom::Open { .. } | Atom::Close { .. })), next)
}

/// `can_break_before` from the line's last atom that is not an Open / Close (None = the line has none).
fn can_break_at(last: Option<&Atom>, next: &Atom) -> bool {
    if matches!(next, Atom::Close { .. }) {
        return false;
    }
    // a break is allowed after a space, a soft hyphen or an atomic, or before an atomic
    match last {
        None => false,
        Some(a @ Atom::Word { .. }) => matches!(next, Atom::Atomic { .. }) || ends_with_break_char(a),
        Some(_) => true,
    }
}

/// What `sim_lines` found.
struct Sim {
    lines: usize,
    /// words on the last line
    last_words: usize,
    /// each line's width (from the line start, the first line's indent in it)
    widths: Vec<f32>,
    /// the atom each line starts with (its first word or atomic)
    starts: Vec<usize>,
}

/// Greedy line breaking without laying anything out (`text-wrap` planning, V7), lines `from..to` broken at the
/// whole-line width `bw`, a new line also before each atom of `forced` (sorted). None = a word would not fit (it
/// would overflow or be cut) or a float is in the text: no planning then.
#[allow(clippy::too_many_arguments)]
fn sim_lines(atoms: &[Atom], w: f32, indent: f32, preserves: bool, bw: f32, from: usize, to: usize, forced: &[usize]) -> Option<Sim> {
    let mut sim = Sim { lines: 0, last_words: 0, widths: Vec::new(), starts: Vec::new() };
    let mut width = 0.0f32;
    let mut w_end = 0.0f32;
    let mut content = false;
    let mut words = 0usize;
    let mut last: Option<&Atom> = None;
    let mut opens_w = 0.0f32;
    let mut fi = 0usize;
    let mut i = 0;
    let mut guard = 0u32;
    while i < atoms.len() {
        guard += 1;
        if guard > 200_000 {
            return None;
        }
        let a = &atoms[i];
        match a {
            Atom::Float { .. } => return None,
            Atom::Abs { .. } => {
                i += 1;
                continue;
            }
            Atom::Break { .. } => {
                let ind = if sim.lines == 0 { indent } else { 0.0 };
                sim.widths.push(w_end + ind);
                sim.lines += 1;
                (width, w_end, content, words, last, opens_w) = (0.0, 0.0, false, 0, None, 0.0);
                i += 1;
                continue;
            }
            _ => {}
        }
        while fi < forced.len() && forced[fi] < i {
            fi += 1;
        }
        let aw = atom_w(a);
        let is_space = matches!(a, Atom::Space { .. });
        if is_space && !content && !preserves {
            i += 1;
            continue;
        }
        let ind = if sim.lines == 0 { indent } else { 0.0 };
        let lim = (if sim.lines >= from && sim.lines < to { fmin(w, bw) } else { w }) - ind;
        let force = fi < forced.len() && forced[fi] == i;
        if !is_space && content && (width + aw > lim + 0.01 || force) && can_break_at(last, a) {
            sim.widths.push(w_end + ind);
            sim.lines += 1;
            // (the Open atoms at its end go to the new line with the word)
            (width, w_end, content, words, last) = (opens_w, opens_w, false, 0, None);
            if force {
                fi += 1;
            }
            continue;
        }
        if matches!(a, Atom::Word { .. } | Atom::Atomic { .. }) && !content && aw > lim - width + 0.01 {
            return None;
        }
        width += aw;
        match a {
            Atom::Word { .. } | Atom::Atomic { .. } => {
                if !content {
                    sim.starts.push(i);
                }
                if matches!(a, Atom::Atomic { .. }) || !matches!(last, Some(Atom::Word { .. }) | Some(Atom::Shy { .. })) {
                    words += 1;
                }
                content = true;
            }
            _ => {}
        }
        if !is_space {
            w_end = width;
        }
        if matches!(a, Atom::Open { .. }) {
            opens_w += aw;
        } else if !matches!(a, Atom::Close { .. }) {
            opens_w = 0.0;
        }
        if !matches!(a, Atom::Open { .. } | Atom::Close { .. }) {
            last = Some(a);
        }
        i += 1;
    }
    if content {
        let ind = if sim.lines == 0 { indent } else { 0.0 };
        sim.widths.push(w_end + ind);
        sim.lines += 1;
    }
    sim.last_words = words;
    Some(sim)
}

/// The plan of `text-wrap` for `layout_lines`: lines `from..to` broken at width `bw`, a new line before each atom
/// of `forced`.
struct WrapPlan {
    bw: f32,
    from: usize,
    to: usize,
    forced: Vec<usize>,
}

impl WrapPlan {
    fn none() -> WrapPlan {
        WrapPlan { bw: f32::MAX, from: 0, to: 0, forced: Vec::new() }
    }
}

/// `text-wrap: balance` (`style` 1): the narrowest width that keeps the number of lines (Chrome: for at most 6
/// lines). `pretty` (2): when the last line would be one word, the last (up to 4) lines are broken again where the
/// sum of the squared room left on them is smallest, with the same number of lines and two words or more on the last
/// one (Chrome's score-based breaking).
fn wrap_plan(atoms: &[Atom], w: f32, indent: f32, preserves: bool, style: u8) -> WrapPlan {
    let Some(g) = sim_lines(atoms, w, indent, preserves, f32::MAX, 0, 0, &[]) else { return WrapPlan::none() };
    let n = g.lines;
    if n < 2 {
        return WrapPlan::none();
    }
    if style == 1 {
        if n > BALANCE_MAX_LINES {
            return WrapPlan::none();
        }
        let (mut lo, mut hi) = (0.0f32, w);
        for _ in 0..24 {
            if hi - lo < 0.25 {
                break;
            }
            let mid = (lo + hi) / 2.0;
            match sim_lines(atoms, w, indent, preserves, mid, 0, usize::MAX, &[]) {
                Some(t) if t.lines == n => hi = mid,
                _ => lo = mid,
            }
        }
        return if hi < w - 0.01 { WrapPlan { bw: hi, from: 0, to: usize::MAX, forced: Vec::new() } } else { WrapPlan::none() };
    }
    if g.last_words >= 2 || g.starts.len() != n {
        return WrapPlan::none();
    }
    let r0 = n.saturating_sub(PRETTY_LINES);
    let lines = n - r0;
    let region = g.starts[r0];
    // prefix widths of the atoms
    let mut pos: Vec<f32> = Vec::with_capacity(atoms.len() + 1);
    pos.push(0.0);
    for a in atoms {
        let last = *pos.last().unwrap_or(&0.0);
        pos.push(last + atom_w(a));
    }
    // where a line may start: a word or atomic after a break opportunity
    let mut cands: Vec<usize> = alloc::vec![region];
    let mut last: Option<&Atom> = None;
    for (i, a) in atoms.iter().enumerate() {
        if i > region && matches!(a, Atom::Word { .. } | Atom::Atomic { .. }) && can_break_at(last, a) {
            cands.push(i);
        }
        if matches!(a, Atom::Float { .. } | Atom::Break { .. }) && i >= region {
            return WrapPlan::none();
        }
        if !matches!(a, Atom::Open { .. } | Atom::Close { .. } | Atom::Abs { .. }) {
            last = Some(a);
        }
    }
    let m = cands.len();
    if m > 400 {
        return WrapPlan::none();
    }
    // a line from candidate a to b (b = atoms.len() for the end): its width as the line builder makes it (the Open
    // atoms right before a word move with it, spaces at the end go)
    let opens_before = |i: usize| {
        let mut s = i;
        while s > 0 && matches!(atoms[s - 1], Atom::Open { .. }) {
            s -= 1;
        }
        s
    };
    let line_w = |a: usize, b: usize| -> (f32, usize) {
        let s0 = opens_before(a);
        let s1 = if b >= atoms.len() { atoms.len() } else { opens_before(b) };
        let mut e = s1;
        let mut closes = 0.0;
        while e > s0 && matches!(atoms[e - 1], Atom::Space { .. } | Atom::Close { .. } | Atom::Abs { .. }) {
            if let Atom::Close { w: cw, .. } = atoms[e - 1] {
                closes += cw;
            }
            e -= 1;
        }
        let mut wdt = pos[e] - pos[s0] + closes;
        if b < atoms.len() {
            if let Some(Atom::Shy { w: hw, zw: false, .. }) = atoms[s0..s1].iter().rev().find(|x| !matches!(x, Atom::Open { .. } | Atom::Close { .. })) {
                wdt += *hw;
            }
        }
        let mut words = 0usize;
        let mut prev: Option<&Atom> = None;
        for x in &atoms[a..s1] {
            if matches!(x, Atom::Atomic { .. }) || (matches!(x, Atom::Word { .. }) && !matches!(prev, Some(Atom::Word { .. }) | Some(Atom::Shy { .. }))) {
                words += 1;
            }
            if !matches!(x, Atom::Open { .. } | Atom::Close { .. }) {
                prev = Some(x);
            }
        }
        (wdt, words)
    };
    let avail = |line: usize| w - if line == 0 { indent } else { 0.0 };
    // best[k][c]: the smallest cost of `k` lines from the region start up to candidate c (the start of line k)
    let inf = f32::MAX;
    let mut best: Vec<Vec<f32>> = alloc::vec![alloc::vec![inf; m]; lines];
    let mut back: Vec<Vec<usize>> = alloc::vec![alloc::vec![0; m]; lines];
    best[0][0] = 0.0;
    for k in 1..lines {
        for c in 1..m {
            for p in 0..c {
                if best[k - 1][p] == inf {
                    continue;
                }
                let (lw, _) = line_w(cands[p], cands[c]);
                let room = avail(r0 + k - 1) - lw;
                if room < -0.01 {
                    continue;
                }
                let cost = best[k - 1][p] + room * room;
                if cost < best[k][c] {
                    best[k][c] = cost;
                    back[k][c] = p;
                }
            }
        }
    }
    // the last line: it fits and holds two words or more
    let mut pick: Option<(f32, usize)> = None;
    for c in 0..m {
        if best[lines - 1][c] == inf {
            continue;
        }
        let (lw, words) = line_w(cands[c], atoms.len());
        if lw > avail(n - 1) + 0.01 || words < 2 {
            continue;
        }
        if pick.map(|(b, _)| best[lines - 1][c] < b).unwrap_or(true) {
            pick = Some((best[lines - 1][c], c));
        }
    }
    let Some((_, mut c)) = pick else { return WrapPlan::none() };
    let mut forced: Vec<usize> = Vec::new();
    for k in (1..lines).rev() {
        forced.push(cands[c]);
        c = back[k][c];
    }
    forced.extend(g.starts[1..=r0].iter().copied());
    forced.sort_unstable();
    forced.dedup();
    match sim_lines(atoms, w, indent, preserves, f32::MAX, 0, 0, &forced) {
        Some(t) if t.lines == n && t.last_words >= 2 => WrapPlan { bw: f32::MAX, from: 0, to: 0, forced },
        _ => WrapPlan::none(),
    }
}

/// Chrome balances at most this many lines.
const BALANCE_MAX_LINES: usize = 6;
/// `pretty` breaks the last this many lines again.
const PRETTY_LINES: usize = 4;

fn ends_with_break_char(a: &Atom) -> bool {
    match a {
        Atom::Word { text, .. } => text.chars().next_back().map(breaks_after).unwrap_or(false) && text.chars().count() > 1,
        _ => false,
    }
}

/// A character the line may break after inside a word (UAX #14 HY / BA / B2 / SY): hyphen, hyphen-minus, en and
/// em dash, slash.
fn breaks_after(c: char) -> bool {
    matches!(c, '-' | '\u{2010}' | '\u{2013}' | '\u{2014}' | '/')
}

/// A word cut after its hyphens, dashes and slashes that the line may break after (V7): not one that starts the
/// word ("-5", "-foo") and not before a digit or another sign ("1-2", "a//b").
pub(crate) fn hyphen_parts(w: &str) -> Vec<&str> {
    let mut out: Vec<&str> = Vec::new();
    let mut start = 0;
    let mut it = w.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if breaks_after(c) && i > start {
            if let Some(&(j, n)) = it.peek() {
                if n.is_alphabetic() {
                    out.push(&w[start..j]);
                    start = j;
                }
            }
        }
    }
    out.push(&w[start..]);
    out
}

/// When a word must move to the next line, the Open atoms right before it
/// (e.g. `<a>` starting just before the word) move with it.
fn split_carry(cur: &mut Pending) -> Vec<Atom> {
    let mut carry = Vec::new();
    while let Some(last) = cur.atoms.last() {
        if matches!(last, Atom::Open { .. }) {
            let a = cur.atoms.pop().unwrap();
            cur.width -= atom_w(&a);
            carry.push(a);
        } else {
            break;
        }
    }
    carry.reverse();
    carry
}

#[allow(clippy::too_many_arguments)]
fn flush(
    cx: &mut LayoutCtx,
    block_id: BoxId,
    lines: &mut Vec<LineFrag>,
    cur: &mut Pending,
    open: &mut Vec<BoxId>,
    y: &mut f32,
    lx: f32,
    rx: f32,
    st: &ComputedStyle,
    strut: (f32, f32),
    indent: f32,
    last_line: bool,
    first_baseline: &mut Option<f32>,
) {
    let mut atoms = core::mem::take(&mut cur.atoms);
    cur.width = 0.0;
    cur.content = false;
    let has_content = atoms.iter().any(|a| matches!(a, Atom::Word { .. } | Atom::Atomic { .. }))
        || atoms.iter().any(|a| matches!(a, Atom::Open { b, .. } | Atom::Close { b, .. } if inline_has_box(cx, *b)));
    let only_break = !has_content && atoms.iter().any(|a| matches!(a, Atom::Break { .. }));
    // a line broken at a soft hyphen ends with a hyphen (V7)
    if !last_line {
        if let Some(k) = atoms.iter().rposition(|a| !matches!(a, Atom::Open { .. } | Atom::Close { .. })) {
            if let Atom::Shy { from, w, zw: false } = atoms[k] {
                atoms[k] = Atom::Word { text: String::from("-"), w, from, small: false };
            }
        }
    }
    if !has_content && !only_break {
        // nothing visible: keep open inline state consistent
        for a in &atoms {
            match a {
                Atom::Open { b, .. } => open.push(*b),
                Atom::Close { b, .. } => {
                    if let Some(p) = open.iter().rposition(|x| x == b) {
                        open.remove(p);
                    }
                }
                _ => {}
            }
        }
        return;
    }
    // trim trailing collapsible spaces
    let mut end = atoms.len();
    if !st.white_space.preserves_spaces() {
        while end > 0 {
            match &atoms[end - 1] {
                Atom::Space { .. } => end -= 1,
                Atom::Close { .. } | Atom::Break { .. } => {
                    // spaces before a close tag at line end also collapse
                    let mut k = end - 1;
                    let mut found = false;
                    while k > 0 {
                        k -= 1;
                        match &atoms[k] {
                            Atom::Close { .. } | Atom::Break { .. } => continue,
                            Atom::Space { .. } => {
                                found = true;
                                break;
                            }
                            _ => break,
                        }
                    }
                    if !found {
                        break;
                    }
                    // drop that space
                    atoms.truncate(end);
                    atoms.remove(k);
                    return flush_atoms(cx, block_id, lines, atoms, open, y, lx, rx, st, strut, indent, last_line, first_baseline);
                }
                _ => break,
            }
        }
    }
    atoms.truncate(end);
    flush_atoms(cx, block_id, lines, atoms, open, y, lx, rx, st, strut, indent, last_line, first_baseline)
}

fn inline_has_box(cx: &LayoutCtx, b: BoxId) -> bool {
    let bx = &cx.boxes[b];
    bx.padding[1] + bx.padding[3] + bx.border[1] + bx.border[3] > 0.0 || !bx.style.bg_color.is_transparent()
}

#[allow(clippy::too_many_arguments)]
fn flush_atoms(
    cx: &mut LayoutCtx,
    _block_id: BoxId,
    lines: &mut Vec<LineFrag>,
    atoms: Vec<Atom>,
    open: &mut Vec<BoxId>,
    y: &mut f32,
    lx: f32,
    rx: f32,
    st: &ComputedStyle,
    strut: (f32, f32),
    indent: f32,
    last_line: bool,
    first_baseline: &mut Option<f32>,
) {
    // --- vertical metrics
    let (mut asc, mut desc) = strut;
    let _ = &mut desc;
    let mut tops: Vec<(BoxId, f32)> = Vec::new(); // top/bottom aligned atomics: (box, height)
    let mut line_w = 0.0;
    for a in &atoms {
        line_w += atom_w(a);
        match a {
            Atom::Word { from, .. } | Atom::Space { from, .. } => {
                let s = &cx.boxes[*from].style;
                let (a1, d1) = cx.text_metrics(s);
                let shift = valign_shift(s);
                asc = fmax(asc, a1 + shift);
                desc = fmax(desc, d1 - shift);
            }
            Atom::Atomic { b, .. } => {
                let bx = &cx.boxes[*b];
                let mh = bx.h + bx.margin[0] + bx.margin[2];
                match bx.style.vertical_align {
                    VAlign::Top | VAlign::Bottom | VAlign::TextTop | VAlign::TextBottom => tops.push((*b, mh)),
                    VAlign::Middle => {
                        let mid = st.font_size * 0.3;
                        asc = fmax(asc, mh / 2.0 + mid);
                        desc = fmax(desc, mh / 2.0 - mid);
                    }
                    _ => {
                        let base = bx.margin[0] + bx.baseline;
                        let shift = valign_shift(&bx.style);
                        asc = fmax(asc, base + shift);
                        desc = fmax(desc, mh - base - shift);
                    }
                }
            }
            Atom::Open { b, .. } => {
                let s = &cx.boxes[*b].style;
                let (a1, d1) = cx.text_metrics(s);
                let shift = valign_shift(s);
                asc = fmax(asc, a1 + shift);
                desc = fmax(desc, d1 - shift);
            }
            _ => {}
        }
    }
    let mut line_h = asc + desc;
    for &(_, h) in &tops {
        if h > line_h {
            line_h = h;
        }
    }
    let top = *y;
    let baseline = top + asc;
    if first_baseline.is_none() {
        *first_baseline = Some(baseline);
    }
    // --- horizontal alignment
    let avail = rx - lx - indent;
    let slack = fmax(0.0, avail - line_w);
    let mut x = lx + indent
        + match st.text_align {
            TextAlign::Center => slack / 2.0,
            TextAlign::Right => slack,
            _ => 0.0,
        };
    let spaces = atoms.iter().filter(|a| matches!(a, Atom::Space { .. })).count();
    let justify_extra = if st.text_align == TextAlign::Justify && !last_line && spaces > 0 { slack / spaces as f32 } else { 0.0 };
    // --- emit
    let mut frag = LineFrag { y: top, h: line_h, baseline, runs: Vec::new(), decos: Vec::new(), atomics: Vec::new() };
    // the runs' texts while words and spaces join them (shared `Rc<str>` once the line is done)
    let mut texts: Vec<String> = Vec::new();
    let empty: Rc<str> = Rc::from("");
    let mut deco_start: Vec<(BoxId, f32, bool)> = open.iter().map(|&b| (b, x, false)).collect();
    for a in atoms {
        match &a {
            Atom::Word { w, from, small, .. } => {
                let (w, from, small) = (*w, *from, *small);
                let ty = {
                    let s = &cx.boxes[from].style;
                    baseline - valign_shift(s) - glyph_top(if small { small_px(s) } else { s.font_size })
                };
                let Atom::Word { text, .. } = a else { continue };
                // merge with previous run of the same box on the same baseline
                if let Some(last) = frag.runs.last_mut() {
                    if last.from == from && last.small == small && (last.x + last.w - x).abs_lt(0.5) && (last.y - ty).abs_lt(0.1) {
                        if let Some(t) = texts.last_mut() {
                            t.push_str(&text);
                        }
                        last.w += w;
                        x += w;
                        continue;
                    }
                }
                frag.runs.push(TextRun { x, y: ty, w, text: empty.clone(), from, small });
                texts.push(text);
                x += w;
            }
            Atom::Space { w, from } => {
                // a justified line (or word-spacing) places every word by itself: a space
                // inside a run would be drawn at its plain width
                let plain = justify_extra == 0.0 && cx.boxes[*from].style.word_spacing == 0.0;
                if let Some(last) = frag.runs.last_mut().filter(|_| plain) {
                    if last.from == *from && !last.small && (last.x + last.w - x).abs_lt(0.5) {
                        if let Some(t) = texts.last_mut() {
                            t.push(' ');
                        }
                        last.w += *w + justify_extra;
                        x += *w + justify_extra;
                        continue;
                    }
                }
                x += *w + justify_extra;
            }
            Atom::Open { b, w } => {
                let m = cx.boxes[*b].margin[3];
                deco_start.push((*b, x + m, true));
                open.push(*b);
                x += *w;
            }
            Atom::Close { b, w } => {
                let m = cx.boxes[*b].margin[1];
                if let Some(p) = deco_start.iter().rposition(|d| d.0 == *b) {
                    let (_, sx, first) = deco_start.remove(p);
                    let end = x + *w - m;
                    push_deco(cx, &mut frag, *b, sx, end, baseline, first, true);
                }
                if let Some(p) = open.iter().rposition(|o| o == b) {
                    open.remove(p);
                }
                x += *w;
            }
            Atom::Atomic { b, w } => {
                let (bh, mt, ml, base, va) = {
                    let bx = &cx.boxes[*b];
                    (bx.h + bx.margin[0] + bx.margin[2], bx.margin[0], bx.margin[3], bx.baseline, bx.style.vertical_align)
                };
                let target_top = match va {
                    VAlign::Top | VAlign::TextTop => top,
                    VAlign::Bottom | VAlign::TextBottom => top + line_h - bh,
                    VAlign::Middle => baseline - st.font_size * 0.3 - bh / 2.0,
                    _ => baseline - valign_shift(&cx.boxes[*b].style) - mt - base,
                };
                let nx = x + ml;
                let ny = target_top + mt;
                let (ox, oy) = (cx.boxes[*b].x, cx.boxes[*b].y);
                block::shift_subtree(cx, *b, nx - ox, ny - oy);
                frag.atomics.push(*b);
                x += *w;
            }
            _ => {}
        }
    }
    for (r, t) in frag.runs.iter_mut().zip(texts) {
        r.text = Rc::from(t);
    }
    // inline boxes still open at the end of the line get a fragment up to here
    for (b, sx, first) in deco_start {
        push_deco(cx, &mut frag, b, sx, x, baseline, first, false);
    }
    // text-overflow: ellipsis - a line too long for a box that cuts it ends in "..."
    if st.text_overflow_ellipsis && st.overflow_x != crate::css::style::Overflow::Visible && line_w > avail + 0.5 {
        ellipsize(cx, &mut frag, lx + indent + avail);
    }
    *y = top + line_h;
    lines.push(frag);
}

/// Cuts the runs of `frag` at `right` and ends the last one that fits with an ellipsis.
fn ellipsize(cx: &LayoutCtx, frag: &mut LineFrag, right: f32) {
    let Some(k) = frag.runs.iter().position(|r| r.x + r.w > right + 0.5) else { return };
    ellipsize_at(cx, frag, right, k);
}

/// Width of text `t` drawn like run `r` (its style, small capitals).
fn run_w(cx: &LayoutCtx, r: &TextRun, t: &str) -> f32 {
    let st = &cx.boxes[r.from].style;
    if r.small { text_width_at(cx, t, st, small_px(st)) } else { text_width(cx, t, st) }
}

/// `ellipsize` from run `k` on: the longest start of it that leaves room for the dots before `right`.
fn ellipsize_at(cx: &LayoutCtx, frag: &mut LineFrag, right: f32, mut k: usize) {
    loop {
        let st = cx.boxes[frag.runs[k].from].style.clone();
        let ew = run_w(cx, &frag.runs[k], "\u{2026}");
        let room = right - frag.runs[k].x - ew;
        let text = frag.runs[k].text.clone();
        // the longest prefix (whole characters) that leaves room for the dots
        let ends: Vec<usize> = text.char_indices().map(|(i, c)| i + c.len_utf8()).collect();
        let (mut lo, mut hi) = (0usize, ends.len());
        while lo < hi {
            let mid = (lo + hi + 1) / 2;
            // (room comes from page positions: within 1/100 px is a fit, whatever the last bits of the sums say)
            if run_w(cx, &frag.runs[k], &text[..ends[mid - 1]]) <= room + 0.01 {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        if lo == 0 && k > 0 {
            // not even one character fits here: the dots go after the run before
            k -= 1;
            continue;
        }
        let _ = st;
        let mut t = String::from(if lo == 0 { "" } else { text[..ends[lo - 1]].trim_end() });
        t.push('\u{2026}');
        frag.runs[k].w = run_w(cx, &frag.runs[k], &t);
        frag.runs[k].text = Rc::from(t);
        frag.runs.truncate(k + 1);
        return;
    }
}

/// Ends line `frag` with an ellipsis (a line clamp, V7): right after its last text, which is cut back where the
/// dots would not fit before `right`.
pub(crate) fn clamp_ellipsis(cx: &LayoutCtx, frag: &mut LineFrag, right: f32) {
    let Some(k) = frag.runs.len().checked_sub(1) else { return };
    let r = frag.runs[k].clone();
    let st = cx.boxes[r.from].style.clone();
    let ew = text_width(cx, "\u{2026}", &st);
    if r.x + r.w + ew > right + 0.5 {
        ellipsize_at(cx, frag, right, k);
        return;
    }
    if r.small {
        // (the dots at the full size, after the small capitals)
        let y = frag.baseline - valign_shift(&st) - glyph_top(st.font_size);
        frag.runs.push(TextRun { x: r.x + r.w, y, w: ew, text: Rc::from("\u{2026}"), from: r.from, small: false });
        return;
    }
    let mut t = String::from(&*r.text);
    t.push('\u{2026}');
    frag.runs[k].w = run_w(cx, &r, &t);
    frag.runs[k].text = Rc::from(t);
}

trait AbsLt {
    fn abs_lt(self, v: f32) -> bool;
}

impl AbsLt for f32 {
    fn abs_lt(self, v: f32) -> bool {
        self < v && self > -v
    }
}

/// From the baseline up to where a text run's `y` is (the renderer puts the baseline back at `y + px * 4 / 5` in
/// whole pixels, so a run's baseline is drawn exactly where the line has it, rounded once).
pub(crate) fn glyph_top(px: f32) -> f32 {
    ((crate::css::values::round_i(px).max(1) * 4) / 5) as f32
}

fn valign_shift(s: &ComputedStyle) -> f32 {
    match s.vertical_align {
        VAlign::Sub => -s.font_size * 0.25,
        VAlign::Super => s.font_size * 0.4,
        VAlign::Len(v) => v,
        _ => 0.0,
    }
}

#[allow(clippy::too_many_arguments)]
fn push_deco(cx: &LayoutCtx, frag: &mut LineFrag, b: BoxId, x0: f32, x1: f32, baseline: f32, first: bool, last: bool) {
    let bx = &cx.boxes[b];
    let s = &bx.style;
    let visible = !s.bg_color.is_transparent()
        || bx.border.iter().any(|&w| w > 0.0)
        || s.bg_gradient.is_some()
        || s.bg_image.is_some();
    let has_link = bx.node != NONE && (s.pointer || cx.doc.is_tag(bx.node, "a"));
    if !visible && !has_link && bx.node == NONE {
        return;
    }
    // the content area of its face (V7)
    let m = cx.font_metrics(s);
    let top = baseline - m.ascent - bx.padding[0] - bx.border[0];
    let h = m.ascent + m.descent + bx.padding[0] + bx.padding[2] + bx.border[0] + bx.border[2];
    frag.decos.push(InlineDeco { from: b, x: x0, y: top, w: fmax(0.0, x1 - x0), h, first, last });
}
