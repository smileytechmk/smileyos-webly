//! Layout: DOM + computed styles -> box tree -> positioned boxes -> display list.
//!
//! Everything is laid out in document coordinates (px, f32). The display list
//! (see `paint`) is what a renderer draws; `LayoutResult` also keeps element
//! rectangles for hit testing and `getBoundingClientRect`.

pub mod block;
pub mod build;
pub mod flex;
pub mod grid;
pub mod inline;
pub mod intrinsic;
pub mod multicol;
pub mod paint;
pub mod reuse;
pub mod scale;
pub mod unsupported;
pub mod table;

use crate::css::style::{ComputedStyle, Styles};
use crate::css::values::{fmax, fmin, Len};
use crate::dom::{Document, NodeId, NONE};
use alloc::sync::Arc as Rc;
use alloc::string::String;
use alloc::vec::Vec;

pub use paint::{DisplayList, Item};

/// Text measurement supplied by the renderer.
pub trait TextMeasure {
    /// Advance width of `s` at `px` in the given weight.
    fn width(&self, s: &str, px: f32, bold: bool) -> f32;
    /// Advance width of `s` in text face `face` (`font_key`: family, weight, italic). Default: the weight only.
    fn width_face(&self, s: &str, px: f32, face: u32) -> f32 {
        self.width(s, px, face_weight(face) >= 600)
    }
    /// Bumped when the widths it gives may have changed (a font arrived): the next layout keeps nothing (S2).
    fn generation(&self) -> u32 {
        0
    }
    /// Vertical metrics of text face `face` as fractions of the em (V7): (ascent, descent, line gap), as Chrome takes
    /// them from the face (OS/2 typo metrics with USE_TYPO_METRICS, else hhea). None = not known: the engine's own
    /// guess (0.9 / 0.25 em, `normal` = 1.2 em).
    fn line_metrics(&self, _face: u32) -> Option<(f32, f32, f32)> {
        None
    }
    /// Kerning between characters `l` and `r` of face `face` at `px` (V7; 0 = none).
    fn kern(&self, _face: u32, _l: char, _r: char, _px: f32) -> f32 {
        0.0
    }
    /// What a text field is sized by (V8): the face's average character width and bounding box width as fractions
    /// of the em (an average of 0 = the font has none). None = not known: Arial's (Liberation Sans) numbers.
    fn char_widths(&self, _face: u32) -> Option<(f32, f32)> {
        None
    }
}

/// The text of a list item's marker (`list_index` = its number): "1.", "a.", the disclosure triangles; None for
/// the bullets drawn as shapes (disc, circle, square) and `none`.
pub fn marker_text(st: &ComputedStyle, n: i32) -> Option<alloc::string::String> {
    use crate::css::style::ListStyle;
    let mut t = match st.list_style {
        ListStyle::None | ListStyle::Disc | ListStyle::Circle | ListStyle::Square => return None,
        ListStyle::DisclosureOpen => alloc::string::String::from("\u{25BE}"),
        ListStyle::DisclosureClosed => alloc::string::String::from("\u{25B8}"),
        s => list_text(n, s),
    };
    if !matches!(st.list_style, ListStyle::DisclosureOpen | ListStyle::DisclosureClosed | ListStyle::CjkDecimal) {
        t.push('.');
    } else if st.list_style == ListStyle::CjkDecimal {
        t.push('\u{3001}');
    }
    Some(t)
}

/// A style's text metrics in px (`LayoutCtx::font_metrics`).
#[derive(Clone, Copy, Debug)]
pub struct FontM {
    pub ascent: f32,
    pub descent: f32,
    /// `line-height: normal`
    pub normal: f32,
    /// from the face (Chrome's rounding); false = the old guess
    pub exact: bool,
}

/// A number as a list style writes it (list markers, `counter()`; V7): decimal, roman, alphabetic, greek,
/// armenian, georgian, cjk digits. Bullets give "".
pub fn list_text(n: i32, style: crate::css::style::ListStyle) -> String {
    use crate::css::style::ListStyle as L;
    fn alphabetic(n: i32, letters: &[char]) -> String {
        if n <= 0 {
            return alloc::format!("{}", n);
        }
        let k = letters.len() as i64;
        let mut v = n as i64;
        let mut out: Vec<char> = Vec::new();
        while v > 0 {
            v -= 1;
            out.push(letters[(v % k) as usize]);
            v /= k;
        }
        out.iter().rev().collect()
    }
    fn additive(n: i32, table: &[(i32, &str)]) -> String {
        if n <= 0 || n > 9999 {
            return alloc::format!("{}", n);
        }
        let mut v = n;
        let mut s = String::new();
        for &(w, t) in table {
            while v >= w {
                s.push_str(t);
                v -= w;
            }
        }
        s
    }
    const ROMAN: [(i32, &str); 13] = [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")];
    match style {
        L::None | L::Disc | L::Circle | L::Square | L::DisclosureOpen | L::DisclosureClosed => String::new(),
        L::Decimal => alloc::format!("{}", n),
        L::DecimalLeadingZero => alloc::format!("{:02}", n),
        L::LowerRoman | L::UpperRoman => {
            let r = if n > 0 && n < 4000 { additive(n, &ROMAN) } else { alloc::format!("{}", n) };
            if style == L::UpperRoman { r.to_uppercase() } else { r }
        }
        L::LowerAlpha => alphabetic(n, &['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z']),
        L::UpperAlpha => alphabetic(n, &['A', 'B', 'C', 'D', 'E', 'F', 'G', 'H', 'I', 'J', 'K', 'L', 'M', 'N', 'O', 'P', 'Q', 'R', 'S', 'T', 'U', 'V', 'W', 'X', 'Y', 'Z']),
        L::LowerGreek => alphabetic(n, &['α', 'β', 'γ', 'δ', 'ε', 'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ', 'τ', 'υ', 'φ', 'χ', 'ψ', 'ω']),
        L::Armenian => additive(n, &[(9000, "Ք"), (8000, "Փ"), (7000, "Ւ"), (6000, "Ց"), (5000, "Ր"), (4000, "Տ"), (3000, "Վ"), (2000, "Ս"), (1000, "Ռ"), (900, "Ջ"), (800, "Պ"), (700, "Չ"), (600, "Ո"), (500, "Շ"), (400, "Ն"), (300, "Յ"), (200, "Մ"), (100, "Ճ"), (90, "Ղ"), (80, "Ձ"), (70, "Հ"), (60, "Կ"), (50, "Ծ"), (40, "Խ"), (30, "Լ"), (20, "Ի"), (10, "Ժ"), (9, "Թ"), (8, "Ը"), (7, "Է"), (6, "Զ"), (5, "Ե"), (4, "Դ"), (3, "Գ"), (2, "Բ"), (1, "Ա")]),
        L::Georgian => {
            if n > 19999 {
                return alloc::format!("{}", n);
            }
            let mut v = n;
            let mut out = String::new();
            if v >= 10000 {
                out.push('\u{10F5}');
                v -= 10000;
            }
            out.push_str(&additive(v, &[(9000, "ჰ"), (8000, "ჯ"), (7000, "ჴ"), (6000, "ხ"), (5000, "ჭ"), (4000, "წ"), (3000, "ძ"), (2000, "ც"), (1000, "ჩ"), (900, "შ"), (800, "ყ"), (700, "ღ"), (600, "ქ"), (500, "ფ"), (400, "ჳ"), (300, "ტ"), (200, "ს"), (100, "რ"), (90, "ჟ"), (80, "პ"), (70, "ო"), (60, "ჲ"), (50, "ნ"), (40, "მ"), (30, "ლ"), (20, "კ"), (10, "ი"), (9, "თ"), (8, "ჱ"), (7, "ზ"), (6, "ვ"), (5, "ე"), (4, "დ"), (3, "გ"), (2, "ბ"), (1, "ა")]));
            out
        }
        L::CjkDecimal => {
            let digits = ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
            alloc::format!("{}", n).chars().map(|c| c.to_digit(10).map(|d| digits[d as usize]).unwrap_or(c)).collect()
        }
    }
}

/// The text face a style asks for (web-render V2 / V3), as the font hooks take it: family (bits 0-11: 0..15 the
/// built-in faces, 16.. web font families, `css::fonts`), weight (bits 12-21), italic (bit 22), the built-in family
/// that stands in for a web font while it loads or for characters it does not have (bits 23-26). Never 0 (weight is at
/// least 1), so 0 can mean "not given" in hand-built items.
pub fn font_key(s: &ComputedStyle) -> u32 {
    // bit 27: the digits of a web font from its `tnum` glyphs, bit 28: no kerning (V7)
    let web = s.family >= crate::css::fonts::FIRST_WEB_FAMILY;
    face_key_fb(s.family, s.font_weight, s.italic, s.family_fb) | (((s.tnum && web) as u32) << 27) | (((s.no_kern && web) as u32) << 28)
}

pub fn face_key(family: u16, weight: u16, italic: bool) -> u32 {
    face_key_fb(family, weight, italic, 0)
}

pub fn face_key_fb(family: u16, weight: u16, italic: bool, fallback: u8) -> u32 {
    let w = (weight as u32).clamp(1, 1000);
    (family as u32 & 0xFFF) | (w << 12) | ((italic as u32) << 22) | ((fallback as u32 & 0xF) << 23)
}

pub fn face_weight(face: u32) -> u16 {
    ((face >> 12) & 0x3FF) as u16
}

pub fn face_family(face: u32) -> u16 {
    (face & 0xFFF) as u16
}

pub fn face_italic(face: u32) -> bool {
    face & (1 << 22) != 0
}

/// The built-in family behind a web font family.
pub fn face_fallback(face: u32) -> u8 {
    ((face >> 23) & 0xF) as u8
}

/// What the renderer knows about images (natural size once decoded).
pub trait ImageInfo {
    fn natural_size(&self, url: &str) -> Option<(u32, u32)>;
    /// Starts loading `url`; its size does not affect layout (sized by CSS).
    fn prefetch(&self, url: &str) {
        let _ = url;
    }
    /// Size when already loaded, without making the layout wait for it.
    fn natural_size_known(&self, url: &str) -> Option<(u32, u32)> {
        self.natural_size(url)
    }
}

pub struct NoImages;

impl ImageInfo for NoImages {
    fn natural_size(&self, _url: &str) -> Option<(u32, u32)> {
        None
    }
}

/// Fixed-advance measurer for tests.
pub struct MonoMeasure;

impl TextMeasure for MonoMeasure {
    fn width(&self, s: &str, px: f32, bold: bool) -> f32 {
        s.chars().count() as f32 * px * if bold { 0.6 } else { 0.5 }
    }
}

pub type BoxId = usize;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ReplacedKind {
    Image,
    TextInput,
    Password,
    TextArea,
    Checkbox,
    Radio,
    Select,
    SubmitButton,
    Range,
    Svg,
    Frame,
    Hr,
    Other,
    /// `<input type=color>` (V8)
    Color,
    /// `<input type=file>` (V8): a button and the file's name
    File,
    /// `<progress>` / `<meter>` (V8)
    Progress,
    Meter,
}

#[derive(Clone, Debug)]
pub enum Kind {
    /// Block container (block-level or inline-block when `atomic`).
    Block,
    /// Inline element: its children flow in the parent's lines.
    Inline,
    /// A run of text (already white-space-processed text is done at line time).
    Text(String),
    /// `<br>`
    Break,
    Replaced(ReplacedKind),
    Flex,
    Grid,
    Table,
    RowGroup,
    Row,
    Cell,
    Caption,
}

#[derive(Clone, Debug)]
pub struct LBox {
    pub node: NodeId,
    pub style: Rc<ComputedStyle>,
    pub kind: Kind,
    pub children: Vec<BoxId>,
    pub parent: BoxId,
    /// Inline-level box that is laid out as one unit in a line (inline-block,
    /// inline-flex, images, form controls...).
    pub atomic: bool,
    /// Block container whose children are inline-level (lines inside).
    pub inline_ctx: bool,
    /// ::before / ::after / list marker text.
    pub generated: bool,
    /// Image URL / field value etc.
    pub src: Option<String>,
    pub colspan: u32,
    pub rowspan: u32,
    pub list_index: Option<i32>,
    // ---- results (border box, document coordinates) ----
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub margin: [f32; 4],
    pub border: [f32; 4],
    pub padding: [f32; 4],
    /// Baseline offset from the top of the border box (inline-level boxes).
    pub baseline: f32,
    /// Static position for absolutely positioned boxes.
    pub static_pos: (f32, f32),
    /// Lines produced by inline layout (only for inline_ctx blocks).
    pub lines: Vec<inline::LineFrag>,
    pub laid_out: bool,
    /// cached intrinsic (min, max) content widths of the border box
    pub intrinsic: Option<(f32, f32)>,
    /// multi-column box: (columns, column width, gap, used height) for the column rules
    pub cols: Option<(u16, f32, f32, f32)>,
    /// replaced box: what else its size depends on (attributes, form state, picture size), `reuse::sign`
    pub sig: u32,
    /// replaced box: its layout waited for the picture's size
    pub waits_img: bool,
    /// absolutely positioned box its parent's layout queued (S2 queues the same ones when it copies the parent)
    pub queued: bool,
    /// the last content layout (S2 `reuse`)
    pub rec: Option<reuse::Rec>,
    /// its parent counted the top margins of its first in-flow child (and theirs) with its own: that child is
    /// placed at the top of the content box (CSS 2.1 8.3.1, parent-child margin collapsing)
    pub top_escaped: bool,
    /// the bottom margin of its last in-flow child that goes through its bottom edge (collapses with its own)
    pub esc_mb: f32,
}

impl LBox {
    pub fn new(node: NodeId, style: Rc<ComputedStyle>, kind: Kind) -> LBox {
        LBox {
            node,
            style,
            kind,
            children: Vec::new(),
            parent: usize::MAX,
            atomic: false,
            inline_ctx: false,
            generated: false,
            src: None,
            colspan: 1,
            rowspan: 1,
            list_index: None,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            margin: [0.0; 4],
            border: [0.0; 4],
            padding: [0.0; 4],
            baseline: 0.0,
            static_pos: (0.0, 0.0),
            lines: Vec::new(),
            laid_out: false,
            intrinsic: None,
            cols: None,
            sig: 0,
            waits_img: false,
            queued: false,
            rec: None,
            top_escaped: false,
            esc_mb: 0.0,
        }
    }

    pub fn is_block_level(&self) -> bool {
        !self.atomic && !matches!(self.kind, Kind::Inline | Kind::Text(_) | Kind::Break)
    }

    pub fn content_x(&self) -> f32 {
        self.x + self.border[3] + self.padding[3]
    }

    pub fn content_y(&self) -> f32 {
        self.y + self.border[0] + self.padding[0]
    }

    pub fn content_w(&self) -> f32 {
        fmax(0.0, self.w - self.border[1] - self.border[3] - self.padding[1] - self.padding[3])
    }

    pub fn content_h(&self) -> f32 {
        fmax(0.0, self.h - self.border[0] - self.border[2] - self.padding[0] - self.padding[2])
    }

    /// Text boxes carry their element's style, but they are that element's
    /// content: never positioned or floated themselves (an absolute badge or a floated
    /// link with plain text inside used to lose its text and collapse).
    fn is_content(&self) -> bool {
        matches!(self.kind, Kind::Text(_))
    }

    pub fn is_abs(&self) -> bool {
        !self.is_content() && self.style.is_out_of_flow()
    }

    pub fn is_float(&self) -> bool {
        !self.is_content() && self.style.float != crate::css::style::Float::None && !self.is_abs()
    }

    pub fn hbox(&self) -> f32 {
        self.border[1] + self.border[3] + self.padding[1] + self.padding[3]
    }

    pub fn vbox(&self) -> f32 {
        self.border[0] + self.border[2] + self.padding[0] + self.padding[2]
    }
}

/// Floats that affect line boxes in one block formatting context.
#[derive(Clone, Default, Debug)]
pub struct Floats {
    /// (top, bottom, x) - left floats' right edges / right floats' left edges
    pub left: Vec<(f32, f32, f32)>,
    pub right: Vec<(f32, f32, f32)>,
}

impl Floats {
    /// Available [left, right) at vertical band [y, y+h) inside [x0, x1).
    pub fn band(&self, y: f32, h: f32, x0: f32, x1: f32) -> (f32, f32) {
        let mut l = x0;
        let mut r = x1;
        let h = fmax(h, 1.0);
        // a float that ends (or starts) within 1/100 px of the band does not reach it: the f32 sums of a layout
        // differ in the last bits with where a box sits (S2 copies boxes laid out elsewhere), and a float ending
        // 0.00002 px into the next line must not move it
        const EDGE: f32 = 0.01;
        for &(t, b, x) in &self.left {
            if t < y + h - EDGE && b > y + EDGE && x > l {
                l = x;
            }
        }
        for &(t, b, x) in &self.right {
            if t < y + h - EDGE && b > y + EDGE && x < r {
                r = x;
            }
        }
        (l, fmax(l, r))
    }

    /// Lowest float bottom (for clear / BFC height).
    pub fn bottom(&self, left: bool, right: bool) -> f32 {
        let mut m = f32::MIN;
        if left {
            for &(_, b, _) in &self.left {
                m = fmax(m, b);
            }
        }
        if right {
            for &(_, b, _) in &self.right {
                m = fmax(m, b);
            }
        }
        m
    }

    /// Next y at which the band gets wider (the next float bottom below y).
    pub fn next_edge(&self, y: f32) -> Option<f32> {
        let mut best: Option<f32> = None;
        for &(_, b, _) in self.left.iter().chain(self.right.iter()) {
            if b > y + 0.01 {
                best = Some(match best {
                    Some(v) => fmin(v, b),
                    None => b,
                });
            }
        }
        best
    }

    pub fn is_empty(&self) -> bool {
        self.left.is_empty() && self.right.is_empty()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
}

struct ProfClock(core::cell::UnsafeCell<Option<fn() -> u64>>);
unsafe impl Sync for ProfClock {}
static PROF_CLOCK: ProfClock = ProfClock(core::cell::UnsafeCell::new(None));

/// Installs a microsecond clock (used by the style-pass profiler).
pub fn prof_clock(f: fn() -> u64) {
    unsafe { *PROF_CLOCK.0.get() = Some(f) }
}

pub fn prof_clock_off() {
    unsafe { *PROF_CLOCK.0.get() = None }
}

#[inline(always)]
pub(crate) fn prof_now() -> u64 {
    unsafe { (*PROF_CLOCK.0.get()).map(|f| f()).unwrap_or(0) }
}

// LAYOUTPROF (temporary): where layout time goes. Slots: 0 build, 1 block layout,
// 2 display list, 3 intrinsic sizing, 4 inline lines, 5 flex, 6 text measure, 7 abs pos,
// 8 grid+table. Counts: same slots, plus 9 block-level box layouts, 10 layout_content calls.
pub(crate) struct LProf {
    us: [u64; 9],
    n: [u32; 11],
    depth: [u16; 9],
}
struct LProfCell(core::cell::UnsafeCell<LProf>);
unsafe impl Sync for LProfCell {}
static LPROF: LProfCell = LProfCell(core::cell::UnsafeCell::new(LProf { us: [0; 9], n: [0; 11], depth: [0; 9] }));

/// Times one call of a profiled phase; nested calls of the same phase are counted but
/// only the outermost is timed.
pub(crate) struct LpGuard(usize, u64);
impl LpGuard {
    #[inline(always)]
    pub(crate) fn new(k: usize) -> LpGuard {
        unsafe {
            let p = &mut *LPROF.0.get();
            p.n[k] = p.n[k].wrapping_add(1);
            // (host tests run layouts on several threads at once: never trap on the counters)
            p.depth[k] = p.depth[k].wrapping_add(1);
            LpGuard(k, if p.depth[k] == 1 { prof_now() } else { 0 })
        }
    }
}
impl Drop for LpGuard {
    #[inline(always)]
    fn drop(&mut self) {
        unsafe {
            let p = &mut *LPROF.0.get();
            p.depth[self.0] = p.depth[self.0].saturating_sub(1);
            if p.depth[self.0] == 0 {
                p.us[self.0] += prof_now().saturating_sub(self.1);
            }
        }
    }
}
#[inline(always)]
pub(crate) fn lp_count(k: usize) {
    unsafe {
        let p = &mut *LPROF.0.get();
        p.n[k] = p.n[k].wrapping_add(1);
    }
}
/// Returns and resets the layout profile: (microseconds per slot, calls per slot).
pub fn layout_prof_take() -> ([u64; 9], [u32; 11]) {
    unsafe {
        let p = &mut *LPROF.0.get();
        let r = (p.us, p.n);
        p.us = [0; 9];
        p.n = [0; 11];
        r
    }
}

pub struct LayoutCtx<'a> {
    pub doc: &'a Document,
    pub measure: &'a dyn TextMeasure,
    pub images: &'a dyn ImageInfo,
    pub vw: f32,
    pub vh: f32,
    pub boxes: Vec<LBox>,
    /// Absolutely positioned boxes waiting for their containing block.
    pub pending_abs: Vec<BoxId>,
    pub root_font: f32,
    pub steps: u32,
    /// Widths of the words this pass measured: a word is measured once per size and
    /// weight, however often the intrinsic sizes and the lines ask for it.
    pub words: core::cell::RefCell<WordCache>,
    /// The last pass's boxes paired with this pass's (S2): unchanged subtrees are copied, not laid out.
    pub reuse: Option<reuse::Reuse<'a>>,
    /// counters and quote nesting while the boxes are built (V7)
    pub gen: build::GenState,
}

#[derive(Default)]
pub struct WordCache {
    map: crate::css::FastMap<WordKey, f32>,
    pub hits: u32,
    pub misses: u32,
    /// the faces' vertical metrics this pass asked for (V7)
    metrics: Vec<(u32, Option<(f32, f32, f32)>)>,
}

#[derive(Hash, PartialEq, Eq)]
struct WordKey {
    px: u32,
    face: u32,
    s: alloc::boxed::Box<str>,
}

/// `WordKey` without the copy of the text (looked up through `Equivalent`, hashed the same way).
#[derive(Hash)]
struct WordRef<'s> {
    px: u32,
    face: u32,
    s: &'s str,
}

impl hashbrown::Equivalent<WordKey> for WordRef<'_> {
    fn equivalent(&self, k: &WordKey) -> bool {
        self.px == k.px && self.face == k.face && *self.s == *k.s
    }
}

/// Words measured / taken from the cache by every layout since the last `word_stats_take` (web-render S1).
static WORD_HITS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static WORD_MISSES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// (cache hits, words measured) since the last call.
pub fn word_stats_take() -> (u32, u32) {
    use core::sync::atomic::Ordering;
    (WORD_HITS.swap(0, Ordering::Relaxed), WORD_MISSES.swap(0, Ordering::Relaxed))
}

impl Drop for WordCache {
    fn drop(&mut self) {
        use core::sync::atomic::Ordering;
        WORD_HITS.fetch_add(self.hits, Ordering::Relaxed);
        WORD_MISSES.fetch_add(self.misses, Ordering::Relaxed);
    }
}

/// Words longer than this are measured each time (a long `pre` line, a URL): they rarely come again.
const WORD_CACHE_LEN: usize = 48;
const WORD_CACHE_MAX: usize = 16384;

impl<'a> LayoutCtx<'a> {
    /// `measure.width_face` through the pass's word cache.
    pub fn word_width(&self, s: &str, px: f32, face: u32) -> f32 {
        if s.len() > WORD_CACHE_LEN {
            return self.measure.width_face(s, px, face);
        }
        let Ok(mut c) = self.words.try_borrow_mut() else { return self.measure.width_face(s, px, face) };
        let key = WordRef { px: px.to_bits(), face, s };
        if let Some(&w) = c.map.get(&key) {
            c.hits += 1;
            return w;
        }
        let w = self.measure.width_face(s, px, face);
        if c.map.len() >= WORD_CACHE_MAX {
            c.map.clear();
        }
        c.map.insert(WordKey { px: key.px, face, s: s.into() }, w);
        c.misses += 1;
        w
    }

    /// The vertical metrics (fractions of the em) of face `face`, asked once a pass.
    pub fn face_metrics(&self, face: u32) -> Option<(f32, f32, f32)> {
        let Ok(mut c) = self.words.try_borrow_mut() else { return self.measure.line_metrics(face) };
        if let Some(&(_, m)) = c.metrics.iter().find(|m| m.0 == face) {
            return m;
        }
        let m = self.measure.line_metrics(face);
        if c.metrics.len() < 64 {
            c.metrics.push((face, m));
        }
        m
    }

    /// A style's text metrics in px (V7): Chrome's ascent and descent (rounded to whole pixels) and `line-height:
    /// normal` (their sum + the rounded line gap); without the face's numbers the old guess (0.9 / 0.25 / 1.2 em).
    pub fn font_metrics(&self, st: &ComputedStyle) -> FontM {
        let px = st.font_size;
        match self.face_metrics(font_key(st)) {
            Some((a, d, g)) => {
                let r = |v: f32| crate::css::values::round_i(v) as f32;
                let (ra, rd) = (r(px * a), r(px * d));
                FontM { ascent: ra, descent: rd, normal: ra + rd + r(px * g), exact: true }
            }
            None => FontM { ascent: px * 0.9, descent: px * 0.25, normal: px * 1.2, exact: false },
        }
    }

    /// The used line height of a style (`normal` from its face, V7).
    pub fn line_height(&self, st: &ComputedStyle) -> f32 {
        match st.line_height {
            crate::css::style::LineHeight::Normal => self.font_metrics(st).normal,
            _ => st.line_height_px(),
        }
    }

    /// What text of style `st` takes on a line: (ascent above the baseline, descent below) with the half-leading
    /// of its line height (Chrome: the ascent's half floored to whole pixels; CSS 2.1 10.8.1).
    pub fn text_metrics(&self, st: &ComputedStyle) -> (f32, f32) {
        let m = self.font_metrics(st);
        let lh = match st.line_height {
            crate::css::style::LineHeight::Normal => m.normal,
            _ => st.line_height_px(),
        };
        if m.exact {
            let lead = lh - (m.ascent + m.descent);
            let top = crate::css::values::floorf(lead / 2.0);
            (m.ascent + top, m.descent + lead - top)
        } else {
            let px = st.font_size;
            let half = (lh - px * 1.15) / 2.0;
            (px * 0.9 + half, px * 0.25 + half)
        }
    }

    /// Does this box cut its content (`overflow` other than `visible`)? Not the root and not
    /// `<body>`: their overflow belongs to the window (`html, body { height: 100% }` +
    /// `body { overflow-x: hidden }` must not cut the page at one screen).
    pub fn clips_overflow(&self, id: BoxId) -> bool {
        clips_overflow_box(&self.boxes, self.doc, id)
    }
}

/// `LayoutCtx::clips_overflow` for a finished box list.
pub fn clips_overflow_box(boxes: &[LBox], doc: &Document, id: BoxId) -> bool {
    let b = &boxes[id];
    let s = &b.style;
    if matches!(s.overflow_x, crate::css::style::Overflow::Visible) && matches!(s.overflow_y, crate::css::style::Overflow::Visible) {
        return false;
    }
    id != 0 && !doc.is_tag(b.node, "body") && !doc.is_tag(b.node, "html")
}

/// Sizes of a box that scrolls its content: (client w, client h, scroll w, scroll h).
/// Client = the padding box (what you see), scroll = everything inside it (never smaller
/// than the client size). The largest scroll position is scroll - client.
pub fn scroll_extent(boxes: &[LBox], doc: &Document, id: BoxId) -> (f32, f32, f32, f32) {
    let b = &boxes[id];
    let (px, py) = (b.x + b.border[3], b.y + b.border[0]);
    let (cw, ch) = (fmax(0.0, b.w - b.border[1] - b.border[3]), fmax(0.0, b.h - b.border[0] - b.border[2]));
    let (mut right, mut bottom) = (px, py);
    let lines = |bx: &LBox, right: &mut f32, bottom: &mut f32| {
        for l in &bx.lines {
            *bottom = fmax(*bottom, l.y + l.h);
            for r in &l.runs {
                *right = fmax(*right, r.x + r.w);
            }
        }
    };
    lines(b, &mut right, &mut bottom);
    let mut stack: Vec<BoxId> = b.children.clone();
    while let Some(k) = stack.pop() {
        let bx = &boxes[k];
        let st = &bx.style;
        if st.position == crate::css::style::Position::Fixed || st.transform_hidden || st.display == crate::css::style::Display::None {
            continue;
        }
        let inline = matches!(bx.kind, Kind::Inline | Kind::Text(_) | Kind::Break);
        if !bx.laid_out && !inline {
            continue;
        }
        if bx.laid_out {
            right = fmax(right, bx.x + bx.w);
            // the bottom margin of the last children is part of what scrolls
            bottom = fmax(bottom, bx.y + bx.h + if bx.parent == id { fmax(bx.margin[2], 0.0) } else { 0.0 });
        }
        lines(bx, &mut right, &mut bottom);
        if bx.laid_out && !inline && clips_overflow_box(boxes, doc, k) {
            continue;
        }
        stack.extend(bx.children.iter().copied());
    }
    // content that passes the content box takes the end padding with it
    let sw = if right > px + cw - b.padding[1] + 0.5 { right - px + b.padding[1] } else { cw };
    let sh = if bottom > py + ch - b.padding[2] + 0.5 { bottom - py + b.padding[2] } else { ch };
    (cw, ch, fmax(cw, sw), fmax(ch, sh))
}

pub struct LayoutResult {
    pub boxes: Vec<LBox>,
    pub root: BoxId,
    pub width: f32,
    pub height: f32,
    pub list: DisplayList,
    /// Element border rects in paint order: (node, x, y, w, h).
    pub rects: Vec<(NodeId, f32, f32, f32, f32)>,
    /// Background color of the canvas (root / body background).
    pub canvas_bg: crate::css::values::Color,
    /// `Document::generation` the boxes were laid out for (a script that sets a scroll
    /// position while the page changed after this layout is not held to its old range)
    pub doc_gen: u32,
    /// `TextMeasure::generation` the text was measured with (S2: another one = nothing kept)
    pub measure_gen: u32,
}

impl LayoutResult {
    /// First box generated for `node` (for getBoundingClientRect). Page coordinates, or
    /// viewport coordinates for `position: fixed` content (its rects live in the display
    /// list: `fixed_rects`, `pinned_rects`).
    pub fn rect_of(&self, node: NodeId) -> Option<(f32, f32, f32, f32)> {
        Self::union_of(&self.rects, node).or_else(|| Self::union_of(&self.list.fixed_rects, node)).or_else(|| Self::union_of(&self.list.pinned_rects, node))
    }

    fn union_of(rects: &[(NodeId, f32, f32, f32, f32)], node: NodeId) -> Option<(f32, f32, f32, f32)> {
        let mut out: Option<(f32, f32, f32, f32)> = None;
        for &(n, x, y, w, h) in rects {
            if n == node {
                out = Some(rect_union(out, x, y, w, h));
            }
        }
        out
    }

    /// Is page rect `i` (index into `rects`) really shown at this point? False where an
    /// `overflow` box of an ancestor cuts it away (a card scrolled out of its list must not
    /// take clicks meant for what is drawn there).
    pub fn rect_shown_at(&self, i: usize, x: f32, y: f32) -> bool {
        Self::in_clip(&self.list.clips, self.list.rect_clip.get(i).copied().unwrap_or(0), x, y)
    }

    /// `rect_shown_at` for `list.fixed_rects` (viewport coordinates).
    pub fn fixed_rect_shown_at(&self, i: usize, x: f32, y: f32) -> bool {
        Self::in_clip(&self.list.clips, self.list.fixed_rect_clip.get(i).copied().unwrap_or(0), x, y)
    }

    /// Pinned rect `pi` was painted after rect `ri` of `rects` (so it is on top of it).
    pub fn pinned_over(&self, pi: usize, ri: usize) -> bool {
        self.list.pinned_rect_seq.get(pi).copied().unwrap_or(0) > self.list.rect_seq.get(ri).copied().unwrap_or(0)
    }

    /// `rect_shown_at` for `list.pinned_rects` (viewport coordinates).
    pub fn pinned_rect_shown_at(&self, i: usize, x: f32, y: f32) -> bool {
        Self::in_clip(&self.list.clips, self.list.pinned_rect_clip.get(i).copied().unwrap_or(0), x, y)
    }

    fn in_clip(clips: &[(f32, f32, f32, f32)], c: u16, x: f32, y: f32) -> bool {
        if c == 0 {
            return true;
        }
        match clips.get(c as usize) {
            Some(&(x0, y0, x1, y1)) => x >= x0 && x < x1 && y >= y0 && y < y1,
            None => true,
        }
    }

    /// The scrolling box of an element, as painted (None: it does not scroll).
    pub fn scroller(&self, node: NodeId) -> Option<&paint::Scroller> {
        self.list.scrollers.iter().find(|s| s.node == node)
    }

    /// (client w, client h, scroll w, scroll h) of an element's box (scrollHeight & co).
    pub fn scroll_metrics(&self, doc: &Document, node: NodeId) -> Option<(f32, f32, f32, f32)> {
        let id = self.boxes.iter().position(|b| b.node == node && metrics_box(b))?;
        self.metrics_of(doc, id)
    }

    fn metrics_of(&self, doc: &Document, id: BoxId) -> Option<(f32, f32, f32, f32)> {
        if clips_overflow_box(&self.boxes, doc, id) {
            Some(scroll_extent(&self.boxes, doc, id))
        } else {
            let b = &self.boxes[id];
            let (cw, ch) = (fmax(0.0, b.w - b.border[1] - b.border[3]), fmax(0.0, b.h - b.border[0] - b.border[2]));
            Some((cw, ch, cw, ch))
        }
    }

    /// Deepest element whose box contains the point (document coordinates); the content of a
    /// frame counts as deeper than its iframe (`frames::depth_in_page`).
    pub fn hit(&self, x: f32, y: f32, doc: &Document) -> NodeId {
        let mut best = NONE;
        let mut best_depth = 0usize;
        for (i, &(n, rx, ry, rw, rh)) in self.rects.iter().enumerate() {
            if x >= rx && x < rx + rw && y >= ry && y < ry + rh && self.rect_shown_at(i, x, y) {
                let d = crate::frames::depth_in_page(doc, n);
                if d >= best_depth {
                    best = n;
                    best_depth = d;
                }
            }
        }
        best
    }
}

/// One more rect into the union of an element's rects (`rect_of`: rects in paint order).
#[inline]
fn rect_union(out: Option<(f32, f32, f32, f32)>, x: f32, y: f32, w: f32, h: f32) -> (f32, f32, f32, f32) {
    match out {
        None => (x, y, w, h),
        Some((ax, ay, aw, ah)) => {
            let x0 = fmin(ax, x);
            let y0 = fmin(ay, y);
            let x1 = fmax(ax + aw, x + w);
            let y1 = fmax(ay + ah, y + h);
            (x0, y0, x1 - x0, y1 - y0)
        }
    }
}

/// The box `scroll_metrics` measures: laid out, not inline content.
#[inline]
fn metrics_box(b: &LBox) -> bool {
    b.laid_out && !matches!(b.kind, Kind::Inline | Kind::Text(_) | Kind::Break)
}

const NO_ENTRY: u32 = u32::MAX;

/// Kill-switch for `RectIndex` (false = scripts' size reads scan the rects as before).
pub static RECT_INDEX: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

/// Where each element's rects and first box are in one `LayoutResult`, so a script's size
/// reads (`getBoundingClientRect`, `offsetWidth`, `scrollHeight` ...) go straight to them
/// instead of scanning every rect / box of the page (web-speed-3 L1.1: Facebook reads sizes
/// hundreds of times per layout). Made on the first read of a layout; answers exactly what
/// `rect_of` / `scroll_metrics` answer (the same rects, folded in the same order).
pub struct RectIndex {
    /// the layout it was made for: (address, display list serial - every new list has its own)
    pub of: (usize, u32),
    /// per node: its first entry in `rects`, `list.fixed_rects`, `list.pinned_rects`
    heads: [Vec<u32>; 3],
    /// per entry of those lists: the next entry of the same node (in list order)
    next: [Vec<u32>; 3],
    /// per node: the box `scroll_metrics` measures
    first_box: Vec<u32>,
}

impl RectIndex {
    pub fn key(lr: &LayoutResult) -> (usize, u32) {
        (lr as *const LayoutResult as usize, lr.list.serial)
    }

    pub fn new(lr: &LayoutResult) -> RectIndex {
        let lists: [&[(NodeId, f32, f32, f32, f32)]; 3] = [&lr.rects, &lr.list.fixed_rects, &lr.list.pinned_rects];
        let mut n = 0usize;
        for l in lists.iter() {
            for r in l.iter() {
                if r.0 != NONE {
                    n = n.max(r.0 as usize + 1);
                }
            }
        }
        for b in &lr.boxes {
            if b.node != NONE {
                n = n.max(b.node as usize + 1);
            }
        }
        let mut heads: [Vec<u32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        let mut next: [Vec<u32>; 3] = [Vec::new(), Vec::new(), Vec::new()];
        for (k, l) in lists.iter().enumerate() {
            if l.is_empty() {
                continue;
            }
            let mut h = alloc::vec![NO_ENTRY; n];
            let mut nx = alloc::vec![NO_ENTRY; l.len()];
            // backwards, so every chain runs in list order
            for i in (0..l.len()).rev() {
                let node = l[i].0;
                if node == NONE {
                    continue;
                }
                nx[i] = h[node as usize];
                h[node as usize] = i as u32;
            }
            heads[k] = h;
            next[k] = nx;
        }
        let mut first_box = alloc::vec![NO_ENTRY; n];
        for (i, b) in lr.boxes.iter().enumerate() {
            if b.node != NONE && first_box[b.node as usize] == NO_ENTRY && metrics_box(b) {
                first_box[b.node as usize] = i as u32;
            }
        }
        RectIndex { of: Self::key(lr), heads, next, first_box }
    }

    /// `LayoutResult::rect_of` (`lr` = the layout this index was made for).
    pub fn rect_of(&self, lr: &LayoutResult, node: NodeId) -> Option<(f32, f32, f32, f32)> {
        let lists: [&[(NodeId, f32, f32, f32, f32)]; 3] = [&lr.rects, &lr.list.fixed_rects, &lr.list.pinned_rects];
        for (k, l) in lists.iter().enumerate() {
            let mut i = self.heads[k].get(node as usize).copied().unwrap_or(NO_ENTRY);
            let mut out = None;
            while i != NO_ENTRY {
                let &(_, x, y, w, h) = &l[i as usize];
                out = Some(rect_union(out, x, y, w, h));
                i = self.next[k][i as usize];
            }
            if out.is_some() {
                return out;
            }
        }
        None
    }

    /// `LayoutResult::scroll_metrics` (`lr` = the layout this index was made for).
    pub fn scroll_metrics(&self, lr: &LayoutResult, doc: &Document, node: NodeId) -> Option<(f32, f32, f32, f32)> {
        let id = self.first_box.get(node as usize).copied().unwrap_or(NO_ENTRY);
        if id == NO_ENTRY {
            return None;
        }
        lr.metrics_of(doc, id as usize)
    }
}

pub(crate) fn resolve(l: Len, base: f32) -> f32 {
    l.resolve(base).unwrap_or(0.0)
}

/// Lays out a document.
pub fn layout(doc: &Document, styles: &Styles, measure: &dyn TextMeasure, images: &dyn ImageInfo, vp: Viewport) -> LayoutResult {
    layout_reusing(doc, styles, measure, images, vp, None)
}

/// Lays out a document, taking the boxes of `prev` (the last layout of the same document) over where nothing
/// that they depend on changed (S2). The result is the same as `layout` gives.
pub fn layout_reusing<'a>(doc: &'a Document, styles: &Styles, measure: &'a dyn TextMeasure, images: &'a dyn ImageInfo, vp: Viewport, prev: Option<&'a LayoutResult>) -> LayoutResult {
    let mut cx = LayoutCtx {
        doc,
        measure,
        images,
        vw: vp.width,
        vh: vp.height,
        boxes: Vec::new(),
        pending_abs: Vec::new(),
        root_font: styles.root_font,
        steps: 0,
        words: Default::default(),
        reuse: None,
        gen: Default::default(),
    };
    let root = {
        let _g = LpGuard::new(0);
        build::build_tree(&mut cx, styles)
    };
    let measure_gen = measure.generation();
    if let Some(root) = root {
        let _g = LpGuard::new(0);
        reuse::sign(&mut cx);
        if let Some(p) = prev {
            if (p.width - vp.width).abs() < 0.01 && p.measure_gen == measure_gen {
                cx.reuse = reuse::Reuse::new(&mut cx, root, p);
            }
        }
    }
    let Some(root) = root else {
        return LayoutResult {
            boxes: Vec::new(),
            root: 0,
            width: vp.width,
            height: 0.0,
            list: DisplayList::default(),
            rects: Vec::new(),
            canvas_bg: crate::css::values::Color::WHITE,
            doc_gen: doc.generation,
            measure_gen,
        };
    };
    {
        let _g = LpGuard::new(1);
        block::layout_root(&mut cx, root, vp.width, vp.height);
    }
    let height = {
        let r = &cx.boxes[root];
        fmax(r.y + r.h + r.margin[2], block::subtree_bottom(&cx, root))
    };
    if let Some(r) = cx.reuse.take() {
        reuse::add_totals(&r.stats, true);
    } else {
        reuse::add_totals(&reuse::Stats { total: cx.boxes.len() as u32, ..Default::default() }, false);
    }
    let _g = LpGuard::new(2);
    let (list, rects) = paint::build_display_list(&cx, root);
    let canvas_bg = paint::canvas_background(&cx, root);
    drop(_g);
    LayoutResult { boxes: cx.boxes, root, width: vp.width, height, list, rects, canvas_bg, doc_gen: doc.generation, measure_gen }
}

/// True when `a` and `b` differ only in properties that change how boxes are painted,
/// not where they are: colours, backgrounds, border colours, radius, opacity, z-index,
/// text decorations, visibility, shadows, pointer events, custom properties.
pub fn paint_only_diff(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    let mut t = a.clone();
    t.color = b.color;
    t.bg_color = b.bg_color;
    t.bg_image = b.bg_image.clone();
    t.bg_gradient = b.bg_gradient;
    t.bg_size = b.bg_size;
    t.bg_pos = b.bg_pos;
    t.bg_repeat = b.bg_repeat;
    t.border_color = b.border_color;
    t.radius = b.radius;
    t.z_index = b.z_index;
    t.opacity = b.opacity;
    t.underline = b.underline;
    t.line_through = b.line_through;
    t.overline = b.overline;
    t.deco_style = b.deco_style;
    t.deco_color = b.deco_color;
    t.deco_thick = b.deco_thick;
    t.box_shadow = b.box_shadow;
    t.shadows = b.shadows.clone();
    t.text_shadow = b.text_shadow.clone();
    t.bg_grad = b.bg_grad.clone();
    t.outline_on = b.outline_on;
    t.outline_w = b.outline_w;
    t.outline_color = b.outline_color;
    t.outline_off = b.outline_off;
    t.svg = b.svg.clone();
    t.blur = b.blur;
    t.transform_hidden = b.transform_hidden;
    t.translate = b.translate;
    t.visible = b.visible;
    t.pointer = b.pointer;
    t.pointer_events = b.pointer_events;
    t.object_fit = b.object_fit;
    t.appearance_none = b.appearance_none;
    t.bg_clip_text = b.bg_clip_text;
    t.custom = b.custom.clone();
    t.mask = b.mask.clone();
    t.fx = b.fx.clone();
    t.radius_y = b.radius_y.clone();
    t.outline_style = b.outline_style;
    // A NaN in a paint property (NaN != NaN) made identical styles compare unequal:
    // Apple's carousel ticks were refused as "<picture> : other" and fully relaid out
    // (35 ms each). Every other field is a layout field and is checked by name.
    t == *b || layout_fields(a, b).is_empty()
}

/// Restyle without relayout: when every box's new style differs from the one it was laid
/// out with only in paint properties (`paint_only_diff`), the boxes are kept, the styles
/// swapped and only the display list is rebuilt (~4 ms instead of a 20-45 ms full layout;
/// reveal-on-scroll pages flip one element's opacity per step). None = some box moved
/// (layout property changed, element gone, pseudo-element added or removed): do a full layout.
/// A `dirty` element whose `display` differs between the `old` and the `new` styles: the boxes
/// cannot be kept then. `repaint_only` only compares the boxes there are - an element that
/// gets a box (a menu shown by `display: block` through a class or a style) has none yet and
/// stayed invisible (Webly, 10-27). Callers of `repaint_only` check this first.
pub fn display_changed(old: &Styles, new: &Styles, dirty: &[bool]) -> Option<NodeId> {
    dirty.iter().enumerate().filter(|(_, d)| **d).map(|(i, _)| i as NodeId).find(|&n| old.get(n).map(|s| s.display) != new.get(n).map(|s| s.display))
}

pub fn repaint_only(prev: LayoutResult, doc: &Document, styles: &Styles, measure: &dyn TextMeasure, images: &dyn ImageInfo, vp: Viewport) -> Result<LayoutResult, String> {
    repaint_only_back(prev, doc, styles, measure, images, vp).map_err(|(why, _)| why)
}

/// `repaint_only` that gives the boxes back when it refuses (the next layout can take them over, S2). Boxes whose
/// style changed only in paint properties already carry the new style then.
pub fn repaint_only_back(prev: LayoutResult, doc: &Document, styles: &Styles, measure: &dyn TextMeasure, images: &dyn ImageInfo, vp: Viewport) -> Result<LayoutResult, (String, LayoutResult)> {
    let mut prev = prev;
    match repaint_only_check(&mut prev, doc, styles, vp) {
        Ok(()) => {}
        Err(why) => return Err((why, prev)),
    }
    let cx = LayoutCtx {
        doc,
        measure,
        images,
        vw: vp.width,
        vh: vp.height,
        boxes: prev.boxes,
        pending_abs: Vec::new(),
        root_font: styles.root_font,
        steps: 0,
        words: Default::default(),
        reuse: None,
        gen: Default::default(),
    };
    let _g = LpGuard::new(2);
    let (list, rects) = paint::build_display_list(&cx, prev.root);
    let canvas_bg = paint::canvas_background(&cx, prev.root);
    drop(_g);
    Ok(LayoutResult { boxes: cx.boxes, root: prev.root, width: prev.width, height: prev.height, list, rects, canvas_bg, doc_gen: doc.generation, measure_gen: prev.measure_gen })
}

fn repaint_only_check(prev: &mut LayoutResult, doc: &Document, styles: &Styles, vp: Viewport) -> Result<(), String> {
    if prev.boxes.is_empty() || (prev.width - vp.width).abs() > 0.01 || prev.root >= prev.boxes.len() {
        return Err(String::from("no boxes / viewport width changed"));
    }
    // (box, parent's new style, parent is generated content, parent's style changed)
    let mut stack: Vec<(BoxId, Option<Rc<ComputedStyle>>, bool, bool)> = alloc::vec![(prev.root, None, false, false)];
    let mut changed = 0usize;
    while let Some((b, parent_new, parent_generated, parent_changed)) = stack.pop() {
        let old = prev.boxes[b].style.clone();
        let node = prev.boxes[b].node;
        let generated = prev.boxes[b].generated;
        let new: Rc<ComputedStyle> = if node != NONE && doc.node(node).is_element() {
            styles.get(node).ok_or_else(|| alloc::format!("<{}> lost its style", doc.tag(node)))?.clone()
        } else if node != NONE {
            // text: the style of its element (display: contents parents take the outer box)
            let el = doc.node(node).parent;
            if el == NONE {
                return Err(String::from("text without parent"));
            }
            let st = styles.get(el).ok_or_else(|| alloc::format!("text parent <{}> lost its style", doc.tag(el)))?;
            if st.display == crate::css::style::Display::Contents {
                return Err(String::from("text under display:contents"));
            }
            st.clone()
        } else if generated {
            let p = prev.boxes[b].parent;
            if p >= prev.boxes.len() {
                return Err(String::from("generated box without parent"));
            }
            let el = prev.boxes[p].node;
            let (bf, af) = (styles.before.get(&el), styles.after.get(&el));
            let live = |s: Option<&Rc<ComputedStyle>>| s.map(|s| s.display != crate::css::style::Display::None).unwrap_or(false);
            let have = prev.boxes[p].children.iter().filter(|&&c| prev.boxes[c].generated).count();
            if have != live(bf) as usize + live(af) as usize {
                return Err(alloc::format!("pseudo-elements of <{}> added/removed", doc.tag(el)));
            }
            match (bf, af) {
                (Some(x), _) if Rc::ptr_eq(x, &old) => x.clone(),
                (_, Some(x)) if Rc::ptr_eq(x, &old) => x.clone(),
                _ => {
                    let first = prev.boxes[p].children.first() == Some(&b);
                    let pick = if first && live(bf) { bf } else { af };
                    pick.ok_or_else(|| String::from("pseudo style missing"))?.clone()
                }
            }
        } else {
            // children of generated content share its style; anonymous boxes inherit
            let pn = parent_new.as_ref().ok_or_else(|| String::from("anonymous root"))?;
            if parent_generated {
                pn.clone()
            } else if !parent_changed {
                old.clone()
            } else {
                let mut st = ComputedStyle::inherit_from(pn);
                st.display = old.display;
                Rc::new(st)
            }
        };
        // build::fixup turns an inline box with block children into a block (its style is a
        // clone with display: block): redo that before comparing
        let new = if matches!(prev.boxes[b].kind, Kind::Block) && old.display == crate::css::style::Display::Block && new.display == crate::css::style::Display::Inline {
            let mut st = (*new).clone();
            st.display = crate::css::style::Display::Block;
            Rc::new(st)
        } else {
            new
        };
        let this_changed = !Rc::ptr_eq(&old, &new);
        if this_changed {
            if !paint_only_diff(&old, &new) {
                return Err(alloc::format!("<{}> {}: {}", if node != NONE { doc.tag(node) } else { "anon" }, if generated { "(pseudo)" } else { "" }, layout_diff(&old, &new)));
            }
            prev.boxes[b].style = new.clone();
            changed += 1;
        }
        for &c in prev.boxes[b].children.iter().rev() {
            stack.push((c, Some(new.clone()), generated, this_changed));
        }
    }
    let _ = changed;
    Ok(())
}

/// The query containers of a layout (web-render V10): every element whose style has a `container-type`, with its
/// content box and names. The host stores it in `Document::containers` (`set_containers`) and restyles when it
/// changed: `@container` rules and `cq*` units are worked out against it.
pub fn containers_of(lr: &LayoutResult, doc: &Document) -> alloc::collections::BTreeMap<NodeId, crate::dom::ContainerBox> {
    let mut out = alloc::collections::BTreeMap::new();
    for b in lr.boxes.iter() {
        let st = &b.style;
        if st.container_type == 0 || b.node == NONE || b.generated || doc.element(b.node).is_none() || out.contains_key(&b.node) {
            continue;
        }
        let w = b.w - b.padding[1] - b.padding[3] - b.border[1] - b.border[3];
        let h = b.h - b.padding[0] - b.padding[2] - b.border[0] - b.border[2];
        // whole 1/64 px, so a pass that lands a hair away does not count as a change
        let q = |v: f32| (fmax(v, 0.0) * 64.0 + 0.5) as i32 as f32 / 64.0;
        // (an inline-size container answers no question about its height: a new height is no change)
        let h = if st.container_type == 2 { q(h) } else { 0.0 };
        out.insert(b.node, crate::dom::ContainerBox { w: q(w), h, kind: st.container_type, names: st.container_name.as_deref().cloned().unwrap_or_default() });
    }
    out
}

/// Puts a layout's containers into the document; true = they changed (a restyle is due when the page has
/// `@container` rules or `cq*` units).
pub fn set_containers(doc: &mut Document, lr: &LayoutResult) -> bool {
    let now = containers_of(lr, doc);
    if now == doc.containers {
        return false;
    }
    doc.containers = now;
    true
}

/// A new display list from the boxes of `prev`, nothing laid out again: after an element's
/// scroll position (`Document::scroll`) changed.
pub fn relist(prev: LayoutResult, doc: &Document, styles: &Styles, measure: &dyn TextMeasure, images: &dyn ImageInfo, vp: Viewport) -> LayoutResult {
    if prev.boxes.is_empty() || prev.root >= prev.boxes.len() {
        return prev;
    }
    let cx = LayoutCtx { doc, measure, images, vw: vp.width, vh: vp.height, boxes: prev.boxes, pending_abs: Vec::new(), root_font: styles.root_font, steps: 0, words: Default::default(), reuse: None, gen: Default::default() };
    let _g = LpGuard::new(2);
    let (list, rects) = paint::build_display_list(&cx, prev.root);
    drop(_g);
    LayoutResult { boxes: cx.boxes, root: prev.root, width: prev.width, height: prev.height, list, rects, canvas_bg: prev.canvas_bg, doc_gen: prev.doc_gen, measure_gen: prev.measure_gen }
}

/// Names of the layout-affecting properties that differ (for the refusal log).
fn layout_diff(a: &ComputedStyle, b: &ComputedStyle) -> String {
    let mut out = layout_fields(a, b);
    if out.is_empty() {
        // paint fields that compare unequal (NaN) - should not happen any more
        macro_rules! d {
            ($($f:ident),*) => { $( if a.$f != b.$f { out.push(stringify!($f)); } )* };
        }
        d!(color, bg_color, bg_image, bg_gradient, bg_size, bg_pos, bg_repeat, border_color, radius, z_index, opacity, underline, line_through, overline, deco_style, deco_color, deco_thick, box_shadow, shadows, text_shadow, bg_grad, outline_on, outline_w, outline_color, outline_off, svg, blur, transform_hidden, translate, visible, pointer, pointer_events, object_fit, appearance_none, bg_clip_text, custom);
        out.insert(0, "other/paint");
    }
    out.join(",")
}

/// Layout-affecting properties that differ. Together with the paint list in
/// `paint_only_diff` this must name every ComputedStyle field.
macro_rules! with_layout_fields {
    ($m:ident) => {
        $m!(display, position, float, clear, box_border, overflow_x, overflow_y, width, height, min_width, min_height, max_width, max_height, aspect_ratio, margin, padding, inset, border_width, border_style, font_size, font_weight, italic, mono, family, line_height, text_align, text_indent, text_transform, white_space, break_words, break_anywhere, text_overflow_ellipsis, letter_spacing, word_spacing, vertical_align, list_style, list_inside, list_image, flex_dir, flex_wrap, justify, align_items, align_self, align_content, justify_items, flex_grow, flex_shrink, flex_basis, order, row_gap, col_gap, col_gap_set, col_count, col_width, caption_bottom, grid_cols, grid_col, grid_row, grid_rows, grid_areas, grid_area, grid_flow_col, grid_dense, grid_auto_rows, content, border_collapse, border_spacing, table_fixed)
    };
}

fn layout_fields(a: &ComputedStyle, b: &ComputedStyle) -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    macro_rules! d {
        ($($f:ident),*) => { $( if a.$f != b.$f { out.push(stringify!($f)); } )* };
    }
    with_layout_fields!(d);
    out
}

/// No layout property differs (the same rule as `paint_only_diff`, without its copy of the style): S2 reuses
/// a box laid out with `a` for `b`.
pub fn layout_eq(a: &ComputedStyle, b: &ComputedStyle) -> bool {
    macro_rules! e {
        ($($f:ident),*) => { true $( && a.$f == b.$f )* };
    }
    with_layout_fields!(e)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod reuse_tests;
