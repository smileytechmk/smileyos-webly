//! Display list: what to draw, in paint order, in document coordinates.
//! Positioned boxes are painted after the normal flow, sorted by z-index per
//! stacking context; `position: fixed` content goes to a separate list that
//! the renderer draws without the scroll offset.

use super::*;
use crate::css::style::{BgSize, ClipPath, Display, Filter, ListStyle, Position, ShapeRadius, TransformFn};
use crate::css::style::ComputedStyle;
use crate::css::values::{fabs, Color};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BgMode {
    Natural,
    Cover,
    Contain,
    Size(i32, i32),
}

#[derive(Clone, Debug)]
pub enum Item {
    Rect { x: i32, y: i32, w: i32, h: i32, color: Color, radius: i32 },
    Gradient { x: i32, y: i32, w: i32, h: i32, from: Color, to: Color, horizontal: bool, radius: i32 },
    /// Any CSS gradient (angles, many stops, radial, conic, repeating), cut to rounded corners.
    Grad { x: i32, y: i32, w: i32, h: i32, spec: Rc<GradSpec>, radius: i32 },
    /// `box-shadow`. Outer: the shadow shape (x, y, w, h, radius) blurred by `blur`, not drawn
    /// inside the hole (the border box). Inset: drawn only inside the hole (the padding box),
    /// everywhere except the blurred shape.
    Shadow { x: i32, y: i32, w: i32, h: i32, radius: i32, blur: i32, color: Color, inset: bool, hx: i32, hy: i32, hw: i32, hh: i32, hr: i32 },
    /// `text-shadow`: the text again in the shadow colour (not selectable, not found by Find).
    TextShadow { x: i32, y: i32, w: i32, text: Rc<str>, px: u16, bold: bool, color: Color, blur: i32, italic: bool, spacing: i16, sub: u8, face: u32, size4: u16 },
    /// `styles`: `BorderStyle` per side as u8 (solid, dashed, dotted, double, groove, ridge, inset, outset; V6)
    /// `radius` = one circle for every corner, `radii` = each corner's (horizontal, vertical) radii when they differ
    /// (V6; `radius` is then 0)
    Border { x: i32, y: i32, w: i32, h: i32, widths: [i32; 4], colors: [Color; 4], radius: i32, radii: Option<Rc<[(i32, i32); 4]>>, styles: [u8; 4] },
    Text {
        x: i32,
        y: i32,
        w: i32,
        /// shared with the line it comes from (S3: building the list copies no text)
        text: Rc<str>,
        px: u16,
        bold: bool,
        italic: bool,
        mono: bool,
        color: Color,
        underline: bool,
        strike: bool,
        /// Text node (for selection / find) and the nearest <a href> (NONE if none).
        node: NodeId,
        link: NodeId,
        /// letter spacing and how the decoration lines look (`TextFx::default()` = plain)
        fx: TextFx,
    },
    Image { x: i32, y: i32, w: i32, h: i32, url: String, radius: i32, cover: bool },
    BgImage { x: i32, y: i32, w: i32, h: i32, url: String, mode: BgMode, px: i32, py: i32, pos_pct: (f32, f32), repeat: (bool, bool) },
    Bullet { x: i32, y: i32, size: i32, kind: u8, color: Color },
    /// `bare`: `appearance: none` - no built-in parts (check mark, radio dot, select arrow, slider), only the value text;
    /// (x, y, w, h) = the content box; `look` = its face, baseline, accent, the file button (V8)
    Widget { x: i32, y: i32, w: i32, h: i32, node: NodeId, kind: ReplacedKind, px: u16, color: Color, bare: bool, look: Rc<WidgetLook> },
    PushClip { x: i32, y: i32, w: i32, h: i32 },
    PopClip,
    /// `mask` (web-render V4): the items up to the matching `MaskEnd` are cut by the mask's alpha (the box and
    /// everything in it, a stacking context of its own; a `PushClip` of the box comes right before it).
    MaskStart { x: i32, y: i32, w: i32, h: i32, mask: Rc<MaskPaint> },
    MaskEnd,
    /// A layer (web-render V5): the items up to the matching `LayerEnd` are put down as one picture - group opacity,
    /// filters, blending, a transform, a clip-path, a backdrop filter. (x, y, w, h) = where it can paint (after the
    /// transform; filters' spread included), `LayerPaint::src` = the picture's own area.
    LayerStart { x: i32, y: i32, w: i32, h: i32, layer: Rc<LayerPaint> },
    LayerEnd,
    /// `position: fixed` content that paints UNDER later page content (a page frozen under a
    /// dialog: Facebook, React modals). Its items sit in `items` (viewport coordinates)
    /// between these two and are drawn without the page scroll.
    PinStart,
    PinEnd,
}

impl DisplayList {
    /// A fixed box filters what is behind it (`backdrop-filter`, V5): the fixed content must be painted over the
    /// page every frame (a picture of it kept apart cannot see the page scroll under it).
    pub fn fixed_backdrop(&self) -> bool {
        self.fixed.iter().any(|it| matches!(it, Item::LayerStart { layer, .. } if !layer.backdrop.is_empty()))
    }
}

/// How a form control is drawn (V8): what its text is drawn in and where, the built-in look's colours.
#[derive(Clone, Debug, PartialEq)]
pub struct WidgetLook {
    /// the text face and size (`TextFx::face` / `size4`)
    pub face: u32,
    pub size4: u16,
    pub bold: bool,
    /// the text's baseline below the content box's top, px
    pub base: i16,
    /// border + padding on each side (left, top, right, bottom): the border box around the content box, px
    pub frame: [i16; 4],
    /// `accent-color` (None = the system accent)
    pub accent: Option<Color>,
    /// `::placeholder` colour (None = Chrome's grey #757575)
    pub placeholder: Option<Color>,
    /// device pixels per CSS pixel (`scale::for_paint`), for the built-in parts
    pub scale: u8,
    /// a file input's button, in the content box
    pub button: Option<ButtonLook>,
}

/// A file input's button (V8): Chrome's own, or the page's `::file-selector-button`.
#[derive(Clone, Debug, PartialEq)]
pub struct ButtonLook {
    /// its border box (x from the content box's left, y from its top, width, height)
    pub rect: (i16, i16, i16, i16),
    /// where its text starts (from the button's left) and its baseline (from the button's top)
    pub text_x: i16,
    pub base: i16,
    pub fill: Color,
    pub border: Color,
    pub border_w: i16,
    pub radius: i16,
    pub color: Color,
    pub face: u32,
    pub size4: u16,
    pub px: u16,
    /// the gap after it (`margin-right`, Chrome 4px)
    pub gap: i16,
}

/// The less common parts of a text run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextFx {
    /// `letter-spacing`: extra space after every character, in 1/16 px (may be negative)
    pub spacing: i16,
    /// underline / line-through / overline style: 0 solid, 1 double, 2 dotted, 3 dashed, 4 wavy
    pub deco_style: u8,
    /// their thickness in px (0 = from the font size)
    pub deco_thick: u8,
    /// their colour (alpha 0 = the text colour)
    pub deco_color: Color,
    pub overline: bool,
    /// where the run starts past `x`, in 1/64 px (text is laid out in fractions; drawn from its exact pen)
    pub sub: u8,
    /// the text face (`layout::font_key`: family, weight, italic); 0 = from `bold` / `italic` (hand-built items)
    pub face: u32,
    /// the size in 1/4 px for the face (0 = `px`): 13.33 px text is drawn at 13.25 px, not 13
    pub size4: u16,
    /// `text-underline-offset` px (V7); `UOFF_AUTO` = auto (Chrome: a gap of half the thickness under the baseline)
    pub uoff: i8,
    /// the face's ascent in whole px (V7: where line-through and overline go); 0 = not known (0.8 em)
    pub asc: u8,
}

impl TextFx {
    pub fn of(s: &ComputedStyle, op: f32) -> TextFx {
        let sp = crate::css::values::clampf(s.letter_spacing * 16.0, -2000.0, 8000.0);
        TextFx {
            spacing: ri(sp) as i16,
            deco_style: s.deco_style,
            deco_thick: ri(crate::css::values::clampf(s.deco_thick, 0.0, 40.0)) as u8,
            deco_color: match s.deco_color {
                Some(c) => with_opacity(c, op),
                None => Color::TRANSPARENT,
            },
            overline: s.overline,
            sub: 0,
            face: super::font_key(s),
            size4: size4(s.font_size),
            uoff: match s.underline_off {
                Some(v) => ri(crate::css::values::clampf(v, -100.0, 100.0)) as i8,
                None => UOFF_AUTO,
            },
            asc: 0,
        }
    }
}

/// The built-in frame of a form control (V8): (fill, border colour) when it is drawn in its built-in look - a
/// text field, a text area, a button (`<button>` too), a select, a colour input whose page set neither
/// `appearance: none` nor a background or border (Blink's `AdjustAppearanceWithAuthorStyle`).
pub fn native_frame(cx: &LayoutCtx, b: &LBox) -> Option<(Color, Color)> {
    native_frame_of(cx.doc, b)
}

/// `native_frame` given the document.
pub fn native_frame_of(doc: &Document, b: &LBox) -> Option<(Color, Color)> {
    let s = &b.style;
    if s.appearance_none || s.author_box {
        return None;
    }
    let framed = match b.kind {
        Kind::Replaced(rk) => matches!(rk, ReplacedKind::TextInput | ReplacedKind::Password | ReplacedKind::TextArea | ReplacedKind::SubmitButton | ReplacedKind::Select | ReplacedKind::Color),
        _ => b.node != NONE && doc.is_tag(b.node, "button"),
    };
    if !framed {
        return None;
    }
    Some((s.bg_color, s.border_color_of(0)))
}

/// What a form control's painter needs from its style (V8).
fn widget_look(cx: &LayoutCtx, b: &LBox, rk: ReplacedKind, op: f32) -> WidgetLook {
    let s = &b.style;
    let (asc, desc) = cx.text_metrics(s);
    let ch = b.content_h();
    let base = match rk {
        ReplacedKind::TextArea => {
            // the first line's baseline: the half-leading floored (V7)
            asc
        }
        ReplacedKind::Select => {
            let m = cx.font_metrics(s);
            (ch - (m.ascent + m.descent)) / 2.0 + m.ascent
        }
        _ => (ch - (asc + desc)) / 2.0 + asc,
    };
    let fr = |v: f32| ri(v) as i16;
    let frame = [fr(b.border[3] + b.padding[3]), fr(b.border[0] + b.padding[0]), fr(b.border[1] + b.padding[1]), fr(b.border[2] + b.padding[2])];
    let button = if rk == ReplacedKind::File { Some(file_button_look(cx, s, op)) } else { None };
    WidgetLook {
        scale: 1,
        face: super::font_key(s),
        size4: size4(s.font_size),
        bold: s.bold(),
        base: ri(base) as i16,
        frame,
        accent: s.accent.map(|c| with_opacity(c, op)),
        placeholder: s.placeholder_color.map(|c| with_opacity(c, op)),
        button,
    }
}

/// A file input's button (V8): the page's `::file-selector-button` when it has rules for it (its colours, border,
/// corners, padding, gap), else Chrome's (light grey, a 1 px frame, "Choose File" in the input's font).
fn file_button_look(cx: &LayoutCtx, s: &ComputedStyle, op: f32) -> ButtonLook {
    let (_pad_x, pad_top, bw, bh) = super::block::file_button(cx, s);
    let i16r = |v: f32| ri(v) as i16;
    match s.file_button.as_deref() {
        Some(p) => {
            let res = |l: &crate::css::values::Len| l.resolve(0.0).unwrap_or(0.0);
            let border_w = if p.border_style[0] == crate::css::style::BorderStyle::None { 0.0 } else { p.border_width[0] };
            let styled = p.author_box || p.appearance_none;
            let (asc, _) = cx.text_metrics(p);
            ButtonLook {
                rect: (0, 0, i16r(bw), i16r(bh)),
                text_x: i16r(res(&p.padding[3]) + border_w),
                base: i16r(pad_top + asc),
                fill: with_opacity(if styled { p.bg_color } else { Color::rgb(0xef, 0xef, 0xef) }, op),
                border: with_opacity(if styled { p.border_color_of(0) } else { Color::rgb(0x76, 0x76, 0x76) }, op),
                border_w: if styled { i16r(border_w) } else { 1 },
                radius: if styled { i16r(fmin(p.radius[0].resolve(bw).unwrap_or(0.0), fmin(bw, bh) / 2.0)) } else { 2 },
                color: with_opacity(p.color, op),
                face: super::font_key(p),
                size4: size4(p.font_size),
                px: ri(p.font_size).max(1) as u16,
                gap: i16r(match p.margin[1] {
                    crate::css::values::Len::Val(px, _) => px,
                    _ => 4.0,
                }),
            }
        }
        None => {
            let (asc, _) = cx.text_metrics(s);
            ButtonLook {
                rect: (0, 0, i16r(bw), i16r(bh)),
                text_x: 8,
                base: i16r(pad_top + asc),
                fill: with_opacity(Color::rgb(0xef, 0xef, 0xef), op),
                border: with_opacity(Color::rgb(0x76, 0x76, 0x76), op),
                border_w: 1,
                radius: 2,
                color: with_opacity(s.color, op),
                face: super::font_key(s),
                size4: size4(s.font_size),
                px: ri(s.font_size).max(1) as u16,
                gap: 4,
            }
        }
    }
}

/// `TextFx::uoff` of `text-underline-offset: auto`.
pub const UOFF_AUTO: i8 = i8::MIN;

impl Default for TextFx {
    fn default() -> TextFx {
        TextFx { spacing: 0, deco_style: 0, deco_thick: 0, deco_color: Color::TRANSPARENT, overline: false, sub: 0, face: 0, size4: 0, uoff: UOFF_AUTO, asc: 0 }
    }
}

/// A font size in 1/4 px (`TextFx::size4`).
pub fn size4(px: f32) -> u16 {
    ri(crate::css::values::clampf(px * 4.0, 4.0, 16000.0)) as u16
}

/// A position in whole pixels + 1/64 px (`TextFx::sub`): `x` is the floor, so the run is drawn from its exact place.
pub fn sub64(v: f32) -> (i32, u8) {
    let q = crate::css::values::round_i(crate::css::values::clampf(v * 64.0, -2.0e9, 2.0e9));
    (q.div_euclid(64), q.rem_euclid(64) as u8)
}

#[derive(Default, Clone, Debug)]
pub struct DisplayList {
    pub items: Vec<Item>,
    /// `position: fixed` content (viewport coordinates, drawn last, no scroll).
    pub fixed: Vec<Item>,
    /// Hit rects of fixed content (viewport coordinates).
    pub fixed_rects: Vec<(NodeId, f32, f32, f32, f32)>,
    /// Hit rects of pinned fixed content (`Item::PinStart`, viewport coordinates): hit after
    /// the page's own rects, because the page paints over it.
    pub pinned_rects: Vec<(NodeId, f32, f32, f32, f32)>,
    pub pinned_rect_clip: Vec<u16>,
    /// Paint order of every entry of `LayoutResult::rects` / `pinned_rects` (one counter
    /// for both): a pinned box painted after the page element under the point is on top of
    /// it (a captcha's challenge bubble over the page's text), one painted before is under it
    /// (a page frozen under a dialog).
    pub rect_seq: Vec<u32>,
    pub pinned_rect_seq: Vec<u32>,
    /// Number of pinned groups in `items` (> 0: a scroll moves the page but not them, so
    /// the browser repaints fully instead of copying scrolled pixels).
    pub pins: u32,
    /// For every entry of `LayoutResult::rects` / `fixed_rects`: index into `clips` of the
    /// `overflow` cut around it (0 = not cut). See `LayoutResult::rect_shown_at`.
    pub rect_clip: Vec<u16>,
    pub fixed_rect_clip: Vec<u16>,
    /// Cut rectangles (x0, y0, x1, y1); entry 0 is unused.
    pub clips: Vec<(f32, f32, f32, f32)>,
    /// Boxes that scroll their content, in paint order.
    pub scrollers: Vec<Scroller>,
    /// Different for every list built (0 = empty default): page scripts re-check their
    /// IntersectionObserver / ResizeObserver targets when it changes.
    pub serial: u32,
}

static LIST_SERIAL: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

/// A box that scrolls its content, as painted: page coordinates (viewport coordinates when
/// `fixed`), outer scroll positions already applied.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scroller {
    pub node: NodeId,
    /// the padding box: the part that stays in place
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// current scroll position (left, top) and the largest one
    pub pos: (f32, f32),
    pub max: (f32, f32),
    /// the user may scroll this axis (`auto` / `scroll`; `hidden` moves from scripts only)
    pub user: (bool, bool),
    pub fixed: bool,
}

/// Thickness of the scrollbar thumb drawn over a scrolling box, and its gap to the edge.
pub const BAR_W: f32 = 5.0;
pub const BAR_GAP: f32 = 2.0;

impl Scroller {
    /// The scrollbar thumb of one axis as drawn: (x, y, w, h, free track length). None when
    /// that axis has nothing to scroll or the user cannot scroll it. The free track length
    /// is how far the thumb travels while the content scrolls from 0 to `max`.
    pub fn thumb(&self, vertical: bool) -> Option<(f32, f32, f32, f32, f32)> {
        if vertical {
            if !self.user.1 || self.max.1 <= 0.0 || self.h <= 4.0 * BAR_GAP {
                return None;
            }
            let track = self.h - 2.0 * BAR_GAP;
            let len = fmin(track, fmax(24.0, track * self.h / (self.h + self.max.1)));
            let y = self.y + BAR_GAP + (track - len) * self.pos.1 / self.max.1;
            Some((self.x + self.w - BAR_W - BAR_GAP, y, BAR_W, len, track - len))
        } else {
            if !self.user.0 || self.max.0 <= 0.0 || self.w <= 4.0 * BAR_GAP {
                return None;
            }
            let track = self.w - 2.0 * BAR_GAP;
            let len = fmin(track, fmax(24.0, track * self.w / (self.w + self.max.0)));
            let x = self.x + BAR_GAP + (track - len) * self.pos.0 / self.max.0;
            Some((x, self.y + self.h - BAR_W - BAR_GAP, len, BAR_W, track - len))
        }
    }
}

fn ri(v: f32) -> i32 {
    crate::css::values::round_i(v)
}

/// How a resolved gradient maps a pixel (relative to its box) to `t`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradGeom {
    /// t = (px - x0) * ux + (py - y0) * uy
    Linear { x0: f32, y0: f32, ux: f32, uy: f32 },
    /// t = distance from (cx, cy) in units of (1 / irx, 1 / iry)
    Radial { cx: f32, cy: f32, irx: f32, iry: f32 },
    /// t = clockwise turns from `from` (degrees, 0 = up) around (cx, cy)
    Conic { cx: f32, cy: f32, from: f32 },
}

/// A mask layer of one box (V4), in page coordinates: the box its picture is sized and placed in (`area`, its
/// `mask-origin`) and the box outside which it hides everything (`clip`, None = `no-clip`).
#[derive(Clone, Debug)]
pub struct MaskLayerPaint {
    pub url: Option<String>,
    pub spec: Option<Rc<GradSpec>>,
    pub area: (i32, i32, i32, i32),
    pub clip: Option<(i32, i32, i32, i32)>,
    pub mode: BgMode,
    pub px: i32,
    pub py: i32,
    pub pos_pct: (f32, f32),
    pub repeat: (bool, bool),
    /// with the layers under it: 0 add, 1 subtract, 2 intersect, 3 exclude
    pub op: u8,
    pub luminance: bool,
    /// a rounded rectangle instead of a picture (V6: corners that are not one circle, rounded `overflow` clips):
    /// the radii (horizontal, vertical) of `area`'s corners, top-left first
    pub shape: Option<[(i32, i32); 4]>,
}

/// The mask of a box (`Item::MaskStart`): layers, first = on top.
#[derive(Clone, Debug)]
pub struct MaskPaint {
    pub layers: Vec<MaskLayerPaint>,
    /// hash of the layers (repaint signatures)
    pub sig: u64,
}

impl MaskPaint {
    /// One rounded rectangle: only its four corners are cut (the renderer keeps and works on those alone).
    pub fn corner_rects(&self) -> Option<[(i32, i32, i32, i32); 4]> {
        match self.layers.as_slice() {
            [l] if l.op == 0 && !l.luminance => {
                let r = l.shape?;
                let (x, y, w, h) = l.area;
                Some([(x, y, r[0].0, r[0].1), (x + w - r[1].0, y, r[1].0, r[1].1), (x + w - r[2].0, y + h - r[2].1, r[2].0, r[2].1), (x, y + h - r[3].1, r[3].0, r[3].1)])
            }
            _ => None,
        }
    }

    /// A mask that is one rounded rectangle (or a ring of two) of `area` with `radii`.
    pub fn shape(area: (i32, i32, i32, i32), radii: [(i32, i32); 4], hole: Option<((i32, i32, i32, i32), [(i32, i32); 4])>) -> MaskPaint {
        let layer = |area: (i32, i32, i32, i32), r: [(i32, i32); 4], op: u8| MaskLayerPaint { url: None, spec: None, area, clip: Some(area), mode: BgMode::Natural, px: 0, py: 0, pos_pct: (0.0, 0.0), repeat: (false, false), op, luminance: false, shape: Some(r) };
        let mut layers = alloc::vec![layer(area, radii, if hole.is_some() { 1 } else { 0 })];
        if let Some((a, r)) = hole {
            layers.push(layer(a, r, 0));
        }
        let mut sig = 0xcbf2_9ce4_8422_2325u64;
        for l in &layers {
            for v in [l.area.0, l.area.1, l.area.2, l.area.3, l.op as i32] {
                sig = (sig ^ v as u32 as u64).wrapping_mul(0x100_0000_01b3);
            }
            for (a, b) in l.shape.unwrap_or_default() {
                sig = (sig ^ ((a as u32 as u64) << 20 | b as u32 as u64)).wrapping_mul(0x100_0000_01b3);
            }
        }
        MaskPaint { layers, sig }
    }
}

/// A filter as the renderer applies it (V5), in whole numbers.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FilterPaint {
    /// a Gaussian blur, its standard deviation in 1/16 px
    Blur(i32),
    /// a colour matrix on straight (not premultiplied) colours, rows r g b a, columns r g b a 1, in 1/4096
    Color([i32; 20]),
    /// a drop shadow: offset px, blur 1/16 px, colour
    Shadow(i32, i32, i32, Color),
}

/// A `clip-path` as the renderer cuts it (V5), page coordinates.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipPaint {
    /// a rounded rectangle (`inset()`, `circle()`, `ellipse()`): x, y, w, h and the corner radii
    RRect((i32, i32, i32, i32), [(i32, i32); 4]),
    /// a polygon, points in 1/16 px; even-odd
    Poly(Vec<(i32, i32)>, bool),
}

/// What a layer does with its picture (V5).
#[derive(Clone, Debug)]
pub struct LayerPaint {
    /// the picture's own area (page coordinates, before the transform; filters' spread included)
    pub src: (i32, i32, i32, i32),
    /// group opacity, 0..=256 (256 = none)
    pub opacity: u32,
    pub filters: Vec<FilterPaint>,
    /// what is behind the box is filtered first (`backdrop-filter`), inside `backdrop_box` with its corners
    pub backdrop: Vec<FilterPaint>,
    pub backdrop_box: (i32, i32, i32, i32),
    pub backdrop_radii: [(i32, i32); 4],
    /// `mix-blend-mode` (`Effects::blend`)
    pub blend: u8,
    /// page -> page, [a, b, c, d, e, f] in 1/65536 (x' = a x + c y + e, y' = b x + d y + f), and its inverse
    pub matrix: Option<([i64; 6], [i64; 6])>,
    pub clip: Option<ClipPaint>,
    /// the filters reach this far out of the content (left, top, right, bottom px)
    pub spread: (i32, i32, i32, i32),
    /// hash of all of it (repaint signatures)
    pub sig: u64,
    /// its box is animated (V9): no picture of it is kept (it changes every frame)
    pub live: bool,
    /// the box it was made for, and that box's border box as painted (x, y, w, h): an animation frame that
    /// only moves or fades the box makes the layer again from these (`patch_layers`), not the whole list
    pub box_id: u32,
    pub at: (f32, f32, f32, f32),
    /// hash of everything but the matrix and the opacity (filters, blending, clip, corners)
    pub rest: u64,
}

impl LayerPaint {
    /// Needs a picture of its own (filters, blending, a transform); else the layer is a mix of what it paints with
    /// what was under it (opacity, clip-path).
    pub fn isolated(&self) -> bool {
        !self.filters.is_empty() || self.blend != 0 || self.matrix.is_some()
    }

    /// Its pixels can land outside its items' own boxes (a transform, a blur, a shadow).
    pub fn moves_pixels(&self) -> bool {
        self.matrix.is_some() || self.filters.iter().any(|f| !matches!(f, FilterPaint::Color(_)))
    }
}

/// Layers on (`settest layers`): off = opacity per item, blurred blobs as rings, no other effects.
static LAYERS: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

pub fn set_layers(on: bool) {
    LAYERS.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub fn layers_on() -> bool {
    LAYERS.load(core::sync::atomic::Ordering::Relaxed)
}

/// A 4 x 5 colour matrix as 5 x 5 (f32) for joining.
type Mat5 = [[f32; 5]; 5];

fn mat_id() -> Mat5 {
    let mut m = [[0.0; 5]; 5];
    for (i, row) in m.iter_mut().enumerate() {
        row[i] = 1.0;
    }
    m
}

/// `b` after `a`.
fn mat_mul(b: &Mat5, a: &Mat5) -> Mat5 {
    let mut m = [[0.0; 5]; 5];
    for i in 0..5 {
        for j in 0..5 {
            let mut v = 0.0;
            for k in 0..5 {
                v += b[i][k] * a[k][j];
            }
            m[i][j] = v;
        }
    }
    m
}

/// The colour matrix of a CSS filter function (Filter Effects 1, the shorthands; sRGB).
fn filter_matrix(f: &Filter) -> Option<Mat5> {
    let rgb = |m3: [[f32; 3]; 3]| {
        let mut m = mat_id();
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] = m3[i][j];
            }
        }
        m
    };
    Some(match *f {
        Filter::Brightness(b) => rgb([[b, 0.0, 0.0], [0.0, b, 0.0], [0.0, 0.0, b]]),
        Filter::Contrast(c) => {
            let mut m = rgb([[c, 0.0, 0.0], [0.0, c, 0.0], [0.0, 0.0, c]]);
            for row in m.iter_mut().take(3) {
                row[4] = 0.5 - 0.5 * c;
            }
            m
        }
        Filter::Grayscale(g) => {
            let s = 1.0 - g;
            rgb([[0.2126 + 0.7874 * s, 0.7152 - 0.7152 * s, 0.0722 - 0.0722 * s], [0.2126 - 0.2126 * s, 0.7152 + 0.2848 * s, 0.0722 - 0.0722 * s], [0.2126 - 0.2126 * s, 0.7152 - 0.7152 * s, 0.0722 + 0.9278 * s]])
        }
        Filter::Sepia(v) => {
            let s = 1.0 - v;
            rgb([[0.393 + 0.607 * s, 0.769 - 0.769 * s, 0.189 - 0.189 * s], [0.349 - 0.349 * s, 0.686 + 0.314 * s, 0.168 - 0.168 * s], [0.272 - 0.272 * s, 0.534 - 0.534 * s, 0.131 + 0.869 * s]])
        }
        Filter::Saturate(s) => rgb([[0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s], [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s], [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s]]),
        Filter::HueRotate(d) => {
            let a = d * core::f32::consts::PI / 180.0;
            let (c, sn) = (libm::cosf(a), libm::sinf(a));
            rgb([
                [0.213 + c * 0.787 - sn * 0.213, 0.715 - c * 0.715 - sn * 0.715, 0.072 - c * 0.072 + sn * 0.928],
                [0.213 - c * 0.213 + sn * 0.143, 0.715 + c * 0.285 + sn * 0.140, 0.072 - c * 0.072 - sn * 0.283],
                [0.213 - c * 0.213 - sn * 0.787, 0.715 - c * 0.715 + sn * 0.715, 0.072 + c * 0.928 + sn * 0.072],
            ])
        }
        Filter::Invert(i) => {
            let mut m = rgb([[1.0 - 2.0 * i, 0.0, 0.0], [0.0, 1.0 - 2.0 * i, 0.0], [0.0, 0.0, 1.0 - 2.0 * i]]);
            for row in m.iter_mut().take(3) {
                row[4] = i;
            }
            m
        }
        Filter::Opacity(o) => {
            let mut m = mat_id();
            m[3][3] = o;
            m
        }
        _ => return None,
    })
}

/// The filters of a box in whole numbers: colour functions next to each other joined into one matrix, those that
/// change nothing left out.
pub fn filter_paints(fs: &[Filter], text: Color) -> Vec<FilterPaint> {
    let mut out = Vec::new();
    let mut acc: Option<Mat5> = None;
    let flush = |acc: &mut Option<Mat5>, out: &mut Vec<FilterPaint>| {
        if let Some(m) = acc.take() {
            let mut q = [0i32; 20];
            let mut same = true;
            for i in 0..4 {
                for j in 0..5 {
                    let want = if i == j { 1.0 } else { 0.0 };
                    if (m[i][j] - want) * (m[i][j] - want) > 1e-8 {
                        same = false;
                    }
                    q[i * 5 + j] = (m[i][j] * 4096.0 + if m[i][j] < 0.0 { -0.5 } else { 0.5 }) as i32;
                }
            }
            if !same {
                out.push(FilterPaint::Color(q));
            }
        }
    };
    for f in fs {
        if let Some(m) = filter_matrix(f) {
            acc = Some(match acc {
                Some(a) => mat_mul(&m, &a),
                None => m,
            });
            continue;
        }
        flush(&mut acc, &mut out);
        match *f {
            Filter::Blur(b) => {
                let s16 = (b * 16.0 + 0.5) as i32;
                if s16 >= 4 {
                    out.push(FilterPaint::Blur(s16.min(16 * 300)));
                }
            }
            Filter::DropShadow { dx, dy, blur, color } => {
                let c = color.unwrap_or(text);
                if c.a > 0 {
                    out.push(FilterPaint::Shadow(ri(dx).clamp(-2000, 2000), ri(dy).clamp(-2000, 2000), ((blur * 16.0 + 0.5) as i32).clamp(0, 16 * 300), c));
                }
            }
            _ => {}
        }
    }
    flush(&mut acc, &mut out);
    out
}

/// A blur of standard deviation `s16` / 16 px is worked out on a picture this many times smaller (1, 2, 4, 8):
/// its standard deviation there stays 4-8 px.
pub fn blur_factor(s16: i32) -> i32 {
    let mut f = 1;
    while s16 >= 16 * 8 * f && f < 8 {
        f *= 2;
    }
    f
}

/// How far a blur reaches (px): 3 standard deviations, and the blocks of its smaller picture.
fn blur_reach(s16: i32) -> i32 {
    (s16 * 3 + 15) / 16 + 1 + 2 * blur_factor(s16)
}

/// How far the filters reach out of the content (left, top, right, bottom px): a blur 3 standard deviations, a
/// shadow its offset and its blur.
pub fn filter_spread(fs: &[FilterPaint]) -> (i32, i32, i32, i32) {
    let mut e = (0, 0, 0, 0);
    for f in fs {
        match *f {
            FilterPaint::Blur(s) => {
                let r = blur_reach(s);
                e = (e.0 + r, e.1 + r, e.2 + r, e.3 + r);
            }
            FilterPaint::Shadow(dx, dy, s, _) => {
                let r = blur_reach(s);
                e = (e.0.max(r - dx), e.1.max(r - dy), e.2.max(r + dx), e.3.max(r + dy));
            }
            FilterPaint::Color(_) => {}
        }
    }
    (e.0.max(0), e.1.max(0), e.2.max(0), e.3.max(0))
}

/// How much of the content around an area the filters need to work out that area's pixels (left, top, right,
/// bottom px): a blur its reach each way; a shadow its blur's reach each way (the shadow is blurred where it lies)
/// plus its offset on the side it comes from. Chained filters add up.
pub fn filter_need(fs: &[FilterPaint]) -> (i32, i32, i32, i32) {
    let mut e = (0, 0, 0, 0);
    for f in fs {
        match *f {
            FilterPaint::Blur(s) => {
                let r = blur_reach(s);
                e = (e.0 + r, e.1 + r, e.2 + r, e.3 + r);
            }
            FilterPaint::Shadow(dx, dy, s, _) => {
                let r = blur_reach(s);
                e = (e.0 + r + dx.max(0), e.1 + r + dy.max(0), e.2 + r + (-dx).max(0), e.3 + r + (-dy).max(0));
            }
            FilterPaint::Color(_) => {}
        }
    }
    e
}

/// Where an item can paint (x, y, w, h; None = nothing of its own), the geometry the renderer's signatures use.
fn reach(it: &Item) -> Option<(i32, i32, i32, i32)> {
    Some(match it {
        Item::Rect { x, y, w, h, .. } | Item::Gradient { x, y, w, h, .. } | Item::Grad { x, y, w, h, .. } | Item::Border { x, y, w, h, .. } => (*x, *y, *w, *h),
        Item::Image { x, y, w, h, .. } | Item::BgImage { x, y, w, h, .. } | Item::Widget { x, y, w, h, .. } | Item::MaskStart { x, y, w, h, .. } | Item::LayerStart { x, y, w, h, .. } => (*x, *y, *w, *h),
        Item::Shadow { x, y, w, h, blur, inset, hx, hy, hw, hh, .. } => {
            if *inset {
                (*hx, *hy, *hw, *hh)
            } else {
                (x - blur, y - blur, w + 2 * blur, h + 2 * blur)
            }
        }
        Item::Text { x, y, w, px, .. } => (*x, *y - 2, *w + 2, (*px as i32 * 3) / 2 + 4),
        Item::TextShadow { x, y, w, px, blur, .. } => (x - blur, y - blur - 2, w + 2 * blur + 2, (*px as i32 * 3) / 2 + 4 + 2 * blur),
        Item::Bullet { x, y, size, .. } => (*x, *y, *size, *size),
        _ => return None,
    })
}

fn union_of(items: &[Item]) -> Option<(i32, i32, i32, i32)> {
    let mut u: Option<(i32, i32, i32, i32)> = None;
    let mut skip = 0usize;
    for it in items {
        // a nested layer counts by its own bounds (its items are inside them)
        match it {
            Item::LayerStart { .. } if skip > 0 => {
                skip += 1;
                continue;
            }
            Item::LayerEnd if skip > 0 => {
                skip -= 1;
                continue;
            }
            _ if skip > 0 => continue,
            _ => {}
        }
        if let Item::LayerStart { .. } = it {
            skip = 1;
        }
        let Some((x, y, w, h)) = reach(it) else { continue };
        if w <= 0 || h <= 0 {
            continue;
        }
        u = Some(match u {
            None => (x, y, x + w, y + h),
            Some(a) => (a.0.min(x), a.1.min(y), a.2.max(x + w), a.3.max(y + h)),
        });
    }
    u.map(|a| (a.0, a.1, a.2 - a.0, a.3 - a.1))
}

/// A `clip-path` against the border box (x, y, w, h) in page px.
fn clip_paint(c: &ClipPath, x: f32, y: f32, w: f32, h: f32) -> ClipPaint {
    let rx = |r: &ShapeRadius, cx: f32, cy: f32, axis: u8| -> f32 {
        // the distance to the sides of the reference box (axis 0 = horizontal, 1 = vertical, 2 = both)
        let (dx0, dx1, dy0, dy1) = (cx - x, x + w - cx, cy - y, y + h - cy);
        let (near, far) = match axis {
            0 => (fmin(fabs(dx0), fabs(dx1)), fmax(fabs(dx0), fabs(dx1))),
            1 => (fmin(fabs(dy0), fabs(dy1)), fmax(fabs(dy0), fabs(dy1))),
            _ => (fmin(fmin(fabs(dx0), fabs(dx1)), fmin(fabs(dy0), fabs(dy1))), fmax(fmax(fabs(dx0), fabs(dx1)), fmax(fabs(dy0), fabs(dy1)))),
        };
        match r {
            ShapeRadius::ClosestSide => near,
            ShapeRadius::FarthestSide => far,
            ShapeRadius::Len(l) => {
                let base = match axis {
                    0 => w,
                    1 => h,
                    _ => libm::sqrtf(w * w + h * h) / core::f32::consts::SQRT_2,
                };
                fmax(0.0, l.resolve(base).unwrap_or(0.0))
            }
        }
    };
    match c {
        ClipPath::Inset(sides, radius) => {
            let (t, r, b, l) = (sides[0].resolve(h).unwrap_or(0.0), sides[1].resolve(w).unwrap_or(0.0), sides[2].resolve(h).unwrap_or(0.0), sides[3].resolve(w).unwrap_or(0.0));
            let (iw, ih) = (fmax(0.0, w - l - r), fmax(0.0, h - t - b));
            let rr = radius.map(|v| {
                let (a, b2) = (fmax(0.0, v.resolve(iw).unwrap_or(0.0)), fmax(0.0, v.resolve(ih).unwrap_or(0.0)));
                if a > 0.0 && b2 > 0.0 { (ri(a).min(4000), ri(b2).min(4000)) } else { (0, 0) }
            });
            ClipPaint::RRect((ri(x + l), ri(y + t), ri(iw), ri(ih)), rr)
        }
        ClipPath::Circle(r, at) => {
            let (cx, cy) = (x + at.0.resolve(w).unwrap_or(w / 2.0), y + at.1.resolve(h).unwrap_or(h / 2.0));
            let r = rx(r, cx, cy, 2);
            let ir = ri(r).clamp(0, 4000);
            ClipPaint::RRect((ri(cx - r), ri(cy - r), 2 * ir, 2 * ir), [(ir, ir); 4])
        }
        ClipPath::Ellipse(a, b2, at) => {
            let (cx, cy) = (x + at.0.resolve(w).unwrap_or(w / 2.0), y + at.1.resolve(h).unwrap_or(h / 2.0));
            let (ex, ey) = (rx(a, cx, cy, 0), rx(b2, cx, cy, 1));
            let (ix, iy) = (ri(ex).clamp(0, 4000), ri(ey).clamp(0, 4000));
            ClipPaint::RRect((ri(cx - ex), ri(cy - ey), 2 * ix, 2 * iy), [(ix, iy); 4])
        }
        ClipPath::Polygon(pts, eo) => ClipPaint::Poly(pts.iter().map(|(px, py)| (((x + px.resolve(w).unwrap_or(0.0)) * 16.0) as i32, ((y + py.resolve(h).unwrap_or(0.0)) * 16.0) as i32)).collect(), *eo),
    }
}

/// The box (x0, y0, x1, y1) around a rect after the matrix (f32, page px).
fn mapped_bbox(m: &[f32; 6], r: (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
    let pts = [(r.0, r.1), (r.0 + r.2, r.1), (r.0, r.1 + r.3), (r.0 + r.2, r.1 + r.3)];
    let mut b = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for (px, py) in pts {
        let (qx, qy) = (m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]);
        b = (fmin(b.0, qx), fmin(b.1, qy), fmax(b.2, qx), fmax(b.3, qy));
    }
    b
}

/// `n` after `m` (both [a, b, c, d, e, f]).
fn affine_mul(n: &[f32; 6], m: &[f32; 6]) -> [f32; 6] {
    [n[0] * m[0] + n[2] * m[1], n[1] * m[0] + n[3] * m[1], n[0] * m[2] + n[2] * m[3], n[1] * m[2] + n[3] * m[3], n[0] * m[4] + n[2] * m[5] + n[4], n[1] * m[4] + n[3] * m[5] + n[5]]
}

fn fixed6(m: &[f32; 6]) -> [i64; 6] {
    m.map(|v| (v * 65536.0 + if v < 0.0 { -0.5 } else { 0.5 }) as i64)
}

/// The corner radii (horizontal, vertical) of a box of `w` x `h` (V6): `%` of the width / height, made smaller
/// together when two on one side would overlap (CSS Backgrounds 5.5).
pub fn corners(s: &ComputedStyle, w: f32, h: f32) -> [(f32, f32); 4] {
    let ys = s.radius_y.as_deref().unwrap_or(&s.radius);
    let mut c = [(0.0f32, 0.0f32); 4];
    for i in 0..4 {
        c[i] = (fmax(0.0, s.radius[i].resolve(w).unwrap_or(0.0)), fmax(0.0, ys[i].resolve(h).unwrap_or(0.0)));
        if c[i].0 <= 0.0 || c[i].1 <= 0.0 {
            c[i] = (0.0, 0.0);
        }
    }
    let mut f = 1.0f32;
    for (len, a, b) in [(w, c[0].0, c[1].0), (w, c[3].0, c[2].0), (h, c[0].1, c[3].1), (h, c[1].1, c[2].1)] {
        if a + b > len && a + b > 0.0 {
            f = fmin(f, len / (a + b));
        }
    }
    if f < 1.0 {
        for v in c.iter_mut() {
            v.0 *= f;
            v.1 *= f;
        }
    }
    c
}

/// A border's corners as `Item::Border` keeps them: one circle (`radius`) or, when they differ, every corner's
/// radii (`radii`).
pub fn radius_items(c: &[(f32, f32); 4]) -> (i32, Option<Rc<[(i32, i32); 4]>>) {
    match uniform_radius(c) {
        Some(r) => (ri(r).clamp(0, 4000), None),
        None => (0, Some(Rc::new(int_corners(c)))),
    }
}

/// One circle for all four corners: its radius (0 = square corners).
pub fn uniform_radius(c: &[(f32, f32); 4]) -> Option<f32> {
    let r = c[0].0;
    if c.iter().all(|&(a, b)| (a - r) * (a - r) < 0.01 && (b - r) * (b - r) < 0.01) {
        Some(r)
    } else {
        None
    }
}

fn int_corners(c: &[(f32, f32); 4]) -> [(i32, i32); 4] {
    c.map(|(a, b)| (ri(a).clamp(0, 4000), ri(b).clamp(0, 4000)))
}

/// The radii of the box inside the border (`overflow` clips the content to these; V6).
pub fn inner_corners(c: &[(f32, f32); 4], bd: [f32; 4]) -> [(f32, f32); 4] {
    // top-left loses the left / top widths, top-right right / top, bottom-right right / bottom, bottom-left left / bottom
    let side = [(3, 0), (1, 0), (1, 2), (3, 2)];
    let mut o = *c;
    for i in 0..4 {
        o[i] = (fmax(0.0, c[i].0 - bd[side[i].0]), fmax(0.0, c[i].1 - bd[side[i].1]));
        if o[i].0 <= 0.0 || o[i].1 <= 0.0 {
            o[i] = (0.0, 0.0);
        }
    }
    o
}

/// `background-size` / `mask-size` as the painters take it.
fn bg_mode(size: &BgSize, w: f32, h: f32) -> BgMode {
    match size {
        BgSize::Cover => BgMode::Cover,
        BgSize::Contain => BgMode::Contain,
        BgSize::Auto => BgMode::Natural,
        BgSize::Len(a, bb) => match (a.resolve(w), bb.resolve(h)) {
            (Some(ww), Some(hh)) => BgMode::Size(ri(ww), ri(hh)),
            (Some(ww), None) => BgMode::Size(ri(ww), -1),
            (None, Some(hh)) => BgMode::Size(-1, ri(hh)),
            _ => BgMode::Natural,
        },
    }
}

/// `background-position` / `mask-position`: (px x, part x, px y, part y).
fn bg_pos(pos: &(Len, Len)) -> (f32, f32, f32, f32) {
    let (px, pct_x) = match pos.0 {
        Len::Val(p, pc) => (p, pc),
        _ => (0.0, 0.0),
    };
    let (py, pct_y) = match pos.1 {
        Len::Val(p, pc) => (p, pc),
        _ => (0.0, 0.0),
    };
    (px, pct_x, py, pct_y)
}

/// A gradient resolved for one box: geometry + a colour table over t in `t0..t1`.
#[derive(Clone, Debug, PartialEq)]
pub struct GradSpec {
    pub geom: GradGeom,
    /// 0xAARRGGBB, straight alpha, opacity applied; 256 or 1024 entries.
    pub lut: Vec<u32>,
    pub t0: f32,
    /// 1 / (t1 - t0)
    pub inv: f32,
    pub repeat: bool,
    pub opaque: bool,
    /// hash of everything above (repaint signatures)
    pub sig: u64,
}

/// Colour of a stop list at `t` (premultiplied mixing, so a transparent stop fades instead
/// of going through grey).
fn stops_at(stops: &[(f32, Color)], t: f32) -> Color {
    let first = stops[0];
    if t <= first.0 {
        return first.1;
    }
    for k in 1..stops.len() {
        let (p1, c1) = stops[k];
        if t <= p1 {
            let (p0, c0) = stops[k - 1];
            let span = p1 - p0;
            if span <= 0.000_001 {
                return c1;
            }
            let f = (t - p0) / span;
            let (a0, a1) = (c0.a as f32, c1.a as f32);
            let a = a0 + (a1 - a0) * f;
            if a <= 0.5 {
                return Color { r: c1.r, g: c1.g, b: c1.b, a: 0 };
            }
            let mix = |x: u8, y: u8| {
                let v = (x as f32 * a0 * (1.0 - f) + y as f32 * a1 * f) / a;
                if v >= 255.0 { 255 } else { (v + 0.5) as u8 }
            };
            return Color { r: mix(c0.r, c1.r), g: mix(c0.g, c1.g), b: mix(c0.b, c1.b), a: (a + 0.5) as u8 };
        }
    }
    stops[stops.len() - 1].1
}

/// A CSS gradient for a `w` x `h` box (None = nothing to draw).
pub fn grad_spec(g: &crate::css::style::Gradient, w: f32, h: f32, op: f32) -> Option<GradSpec> {
    use crate::css::style::{GradDir, GradKind, RadialSize};
    if w < 1.0 || h < 1.0 || g.stops.is_empty() {
        return None;
    }
    let pi = core::f32::consts::PI;
    let at = |p: (Len, Len)| (p.0.resolve(w).unwrap_or(w / 2.0), p.1.resolve(h).unwrap_or(h / 2.0));
    // geometry + the length stop positions in px refer to
    let (geom, line) = match g.kind {
        GradKind::Linear(dir) => {
            let (dx, dy) = match dir {
                GradDir::Angle(deg) => {
                    let a = deg * pi / 180.0;
                    (libm::sinf(a), -libm::cosf(a))
                }
                GradDir::To(x, y) if x != 0 && y != 0 => {
                    // towards a corner: the 50% line runs through the two other corners
                    let (vx, vy) = (h * x as f32, w * y as f32);
                    let n = libm::sqrtf(vx * vx + vy * vy);
                    (vx / n, vy / n)
                }
                GradDir::To(x, y) => (x as f32, if x == 0 && y == 0 { 1.0 } else { y as f32 }),
            };
            let len = fabs(w * dx) + fabs(h * dy);
            if len < 0.5 {
                return None;
            }
            let (x0, y0) = (w / 2.0 - dx * len / 2.0, h / 2.0 - dy * len / 2.0);
            (GradGeom::Linear { x0, y0, ux: dx / len, uy: dy / len }, len)
        }
        GradKind::Radial { circle, size, pos } => {
            let (cx, cy) = at(pos);
            // distances to the nearer / farther side on each axis
            let (nx, fx) = (fmin(fabs(cx), fabs(w - cx)), fmax(fabs(cx), fabs(w - cx)));
            let (ny, fy) = (fmin(fabs(cy), fabs(h - cy)), fmax(fabs(cy), fabs(h - cy)));
            let hyp = |a: f32, b: f32| libm::sqrtf(a * a + b * b);
            let (rx, ry) = match (size, circle) {
                (RadialSize::Len(a, b), true) => {
                    let r = a.resolve(w).unwrap_or(0.0);
                    let _ = b;
                    (r, r)
                }
                (RadialSize::Len(a, b), false) => (a.resolve(w).unwrap_or(0.0), b.resolve(h).unwrap_or(0.0)),
                (RadialSize::ClosestSide, true) => (fmin(nx, ny), fmin(nx, ny)),
                (RadialSize::ClosestSide, false) => (nx, ny),
                (RadialSize::FarthestSide, true) => (fmax(fx, fy), fmax(fx, fy)),
                (RadialSize::FarthestSide, false) => (fx, fy),
                (RadialSize::ClosestCorner, true) => (hyp(nx, ny), hyp(nx, ny)),
                (RadialSize::ClosestCorner, false) => (nx * 1.414_213_5, ny * 1.414_213_5),
                (RadialSize::FarthestCorner, true) => (hyp(fx, fy), hyp(fx, fy)),
                (RadialSize::FarthestCorner, false) => (fx * 1.414_213_5, fy * 1.414_213_5),
            };
            let (rx, ry) = (fmax(rx, 0.01), fmax(ry, 0.01));
            (GradGeom::Radial { cx, cy, irx: 1.0 / rx, iry: 1.0 / ry }, rx)
        }
        GradKind::Conic { from, pos } => {
            let (cx, cy) = at(pos);
            (GradGeom::Conic { cx, cy, from }, 0.0)
        }
    };
    // stop positions: given ones, then the CSS fix-ups (ends, never backwards, even spacing)
    let n = g.stops.len();
    let mut pos: Vec<Option<f32>> = g
        .stops
        .iter()
        .map(|s| match s.pos {
            Some(Len::Val(px, pct)) => Some(pct + if line > 0.0 { px / line } else { 0.0 }),
            _ => None,
        })
        .collect();
    if pos[0].is_none() {
        pos[0] = Some(0.0);
    }
    if pos[n - 1].is_none() {
        pos[n - 1] = Some(fmax(1.0, pos.iter().filter_map(|p| *p).fold(0.0, fmax)));
    }
    let mut top = pos[0].unwrap_or(0.0);
    for p in pos.iter_mut() {
        if let Some(v) = p {
            if *v < top {
                *v = top;
            }
            top = *v;
        }
    }
    let mut k = 0;
    while k < n {
        if pos[k].is_some() {
            k += 1;
            continue;
        }
        let a = k - 1;
        let mut b = k;
        while pos[b].is_none() {
            b += 1;
        }
        let (pa, pb) = (pos[a].unwrap_or(0.0), pos[b].unwrap_or(1.0));
        for j in k..b {
            pos[j] = Some(pa + (pb - pa) * (j - a) as f32 / (b - a) as f32);
        }
        k = b;
    }
    let stops: Vec<(f32, Color)> = g.stops.iter().zip(pos.iter()).map(|(s, p)| (p.unwrap_or(0.0), with_opacity(s.color, op))).collect();
    let (first, last) = (stops[0].0, stops[n - 1].0);
    let repeat = g.repeating && last - first > 0.000_5;
    let (t0, t1) = if repeat { (first, last) } else { (0.0, 1.0) };
    // hard edges (two stops at almost the same place) need a finer table to stay sharp
    let hard = stops.windows(2).any(|p| p[1].0 - p[0].0 < (t1 - t0) / 128.0 && p[0].1 != p[1].1);
    let size = if hard { 1024 } else { 256 };
    let mut lut = Vec::with_capacity(size);
    let mut opaque = true;
    for i in 0..size {
        let t = t0 + (t1 - t0) * (i as f32 + 0.5) / size as f32;
        let c = stops_at(&stops, t);
        opaque &= c.a == 255;
        lut.push(((c.a as u32) << 24) | ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32);
    }
    if lut.iter().all(|c| c >> 24 == 0) {
        return None;
    }
    let mut sig: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |v: u32| {
        for b in v.to_le_bytes() {
            sig = (sig ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    match geom {
        GradGeom::Linear { x0, y0, ux, uy } => [1u32, x0.to_bits(), y0.to_bits(), ux.to_bits(), uy.to_bits()].into_iter().for_each(&mut eat),
        GradGeom::Radial { cx, cy, irx, iry } => [2u32, cx.to_bits(), cy.to_bits(), irx.to_bits(), iry.to_bits()].into_iter().for_each(&mut eat),
        GradGeom::Conic { cx, cy, from } => [3u32, cx.to_bits(), cy.to_bits(), from.to_bits(), 0].into_iter().for_each(&mut eat),
    }
    eat(repeat as u32);
    eat(t0.to_bits());
    for c in &lut {
        eat(*c);
    }
    Some(GradSpec { geom, lut, t0, inv: 1.0 / (t1 - t0), repeat, opaque, sig })
}

/// Text colour of a box: with `background-clip: text` and a transparent colour the
/// background (gradient middle / colour) is what the glyphs show.
pub fn text_color(s: &ComputedStyle) -> Color {
    if s.bg_clip_text && s.color.a == 0 {
        if let Some((f, t, _)) = s.bg_gradient {
            let mix = |a: u8, b: u8| ((a as u16 + b as u16) / 2) as u8;
            return Color { r: mix(f.r, t.r), g: mix(f.g, t.g), b: mix(f.b, t.b), a: mix(f.a, t.a) };
        }
        if !s.bg_color.is_transparent() {
            return s.bg_color;
        }
    }
    s.color
}

fn with_opacity(c: Color, o: f32) -> Color {
    if o >= 0.999 {
        c
    } else {
        Color { a: (c.a as f32 * o) as u8, ..c }
    }
}

#[derive(Clone)]
struct Deferred {
    id: BoxId,
    z: i32,
    order: usize,
    dx: f32,
    dy: f32,
    opacity: f32,
    fixed: bool,
    /// Inside an opacity:0 / hidden-transform subtree: boxes are recorded, nothing is drawn.
    hidden: bool,
    /// `overflow` clips of its ancestors that cut it (it is painted later, outside their
    /// PushClip / PopClip pair): (x, y, w, h, clipping box).
    clips: Vec<ClipEntry>,
}

/// (x, y, w, h, clipping box, its scroll left, its scroll top)
type ClipEntry = (i32, i32, i32, i32, BoxId, f32, f32);

/// `data:` address of an inline `<svg>`: the root tag (its attributes, the CSS colour /
/// fill / opacity around it, a view box when it has none) + the markup made at box build
/// time (build::svg_inner). The kernel draws it like any SVG picture.
fn svg_url(doc: &Document, b: &LBox, inner: &str, iw: f32, ih: f32, op: f32) -> String {
    use core::fmt::Write;
    let mut svg = String::from("<svg");
    let mut css = String::new();
    super::build::svg_css(&b.style, None, &mut css);
    if op < 0.999 {
        let _ = write!(css, "opacity:{:.3};", op);
    }
    let (mut has_vb, mut has_w, mut has_h) = (false, false, false);
    if let Some(e) = doc.element(b.node) {
        for (k, v) in &e.attrs {
            match k.as_str() {
                "style" => {
                    css.push_str(v);
                    continue;
                }
                "viewbox" | "viewBox" => has_vb = true,
                "width" => has_w = !v.contains('%') && !v.trim().is_empty(),
                "height" => has_h = !v.contains('%') && !v.trim().is_empty(),
                _ => {}
            }
            svg.push(' ');
            svg.push_str(k);
            svg.push_str("=\"");
            for c in v.chars() {
                match c {
                    '"' => svg.push_str("&quot;"),
                    '<' => svg.push_str("&lt;"),
                    c => svg.push(c),
                }
            }
            svg.push('"');
        }
    }
    if !has_vb && !(has_w && has_h) {
        // no view box: user units are CSS pixels of the box
        let _ = write!(svg, " viewBox=\"0 0 {} {}\"", ri(iw), ri(ih));
    }
    let _ = write!(svg, " style=\"{}\">", css.replace('"', "'"));
    svg.push_str(inner);
    svg.push_str("</svg>");
    let mut url = String::with_capacity(svg.len() + 32);
    url.push_str("data:image/svg+xml;utf8,");
    for c in svg.chars() {
        match c {
            '%' => url.push_str("%25"),
            '#' => url.push_str("%23"),
            '\n' | '\r' | '\t' => url.push(' '),
            c => url.push(c),
        }
    }
    url
}

struct Painter<'a, 'b> {
    cx: &'a LayoutCtx<'b>,
    rects: Vec<(NodeId, f32, f32, f32, f32)>,
    fixed_rects: Vec<(NodeId, f32, f32, f32, f32)>,
    /// painting a pinned fixed subtree (its rects go to `pinned_rects`)
    pinning: bool,
    pins: u32,
    /// page content (not fixed) is painted after the stacking context being painted now,
    /// in one of the contexts around it: a fixed box there is under that content
    later_outer: bool,
    /// a big fixed box was pinned: from then on every fixed box with page content painted
    /// after it is pinned too, so the fixed boxes keep their order among themselves
    pin_mode: bool,
    pinned_rects: Vec<(NodeId, f32, f32, f32, f32)>,
    pinned_rect_clip: Vec<u16>,
    rect_seq: Vec<u32>,
    pinned_rect_seq: Vec<u32>,
    seq: u32,
    order: usize,
    fixed: Vec<Item>,
    /// > 0 while painting an invisible (opacity:0) subtree into a scratch list: its
    /// element rects still exist (getBoundingClientRect, IntersectionObserver reveal-on-
    /// scroll pages, hit testing), only the items are thrown away.
    hidden_depth: u32,
    /// `overflow` clips open around the box being painted (innermost last).
    clip_stack: Vec<ClipEntry>,
    rect_clip: Vec<u16>,
    fixed_rect_clip: Vec<u16>,
    clips: Vec<(f32, f32, f32, f32)>,
    scrollers: Vec<Scroller>,
    /// scrollbar thumbs: (fixed layer, the clips around the box, the thumb). Drawn last.
    bars: Vec<(bool, Vec<ClipEntry>, Item)>,
    /// masked boxes being painted inside their `MaskStart` (V4): painted plainly there
    masking: Vec<BoxId>,
    /// boxes being painted inside their `LayerStart` (V5): painted plainly there
    layering: Vec<BoxId>,
    /// boxes whose opacity their layer puts down (their items keep the colours they have)
    group_op: Vec<BoxId>,
}

fn link_of(doc: &Document, node: NodeId) -> NodeId {
    let mut c = node;
    let mut k = 0;
    while c != NONE && k < 64 {
        if doc.is_tag(c, "a") && doc.attr(c, "href").is_some() {
            return c;
        }
        c = doc.node(c).parent;
        k += 1;
    }
    NONE
}


/// The layer box `b` (border box x, y, w, h) needs, if any (V5); `src`, `spread` and `box_id` are filled in later.
fn layer_of(b: &LBox, x: f32, y: f32, w: f32, h: f32) -> Option<LayerPaint> {
    {
        let s = &b.style;
        let e = s.fx.as_deref();
        let opacity = if s.opacity < 0.996 && s.opacity > 0.01 { ((s.opacity * 256.0) as u32).clamp(1, 255) } else { 256 };
        let filters = e.map(|e| filter_paints(&e.filters, s.color)).unwrap_or_default();
        let backdrop = e.map(|e| filter_paints(&e.backdrop, s.color)).unwrap_or_default();
        let blend = e.map(|e| e.blend).unwrap_or(0);
        // the matrix: origin, translate, rotate, scale, the transform functions, origin back
        let mut matrix = None;
        if let Some(e) = e.filter(|e| e.needs_matrix()) {
            let (oxl, oyl) = e.origin.unwrap_or((Len::Val(0.0, 0.5), Len::Val(0.0, 0.5)));
            let (ox, oy) = (x + oxl.resolve(w).unwrap_or(w / 2.0), y + oyl.resolve(h).unwrap_or(h / 2.0));
            let mut m = [1.0, 0.0, 0.0, 1.0, ox, oy];
            if let Some((tx, ty)) = e.translate {
                m = affine_mul(&m, &[1.0, 0.0, 0.0, 1.0, tx.resolve(w).unwrap_or(0.0), ty.resolve(h).unwrap_or(0.0)]);
            }
            let rot = |d: f32| {
                let a = d * core::f32::consts::PI / 180.0;
                let (c, sn) = (libm::cosf(a), libm::sinf(a));
                [c, sn, -sn, c, 0.0, 0.0]
            };
            if e.rotate != 0.0 {
                m = affine_mul(&m, &rot(e.rotate));
            }
            if let Some((sx, sy)) = e.scale {
                m = affine_mul(&m, &[sx, 0.0, 0.0, sy, 0.0, 0.0]);
            }
            if e.transform.is_empty() {
                // the `transform` property's translations (kept apart when it has nothing else)
                let t = s.translate;
                m = affine_mul(&m, &[1.0, 0.0, 0.0, 1.0, t[0].0 + t[0].1 * w / 100.0, t[1].0 + t[1].1 * h / 100.0]);
            }
            for f in &e.transform {
                let n = match *f {
                    TransformFn::Translate(tx, ty) => [1.0, 0.0, 0.0, 1.0, tx.resolve(w).unwrap_or(0.0), ty.resolve(h).unwrap_or(0.0)],
                    TransformFn::Scale(sx, sy) => [sx, 0.0, 0.0, sy, 0.0, 0.0],
                    TransformFn::Rotate(d) => rot(d),
                    TransformFn::Skew(ax, ay) => [1.0, libm::tanf(ay * core::f32::consts::PI / 180.0), libm::tanf(ax * core::f32::consts::PI / 180.0), 1.0, 0.0, 0.0],
                    TransformFn::Matrix(v) => v,
                };
                m = affine_mul(&m, &n);
            }
            m = affine_mul(&m, &[1.0, 0.0, 0.0, 1.0, -ox, -oy]);
            let det = m[0] * m[3] - m[1] * m[2];
            let ok = m.iter().all(|v| v.is_finite() && fabs(*v) < 1.0e6);
            if !ok || fabs(det) < 1.0e-6 {
                // flat (scale 0) or broken: nothing to draw (opacity 0 = painted as hidden)
                return Some(LayerPaint { src: (0, 0, 0, 0), opacity: 0, filters: Vec::new(), backdrop: Vec::new(), backdrop_box: (0, 0, 0, 0), backdrop_radii: [(0, 0); 4], blend: 0, matrix: None, clip: None, spread: (0, 0, 0, 0), sig: 0, live: false, box_id: u32::MAX, at: (x, y, w, h), rest: 0 });
            }
            let ident = fabs(m[0] - 1.0) < 1.0e-4 && fabs(m[3] - 1.0) < 1.0e-4 && fabs(m[1]) < 1.0e-4 && fabs(m[2]) < 1.0e-4;
            if !ident || fabs(m[4]) > 0.004 || fabs(m[5]) > 0.004 {
                let inv = [m[3] / det, -m[1] / det, -m[2] / det, m[0] / det, (m[2] * m[5] - m[3] * m[4]) / det, (m[1] * m[4] - m[0] * m[5]) / det];
                matrix = Some((m, inv));
            }
        }
        let clip = e.and_then(|e| e.clip.as_ref()).map(|c| clip_paint(c, x, y, w, h));
        if opacity >= 256 && filters.is_empty() && backdrop.is_empty() && blend == 0 && matrix.is_none() && clip.is_none() {
            return None;
        }
        let corners_now = corners(s, w, h);
        let mut sig = 0xcbf2_9ce4_8422_2325u64;
        // (`rest`: the same things without the opacity and the matrix, hashed apart below)
        let mut rest = 0x9e37_79b9_7f4a_7c15u64;
        let mut mix_rest = |v: u64| rest = (rest ^ v).wrapping_mul(0x100_0000_01b3);
        mix_rest(blend as u64);
        for f in filters.iter().chain(backdrop.iter()) {
            match *f {
                FilterPaint::Blur(r) => mix_rest(1 << 40 | r as u32 as u64),
                FilterPaint::Color(q) => q.iter().for_each(|v| mix_rest(2 << 40 | *v as u32 as u64)),
                FilterPaint::Shadow(a, b2, c, col) => {
                    mix_rest(3 << 40 | a as u32 as u64);
                    mix_rest(b2 as u32 as u64);
                    mix_rest(c as u32 as u64);
                    mix_rest(u32::from_le_bytes([col.r, col.g, col.b, col.a]) as u64);
                }
            }
        }
        mix_rest(filters.len() as u64 | (backdrop.len() as u64) << 20);
        match &clip {
            Some(ClipPaint::RRect(r, rr)) => {
                for v in [r.0, r.1, r.2, r.3] {
                    mix_rest(v as u32 as u64);
                }
                rr.iter().for_each(|(a, b2)| mix_rest((*a as u32 as u64) << 20 | *b2 as u32 as u64));
            }
            Some(ClipPaint::Poly(p, eo)) => {
                mix_rest(4 << 40 | *eo as u64);
                p.iter().for_each(|(a, b2)| mix_rest((*a as u32 as u64) << 32 | *b2 as u32 as u64));
            }
            None => mix_rest(5 << 40),
        }
        int_corners(&corners_now).iter().for_each(|(a, b2)| mix_rest((*a as u32 as u64) << 20 | *b2 as u32 as u64));
        let mut mix = |v: u64| sig = (sig ^ v).wrapping_mul(0x100_0000_01b3);
        mix(opacity as u64);
        mix(blend as u64);
        for f in filters.iter().chain(backdrop.iter()) {
            match *f {
                FilterPaint::Blur(r) => mix(1 << 40 | r as u32 as u64),
                FilterPaint::Color(q) => q.iter().for_each(|v| mix(2 << 40 | *v as u32 as u64)),
                FilterPaint::Shadow(a, b2, c, col) => {
                    mix(3 << 40 | a as u32 as u64);
                    mix(b2 as u32 as u64);
                    mix(c as u32 as u64);
                    mix(u32::from_le_bytes([col.r, col.g, col.b, col.a]) as u64);
                }
            }
        }
        if let Some((m, _)) = &matrix {
            for v in m {
                mix((*v * 4096.0) as i64 as u64);
            }
        }
        match &clip {
            Some(ClipPaint::RRect(r, rr)) => {
                for v in [r.0, r.1, r.2, r.3] {
                    mix(v as u32 as u64);
                }
                rr.iter().for_each(|(a, b2)| mix((*a as u32 as u64) << 20 | *b2 as u32 as u64));
            }
            Some(ClipPaint::Poly(p, eo)) => {
                mix(*eo as u64);
                p.iter().for_each(|(a, b2)| mix((*a as u32 as u64) << 32 | *b2 as u32 as u64));
            }
            None => {}
        }
        Some(LayerPaint {
            src: (0, 0, 0, 0),
            opacity,
            filters,
            backdrop,
            backdrop_box: (ri(x), ri(y), ri(w), ri(h)),
            backdrop_radii: int_corners(&corners_now),
            blend,
            matrix: matrix.map(|(m, i)| (fixed6(&m), fixed6(&i))),
            clip,
            spread: (0, 0, 0, 0),
            sig,
            live: s.animated,
            box_id: u32::MAX,
            at: (x, y, w, h),
            rest,
        })
    }
}

/// How far a `translate` moves the painted box of size `w` x `h` when no layer's matrix does it (`rel_offset`).
/// An animation that changes this moves the box's items: the whole list is built again (`anim::apply_to_boxes`).
pub(crate) fn translate_shift(s: &ComputedStyle, w: f32, h: f32) -> (f32, f32) {
    let t = s.translate;
    let (mut tx, mut ty) = (t[0].0 + t[0].1 * w / 100.0, t[1].0 + t[1].1 * h / 100.0);
    if let Some(e) = s.fx.as_deref() {
        if e.needs_matrix() && layers_on() {
            tx = 0.0;
            ty = 0.0;
        } else if let Some((lx, ly)) = e.translate {
            tx += lx.resolve(w).unwrap_or(0.0);
            ty += ly.resolve(h).unwrap_or(0.0);
        }
    }
    (tx, ty)
}

/// Where the picture of layer `lp` lies, from what it paints (`content`: the items between its `LayerStart` and
/// `LayerEnd`): fills in `src` and `spread` and answers the `LayerStart`'s rectangle. None = it paints nothing.
fn place_layer(lp: &mut LayerPaint, content: &[Item]) -> Option<(i32, i32, i32, i32)> {
    // what it painted, with the filters' spread; a backdrop filter paints its whole box
    let mut u = union_of(content);
    if !lp.backdrop.is_empty() {
        let bb = lp.backdrop_box;
        u = Some(match u {
            None => bb,
            Some(a) => {
                let (x0, y0, x1, y1) = (a.0.min(bb.0), a.1.min(bb.1), (a.0 + a.2).max(bb.0 + bb.2), (a.1 + a.3).max(bb.1 + bb.3));
                (x0, y0, x1 - x0, y1 - y0)
            }
        });
    }
    let u = u?;
    let sp = filter_spread(&lp.filters);
    lp.spread = sp;
    let src = (u.0 - sp.0, u.1 - sp.1, u.2 + sp.0 + sp.2, u.3 + sp.1 + sp.3);
    lp.src = src;
    Some(match &lp.matrix {
        Some((m, _)) => {
            let mf = m.map(|v| v as f32 / 65536.0);
            let b = mapped_bbox(&mf, (src.0 as f32, src.1 as f32, src.2 as f32, src.3 as f32));
            let x0 = libm::floorf(b.0) as i32 - 1;
            let y0 = libm::floorf(b.1) as i32 - 1;
            (x0, y0, libm::ceilf(b.2) as i32 + 1 - x0, libm::ceilf(b.3) as i32 + 1 - y0)
        }
        None => src,
    })
}

/// web-speed-4 F2.1: an animation frame that only turned, moved through a matrix or faded some boxes
/// (`anim::Patches::layer_boxes`) puts their layers into the display list as it is, instead of building the
/// whole list again (51 ms for a 10,900-box page with one 18 px spinner in QEMU). Each of `boxes` carries its new
/// style already. A layer around a changed one (a faded or turned parent) is placed again too: its picture's
/// area follows what is inside it.
///
/// True = the list now equals what `relist` would build, but for the hit rects inside those layers (they stay
/// where the last whole list put them: the host builds a whole list now and then). False = nothing was changed
/// and the host builds the whole list: a layer appears or goes (an identity matrix, an opacity of 1 or 0),
/// sits inside a mask, or is not found.
pub fn patch_layers(lr: &mut LayoutResult, boxes: &[BoxId]) -> bool {
    if !layers_on() || boxes.iter().any(|&b| b >= lr.boxes.len()) {
        return false;
    }
    // One group of a list: its LayerStart / LayerEnd (or mask) and what is done with it.
    struct Group {
        list: u8,
        start: usize,
        end: usize,
        /// a mask (never placed again)
        mask: bool,
        /// the new layer of a box of `boxes`
        new: Option<LayerPaint>,
        /// a changed layer lies inside: placed again
        around: bool,
    }
    // every layer and mask of both lists, inner ones before the ones around them
    let mut groups: Vec<Group> = Vec::new();
    let mut seen: Vec<BoxId> = Vec::new();
    for (list, items) in [(0u8, &lr.list.items), (1u8, &lr.list.fixed)] {
        // (index into `groups` is not known until a group closes: the open ones wait here)
        let mut open: Vec<(usize, bool, Option<LayerPaint>, bool)> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            match it {
                Item::LayerStart { layer: old, .. } => {
                    let id = old.box_id as usize;
                    let mut new = None;
                    if old.box_id != u32::MAX && boxes.contains(&id) {
                        if seen.contains(&id) {
                            return false;
                        }
                        seen.push(id);
                        let (x, y, w, h) = old.at;
                        let Some(mut lp) = layer_of(&lr.boxes[id], x, y, w, h) else { return false };
                        lp.box_id = old.box_id;
                        // the same kind of layer: what it paints inside is painted the same way
                        if lp.opacity == 0 || old.opacity == 0 || lp.rest != old.rest || lp.matrix.is_some() != old.matrix.is_some() || (lp.opacity < 256) != (old.opacity < 256) || lp.live != old.live {
                            return false;
                        }
                        // everything around it follows; a mask around it is not placed again here
                        if open.iter().any(|o| o.1) {
                            return false;
                        }
                        open.iter_mut().for_each(|o| o.3 = true);
                        new = Some(lp);
                    }
                    open.push((i, false, new, false));
                }
                Item::MaskStart { .. } => open.push((i, true, None, false)),
                Item::LayerEnd | Item::MaskEnd => {
                    let Some((start, mask, new, around)) = open.pop() else { return false };
                    if new.is_some() || around {
                        groups.push(Group { list, start, end: i, mask, new, around });
                    }
                }
                _ => {}
            }
        }
        if !open.is_empty() {
            return false;
        }
    }
    // a box without a layer in the list: fine while it still needs none (no matrix and no group opacity now)
    for &id in boxes {
        if !seen.contains(&id) {
            let b = &lr.boxes[id];
            if layer_of(b, b.x, b.y, b.w, b.h).is_some() {
                return false;
            }
        }
    }
    // inner ones first: the layer around one is placed from what is inside it now
    for g in groups {
        if g.mask {
            continue;
        }
        let items = if g.list == 0 { &mut lr.list.items } else { &mut lr.list.fixed };
        let mut lp = match g.new {
            Some(lp) => lp,
            None => match &items[g.start] {
                Item::LayerStart { layer, .. } if g.around => (**layer).clone(),
                _ => continue,
            },
        };
        // (it paints nothing: the list keeps the empty layer it has)
        if let Some(dest) = place_layer(&mut lp, &items[g.start + 1..g.end]) {
            items[g.start] = Item::LayerStart { x: dest.0, y: dest.1, w: dest.2, h: dest.3, layer: Rc::new(lp) };
        }
    }
    true
}

impl<'a, 'b> Painter<'a, 'b> {

    /// Paints box `id` inside the layer `lp` (V5) and fills in where the layer's picture lies.
    #[allow(clippy::too_many_arguments)]
    fn paint_layer(&mut self, out: &mut Vec<Item>, id: BoxId, mut lp: LayerPaint, dx0: f32, dy0: f32, op0: f32, fixed: bool) {
        let start = out.len();
        out.push(Item::LayerEnd);
        let r0 = (self.rects.len(), self.fixed_rects.len(), self.pinned_rects.len());
        self.layering.push(id);
        let group = lp.opacity < 256;
        if group {
            self.group_op.push(id);
        }
        self.stacking(out, id, dx0, dy0, op0, fixed);
        if group {
            self.group_op.pop();
        }
        self.layering.pop();
        out.push(Item::LayerEnd);
        let Some(dest) = place_layer(&mut lp, &out[start + 1..out.len() - 1]) else {
            // nothing painted: no layer
            out.truncate(start);
            out.push(Item::LayerStart { x: 0, y: 0, w: 0, h: 0, layer: Rc::new(lp) });
            out.push(Item::LayerEnd);
            return;
        };
        if let Some((m, _)) = &lp.matrix {
            let mf = m.map(|v| v as f32 / 65536.0);
            // every rect recorded in it moves with the picture (hit testing: the box around the turned rect)
            let tr = |v: &mut Vec<(NodeId, f32, f32, f32, f32)>, from: usize| {
                for r in v.iter_mut().skip(from) {
                    let q = mapped_bbox(&mf, (r.1, r.2, r.3, r.4));
                    *r = (r.0, q.0, q.1, q.2 - q.0, q.3 - q.1);
                }
            };
            tr(&mut self.rects, r0.0);
            tr(&mut self.fixed_rects, r0.1);
            tr(&mut self.pinned_rects, r0.2);
        }
        out[start] = Item::LayerStart { x: dest.0, y: dest.1, w: dest.2, h: dest.3, layer: Rc::new(lp) };
    }

    fn rel_offset(&self, id: BoxId) -> (f32, f32) {
        let b = &self.cx.boxes[id];
        let s = &b.style;
        // transform: translate(...) moves the painted box (percent of its own border box); with a rotation or a
        // scale (V5) the matrix of its layer moves it
        let (tx, ty) = translate_shift(s, b.w, b.h);
        if !matches!(s.position, Position::Relative | Position::Sticky) {
            return (tx, ty);
        }
        let p = b.parent;
        let (pw, ph) = if p != usize::MAX { (self.cx.boxes[p].content_w(), self.cx.boxes[p].content_h()) } else { (self.cx.vw, self.cx.vh) };
        let dx = match (s.inset[3].resolve(pw), s.inset[1].resolve(pw)) {
            (Some(l), _) => l,
            (None, Some(r)) => -r,
            _ => 0.0,
        };
        let dy = if s.position == Position::Sticky {
            0.0
        } else {
            match (s.inset[0].resolve(ph), s.inset[2].resolve(ph)) {
                (Some(t), _) => t,
                (None, Some(b)) => -b,
                _ => 0.0,
            }
        };
        (dx + tx, dy + ty)
    }

    fn push_rect(&mut self, fixed: bool, node: NodeId, x: f32, y: f32, w: f32, h: f32) {
        if node == NONE {
            return;
        }
        let c = self.clip_index();
        self.seq += 1;
        if fixed && self.pinning {
            self.pinned_rects.push((node, x, y, w, h));
            self.pinned_rect_clip.push(c);
            self.pinned_rect_seq.push(self.seq);
        } else if fixed {
            self.fixed_rects.push((node, x, y, w, h));
            self.fixed_rect_clip.push(c);
        } else {
            self.rects.push((node, x, y, w, h));
            self.rect_clip.push(c);
            self.rect_seq.push(self.seq);
        }
    }

    /// Index into `clips` of the cut made by the open `overflow` clips (0 = none).
    fn clip_index(&mut self) -> u16 {
        if self.clip_stack.is_empty() {
            return 0;
        }
        let mut c = (f32::MIN, f32::MIN, f32::MAX, f32::MAX);
        for e in &self.clip_stack {
            c = (fmax(c.0, e.0 as f32), fmax(c.1, e.1 as f32), fmin(c.2, (e.0 + e.2) as f32), fmin(c.3, (e.1 + e.3) as f32));
        }
        if self.clips.is_empty() {
            self.clips.push((0.0, 0.0, 0.0, 0.0));
        }
        if self.clips.len() > 1 && self.clips[self.clips.len() - 1] == c {
            return (self.clips.len() - 1) as u16;
        }
        if self.clips.len() >= u16::MAX as usize {
            return 0;
        }
        self.clips.push(c);
        (self.clips.len() - 1) as u16
    }

    /// Scroll position of clipping box `id` (clamped to its range). Registers the box as a
    /// scroller and queues its scrollbar thumbs when it has something to scroll.
    fn scroll_of(&mut self, id: BoxId, px: f32, py: f32, pw: f32, ph: f32, op: f32, fixed: bool) -> (f32, f32) {
        use crate::css::style::Overflow;
        let cx = self.cx;
        let b = &cx.boxes[id];
        let s = &b.style;
        let stored = if b.node == NONE || cx.doc.scroll.is_empty() { (0.0, 0.0) } else { cx.doc.scroll_of(b.node) };
        let user = (matches!(s.overflow_x, Overflow::Auto | Overflow::Scroll), matches!(s.overflow_y, Overflow::Auto | Overflow::Scroll));
        if b.node == NONE || (!user.0 && !user.1 && stored == (0.0, 0.0)) {
            return (0.0, 0.0);
        }
        let (cw, ch, sw, sh) = super::scroll_extent(&cx.boxes, cx.doc, id);
        let max = (fmax(0.0, sw - cw), fmax(0.0, sh - ch));
        let max = (if max.0 < 1.0 { 0.0 } else { max.0 }, if max.1 < 1.0 { 0.0 } else { max.1 });
        let pos = (fmin(stored.0, max.0), fmin(stored.1, max.1));
        if max == (0.0, 0.0) {
            return (0.0, 0.0);
        }
        let sc = Scroller { node: b.node, x: px, y: py, w: pw, h: ph, pos, max, user, fixed };
        self.scrollers.push(sc);
        if self.hidden_depth == 0 && s.visible {
            let color = with_opacity(Color { r: 118, g: 124, b: 136, a: 150 }, op);
            for vertical in [true, false] {
                if let Some((x, y, w, h, _)) = sc.thumb(vertical) {
                    self.bars.push((fixed, self.clip_stack.clone(), Item::Rect { x: ri(x), y: ri(y), w: ri(w), h: ri(h), color, radius: 2 }));
                }
            }
        }
        pos
    }

    /// The mask layers of box `b` (border box x, y, w, h) for `Item::MaskStart`.
    #[allow(clippy::too_many_arguments)]
    fn mask_paint(&self, b: &LBox, x: f32, y: f32, w: f32, h: f32, m: &crate::css::style::Mask, _op: f32) -> MaskPaint {
        use crate::css::style::MaskImage;
        let pad = (x + b.border[3], y + b.border[0], fmax(0.0, w - b.border[1] - b.border[3]), fmax(0.0, h - b.border[0] - b.border[2]));
        let content = (pad.0 + b.padding[3], pad.1 + b.padding[0], fmax(0.0, pad.2 - b.padding[1] - b.padding[3]), fmax(0.0, pad.3 - b.padding[0] - b.padding[2]));
        let boxes = [(x, y, w, h), pad, content];
        let ib = |r: (f32, f32, f32, f32)| (ri(r.0), ri(r.1), ri(r.2), ri(r.3));
        let mut h_sig = 0xcbf2_9ce4_8422_2325u64;
        let mut mix = |v: u64| {
            h_sig ^= v;
            h_sig = h_sig.wrapping_mul(0x100_0000_01b3);
        };
        let mut layers = Vec::new();
        for l in m.layers() {
            let area = boxes[(l.origin as usize).min(2)];
            let clip = if l.clip >= 3 { None } else { Some(ib(boxes[l.clip as usize])) };
            let (url, spec) = match &l.image {
                MaskImage::None => (None, None),
                MaskImage::Url(u) => (Some(u.clone()), None),
                MaskImage::Grad(g) => (None, grad_spec(g, ri(area.2) as f32, ri(area.3) as f32, 1.0).map(Rc::new)),
            };
            if url.is_none() && spec.is_none() {
                // a `none` layer shows nothing of the box (CSS: a transparent black image)
            }
            let (px, pct_x, py, pct_y) = bg_pos(&l.pos);
            let lp = MaskLayerPaint { url, spec, area: ib(area), clip, mode: bg_mode(&l.size, area.2, area.3), px: ri(px), py: ri(py), pos_pct: (pct_x, pct_y), repeat: l.repeat, op: l.op, luminance: l.luminance, shape: None };
            if let Some(u) = &lp.url {
                for c in u.bytes() {
                    mix(c as u64);
                }
            }
            if let Some(sp) = &lp.spec {
                mix(sp.sig);
            }
            for v in [lp.area.0, lp.area.1, lp.area.2, lp.area.3, lp.px, lp.py, lp.op as i32, lp.luminance as i32, lp.repeat.0 as i32, lp.repeat.1 as i32] {
                mix(v as u32 as u64);
            }
            if let Some(c) = lp.clip {
                for v in [c.0, c.1, c.2, c.3] {
                    mix(v as u32 as u64 | 1 << 40);
                }
            }
            mix(lp.pos_pct.0.to_bits() as u64);
            mix(lp.pos_pct.1.to_bits() as u64);
            mix(match lp.mode {
                BgMode::Natural => 1,
                BgMode::Cover => 2,
                BgMode::Contain => 3,
                BgMode::Size(a, b) => 4 ^ ((a as u32 as u64) << 8) ^ ((b as u32 as u64) << 36),
            });
            layers.push(lp);
        }
        MaskPaint { layers, sig: h_sig }
    }

    fn background(&mut self, out: &mut Vec<Item>, b: &LBox, x: f32, y: f32, w: f32, h: f32, op: f32) {
        let s = &b.style;
        if s.bg_clip_text {
            // the background shows through the glyphs only: painted as the text colour
            return;
        }
        // corners that are not one circle (V6: `50%` on a wide box = an ellipse, one corner rounded): the background
        // is cut by a rounded-rectangle mask (a blurred blob keeps its rounded rings until filters come: V5)
        let cs = corners(s, w, h);
        // (with layers off a blurred blob keeps its rounded rings)
        if uniform_radius(&cs).is_none() && (s.blur < 16.0 || layers_on()) && w >= 1.0 && h >= 1.0 && self.background_painted(s) {
            let area = (ri(x), ri(y), ri(w), ri(h));
            out.push(Item::PushClip { x: area.0, y: area.1, w: area.2, h: area.3 });
            out.push(Item::MaskStart { x: area.0, y: area.1, w: area.2, h: area.3, mask: Rc::new(MaskPaint::shape(area, int_corners(&cs), None)) });
            self.background_with(out, b, x, y, w, h, op, 0);
            out.push(Item::MaskEnd);
            out.push(Item::PopClip);
            return;
        }
        let radius = ri(fmin(s.radius[0].resolve(w).unwrap_or(0.0), fmin(w, h) / 2.0));
        self.background_with(out, b, x, y, w, h, op, radius);
    }

    /// The box paints a background (colour, picture or gradient).
    fn background_painted(&self, s: &ComputedStyle) -> bool {
        !s.bg_color.is_transparent() || s.bg_image.is_some() || s.bg_grad.is_some() || s.bg_gradient.is_some()
    }

    #[allow(clippy::too_many_arguments)]
    fn background_with(&mut self, out: &mut Vec<Item>, b: &LBox, x: f32, y: f32, w: f32, h: f32, op: f32, radius: i32) {
        let s = &b.style;
        if !s.bg_color.is_transparent() {
            if s.blur >= 16.0 && !layers_on() && radius > 0 && s.bg_image.is_none() && s.bg_gradient.is_none() {
                // blurred blob: four concentric rounded rects with a quarter of the alpha
                // each fade out towards the edge (a filter: blur() approximation)
                let c = with_opacity(s.bg_color, op);
                let n = 4;
                let step = fmin(s.blur, fmin(w, h) / 2.0) / n as f32;
                for k in 0..n {
                    let ins = step * k as f32;
                    let (rw, rh) = (w - 2.0 * ins, h - 2.0 * ins);
                    if rw <= 0.0 || rh <= 0.0 {
                        break;
                    }
                    let a = ((c.a as u32 * (k as u32 + 1) * 2) / (n as u32 * (n as u32 + 1))).max(1) as u8;
                    let r = ri(fmin(radius as f32, fmin(rw, rh) / 2.0));
                    out.push(Item::Rect { x: ri(x + ins), y: ri(y + ins), w: ri(rw), h: ri(rh), color: Color { a, ..c }, radius: r });
                }
            } else {
                out.push(Item::Rect { x: ri(x), y: ri(y), w: ri(w), h: ri(h), color: with_opacity(s.bg_color, op), radius });
            }
        }
        if let Some(url) = &s.bg_image {
            if w >= 1.0 && h >= 1.0 {
                let mode = bg_mode(&s.bg_size, w, h);
                let (px, pct_x, py, pct_y) = bg_pos(&s.bg_pos);
                out.push(Item::BgImage { x: ri(x), y: ri(y), w: ri(w), h: ri(h), url: url.clone(), mode, px: ri(px), py: ri(py), pos_pct: (pct_x, pct_y), repeat: s.bg_repeat });
            }
        }
        self.gradient(out, s, x, y, w, h, op, radius);
    }

    /// The background gradient of `s` for the box (x, y, w, h).
    #[allow(clippy::too_many_arguments)]
    fn gradient(&mut self, out: &mut Vec<Item>, s: &ComputedStyle, x: f32, y: f32, w: f32, h: f32, op: f32, radius: i32) {
        match &s.bg_grad {
            Some(g) => {
                // two colours straight down / across with square corners: the fast old item
                if let (Some((from, to, horizontal)), 0) = (g.simple(), radius) {
                    out.push(Item::Gradient { x: ri(x), y: ri(y), w: ri(w), h: ri(h), from: with_opacity(from, op), to: with_opacity(to, op), horizontal, radius });
                } else if let Some(spec) = grad_spec(g, ri(w) as f32, ri(h) as f32, op) {
                    out.push(Item::Grad { x: ri(x), y: ri(y), w: ri(w), h: ri(h), spec: Rc::new(spec), radius });
                }
            }
            None => {
                if let Some((from, to, horizontal)) = s.bg_gradient {
                    out.push(Item::Gradient { x: ri(x), y: ri(y), w: ri(w), h: ri(h), from: with_opacity(from, op), to: with_opacity(to, op), horizontal, radius });
                }
            }
        }
    }

    /// `box-shadow` layers of a box: the outer ones (under the background) or the inset
    /// ones (over the background, under the border and the content).
    #[allow(clippy::too_many_arguments)]
    fn shadows(&mut self, out: &mut Vec<Item>, b: &LBox, x: f32, y: f32, w: f32, h: f32, op: f32, inset: bool) {
        let s = &b.style;
        let Some(list) = &s.shadows else { return };
        if w < 1.0 || h < 1.0 {
            return;
        }
        let radius = fmin(s.radius[0].resolve(w).unwrap_or(0.0), fmin(w, h) / 2.0);
        // the first shadow is on top: paint the list backwards
        for sh in list.iter().rev().filter(|sh| sh.inset == inset) {
            let color = with_opacity(sh.color.unwrap_or(s.color), op);
            if color.a == 0 {
                continue;
            }
            let blur = ri(sh.blur);
            if inset {
                // the padding box is the window, the light shape inside it shrinks by the spread
                let (px, py) = (x + b.border[3], y + b.border[0]);
                let (pw, ph) = (w - b.border[1] - b.border[3], h - b.border[0] - b.border[2]);
                if pw < 1.0 || ph < 1.0 {
                    continue;
                }
                let pr = fmax(radius - fmax(b.border[0], b.border[3]), 0.0);
                let (sw, sh_) = (pw - 2.0 * sh.spread, ph - 2.0 * sh.spread);
                out.push(Item::Shadow {
                    x: ri(px + sh.dx + sh.spread),
                    y: ri(py + sh.dy + sh.spread),
                    w: ri(fmax(sw, 0.0)),
                    h: ri(fmax(sh_, 0.0)),
                    radius: ri(fmax(pr - sh.spread, 0.0)),
                    blur,
                    color,
                    inset: true,
                    hx: ri(px),
                    hy: ri(py),
                    hw: ri(pw),
                    hh: ri(ph),
                    hr: ri(pr),
                });
            } else {
                let (sw, sh_) = (w + 2.0 * sh.spread, h + 2.0 * sh.spread);
                if sw < 1.0 || sh_ < 1.0 {
                    continue;
                }
                let sr = if radius > 0.0 { fmax(radius + sh.spread, 0.0) } else { 0.0 };
                out.push(Item::Shadow {
                    x: ri(x + sh.dx - sh.spread),
                    y: ri(y + sh.dy - sh.spread),
                    w: ri(sw),
                    h: ri(sh_),
                    radius: ri(sr),
                    blur,
                    color,
                    inset: false,
                    hx: ri(x),
                    hy: ri(y),
                    hw: ri(w),
                    hh: ri(h),
                    hr: ri(radius),
                });
            }
        }
    }

    /// `outline`: a ring outside the border box (takes no space).
    fn outline(&mut self, out: &mut Vec<Item>, b: &LBox, x: f32, y: f32, w: f32, h: f32, op: f32) {
        let s = &b.style;
        if !s.outline_on || s.outline_w < 0.5 {
            return;
        }
        let ow = fmax(ri(s.outline_w) as f32, 1.0);
        let grow = ow + s.outline_off;
        let (ox, oy, ww, hh) = (x - grow, y - grow, w + 2.0 * grow, h + 2.0 * grow);
        if ww < 1.0 || hh < 1.0 {
            return;
        }
        let c = with_opacity(s.outline_color.unwrap_or(s.color), op);
        // the outline follows the border's corners, grown by its offset and width (as Chrome does)
        let cs = corners(s, w, h).map(|(a, b)| if a > 0.0 && b > 0.0 { (fmax(a + grow, 0.0), fmax(b + grow, 0.0)) } else { (0.0, 0.0) });
        let (radius, radii) = radius_items(&cs);
        let wi = ri(ow);
        out.push(Item::Border { x: ri(ox), y: ri(oy), w: ri(ww), h: ri(hh), widths: [wi; 4], colors: [c; 4], radius, radii, styles: [s.outline_style as u8; 4] });
    }

    fn border(&mut self, out: &mut Vec<Item>, b: &LBox, x: f32, y: f32, w: f32, h: f32, op: f32) {
        let s = &b.style;
        if !b.border.iter().any(|&v| v > 0.0) {
            return;
        }
        let widths = [ri(b.border[0]), ri(b.border[1]), ri(b.border[2]), ri(b.border[3])];
        let mut colors = [Color::TRANSPARENT; 4];
        for i in 0..4 {
            // (inset / outset / groove / ridge get their light and dark sides in the renderer: V6)
            colors[i] = with_opacity(s.border_color_of(i), op);
        }
        let styles = s.border_style.map(|st| st as u8);
        let cs = corners(s, w, h);
        let (radius, radii) = radius_items(&cs);
        out.push(Item::Border { x: ri(x), y: ri(y), w: ri(w), h: ri(h), widths, colors, radius, radii, styles });
    }

    fn marker(&mut self, out: &mut Vec<Item>, id: BoxId, dx: f32, dy: f32, op: f32) {
        let b = &self.cx.boxes[id];
        let s = &b.style;
        if s.list_style == ListStyle::None || !s.visible {
            return;
        }
        // `::marker` (V7): its colour and size
        let px = if s.marker_size > 0.0 { s.marker_size } else { s.font_size };
        let base = block::first_or_last_baseline(self.cx, id, true).map(|v| b.y + v).unwrap_or(b.content_y() + s.font_size * 0.95);
        let x0 = b.content_x() + dx;
        let color = with_opacity(s.marker_color.unwrap_or(s.color), op);
        match s.list_style {
            ListStyle::DisclosureOpen | ListStyle::DisclosureClosed => {
                // Chrome's triangles: 0.66 em square on the baseline, the marker 1.06 em wide
                let size = px * 0.66;
                let bx = if s.list_inside { x0 } else { x0 - px * 1.0586 };
                let kind = if s.list_style == ListStyle::DisclosureClosed { 3 } else { 4 };
                out.push(Item::Bullet { x: ri(bx), y: ri(base + dy - size), size: ri(size), kind, color });
            }
            ListStyle::Disc | ListStyle::Circle | ListStyle::Square => {
                let size = fmax(4.0, px * 0.36);
                let kind = match s.list_style {
                    ListStyle::Disc => 0,
                    ListStyle::Circle => 1,
                    _ => 2,
                };
                let bx = if s.list_inside { x0 } else { x0 - px * 0.9 };
                out.push(Item::Bullet { x: ri(bx), y: ri(base + dy - px * 0.33 - size / 2.0), size: ri(size), kind, color });
            }
            _ => {
                let n = b.list_index.unwrap_or(1);
                let Some(t) = super::marker_text(s, n) else { return };
                let face = super::font_key(s);
                let w = self.cx.word_width(&t, px, face);
                // (Chrome: the marker is "N. " and ends where the item's content starts)
                let tx = if s.list_inside { x0 } else { x0 - w - self.cx.word_width(" ", px, face) };
                let (mx, msub) = sub64(tx);
                out.push(Item::Text {
                    x: mx,
                    y: ri(base + dy - super::inline::glyph_top(px)),
                    w: ri(w + msub as f32 / 64.0),
                    text: Rc::from(t),
                    px: ri(px).max(1) as u16,
                    bold: s.bold(),
                    italic: s.italic,
                    mono: s.mono,
                    color,
                    underline: false,
                    strike: false,
                    node: NONE,
                    link: NONE,
                    fx: TextFx { face, size4: size4(px), sub: msub, ..TextFx::default() },
                });
            }
        }
    }

    fn lines(&mut self, out: &mut Vec<Item>, id: BoxId, dx: f32, dy: f32, op: f32, fixed: bool, deferred: &mut Vec<Deferred>) {
        let cx = self.cx;
        let b = &cx.boxes[id];
        for line in &b.lines {
            for d in &line.decos {
                let db = &cx.boxes[d.from];
                let (x, y, w, h) = (d.x + dx, d.y + dy, d.w, d.h);
                self.push_rect(fixed, db.node, x, y, w, h);
                if !db.style.visible {
                    continue;
                }
                let s = &db.style;
                if !s.bg_color.is_transparent() && !s.bg_clip_text {
                    let radius = ri(fmin(s.radius[0].resolve(w).unwrap_or(0.0), h / 2.0));
                    out.push(Item::Rect { x: ri(x), y: ri(y), w: ri(w), h: ri(h), color: with_opacity(s.bg_color, op), radius });
                }
                if !s.bg_clip_text {
                    let radius = ri(fmin(s.radius[0].resolve(w).unwrap_or(0.0), h / 2.0));
                    self.gradient(out, s, x, y, w, h, op, radius);
                }
                if db.border.iter().any(|&v| v > 0.0) {
                    let mut widths = [ri(db.border[0]), ri(db.border[1]), ri(db.border[2]), ri(db.border[3])];
                    if !d.first {
                        widths[3] = 0;
                    }
                    if !d.last {
                        widths[1] = 0;
                    }
                    let colors = [0, 1, 2, 3].map(|i| with_opacity(s.border_color_of(i), op));
                    let (radius, radii) = radius_items(&corners(s, w, h));
                    out.push(Item::Border { x: ri(x), y: ri(y), w: ri(w), h: ri(h), widths, colors, radius, radii, styles: s.border_style.map(|st| st as u8) });
                }
            }
            for r in &line.runs {
                let tb = &cx.boxes[r.from];
                let s = &tb.style;
                if !s.visible {
                    continue;
                }
                let node = tb.node;
                let link = if node != NONE { link_of(cx.doc, node) } else { NONE };
                // small capitals are drawn at their own size (V7)
                let fs = if r.small { super::inline::small_px(s) } else { s.font_size };
                if let Some(list) = &s.text_shadow {
                    // under the text, the first shadow on top
                    for sh in list.iter().rev() {
                        let color = with_opacity(sh.color.unwrap_or(s.color), op);
                        if color.a == 0 {
                            continue;
                        }
                        let (sx, ssub) = sub64(r.x + dx + sh.dx);
                        out.push(Item::TextShadow {
                            x: sx,
                            y: ri(r.y + dy + sh.dy),
                            w: ri(r.w),
                            text: r.text.clone(),
                            px: ri(fs).max(1) as u16,
                            bold: s.bold(),
                            color,
                            blur: ri(sh.blur),
                            italic: s.italic,
                            spacing: TextFx::of(s, op).spacing,
                            sub: ssub,
                            face: super::font_key(s),
                            size4: size4(fs),
                        });
                    }
                }
                let (tx, sub) = sub64(r.x + dx);
                let mut fx = TextFx::of(s, op);
                fx.sub = sub;
                fx.size4 = size4(fs);
                if s.underline || s.line_through || s.overline {
                    fx.asc = ri(crate::css::values::clampf(cx.font_metrics(s).ascent, 0.0, 255.0)) as u8;
                }
                out.push(Item::Text {
                    x: tx,
                    y: ri(r.y + dy),
                    w: ri(r.w + sub as f32 / 64.0),
                    text: r.text.clone(),
                    px: ri(fs).max(1) as u16,
                    bold: s.bold(),
                    italic: s.italic,
                    mono: s.mono,
                    color: with_opacity(text_color(s), op),
                    underline: s.underline,
                    strike: s.line_through,
                    node,
                    link,
                    fx,
                });
            }
            for &a in &line.atomics {
                self.paint_box(out, a, dx, dy, op, fixed, deferred);
            }
        }
    }

    /// Floats (and positioned boxes) inside the inline content of `id`.
    fn inline_oof(&self, id: BoxId, acc: &mut Vec<BoxId>) {
        for &k in &self.cx.boxes[id].children {
            let b = &self.cx.boxes[k];
            if b.is_float() || b.is_abs() || (b.style.is_positioned() && !b.atomic && matches!(b.kind, Kind::Inline) && false) {
                acc.push(k);
            } else if matches!(b.kind, Kind::Inline) {
                self.inline_oof(k, acc);
            }
        }
    }

    fn paint_box(&mut self, out: &mut Vec<Item>, id: BoxId, dx: f32, dy: f32, op: f32, fixed: bool, deferred: &mut Vec<Deferred>) {
        let cx = self.cx;
        let b = &cx.boxes[id];
        let s = &b.style;
        if s.display == Display::None {
            return;
        }
        let hidden = s.transform_hidden || s.opacity <= 0.01;
        if !b.laid_out && !matches!(b.kind, Kind::Inline | Kind::Text(_) | Kind::Break) {
            return;
        }
        // positioned boxes (other than the one being painted now) are deferred; so are flex
        // and grid items with a z-index: it applies to them even when static (apple.com's
        // `.tile-ctas { z-index: 3 }` buttons sat under the tile picture)
        if (s.is_positioned() || self.z_item(id)) && id != cx_root(cx) && !self.painting_positioned(id) {
            self.order += 1;
            let clips = self.clips_for(id);
            // a box that an open clip does not cut (an absolute box whose containing block is
            // outside the scrolling box) does not scroll with it either
            let (mut ux, mut uy) = (0.0, 0.0);
            if clips.len() != self.clip_stack.len() {
                for c in &self.clip_stack {
                    if !clips.iter().any(|k| k.4 == c.4) {
                        ux += c.5;
                        uy += c.6;
                    }
                }
            }
            deferred.push(Deferred {
                id,
                z: s.z_index.unwrap_or(0),
                order: self.order,
                dx: dx + ux,
                dy: dy + uy,
                opacity: op,
                fixed: fixed || s.position == Position::Fixed,
                hidden: hidden || self.hidden_depth > 0,
                clips,
            });
            return;
        }
        if hidden && self.hidden_depth == 0 {
            // invisible, but it takes space and has boxes: paint into a scratch list so the
            // rects get recorded (a `.reveal { opacity: 0 }` element must intersect the
            // viewport for the page's IntersectionObserver to ever show it)
            self.hidden_depth += 1;
            let mut scratch = Vec::new();
            self.paint_now(&mut scratch, id, dx, dy, op, fixed, deferred);
            self.hidden_depth -= 1;
            return;
        }
        self.paint_now(out, id, dx, dy, op, fixed, deferred);
    }

    /// The open `overflow` clips that cut box `id` when it is painted later (deferred):
    /// all of them for a box in the flow (relative, sticky, a z-indexed flex item); for an
    /// absolute box only those of its containing block and above (an `overflow: hidden`
    /// box that is not positioned does not clip an absolute descendant); none for fixed.
    fn clips_for(&self, id: BoxId) -> Vec<ClipEntry> {
        if self.clip_stack.is_empty() {
            return Vec::new();
        }
        let cx = self.cx;
        match cx.boxes[id].style.position {
            Position::Fixed => Vec::new(),
            Position::Absolute => {
                // the containing block (the nearest positioned ancestor box, or the root)
                // and everything above it
                let mut chain: Vec<BoxId> = Vec::new();
                let mut p = cx.boxes[id].parent;
                let mut found = false;
                let mut guard = 0;
                while p < cx.boxes.len() && guard < 10_000 {
                    guard += 1;
                    let up = cx.boxes[p].parent;
                    if !found && (cx.boxes[p].style.is_positioned() || up >= cx.boxes.len() || up == p) {
                        found = true;
                    }
                    if found {
                        chain.push(p);
                    }
                    if up == p {
                        break;
                    }
                    p = up;
                }
                self.clip_stack.iter().filter(|c| chain.contains(&c.4)).copied().collect()
            }
            _ => self.clip_stack.clone(),
        }
    }

    /// Paints with the clips of a deferred box open again: `f` runs between their
    /// PushClip / PopClip items and sees them as its clip stack.
    fn with_clips(&mut self, out: &mut Vec<Item>, clips: &[ClipEntry], f: impl FnOnce(&mut Self, &mut Vec<Item>)) {
        let saved = core::mem::replace(&mut self.clip_stack, clips.to_vec());
        for c in clips {
            out.push(Item::PushClip { x: c.0, y: c.1, w: c.2, h: c.3 });
        }
        f(self, out);
        for _ in clips {
            out.push(Item::PopClip);
        }
        self.clip_stack = saved;
    }

    /// A deferred (positioned) box of an invisible subtree: record its rects, draw nothing.
    fn paint_hidden(&mut self, d: &Deferred, dx: f32, dy: f32, fixed: bool) {
        self.hidden_depth += 1;
        let mut scratch = Vec::new();
        let mut inner: Vec<Deferred> = Vec::new();
        self.paint_now(&mut scratch, d.id, dx, dy, d.opacity, fixed, &mut inner);
        self.flush_inner(&mut scratch, inner, fixed);
        self.hidden_depth -= 1;
    }

    /// A flex / grid item with a non-auto z-index (stacks like a positioned box).
    fn z_item(&self, id: BoxId) -> bool {
        let b = &self.cx.boxes[id];
        if b.style.z_index.is_none() || b.parent == id {
            return false;
        }
        let Some(p) = self.cx.boxes.get(b.parent) else { return false };
        matches!(p.style.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid)
    }

    fn painting_positioned(&self, _id: BoxId) -> bool {
        false
    }

    fn paint_now(&mut self, out: &mut Vec<Item>, id: BoxId, dx0: f32, dy0: f32, op0: f32, fixed: bool, deferred: &mut Vec<Deferred>) {
        let cx = self.cx;
        let b = &cx.boxes[id];
        let s = &b.style;
        let (rdx, rdy) = self.rel_offset(id);
        let (dx, dy) = (dx0 + rdx, dy0 + rdy);
        let op = if self.group_op.contains(&id) { op0 } else { op0 * s.opacity };
        let (x, y, w, h) = (b.x + dx, b.y + dy, b.w, b.h);
        let is_inline = matches!(b.kind, Kind::Inline | Kind::Text(_) | Kind::Break);
        // a layer (V5): the box and everything in it (a stacking context of its own) between LayerStart / LayerEnd
        if self.hidden_depth == 0 && !self.layering.contains(&id) && (!is_inline || b.atomic) && layers_on() {
            if let Some(mut lp) = layer_of(b, x, y, w, h) {
                lp.box_id = id as u32;
                if lp.opacity == 0 {
                    // a flat transform: its rects are recorded, nothing is drawn
                    self.hidden_depth += 1;
                    self.layering.push(id);
                    let mut scratch = Vec::new();
                    self.stacking(&mut scratch, id, dx0, dy0, op0, fixed);
                    self.layering.pop();
                    self.hidden_depth -= 1;
                    return;
                }
                self.paint_layer(out, id, lp, dx0, dy0, op0, fixed);
                return;
            }
        }
        // a mask (V4): the box and everything in it (positioned descendants too: a stacking context of its own) are
        // painted between MaskStart / MaskEnd, cut to the box
        if let Some(m) = s.mask.as_ref().filter(|m| m.on()) {
            if self.hidden_depth == 0 && !self.masking.contains(&id) && (!is_inline || b.atomic) && w >= 1.0 && h >= 1.0 && s.visible {
                let mask = Rc::new(self.mask_paint(b, x, y, w, h, m, op));
                out.push(Item::PushClip { x: ri(x), y: ri(y), w: ri(w), h: ri(h) });
                out.push(Item::MaskStart { x: ri(x), y: ri(y), w: ri(w), h: ri(h), mask });
                self.masking.push(id);
                self.stacking(out, id, dx0, dy0, op0, fixed);
                self.masking.pop();
                out.push(Item::MaskEnd);
                out.push(Item::PopClip);
                return;
            }
        }
        if !is_inline {
            self.push_rect(fixed, b.node, x, y, w, h);
            if s.visible && !matches!(b.kind, Kind::RowGroup | Kind::Row) || (s.visible && !s.bg_color.is_transparent()) {
                let boxed = !matches!(b.kind, Kind::RowGroup | Kind::Row);
                if boxed {
                    self.shadows(out, b, x, y, w, h, op, false);
                }
                if let Some((fill, stroke)) = native_frame(cx, b) {
                    // a control in the built-in look (V8): Chrome's 1 px rounded frame in the box's (UA) colours
                    // instead of its CSS background and 2 px border
                    if w >= 2.0 && h >= 2.0 {
                        let r = if fmin(w, h) >= 8.0 { 2 } else { 0 };
                        out.push(Item::Rect { x: ri(x), y: ri(y), w: ri(w), h: ri(h), color: with_opacity(fill, op), radius: r });
                        let c = with_opacity(stroke, op);
                        out.push(Item::Border { x: ri(x), y: ri(y), w: ri(w), h: ri(h), widths: [1; 4], colors: [c; 4], radius: r, radii: None, styles: [crate::css::style::BorderStyle::Solid as u8; 4] });
                    }
                    self.outline(out, b, x, y, w, h, op);
                } else {
                    self.background(out, b, x, y, w, h, op);
                    if boxed {
                        self.shadows(out, b, x, y, w, h, op, true);
                        self.border(out, b, x, y, w, h, op);
                        self.outline(out, b, x, y, w, h, op);
                    }
                }
                // column-rule lines between used columns
                if let (Some((n, cw, gap, ch)), Some((rw, rc))) = (b.cols, s.col_rule) {
                    let (cx0, cy0) = (b.content_x() + dx, b.content_y() + dy);
                    let col = with_opacity(rc.unwrap_or(s.color), op);
                    for c in 1..n {
                        let lx = cx0 + c as f32 * (cw + gap) - gap / 2.0 - rw / 2.0;
                        out.push(Item::Rect { x: ri(lx), y: ri(cy0), w: ri(fmax(rw, 1.0)), h: ri(ch), color: col, radius: 0 });
                    }
                }
            }
        }
        if let Kind::Replaced(rk) = b.kind {
            if !s.visible {
                return;
            }
            let (ix, iy) = (x + b.border[3] + b.padding[3], y + b.border[0] + b.padding[0]);
            let (iw, ih) = (b.content_w(), b.content_h());
            match rk {
                ReplacedKind::Image => {
                    if let Some(u) = &b.src {
                        use crate::css::style::ObjectFit;
                        // Size only the painted pixels. The CSS box, hit target
                        // and following content stay put as the image arrives.
                        let (mut dw, mut dh) = (iw, ih);
                        if matches!(s.object_fit, ObjectFit::Contain | ObjectFit::ScaleDown) {
                            if let Some((nw, nh)) = cx.images.natural_size(u).filter(|&(a,b)| a > 0 && b > 0) {
                                let scale = fmin(iw / nw as f32, ih / nh as f32);
                                let scale = if s.object_fit == ObjectFit::ScaleDown { fmin(1.0, scale) } else { scale };
                                dw = nw as f32 * scale;
                                dh = nh as f32 * scale;
                            }
                        }
                        let radius = ri(fmin(s.radius[0].resolve(w).unwrap_or(0.0), fmin(dw, dh) / 2.0));
                        out.push(Item::Image {
                            x: ri(ix + (iw - dw) * 0.5), y: ri(iy + (ih - dh) * 0.5),
                            w: ri(dw), h: ri(dh), url: u.clone(), radius, cover: s.object_fit == ObjectFit::Cover,
                        });
                    }
                }
                ReplacedKind::Svg => {
                    // a photo that fills the drawing (round avatars): the photo itself
                    let photo = if iw >= 1.0 && ih >= 1.0 && b.node != NONE { super::build::svg_photo(cx.doc, b.node) } else { None };
                    if let Some((url, round)) = photo {
                        let radius = if round { ri(fmin(iw, ih) / 2.0) } else { 0 };
                        out.push(Item::Image { x: ri(ix), y: ri(iy), w: ri(iw), h: ri(ih), url, radius, cover: true });
                    } else if let Some(inner) = b.src.as_deref().filter(|_| iw >= 1.0 && ih >= 1.0 && b.node != NONE) {
                        // inline drawing: painted as a picture whose address is the markup itself
                        let url = svg_url(cx.doc, b, inner, iw, ih, op);
                        out.push(Item::Image { x: ri(ix), y: ri(iy), w: ri(iw), h: ri(ih), url, radius: 0, cover: false });
                    }
                }
                ReplacedKind::Hr => {}
                ReplacedKind::Frame => {
                    // video / audio / embedded page / canvas: "not supported yet" card
                    super::unsupported::paint(out, cx.doc, cx.measure, b, ix, iy, iw, ih, op);
                }
                _ => {
                    // (a field whose padding leaves less than one line: its text is centred on the content box and
                    // spills into the padding, like in browsers - the painter's baseline and clip do it, V8)
                    let look = Rc::new(widget_look(cx, b, rk, op));
                    out.push(Item::Widget { x: ri(ix), y: ri(iy), w: ri(iw), h: ri(ih), node: b.node, kind: rk, px: ri(s.font_size).max(1) as u16, color: with_opacity(s.color, op), bare: s.appearance_none, look });
                }
            }
            return;
        }
        let clip = !is_inline && cx.clips_overflow(id);
        let mut rounded_clip = false;
        // the box's own offsets, before its scroll position moves what is inside
        let (own_dx, own_dy) = (dx, dy);
        let (mut dx, mut dy) = (dx, dy);
        if clip {
            let (px, py) = (x + b.border[3], y + b.border[0]);
            let (pw, ph) = (fmax(0.0, w - b.border[1] - b.border[3]), fmax(0.0, h - b.border[0] - b.border[2]));
            let (sx, sy) = self.scroll_of(id, px, py, pw, ph, op, fixed);
            out.push(Item::PushClip { x: ri(px), y: ri(py), w: ri(pw), h: ri(ph) });
            self.clip_stack.push((ri(px), ri(py), ri(pw), ri(ph), id, sx, sy));
            dx -= sx;
            dy -= sy;
            // rounded corners (V6): the content is cut to the padding box's rounded shape (pictures in cards)
            let inner = inner_corners(&corners(s, w, h), b.border);
            if inner.iter().any(|&(a, b2)| a >= 0.5 && b2 >= 0.5) && pw >= 1.0 && ph >= 1.0 && self.hidden_depth == 0 {
                let area = (ri(px), ri(py), ri(pw), ri(ph));
                out.push(Item::MaskStart { x: area.0, y: area.1, w: area.2, h: area.3, mask: Rc::new(MaskPaint::shape(area, int_corners(&inner), None)) });
                rounded_clip = true;
            }
        }
        if s.display == Display::ListItem {
            self.marker(out, id, own_dx, own_dy, op);
        }
        if b.inline_ctx {
            let mut oof = Vec::new();
            self.inline_oof(id, &mut oof);
            for f in &oof {
                self.paint_box(out, *f, dx, dy, op, fixed, deferred);
            }
            self.lines(out, id, dx, dy, op, fixed, deferred);
        } else {
            let kids = b.children.clone();
            // floats paint after in-flow block backgrounds of siblings
            for &k in &kids {
                if !cx.boxes[k].is_float() {
                    self.paint_box(out, k, dx, dy, op, fixed, deferred);
                }
            }
            for &k in &kids {
                if cx.boxes[k].is_float() {
                    self.paint_box(out, k, dx, dy, op, fixed, deferred);
                }
            }
        }
        if clip {
            if rounded_clip {
                out.push(Item::MaskEnd);
            }
            out.push(Item::PopClip);
            self.clip_stack.pop();
        }
    }

    /// Paints `root` as a stacking context: normal flow, then positioned
    /// descendants sorted by z-index (negative ones underneath).
    fn stacking(&mut self, out: &mut Vec<Item>, root: BoxId, dx: f32, dy: f32, op: f32, fixed: bool) {
        let mut deferred: Vec<Deferred> = Vec::new();
        let start = out.len();
        self.paint_now(out, root, dx, dy, op, fixed, &mut deferred);
        let bg_end = start + self.leading_bg_items(out, start);
        deferred.sort_by(|a, b| a.z.cmp(&b.z).then(a.order.cmp(&b.order)));
        let mut negative: Vec<Item> = Vec::new();
        let mut i = 0;
        while i < deferred.len() {
            let d = deferred[i].clone();
            i += 1;
            let cx = self.cx;
            let s = cx.boxes[d.id].style.clone();
            let is_fixed = d.fixed;
            let (bx, by) = if s.position == Position::Fixed { (0.0, 0.0) } else { (d.dx, d.dy) };
            let forms_context = s.z_index.is_some() || s.position == Position::Fixed;
            if d.hidden {
                self.paint_hidden(&d, bx, by, is_fixed || fixed);
                continue;
            }
            // page content painted after this box: later in this context, or after this
            // context in the ones around it
            let later = self.later_outer || deferred[i..].iter().any(|e| !e.fixed && !e.hidden);
            if is_fixed && !fixed && !self.pinning && later && (self.pin_mode || self.pin_big(&d)) {
                // page content paints over it: keep it in the page's list (paint order) and
                // draw it without the scroll
                self.pin_mode = true;
                let target: &mut Vec<Item> = if d.z < 0 { &mut negative } else { out };
                target.push(Item::PinStart);
                self.pins += 1;
                self.pinning = true;
                let saved = core::mem::take(&mut self.clip_stack);
                if forms_context {
                    self.stacking(target, d.id, bx, by, d.opacity, true);
                } else {
                    let mut inner: Vec<Deferred> = Vec::new();
                    self.paint_now(target, d.id, bx, by, d.opacity, true, &mut inner);
                    self.flush_inner(target, inner, true);
                }
                self.clip_stack = saved;
                self.pinning = false;
                target.push(Item::PinEnd);
                continue;
            }
            if is_fixed && !fixed {
                let mut tmp = core::mem::take(&mut self.fixed);
                let saved = core::mem::take(&mut self.clip_stack);
                if forms_context {
                    self.stacking(&mut tmp, d.id, bx, by, d.opacity, true);
                } else {
                    let mut inner: Vec<Deferred> = Vec::new();
                    self.paint_now(&mut tmp, d.id, bx, by, d.opacity, true, &mut inner);
                    self.flush_inner(&mut tmp, inner, true);
                }
                self.clip_stack = saved;
                self.fixed = tmp;
                continue;
            }
            let target: &mut Vec<Item> = if d.z < 0 { &mut negative } else { out };
            if forms_context {
                let saved = self.later_outer;
                self.later_outer = later;
                self.with_clips(target, &d.clips, |p, t| p.stacking(t, d.id, bx, by, d.opacity, is_fixed || fixed));
                self.later_outer = saved;
            } else {
                // z-index:auto: no stacking context of its own - its positioned descendants
                // belong to THIS context and sort by their own z-index (bing's search box,
                // z-index 3, sat under a z-index 2 cover that lived in a later wrapper div)
                let mut inner: Vec<Deferred> = Vec::new();
                self.with_clips(target, &d.clips, |p, t| p.paint_now(t, d.id, bx, by, d.opacity, is_fixed || fixed, &mut inner));
                if !inner.is_empty() {
                    // same z as the parent: right after it (tree order), like before
                    for x in &mut inner {
                        x.order = d.order;
                    }
                    let mut rest: Vec<Deferred> = inner;
                    rest.extend(deferred.drain(i..));
                    rest.sort_by(|a, b| a.z.cmp(&b.z).then(a.order.cmp(&b.order)));
                    deferred.extend(rest);
                }
            }
        }
        if !negative.is_empty() {
            let tail: Vec<Item> = out.split_off(bg_end.min(out.len()));
            out.extend(negative);
            out.extend(tail);
        }
    }

    /// A big fixed box (half the viewport or more: a page frozen under a dialog, a
    /// full-screen backdrop): when page content is painted after it (in its own stacking
    /// context or in one around it: Facebook freezes the page in a fixed box under a
    /// z-index 0 parent and puts its dialog in a later z-index 3 layer) it goes UNDER that
    /// content. Small fixed bars stay on the fixed layer (fast scrolling) until the first
    /// big box is pinned (`pin_mode`).
    fn pin_big(&self, d: &Deferred) -> bool {
        let b = &self.cx.boxes[d.id];
        let vp = self.cx.vw * self.cx.vh;
        vp > 0.0 && b.w * b.h >= vp * 0.5
    }

    /// Positioned descendants of a z-index:auto positioned box join its
    /// parent's stacking context; approximated by painting them right after.
    fn flush_inner(&mut self, out: &mut Vec<Item>, mut inner: Vec<Deferred>, fixed: bool) {
        inner.sort_by(|a, b| a.z.cmp(&b.z).then(a.order.cmp(&b.order)));
        for d in inner {
            let s = self.cx.boxes[d.id].style.clone();
            if d.hidden {
                let (bx, by) = if s.position == Position::Fixed { (0.0, 0.0) } else { (d.dx, d.dy) };
                self.paint_hidden(&d, bx, by, fixed || s.position == Position::Fixed);
                continue;
            }
            if s.position == Position::Fixed && !fixed {
                let mut tmp = core::mem::take(&mut self.fixed);
                let saved = core::mem::take(&mut self.clip_stack);
                self.stacking(&mut tmp, d.id, 0.0, 0.0, d.opacity, true);
                self.clip_stack = saved;
                self.fixed = tmp;
                continue;
            }
            if s.z_index.is_some() {
                self.with_clips(out, &d.clips, |p, t| p.stacking(t, d.id, d.dx, d.dy, d.opacity, fixed));
            } else {
                let mut more = Vec::new();
                self.with_clips(out, &d.clips, |p, t| p.paint_now(t, d.id, d.dx, d.dy, d.opacity, fixed, &mut more));
                self.flush_inner(out, more, fixed);
            }
        }
    }

    fn leading_bg_items(&self, out: &[Item], start: usize) -> usize {
        let mut n = 0;
        let mut extra = 0;
        for it in &out[start..] {
            match it {
                // shadows come with the box's own background, on top of the three it can have
                Item::Shadow { .. } => {
                    n += 1;
                    extra += 1;
                }
                Item::Rect { .. } | Item::Gradient { .. } | Item::Grad { .. } | Item::Border { .. } | Item::BgImage { .. } => n += 1,
                _ => break,
            }
            if n - extra >= 3 || extra >= 12 {
                break;
            }
        }
        n
    }
}

fn cx_root(cx: &LayoutCtx) -> BoxId {
    let _ = cx;
    0
}

pub fn build_display_list(cx: &LayoutCtx, root: BoxId) -> (DisplayList, Vec<(NodeId, f32, f32, f32, f32)>) {
    let mut p = Painter {
        cx,
        rects: Vec::new(),
        fixed_rects: Vec::new(),
        pinning: false,
        pins: 0,
        later_outer: false,
        pin_mode: false,
        pinned_rects: Vec::new(),
        pinned_rect_clip: Vec::new(),
        rect_seq: Vec::new(),
        pinned_rect_seq: Vec::new(),
        seq: 0,
        order: 0,
        fixed: Vec::new(),
        hidden_depth: 0,
        clip_stack: Vec::new(),
        rect_clip: Vec::new(),
        fixed_rect_clip: Vec::new(),
        clips: Vec::new(),
        scrollers: Vec::new(),
        bars: Vec::new(),
        masking: Vec::new(),
        layering: Vec::new(),
        group_op: Vec::new(),
    };
    let mut items = Vec::new();
    p.stacking(&mut items, root, 0.0, 0.0, 1.0, false);
    let mut fixed = core::mem::take(&mut p.fixed);
    // scrollbar thumbs last: over the content of their box, cut by the boxes around it
    for (is_fixed, clips, bar) in core::mem::take(&mut p.bars) {
        let target = if is_fixed { &mut fixed } else { &mut items };
        p.with_clips(target, &clips, |_, t| t.push(bar));
    }
    let fixed_rects = core::mem::take(&mut p.fixed_rects);
    (
        DisplayList {
            items,
            fixed,
            fixed_rects,
            pinned_rects: p.pinned_rects,
            pinned_rect_clip: p.pinned_rect_clip,
            rect_seq: p.rect_seq,
            pinned_rect_seq: p.pinned_rect_seq,
            pins: p.pins,
            rect_clip: p.rect_clip,
            fixed_rect_clip: p.fixed_rect_clip,
            clips: p.clips,
            scrollers: p.scrollers,
            serial: LIST_SERIAL.fetch_add(1, core::sync::atomic::Ordering::Relaxed),
        },
        p.rects,
    )
}

/// Canvas color: the root's background, else body's, else white.
pub fn canvas_background(cx: &LayoutCtx, root: BoxId) -> Color {
    let r = &cx.boxes[root];
    if !r.style.bg_color.is_transparent() {
        return r.style.bg_color;
    }
    for &k in &r.children {
        let b = &cx.boxes[k];
        if b.node != NONE && cx.doc.is_tag(b.node, "body") && !b.style.bg_color.is_transparent() {
            return b.style.bg_color;
        }
    }
    Color::WHITE
}
