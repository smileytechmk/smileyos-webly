//! Computed styles and the cascade.

use super::selectors::{self, PseudoEl, State};
use super::tokenizer::Tok;
use super::values::*;
use super::{Decl, MediaEnv, Origin, RuleIndex};
use crate::dom::{AttrChange, Document, NodeId, NONE};
use alloc::collections::BTreeMap;
use alloc::sync::Arc as Rc;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::borrow::Cow;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Display {
    None,
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    ListItem,
    Table,
    InlineTable,
    TableRow,
    TableCell,
    TableRowGroup,
    TableHeaderGroup,
    TableFooterGroup,
    TableColumn,
    TableColumnGroup,
    TableCaption,
    Contents,
    FlowRoot,
}

impl Display {
    pub fn is_inline_level(self) -> bool {
        matches!(self, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable)
    }

    pub fn blockified(self) -> Display {
        match self {
            Display::Inline | Display::InlineBlock | Display::TableRow | Display::TableCell | Display::TableRowGroup
            | Display::TableHeaderGroup | Display::TableFooterGroup | Display::TableColumn | Display::TableColumnGroup
            | Display::TableCaption => Display::Block,
            Display::InlineFlex => Display::Flex,
            Display::InlineGrid => Display::Grid,
            Display::InlineTable => Display::Table,
            d => d,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Position {
    Static,
    Relative,
    Absolute,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Float {
    None,
    Left,
    Right,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Clear {
    None,
    Left,
    Right,
    Both,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Overflow {
    Visible,
    Hidden,
    Scroll,
    Auto,
    Clip,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TextAlign {
    Left,
    Right,
    Center,
    Justify,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum WhiteSpace {
    Normal,
    Pre,
    NoWrap,
    PreWrap,
    PreLine,
}

impl WhiteSpace {
    pub fn preserves_spaces(self) -> bool {
        matches!(self, WhiteSpace::Pre | WhiteSpace::PreWrap)
    }
    pub fn preserves_newlines(self) -> bool {
        matches!(self, WhiteSpace::Pre | WhiteSpace::PreWrap | WhiteSpace::PreLine)
    }
    pub fn wraps(self) -> bool {
        !matches!(self, WhiteSpace::Pre | WhiteSpace::NoWrap)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FlexDir {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

impl FlexDir {
    pub fn is_row(self) -> bool {
        matches!(self, FlexDir::Row | FlexDir::RowReverse)
    }
    pub fn is_reverse(self) -> bool {
        matches!(self, FlexDir::RowReverse | FlexDir::ColumnReverse)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Justify {
    Start,
    End,
    Center,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
    Stretch,
    Normal,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Align {
    Auto,
    Normal,
    Stretch,
    Start,
    End,
    Center,
    Baseline,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum ListStyle {
    None,
    Disc,
    Circle,
    Square,
    Decimal,
    DecimalLeadingZero,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
    /// V7
    LowerGreek,
    Armenian,
    Georgian,
    CjkDecimal,
    /// `list-style-type: "string"` / a marker string: shown as it is
    DisclosureOpen,
    DisclosureClosed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum VAlign {
    Baseline,
    Top,
    Middle,
    Bottom,
    TextTop,
    TextBottom,
    Sub,
    Super,
    Len(f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TextTransform {
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BorderStyle {
    None,
    Hidden,
    Solid,
    Dashed,
    Dotted,
    Double,
    Groove,
    Ridge,
    Inset,
    Outset,
}

impl BorderStyle {
    pub fn visible(self) -> bool {
        !matches!(self, BorderStyle::None | BorderStyle::Hidden)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum LineHeight {
    Normal,
    Factor(f32),
    Px(f32),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum BgSize {
    Auto,
    Cover,
    Contain,
    Len(Len, Len),
}

/// The image of a mask layer.
#[derive(Clone, Debug, PartialEq)]
pub enum MaskImage {
    None,
    Url(String),
    Grad(Rc<Gradient>),
}

/// A `filter` / `backdrop-filter` function (web-render V5): amounts as fractions (1 = 100 %), angles in degrees,
/// lengths in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Filter {
    Blur(f32),
    Brightness(f32),
    Contrast(f32),
    Grayscale(f32),
    Invert(f32),
    Opacity(f32),
    Saturate(f32),
    Sepia(f32),
    HueRotate(f32),
    /// None = the text colour
    DropShadow { dx: f32, dy: f32, blur: f32, color: Option<Color> },
}

/// A `transform` function (V5): lengths px + % of the box, angles in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TransformFn {
    Translate(Len, Len),
    Scale(f32, f32),
    Rotate(f32),
    Skew(f32, f32),
    Matrix([f32; 6]),
}

/// A radius of a `circle()` / `ellipse()` clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ShapeRadius {
    Len(Len),
    ClosestSide,
    FarthestSide,
}

/// `clip-path` basic shapes (V5), against the border box.
#[derive(Clone, Debug, PartialEq)]
pub enum ClipPath {
    /// top, right, bottom, left; one radius per corner (top-left first)
    Inset([Len; 4], [Len; 4]),
    Circle(ShapeRadius, (Len, Len)),
    Ellipse(ShapeRadius, ShapeRadius, (Len, Len)),
    /// points; `evenodd`
    Polygon(Vec<(Len, Len)>, bool),
}

/// The effects that make a box a layer of its own (V5): none is inherited.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Effects {
    pub filters: Vec<Filter>,
    pub backdrop: Vec<Filter>,
    /// `mix-blend-mode`: 0 normal, 1 multiply, 2 screen, 3 overlay, 4 darken, 5 lighten, 6 color-dodge, 7 color-burn,
    /// 8 hard-light, 9 soft-light, 10 difference, 11 exclusion, 12 hue, 13 saturation, 14 color, 15 luminosity,
    /// 16 plus-lighter
    pub blend: u8,
    /// the `transform` functions when one of them is not a translation (translations alone stay in
    /// `ComputedStyle::translate`)
    pub transform: Vec<TransformFn>,
    /// the `translate` / `rotate` / `scale` properties (CSS Transforms 2)
    pub translate: Option<(Len, Len)>,
    pub rotate: f32,
    pub scale: Option<(f32, f32)>,
    /// `transform-origin` (None = the middle)
    pub origin: Option<(Len, Len)>,
    pub clip: Option<ClipPath>,
}

impl Effects {
    /// More than a translation: the box is drawn through a matrix.
    pub fn needs_matrix(&self) -> bool {
        !self.transform.is_empty() || self.rotate != 0.0 || self.scale.is_some()
    }

    fn is_empty(&self) -> bool {
        *self == Effects::default()
    }
}

fn blend_mode(k: &str) -> Option<u8> {
    Some(match k {
        "normal" => 0,
        "multiply" => 1,
        "screen" => 2,
        "overlay" => 3,
        "darken" => 4,
        "lighten" => 5,
        "color-dodge" => 6,
        "color-burn" => 7,
        "hard-light" => 8,
        "soft-light" => 9,
        "difference" => 10,
        "exclusion" => 11,
        "hue" => 12,
        "saturation" => 13,
        "color" => 14,
        "luminosity" => 15,
        "plus-lighter" => 16,
        _ => return None,
    })
}

/// A number or percentage (`1.5`, `150%`) as a fraction.
fn amount(t: &[Tok]) -> Option<f32> {
    match strip(t) {
        [Tok::Percentage(p)] => Some(*p / 100.0),
        _ => parse_number(t),
    }
}

/// The arguments of a function whose name token is `t[0]`, split on commas, or on spaces when there are none.
fn fn_args(t: &[Tok]) -> Vec<&[Tok]> {
    let end = func_end(t).unwrap_or(t.len());
    let inner = strip(&t[1.min(end)..end]);
    if inner.is_empty() {
        return Vec::new();
    }
    let list = comma_list(inner);
    if list.len() > 1 {
        list
    } else {
        components(inner).into_iter().collect()
    }
}

fn parse_filters(value: &[Tok], current: Color, c: &Ctx) -> Option<Vec<Filter>> {
    if matches!(ident_lower(value).as_deref(), Some("none")) {
        return Some(Vec::new());
    }
    let mut out = Vec::new();
    for comp in components(value) {
        let Some(Tok::Function(f)) = comp.first() else { return None };
        let name = f.to_ascii_lowercase();
        let args = fn_args(comp);
        let a0 = args.first().copied();
        let amt = |d: f32| a0.map(amount).unwrap_or(Some(d));
        let f = match name.as_str() {
            "blur" => Filter::Blur(match a0 {
                None => 0.0,
                Some(a) => match parse_len(a, c, false)? {
                    Len::Val(px, _) => px.clamp(0.0, 500.0),
                    _ => return None,
                },
            }),
            "brightness" => Filter::Brightness(amt(1.0)?.max(0.0)),
            "contrast" => Filter::Contrast(amt(1.0)?.max(0.0)),
            "grayscale" => Filter::Grayscale(amt(1.0)?.clamp(0.0, 1.0)),
            "invert" => Filter::Invert(amt(1.0)?.clamp(0.0, 1.0)),
            "opacity" => Filter::Opacity(amt(1.0)?.clamp(0.0, 1.0)),
            "saturate" => Filter::Saturate(amt(1.0)?.max(0.0)),
            "sepia" => Filter::Sepia(amt(1.0)?.clamp(0.0, 1.0)),
            "hue-rotate" => Filter::HueRotate(match a0 {
                None => 0.0,
                Some(a) => angle_deg(strip(a).first()?)?,
            }),
            "drop-shadow" => {
                let inner = strip(&comp[1..func_end(comp).unwrap_or(comp.len())]);
                let sh = parse_shadows(inner, current, c, false)?;
                let sh = sh.first()?;
                Filter::DropShadow { dx: sh.dx, dy: sh.dy, blur: sh.blur, color: sh.color }
            }
            // url(#svg-filter): not drawn
            _ => continue,
        };
        out.push(f);
        if out.len() >= 8 {
            break;
        }
    }
    Some(out)
}

fn parse_transform_fns(value: &[Tok], c: &Ctx) -> Option<Vec<TransformFn>> {
    if matches!(ident_lower(value).as_deref(), Some("none")) {
        return Some(Vec::new());
    }
    let len = |t: &[Tok]| match parse_len(t, c, true) {
        Some(l @ Len::Val(..)) => Some(l),
        _ => None,
    };
    let ang = |t: &[Tok]| angle_deg(strip(t).first()?);
    let mut out = Vec::new();
    for comp in components(value) {
        let Some(Tok::Function(f)) = comp.first() else { return None };
        let name = f.to_ascii_lowercase();
        let a = fn_args(comp);
        let n = |i: usize| a.get(i).and_then(|t| parse_number(t));
        let f = match name.as_str() {
            "translate" => TransformFn::Translate(len(a.first()?)?, a.get(1).map(|t| len(t)).unwrap_or(Some(Len::ZERO))?),
            "translatex" => TransformFn::Translate(len(a.first()?)?, Len::ZERO),
            "translatey" => TransformFn::Translate(Len::ZERO, len(a.first()?)?),
            "translate3d" => TransformFn::Translate(len(a.first()?)?, len(a.get(1)?)?),
            "translatez" | "perspective" => continue,
            "scale" => {
                let x = n(0)?;
                TransformFn::Scale(x, n(1).unwrap_or(x))
            }
            "scale3d" => TransformFn::Scale(n(0)?, n(1)?),
            "scalex" => TransformFn::Scale(n(0)?, 1.0),
            "scaley" => TransformFn::Scale(1.0, n(0)?),
            "scalez" => continue,
            "rotate" | "rotatez" => TransformFn::Rotate(ang(a.first()?)?),
            // seen straight on, a turn about x or y only squeezes the other axis
            "rotatex" => TransformFn::Scale(1.0, libm::cosf(ang(a.first()?)? * core::f32::consts::PI / 180.0)),
            "rotatey" => TransformFn::Scale(libm::cosf(ang(a.first()?)? * core::f32::consts::PI / 180.0), 1.0),
            "rotate3d" => {
                let (x, y, z, d) = (n(0)?, n(1)?, n(2)?, ang(a.get(3)?)?);
                if x == 0.0 && y == 0.0 && z != 0.0 {
                    TransformFn::Rotate(if z < 0.0 { -d } else { d })
                } else {
                    continue;
                }
            }
            "skew" => TransformFn::Skew(ang(a.first()?)?, a.get(1).map(|t| ang(t)).unwrap_or(Some(0.0))?),
            "skewx" => TransformFn::Skew(ang(a.first()?)?, 0.0),
            "skewy" => TransformFn::Skew(0.0, ang(a.first()?)?),
            "matrix" => TransformFn::Matrix([n(0)?, n(1)?, n(2)?, n(3)?, n(4)?, n(5)?]),
            "matrix3d" => {
                if a.len() != 16 {
                    return None;
                }
                TransformFn::Matrix([n(0)?, n(1)?, n(4)?, n(5)?, n(12)?, n(13)?])
            }
            _ => return None,
        };
        out.push(f);
    }
    Some(out)
}

fn shape_radius(t: &[Tok], c: &Ctx) -> Option<ShapeRadius> {
    match ident_lower(t).as_deref() {
        Some("closest-side") => Some(ShapeRadius::ClosestSide),
        Some("farthest-side") => Some(ShapeRadius::FarthestSide),
        Some(_) => None,
        None => match parse_len(t, c, false)? {
            l @ Len::Val(..) => Some(ShapeRadius::Len(l)),
            _ => None,
        },
    }
}

fn parse_clip_path(value: &[Tok], c: &Ctx) -> Option<Option<ClipPath>> {
    if matches!(ident_lower(value).as_deref(), Some("none")) {
        return Some(None);
    }
    let comps = components(value);
    // a geometry box alone (border-box ...) or url(#..): nothing to cut
    let Some(f) = comps.iter().find(|t| matches!(t.first(), Some(Tok::Function(_)))) else { return Some(None) };
    let Some(Tok::Function(name)) = f.first() else { return Some(None) };
    let end = func_end(f).unwrap_or(f.len());
    let inner = strip(&f[1..end]);
    let parts: Vec<&[Tok]> = components(inner).into_iter().collect();
    let len = |t: &[Tok]| match parse_len(t, c, true) {
        Some(l @ Len::Val(..)) => Some(l),
        _ => None,
    };
    Some(Some(match name.to_ascii_lowercase().as_str() {
        "inset" => {
            let r = parts.iter().position(|p| matches!(ident_lower(p).as_deref(), Some("round")));
            let sides: Vec<Len> = parts[..r.unwrap_or(parts.len())].iter().map(|p| len(p)).collect::<Option<Vec<_>>>()?;
            let sides = four(&sides)?;
            let mut radius = [Len::ZERO; 4];
            if let Some(r) = r {
                let rs: Vec<Len> = parts[r + 1..].iter().take_while(|p| !matches!(strip(p), [Tok::Delim('/')])).map(|p| len(p)).collect::<Option<Vec<_>>>()?;
                radius = four(&rs)?;
            }
            ClipPath::Inset(sides, radius)
        }
        "circle" | "ellipse" => {
            let at = parts.iter().position(|p| matches!(ident_lower(p).as_deref(), Some("at")));
            let radii: Vec<ShapeRadius> = parts[..at.unwrap_or(parts.len())].iter().map(|p| shape_radius(p, c)).collect::<Option<Vec<_>>>()?;
            let pos = match at {
                Some(i) => parse_position(&parts[i + 1..], c),
                None => (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5)),
            };
            if name.eq_ignore_ascii_case("circle") {
                ClipPath::Circle(radii.first().copied().unwrap_or(ShapeRadius::ClosestSide), pos)
            } else {
                let rx = radii.first().copied().unwrap_or(ShapeRadius::ClosestSide);
                ClipPath::Ellipse(rx, radii.get(1).copied().unwrap_or(rx), pos)
            }
        }
        "polygon" => {
            let mut pts = Vec::new();
            let mut evenodd = false;
            for (i, pt) in comma_list(inner).into_iter().enumerate() {
                if i == 0 {
                    match ident_lower(pt).as_deref() {
                        Some("evenodd") => {
                            evenodd = true;
                            continue;
                        }
                        Some("nonzero") => continue,
                        _ => {}
                    }
                }
                let xy: Vec<&[Tok]> = components(pt).into_iter().collect();
                if xy.len() < 2 {
                    return None;
                }
                pts.push((len(xy[0])?, len(xy[1])?));
                if pts.len() > 256 {
                    break;
                }
            }
            if pts.len() < 3 {
                return None;
            }
            ClipPath::Polygon(pts, evenodd)
        }
        // path() / url(): not drawn
        _ => return Some(None),
    }))
}

/// `mask` (web-render V4): each property is a list per layer (first = on top), shorter lists repeat, like the
/// `background-*` lists of CSS.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Mask {
    pub images: Vec<MaskImage>,
    pub sizes: Vec<BgSize>,
    pub positions: Vec<(Len, Len)>,
    /// tiles along x, along y
    pub repeats: Vec<(bool, bool)>,
    /// `mask-origin`: 0 border-box, 1 padding-box, 2 content-box
    pub origins: Vec<u8>,
    /// `mask-clip`: 0 border-box, 1 padding-box, 2 content-box, 3 no-clip
    pub clips: Vec<u8>,
    /// `mask-composite` with the layers under it: 0 add, 1 subtract, 2 intersect, 3 exclude
    pub ops: Vec<u8>,
    /// `mask-mode: luminance` (the light parts show; default: the alpha)
    pub luminance: Vec<bool>,
}

/// One mask layer as it is drawn (`Mask::layer`).
#[derive(Clone, Debug, PartialEq)]
pub struct MaskLayer {
    pub image: MaskImage,
    pub size: BgSize,
    pub pos: (Len, Len),
    pub repeat: (bool, bool),
    pub origin: u8,
    pub clip: u8,
    pub op: u8,
    pub luminance: bool,
}

impl Mask {
    /// A layer has an image: the box is masked.
    pub fn on(&self) -> bool {
        self.images.iter().any(|i| !matches!(i, MaskImage::None))
    }

    pub fn layers(&self) -> Vec<MaskLayer> {
        fn at<T: Clone>(v: &[T], i: usize, d: T) -> T {
            if v.is_empty() { d } else { v[i % v.len()].clone() }
        }
        (0..self.images.len())
            .map(|i| MaskLayer {
                image: self.images[i].clone(),
                size: at(&self.sizes, i, BgSize::Auto),
                pos: at(&self.positions, i, (Len::ZERO, Len::ZERO)),
                repeat: at(&self.repeats, i, (true, true)),
                origin: at(&self.origins, i, 0),
                clip: at(&self.clips, i, 0),
                op: at(&self.ops, i, 0),
                luminance: at(&self.luminance, i, false),
            })
            .collect()
    }
}

fn mask_box(k: &str, clip: bool) -> Option<u8> {
    Some(match k {
        "border-box" | "fill-box" | "stroke-box" | "view-box" | "border" => 0,
        "padding-box" | "padding" => 1,
        "content-box" | "content" => 2,
        "no-clip" if clip => 3,
        _ => return None,
    })
}

fn mask_op(k: &str) -> Option<u8> {
    Some(match k {
        "add" | "source-over" => 0,
        "subtract" | "source-out" => 1,
        "intersect" | "source-in" => 2,
        "exclude" | "xor" => 3,
        _ => return None,
    })
}

fn mask_repeat(k: &str) -> Option<(bool, bool)> {
    Some(match k {
        "repeat" | "space" | "round" => (true, true),
        "no-repeat" => (false, false),
        "repeat-x" => (true, false),
        "repeat-y" => (false, true),
        _ => return None,
    })
}

fn edge_pos(t: &[Tok]) -> Option<Len> {
    match &*ident_lower(t)? {
        "left" | "top" => Some(Len::ZERO),
        "center" => Some(Len::Val(0.0, 0.5)),
        "right" | "bottom" => Some(Len::Val(0.0, 1.0)),
        _ => None,
    }
}

/// `background-size` / `mask-size` of one layer.
fn size_of_layer(t: &[Tok], c: &Ctx) -> Option<BgSize> {
    match ident_lower(t).as_deref() {
        Some("cover") => return Some(BgSize::Cover),
        Some("contain") => return Some(BgSize::Contain),
        Some("auto") => return Some(BgSize::Auto),
        _ => {}
    }
    let comps = components(t);
    let one = |x: &[Tok]| -> Option<Len> {
        if ident_lower(x).as_deref() == Some("auto") {
            Some(Len::Auto)
        } else {
            parse_len(x, c, false)
        }
    };
    let a = one(comps.first()?)?;
    let b = match comps.get(1) {
        Some(x) => one(x)?,
        None => Len::Auto,
    };
    Some(BgSize::Len(a, b))
}

/// `mask-position` of one layer (one or two values: x, y; a single y keyword goes to y).
fn pos_of_layer(t: &[Tok], c: &Ctx) -> Option<(Len, Len)> {
    let comps = components(t);
    let first = comps.first()?;
    let a = edge_pos(first).or_else(|| parse_len(first, c, true))?;
    let b = match comps.get(1) {
        Some(x) => edge_pos(x).or_else(|| parse_len(x, c, true))?,
        None => Len::Val(0.0, 0.5),
    };
    // `top` / `bottom` first: the y value
    match ident_lower(first).as_deref() {
        Some("top") | Some("bottom") if comps.len() == 1 => Some((Len::Val(0.0, 0.5), a)),
        Some("top") | Some("bottom") => Some((b, a)),
        _ => Some((a, b)),
    }
}

impl ComputedStyle {
    /// The `mask*` properties (V4). False = not a value of the property.
    fn apply_mask(&mut self, name: &str, value: &[Tok], c: &Ctx) -> bool {
        let name = name.strip_prefix("-webkit-").unwrap_or(name);
        let layers = comma_list(value);
        let mut m = self.mask.as_deref().cloned().unwrap_or_default();
        let kw = |l: &[Tok]| ident_lower(strip(l)).map(|k| k.into_owned()).unwrap_or_default();
        match name {
            "mask-image" => {
                let mut v = Vec::new();
                for l in &layers {
                    let l = strip(l);
                    if kw(l) == "none" {
                        v.push(MaskImage::None);
                    } else if let Some(u) = url_of(l) {
                        v.push(MaskImage::Url(u));
                    } else if let Some(g) = gradient_full(l, self.color, c) {
                        v.push(MaskImage::Grad(Rc::new(g)));
                    } else {
                        return false;
                    }
                }
                m.images = v;
            }
            "mask-size" => m.sizes = match layers.iter().map(|l| size_of_layer(strip(l), c)).collect::<Option<Vec<_>>>() {
                Some(v) => v,
                None => return false,
            },
            "mask-position" => m.positions = match layers.iter().map(|l| pos_of_layer(strip(l), c)).collect::<Option<Vec<_>>>() {
                Some(v) => v,
                None => return false,
            },
            "mask-repeat" => {
                let mut v = Vec::new();
                for l in &layers {
                    let comps = components(strip(l));
                    let a = comps.first().and_then(|x| ident_lower(x)).and_then(|k| mask_repeat(&k));
                    let r = match (a, comps.get(1).and_then(|x| ident_lower(x))) {
                        (Some(r), None) => r,
                        (Some(_), Some(k2)) => {
                            // two values: x then y
                            let x = comps.first().and_then(|x| ident_lower(x)).map(|k| k != "no-repeat").unwrap_or(true);
                            (x, k2 != "no-repeat")
                        }
                        _ => return false,
                    };
                    v.push(r);
                }
                m.repeats = v;
            }
            "mask-origin" | "mask-clip" => {
                let clip = name == "mask-clip";
                let v: Option<Vec<u8>> = layers.iter().map(|l| mask_box(&kw(l), clip)).collect();
                let Some(v) = v else { return false };
                if clip {
                    m.clips = v;
                } else {
                    m.origins = v;
                }
            }
            "mask-composite" => {
                let v: Option<Vec<u8>> = layers.iter().map(|l| mask_op(&kw(l))).collect();
                let Some(v) = v else { return false };
                m.ops = v;
            }
            "mask-mode" => m.luminance = layers.iter().map(|l| kw(l) == "luminance").collect(),
            "mask" => {
                let mut n = Mask::default();
                for l in &layers {
                    let mut image = MaskImage::None;
                    let mut boxes: Vec<u8> = Vec::new();
                    let (mut size, mut pos, mut rep, mut op, mut lum) = (BgSize::Auto, (Len::ZERO, Len::ZERO), (true, true), 0u8, false);
                    let comps = components(strip(l));
                    let mut i = 0;
                    while i < comps.len() {
                        let x = comps[i];
                        let k = ident_lower(x).map(|k| k.into_owned()).unwrap_or_default();
                        if k == "none" {
                        } else if let Some(u) = url_of(x) {
                            image = MaskImage::Url(u);
                        } else if let Some(g) = gradient_full(x, self.color, c) {
                            image = MaskImage::Grad(Rc::new(g));
                        } else if let Some(r) = mask_repeat(&k) {
                            rep = r;
                        } else if let Some(b) = mask_box(&k, true) {
                            boxes.push(b);
                        } else if let Some(o) = mask_op(&k) {
                            op = o;
                        } else if k == "luminance" || k == "alpha" || k == "match-source" {
                            lum = k == "luminance";
                        } else if edge_pos(x).is_some() || parse_len(x, c, true).is_some() {
                            // position [/ size]
                            let mut p: Vec<&[Tok]> = Vec::new();
                            while i < comps.len() && !comps[i].iter().any(|t| t.is_delim('/')) && (edge_pos(comps[i]).is_some() || parse_len(comps[i], c, true).is_some()) {
                                p.push(comps[i]);
                                i += 1;
                            }
                            let pv: Vec<Tok> = p.iter().flat_map(|x| x.iter().cloned().chain(core::iter::once(Tok::Ws))).collect();
                            if let Some(pp) = pos_of_layer(&pv, c) {
                                pos = pp;
                            }
                            if i < comps.len() && comps[i].iter().any(|t| t.is_delim('/')) {
                                i += 1;
                                let mut sv: Vec<Tok> = Vec::new();
                                let mut n2 = 0;
                                while i < comps.len() && n2 < 2 {
                                    let y = comps[i];
                                    let ky = ident_lower(y).map(|k| k.into_owned()).unwrap_or_default();
                                    if ky == "cover" || ky == "contain" || ky == "auto" || parse_len(y, c, false).is_some() {
                                        sv.extend(y.iter().cloned());
                                        sv.push(Tok::Ws);
                                        i += 1;
                                        n2 += 1;
                                        if ky == "cover" || ky == "contain" {
                                            break;
                                        }
                                    } else {
                                        break;
                                    }
                                }
                                if let Some(sz) = size_of_layer(strip(&sv), c) {
                                    size = sz;
                                }
                            }
                            continue;
                        } else if x.iter().any(|t| t.is_delim('/')) {
                        } else {
                            return false;
                        }
                        i += 1;
                    }
                    n.images.push(image);
                    n.sizes.push(size);
                    n.positions.push(pos);
                    n.repeats.push(rep);
                    n.origins.push(boxes.first().copied().filter(|b| *b < 3).unwrap_or(0));
                    n.clips.push(boxes.get(1).or(boxes.first()).copied().unwrap_or(0));
                    n.ops.push(op);
                    n.luminance.push(lum);
                }
                m = n;
            }
            _ => return false,
        }
        self.mask = if m == Mask::default() { None } else { Some(Rc::new(m)) };
        true
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Track {
    Len(Len),
    Fr(f32),
    Auto,
    MinMax(Len, f32),
    /// minmax(min, length): starts at min, grows up to max with free space
    Clamp(Len, Len),
    /// min-content (never stretched)
    MinContent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum GridCols {
    None,
    Tracks(Vec<Track>),
    /// repeat(auto-fill | auto-fit, minmax(min, 1fr)) - as many columns as fit.
    AutoFill(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContentPart {
    Str(String),
    Attr(String),
    OpenQuote,
    CloseQuote,
    /// `no-open-quote` / `no-close-quote`: the nesting only (V7)
    NoOpenQuote,
    NoCloseQuote,
    /// `counter(name, style)` (V7)
    Counter(String, ListStyle),
    /// `counters(name, "separator", style)`
    Counters(String, String, ListStyle),
    Image(String),
}

/// `counter-reset` / `counter-increment` / `counter-set` of an element (V7): (name, value) each.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CounterOps {
    pub reset: Vec<(String, i32)>,
    pub increment: Vec<(String, i32)>,
    pub set: Vec<(String, i32)>,
}

/// grid-template-areas: the template's size and its named rectangles
/// (name, row start, col start, row end, col end; 0-based, ends exclusive).
#[derive(Clone, Debug, PartialEq)]
pub struct GridAreas {
    pub rows: u16,
    pub cols: u16,
    pub areas: Vec<(String, u16, u16, u16, u16)>,
}

impl GridAreas {
    pub fn find(&self, name: &str) -> Option<(usize, usize, usize, usize)> {
        self.areas.iter().find(|a| a.0 == name).map(|a| (a.1 as usize, a.2 as usize, a.3 as usize, a.4 as usize))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GridLine {
    Auto,
    Line(i32),
    Span(u32),
}

/// Custom properties: each element that sets some gets its own small map
/// chained to its parent's (no copying of the big :root map).
#[derive(Debug)]
pub struct CustomVars {
    /// Shared between elements that set the same custom declarations (Tailwind's
    /// `*, ::before, ::after { --tw-*: ... }` gives every element the same ~47).
    pub own: Rc<BTreeMap<String, Rc<Vec<Tok>>>>,
    pub parent: Option<Rc<CustomVars>>,
    pub depth: u16,
}

/// Structural equality (restyle reuse compares a recomputed style with the previous one).
impl PartialEq for CustomVars {
    fn eq(&self, o: &Self) -> bool {
        if core::ptr::eq(self, o) {
            return true;
        }
        (Rc::ptr_eq(&self.own, &o.own) || *self.own == *o.own)
            && match (&self.parent, &o.parent) {
                (None, None) => true,
                (Some(a), Some(b)) => Rc::ptr_eq(a, b) || **a == **b,
                _ => false,
            }
    }
}

impl CustomVars {
    pub fn get(&self, name: &str) -> Option<&Rc<Vec<Tok>>> {
        let mut cur = Some(self);
        while let Some(c) = cur {
            if let Some(v) = c.own.get(name) {
                return Some(v);
            }
            cur = c.parent.as_deref();
        }
        None
    }

    pub(crate) fn flatten_into(&self, out: &mut BTreeMap<String, Rc<Vec<Tok>>>) {
        if let Some(p) = &self.parent {
            p.flatten_into(out);
        }
        for (k, v) in self.own.iter() {
            out.insert(k.clone(), v.clone());
        }
    }
}

/// How a replaced image fits its content box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObjectFit {
    Fill,
    Cover,
    Contain,
    ScaleDown,
}

/// Where a linear gradient goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradDir {
    /// CSS angle in degrees: 0 = to top, 90 = to right.
    Angle(f32),
    /// `to right`, `to bottom left`...: (x, y) each -1 / 0 / 1, y grows downwards.
    To(i8, i8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RadialSize {
    ClosestSide,
    FarthestSide,
    ClosestCorner,
    FarthestCorner,
    /// explicit radii (a circle has both the same)
    Len(Len, Len),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GradKind {
    Linear(GradDir),
    Radial { circle: bool, size: RadialSize, pos: (Len, Len) },
    /// `from` in degrees
    Conic { from: f32, pos: (Len, Len) },
}

/// One colour stop; `pos` = px + fraction of the gradient line (conic: fraction of a turn).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradStop {
    pub color: Color,
    pub pos: Option<Len>,
}

/// A whole CSS gradient (`linear-gradient`, `radial-gradient`, `conic-gradient`, `repeating-*`).
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    pub kind: GradKind,
    pub stops: Vec<GradStop>,
    pub repeating: bool,
}

impl Gradient {
    /// Two colours, straight up-down or left-right, no positions: the old fast painter does it.
    pub fn simple(&self) -> Option<(Color, Color, bool)> {
        if self.repeating || self.stops.len() != 2 || self.stops.iter().any(|s| s.pos.is_some()) {
            return None;
        }
        let (a, b) = (self.stops[0].color, self.stops[1].color);
        let GradKind::Linear(dir) = self.kind else { return None };
        match dir {
            GradDir::To(0, 1) => Some((a, b, false)),
            GradDir::To(0, -1) => Some((b, a, false)),
            GradDir::To(1, 0) => Some((a, b, true)),
            GradDir::To(-1, 0) => Some((b, a, true)),
            GradDir::Angle(d) => {
                let d = d - 360.0 * libm::floorf(d / 360.0);
                if d == 180.0 {
                    Some((a, b, false))
                } else if d == 0.0 {
                    Some((b, a, false))
                } else if d == 90.0 {
                    Some((a, b, true))
                } else if d == 270.0 {
                    Some((b, a, true))
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// One `box-shadow` / `text-shadow` layer (px). `color` None = the element's text colour.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub dx: f32,
    pub dy: f32,
    pub blur: f32,
    pub spread: f32,
    pub color: Option<Color>,
    pub inset: bool,
}

/// An SVG paint (`fill` / `stroke`) set by a page style sheet.
#[derive(Clone, Debug, PartialEq)]
pub enum SvgPaint {
    None,
    /// `currentColor`
    Current,
    Color(Color),
    /// `url(#gradient)`
    Raw(String),
}

/// SVG properties from page CSS (inherited). Only inline `<svg>` drawings use them: the
/// layout writes them into the markup it hands to the SVG renderer (layout::build::svg_inner).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SvgCss {
    pub fill: Option<SvgPaint>,
    pub stroke: Option<SvgPaint>,
    pub stroke_width: Option<f32>,
    /// `stop-color` of a gradient `<stop>`
    pub stop_color: Option<Color>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ComputedStyle {
    /// `fill` / `stroke` / `stroke-width` (None = no style sheet set any of them)
    pub svg: Option<Rc<SvgCss>>,
    /// The whole background gradient (`bg_gradient` is its two-colour summary).
    pub bg_grad: Option<Rc<Gradient>>,
    /// `mask` / `mask-*` / `-webkit-mask*` (web-render V4): pictures and gradients that cut the box and everything in
    /// it by their alpha. None = no mask property was set.
    pub mask: Option<Rc<Mask>>,
    /// filters, blending, transforms beyond translations, clip-path (V5): None = none of them
    pub fx: Option<Rc<Effects>>,
    /// `box-shadow` layers, first = on top.
    pub shadows: Option<Rc<Vec<Shadow>>>,
    /// `text-shadow` layers (inherited).
    pub text_shadow: Option<Rc<Vec<Shadow>>>,
    /// `outline`: drawn when `outline_on`; width px, colour (None = text colour), offset px.
    pub outline_on: bool,
    /// the outline's line kind (V6: dashed, dotted, double ... as a border)
    pub outline_style: BorderStyle,
    pub outline_w: f32,
    pub outline_color: Option<Color>,
    pub outline_off: f32,
    pub display: Display,
    pub position: Position,
    pub float: Float,
    pub clear: Clear,
    pub box_border: bool,
    pub visible: bool,
    pub overflow_x: Overflow,
    pub overflow_y: Overflow,
    pub width: Len,
    pub height: Len,
    pub min_width: Len,
    pub min_height: Len,
    pub max_width: Len,
    pub max_height: Len,
    pub aspect_ratio: Option<f32>,
    /// top, right, bottom, left
    pub margin: [Len; 4],
    pub padding: [Len; 4],
    pub inset: [Len; 4],
    pub border_width: [f32; 4],
    pub border_style: [BorderStyle; 4],
    pub border_color: [Option<Color>; 4],
    /// top-left, top-right, bottom-right, bottom-left (horizontal radii; `%` of the width)
    pub radius: [Len; 4],
    /// the vertical radii when they are not the same lengths (`border-radius: a / b`; web-render V6). None = `radius`
    /// again, a `%` of the height (so `50%` is an ellipse on a wide box)
    pub radius_y: Option<Rc<[Len; 4]>>,
    pub z_index: Option<i32>,
    pub opacity: f32,
    pub color: Color,
    pub bg_color: Color,
    pub bg_image: Option<String>,
    pub bg_gradient: Option<(Color, Color, bool)>,
    pub bg_size: BgSize,
    pub bg_pos: (Len, Len),
    /// tiles along x, along y
    pub bg_repeat: (bool, bool),
    pub font_size: f32,
    pub font_weight: u16,
    pub italic: bool,
    pub mono: bool,
    /// Text face family (web-render V2): `FAMILY_SANS` / `FAMILY_SERIF` / `FAMILY_MONO` ..., 16+ = a web font family
    /// (V3, `css::fonts`)
    pub family: u16,
    /// The built-in family that stands in for a web font family (while it loads, characters it lacks)
    pub family_fb: u8,
    pub line_height: LineHeight,
    pub text_align: TextAlign,
    pub text_indent: Len,
    pub underline: bool,
    pub line_through: bool,
    pub overline: bool,
    /// `text-decoration-style`: 0 solid, 1 double, 2 dotted, 3 dashed, 4 wavy
    pub deco_style: u8,
    /// `text-decoration-color` (None = the text colour)
    pub deco_color: Option<Color>,
    /// `text-decoration-thickness` in px (0 = from the font size)
    pub deco_thick: f32,
    pub text_transform: TextTransform,
    pub white_space: WhiteSpace,
    pub break_words: bool,
    /// overflow-wrap: anywhere / word-break: break-all | break-word: breaks also shrink min-content
    pub break_anywhere: bool,
    pub text_overflow_ellipsis: bool,
    /// V7 (text layout): `text-wrap-style` 0 auto, 1 balance, 2 pretty (inherited)
    pub wrap_style: u8,
    /// `hyphens`: 0 manual (soft hyphens break), 1 none, 2 auto (as manual: no dictionary) (inherited)
    pub hyphens: u8,
    /// `text-underline-offset` px (inherited; None = auto)
    pub underline_off: Option<f32>,
    /// `quotes` (inherited): None = the language's, Some(empty) = none
    pub quotes: Option<Rc<Vec<(String, String)>>>,
    /// `line-clamp` / `-webkit-line-clamp` (0 = none)
    pub line_clamp: u16,
    /// `-webkit-box-orient: vertical` (with `display: -webkit-box` and a line clamp: a block that clamps its lines)
    pub box_vertical: bool,
    /// counter-reset / -increment / -set
    pub counters: Option<Rc<CounterOps>>,
    /// `::marker` colour and size (V7; None = the list item's)
    pub marker_color: Option<Color>,
    pub marker_size: f32,
    /// `font-variant-caps` (V7, inherited): 0 normal, 1 small-caps, 2 all-small-caps (made up like Chrome does for a
    /// face without them: capitals at 70 %)
    pub small_caps: u8,
    /// `font-variant-numeric: tabular-nums` / `font-feature-settings: "tnum"` (V7, inherited): digits of a web font
    /// from its `tnum` glyphs (face key bit 27)
    pub tnum: bool,
    /// `font-kerning: none` (V7, inherited; face key bit 28)
    pub no_kern: bool,
    pub letter_spacing: f32,
    pub word_spacing: f32,
    pub vertical_align: VAlign,
    pub list_style: ListStyle,
    pub list_inside: bool,
    /// caption-side: bottom
    pub caption_bottom: bool,
    pub list_image: Option<String>,
    pub flex_dir: FlexDir,
    pub flex_wrap: bool,
    pub justify: Justify,
    pub align_items: Align,
    pub align_self: Align,
    pub align_content: Justify,
    pub justify_items: Align,
    /// `justify-self` (grid items; Auto = the container's `justify-items`)
    pub justify_self: Align,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    pub flex_basis: Len,
    pub order: i32,
    pub row_gap: Len,
    pub col_gap: Len,
    /// multi-column: column-count (0 = auto), column-width px (0 = auto), column-rule
    pub col_count: u16,
    /// column-gap given as a length (multi-column `normal` = 1em, flex / grid = 0)
    pub col_gap_set: bool,
    pub col_width: f32,
    pub col_rule: Option<(f32, Option<Color>)>,
    pub grid_cols: GridCols,
    pub grid_col: (GridLine, GridLine),
    pub grid_row: (GridLine, GridLine),
    /// grid-template-rows (Tracks only; None = all rows auto)
    pub grid_rows: GridCols,
    pub grid_areas: Option<Rc<GridAreas>>,
    /// grid-area: <name> (also grid-row / grid-column: <name>)
    pub grid_area: Option<Rc<str>>,
    /// grid-auto-flow: column (else row) / dense
    pub grid_flow_col: bool,
    pub grid_dense: bool,
    /// grid-auto-rows (size of rows not in grid-template-rows)
    pub grid_auto_rows: Track,
    pub content: Option<Vec<ContentPart>>,
    pub pointer: bool,
    pub border_collapse: bool,
    pub border_spacing: f32,
    pub table_fixed: bool,
    pub object_fit: ObjectFit,
    /// `appearance: none` (also `-webkit-`): a form control without its built-in parts (check mark, radio dot,
    /// select arrow, slider) - only what its CSS draws
    pub appearance_none: bool,
    /// `accent-color` (V8; None = auto: the system accent)
    pub accent: Option<Color>,
    /// the page (an author rule, the `style` attribute or a hint) set this element's background or border (V8): a
    /// form control then drops its built-in look for what its CSS draws (Blink's `AdjustAppearanceWithAuthorStyle`)
    pub author_box: bool,
    /// `::placeholder` colour (V8; None = the default grey)
    pub placeholder_color: Option<Color>,
    /// `::file-selector-button` (V8): the style of a file input's button when the page has rules for it
    pub file_button: Option<Rc<ComputedStyle>>,
    /// `animation-*` (V9; None = none)
    pub anim: Option<Rc<crate::anim::AnimLists>>,
    /// `transition-*` (V9)
    pub trans: Option<Rc<crate::anim::TransLists>>,
    /// V9: a style with animated values on it (the renderer keeps no picture of a layer that changes every frame)
    pub animated: bool,
    /// `container-type` (V10): 0 normal, 1 inline-size, 2 size
    pub container_type: u8,
    /// `container-name`s (V10)
    pub container_name: Option<Rc<Vec<String>>>,
    /// background-clip: text (gradient headings): the background paints as the text colour
    pub bg_clip_text: bool,
    pub box_shadow: bool,
    /// filter: blur(px) (decoration blobs): the background fades out at its edge
    pub blur: f32,
    pub transform_hidden: bool,
    /// transform: translate part only, per axis (px, percent of the element's own box).
    /// Paint-time offset like position: relative (scale / rotate are ignored).
    pub translate: [(f32, f32); 2],
    pub pointer_events: bool,
    pub custom: Option<Rc<CustomVars>>,
}

impl ComputedStyle {
    /// The effects to change (V5): a copy of their own, made when shared.
    pub(crate) fn fx_mut(&mut self) -> &mut Effects {
        if self.fx.as_ref().map_or(true, |e| Rc::strong_count(e) > 1) {
            let e = self.fx.as_deref().cloned().unwrap_or_default();
            self.fx = Some(Rc::new(e));
        }
        Rc::get_mut(self.fx.as_mut().unwrap()).unwrap()
    }

    pub(crate) fn fx_settle(&mut self) {
        if self.fx.as_deref().map_or(false, |e| e.is_empty()) {
            self.fx = None;
        }
    }

    pub fn initial() -> ComputedStyle {
        ComputedStyle {
            svg: None,
            bg_grad: None,
            mask: None,
            fx: None,
            shadows: None,
            text_shadow: None,
            outline_on: false,
            outline_style: BorderStyle::Solid,
            outline_w: 3.0,
            outline_color: None,
            outline_off: 0.0,
            display: Display::Inline,
            position: Position::Static,
            float: Float::None,
            clear: Clear::None,
            box_border: false,
            visible: true,
            overflow_x: Overflow::Visible,
            overflow_y: Overflow::Visible,
            width: Len::Auto,
            height: Len::Auto,
            min_width: Len::Auto,
            min_height: Len::Auto,
            max_width: Len::None,
            max_height: Len::None,
            aspect_ratio: None,
            margin: [Len::ZERO; 4],
            padding: [Len::ZERO; 4],
            inset: [Len::Auto; 4],
            border_width: [3.0; 4],
            border_style: [BorderStyle::None; 4],
            border_color: [None; 4],
            radius: [Len::ZERO; 4],
            radius_y: None,
            z_index: None,
            opacity: 1.0,
            color: Color::BLACK,
            bg_color: Color::TRANSPARENT,
            bg_image: None,
            bg_gradient: None,
            bg_size: BgSize::Auto,
            bg_pos: (Len::ZERO, Len::ZERO),
            bg_repeat: (true, true),
            font_size: 16.0,
            font_weight: 400,
            italic: false,
            mono: false,
            family: FAMILY_SANS,
            family_fb: FAMILY_SANS as u8,
            line_height: LineHeight::Normal,
            text_align: TextAlign::Left,
            text_indent: Len::ZERO,
            underline: false,
            line_through: false,
            overline: false,
            deco_style: 0,
            deco_color: None,
            deco_thick: 0.0,
            text_transform: TextTransform::None,
            white_space: WhiteSpace::Normal,
            break_words: false,
            break_anywhere: false,
            caption_bottom: false,
            text_overflow_ellipsis: false,
            wrap_style: 0,
            hyphens: 0,
            underline_off: None,
            quotes: None,
            line_clamp: 0,
            box_vertical: false,
            counters: None,
            marker_color: None,
            marker_size: 0.0,
            small_caps: 0,
            tnum: false,
            no_kern: false,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            vertical_align: VAlign::Baseline,
            list_style: ListStyle::Disc,
            list_inside: false,
            list_image: None,
            flex_dir: FlexDir::Row,
            flex_wrap: false,
            justify: Justify::Normal,
            align_items: Align::Normal,
            align_self: Align::Auto,
            align_content: Justify::Normal,
            justify_items: Align::Normal,
            justify_self: Align::Auto,
            flex_grow: 0.0,
            flex_shrink: 1.0,
            flex_basis: Len::Auto,
            order: 0,
            row_gap: Len::ZERO,
            col_gap: Len::ZERO,
            col_count: 0,
            col_gap_set: false,
            col_width: 0.0,
            col_rule: None,
            grid_cols: GridCols::None,
            grid_col: (GridLine::Auto, GridLine::Auto),
            grid_row: (GridLine::Auto, GridLine::Auto),
            grid_rows: GridCols::None,
            grid_areas: None,
            grid_area: None,
            grid_flow_col: false,
            grid_dense: false,
            grid_auto_rows: Track::Auto,
            content: None,
            pointer: false,
            border_collapse: false,
            border_spacing: 0.0,
            table_fixed: false,
            object_fit: ObjectFit::Fill,
            appearance_none: false,
            accent: None,
            author_box: false,
            placeholder_color: None,
            file_button: None,
            anim: None,
            trans: None,
            animated: false,
            container_type: 0,
            container_name: None,
            bg_clip_text: false,
            box_shadow: false,
            blur: 0.0,
            transform_hidden: false,
            translate: [(0.0, 0.0); 2],
            pointer_events: true,
            custom: None,
        }
    }

    /// Starting point for a child: inherited properties copied, the rest initial.
    pub fn inherit_from(p: &ComputedStyle) -> ComputedStyle {
        let mut s = ComputedStyle::initial();
        s.svg = p.svg.clone();
        s.text_shadow = p.text_shadow.clone();
        s.visible = p.visible;
        s.color = p.color;
        s.font_size = p.font_size;
        s.font_weight = p.font_weight;
        s.italic = p.italic;
        s.mono = p.mono;
        s.family = p.family;
        s.family_fb = p.family_fb;
        s.line_height = p.line_height;
        s.text_align = p.text_align;
        s.text_indent = p.text_indent;
        s.underline = p.underline;
        s.line_through = p.line_through;
        s.overline = p.overline;
        s.deco_style = p.deco_style;
        s.deco_color = p.deco_color;
        s.deco_thick = p.deco_thick;
        s.text_transform = p.text_transform;
        s.white_space = p.white_space;
        s.break_words = p.break_words;
        s.break_anywhere = p.break_anywhere;
        s.caption_bottom = p.caption_bottom;
        s.letter_spacing = p.letter_spacing;
        s.word_spacing = p.word_spacing;
        s.list_style = p.list_style;
        s.list_inside = p.list_inside;
        s.list_image = p.list_image.clone();
        s.pointer = p.pointer;
        s.border_collapse = p.border_collapse;
        s.border_spacing = p.border_spacing;
        s.pointer_events = p.pointer_events;
        s.custom = p.custom.clone();
        s.wrap_style = p.wrap_style;
        s.hyphens = p.hyphens;
        s.underline_off = p.underline_off;
        s.quotes = p.quotes.clone();
        s.small_caps = p.small_caps;
        s.tnum = p.tnum;
        s.no_kern = p.no_kern;
        s.accent = p.accent;
        s
    }

    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            LineHeight::Normal => self.font_size * 1.2,
            LineHeight::Factor(f) => self.font_size * f,
            LineHeight::Px(p) => p,
        }
    }

    pub fn bold(&self) -> bool {
        self.font_weight >= 600
    }

    pub fn border_color_of(&self, side: usize) -> Color {
        self.border_color[side].unwrap_or(self.color)
    }

    /// Border width that actually takes space (0 when the style is none).
    pub fn border(&self, side: usize) -> f32 {
        if self.border_style[side].visible() {
            self.border_width[side]
        } else {
            0.0
        }
    }

    pub fn is_positioned(&self) -> bool {
        !matches!(self.position, Position::Static)
    }

    pub fn is_out_of_flow(&self) -> bool {
        matches!(self.position, Position::Absolute | Position::Fixed)
    }

    pub fn establishes_bfc(&self) -> bool {
        !matches!(self.overflow_x, Overflow::Visible | Overflow::Clip)
            || self.float != Float::None
            || self.is_out_of_flow()
            || matches!(self.display, Display::InlineBlock | Display::FlowRoot | Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid | Display::TableCell | Display::Table | Display::InlineTable)
    }
}

// ------------------------------------------------------------ property application

fn is_global_keyword(t: &[Tok]) -> Option<&'static str> {
    match strip(t) {
        [Tok::Ident(s)] => {
            let l = lower_cow(s);
            match &*l {
                "inherit" => Some("inherit"),
                "initial" => Some("initial"),
                "unset" => Some("unset"),
                "revert" | "revert-layer" => Some("unset"),
                _ => None,
            }
        }
        _ => None,
    }
}

const INHERITED: &[&str] = &[
    "color", "font", "font-size", "font-weight", "font-style", "font-family", "line-height", "text-align", "text-indent",
    "text-transform", "white-space", "word-break", "overflow-wrap", "word-wrap", "letter-spacing", "word-spacing", "visibility",
    "list-style", "list-style-type", "list-style-position", "list-style-image", "cursor", "border-collapse", "border-spacing",
    "text-decoration", "text-decoration-line", "pointer-events", "fill", "stroke", "stroke-width", "text-shadow",
    "text-wrap-style", "hyphens", "-webkit-hyphens", "text-underline-offset", "quotes", "font-variant", "font-variant-caps",
    "font-variant-numeric", "font-feature-settings", "font-kerning", "accent-color",
];

pub struct ApplyCtx<'a> {
    pub parent: &'a ComputedStyle,
    pub root_font: f32,
    pub env: &'a MediaEnv,
    /// the query container's width and height for `cq*` units (V10; the viewport's without one)
    pub cq: (f32, f32),
}

impl<'a> ApplyCtx<'a> {
    fn lctx(&self, s: &ComputedStyle) -> Ctx {
        Ctx { em: s.font_size, rem: self.root_font, vw: self.env.width, vh: self.env.height, lh: s.line_height_px(), cqw: self.cq.0, cqh: self.cq.1 }
    }
}

/// `container-name`: idents (none = no names).
fn container_names(v: &[Tok]) -> Option<Rc<Vec<String>>> {
    let names: Vec<String> = v.iter().filter_map(|t| match t {
        Tok::Ident(n) if !n.eq_ignore_ascii_case("none") => Some(n.clone()),
        _ => None,
    }).collect();
    if names.is_empty() {
        None
    } else {
        Some(Rc::new(names))
    }
}

/// Substitutes var() references. None = invalid at computed-value time.
fn substitute(t: &[Tok], custom: &Option<Rc<CustomVars>>, depth: u32) -> Option<Vec<Tok>> {
    if depth > 12 {
        return None;
    }
    let mut out = Vec::with_capacity(t.len());
    let mut i = 0;
    while i < t.len() {
        match &t[i] {
            Tok::Function(f) if f == "var" => {
                let end = func_end(&t[i..]).map(|e| i + e).unwrap_or(t.len());
                let args = &t[i + 1..end.min(t.len())];
                let comma = args.iter().position(|x| matches!(x, Tok::Comma));
                let name_part = strip(&args[..comma.unwrap_or(args.len())]);
                let name = match name_part {
                    [Tok::Ident(n)] => n.clone(),
                    _ => return None,
                };
                // `--x: initial` (Tailwind's reset) is the guaranteed-invalid value: the
                // fallback applies, and it hides an inherited value
                let is_initial = |v: &[Tok]| matches!(strip(v), [Tok::Ident(k)] if k.eq_ignore_ascii_case("initial"));
                match custom.as_ref().and_then(|c| c.get(&name)) {
                    Some(v) if !strip(v).is_empty() && !is_initial(v) => {
                        let sub = substitute(v, custom, depth + 1)?;
                        out.extend(sub);
                    }
                    _ => {
                        let fb = comma.map(|c| &args[c + 1..])?;
                        let sub = substitute(fb, custom, depth + 1)?;
                        out.extend(sub);
                    }
                }
                i = end + 1;
            }
            Tok::Function(f) if f == "env" => {
                let end = func_end(&t[i..]).map(|e| i + e).unwrap_or(t.len());
                let args = &t[i + 1..end.min(t.len())];
                if let Some(c) = args.iter().position(|x| matches!(x, Tok::Comma)) {
                    out.extend(substitute(&args[c + 1..], custom, depth + 1)?);
                } else {
                    out.push(Tok::Dimension(0.0, String::from("px")));
                }
                i = end + 1;
            }
            other => {
                out.push(other.clone());
                i += 1;
            }
        }
    }
    Some(out)
}

fn has_var(t: &[Tok]) -> bool {
    t.iter().any(|x| matches!(x, Tok::Function(f) if f == "var" || f == "env"))
}

fn parse_display(v: &str) -> Option<Display> {
    Some(match v {
        "none" => Display::None,
        "block" | "run-in" => Display::Block,
        "inline" => Display::Inline,
        "inline-block" => Display::InlineBlock,
        "flex" | "-webkit-flex" | "-webkit-box" | "-ms-flexbox" | "-moz-box" => Display::Flex,
        "inline-flex" | "-webkit-inline-flex" | "-webkit-inline-box" | "-ms-inline-flexbox" => Display::InlineFlex,
        "grid" | "-ms-grid" => Display::Grid,
        "inline-grid" | "-ms-inline-grid" => Display::InlineGrid,
        "list-item" => Display::ListItem,
        "table" => Display::Table,
        "inline-table" => Display::InlineTable,
        "table-row" => Display::TableRow,
        "table-cell" => Display::TableCell,
        "table-row-group" => Display::TableRowGroup,
        "table-header-group" => Display::TableHeaderGroup,
        "table-footer-group" => Display::TableFooterGroup,
        "table-column" => Display::TableColumn,
        "table-column-group" => Display::TableColumnGroup,
        "table-caption" => Display::TableCaption,
        "contents" => Display::Contents,
        "flow-root" => Display::FlowRoot,
        "ruby" | "ruby-text" | "ruby-base" => Display::Inline,
        _ => return None,
    })
}

fn parse_border_style(v: &str) -> Option<BorderStyle> {
    Some(match v {
        "none" => BorderStyle::None,
        "hidden" => BorderStyle::Hidden,
        "solid" => BorderStyle::Solid,
        "dashed" => BorderStyle::Dashed,
        "dotted" => BorderStyle::Dotted,
        "double" => BorderStyle::Double,
        "groove" => BorderStyle::Groove,
        "ridge" => BorderStyle::Ridge,
        "inset" => BorderStyle::Inset,
        "outset" => BorderStyle::Outset,
        _ => return None,
    })
}

fn border_width_kw(t: &[Tok], c: &Ctx) -> Option<f32> {
    match strip(t) {
        [Tok::Ident(s)] => match s.to_ascii_lowercase().as_str() {
            "thin" => Some(1.0),
            "medium" => Some(3.0),
            "thick" => Some(5.0),
            _ => None,
        },
        other => match parse_len(other, c, false)? {
            Len::Val(px, _) => Some(if px > 0.0 && px < 1.0 { 1.0 } else { px }),
            _ => None,
        },
    }
}

fn parse_overflow(v: &str) -> Option<Overflow> {
    Some(match v {
        "visible" => Overflow::Visible,
        "hidden" => Overflow::Hidden,
        "scroll" => Overflow::Scroll,
        "auto" | "overlay" => Overflow::Auto,
        "clip" => Overflow::Clip,
        _ => return None,
    })
}

fn parse_justify(v: &str) -> Option<Justify> {
    Some(match v {
        "flex-start" | "start" | "left" | "self-start" => Justify::Start,
        "flex-end" | "end" | "right" | "self-end" => Justify::End,
        "center" => Justify::Center,
        "space-between" => Justify::SpaceBetween,
        "space-around" => Justify::SpaceAround,
        "space-evenly" => Justify::SpaceEvenly,
        "stretch" => Justify::Stretch,
        "normal" => Justify::Normal,
        _ => return None,
    })
}

fn parse_align(v: &str) -> Option<Align> {
    Some(match v {
        "auto" => Align::Auto,
        "normal" => Align::Normal,
        "stretch" => Align::Stretch,
        "flex-start" | "start" | "self-start" | "left" => Align::Start,
        "flex-end" | "end" | "self-end" | "right" => Align::End,
        "center" => Align::Center,
        "baseline" | "first" | "last" => Align::Baseline,
        _ => return None,
    })
}

fn last_ident(t: &[Tok]) -> Option<Cow<'_, str>> {
    // "safe center" / "first baseline" -> last keyword wins
    let comps = components(t);
    match comps.last() {
        Some([Tok::Ident(s)]) => Some(lower_cow(s)),
        _ => None,
    }
}

fn parse_list_style(v: &str) -> Option<ListStyle> {
    Some(match v {
        "none" => ListStyle::None,
        "disc" => ListStyle::Disc,
        "circle" => ListStyle::Circle,
        "square" => ListStyle::Square,
        "decimal" => ListStyle::Decimal,
        "decimal-leading-zero" => ListStyle::DecimalLeadingZero,
        "lower-alpha" | "lower-latin" => ListStyle::LowerAlpha,
        "upper-alpha" | "upper-latin" => ListStyle::UpperAlpha,
        "lower-roman" => ListStyle::LowerRoman,
        "upper-roman" => ListStyle::UpperRoman,
        "lower-greek" => ListStyle::LowerGreek,
        "armenian" | "upper-armenian" | "lower-armenian" => ListStyle::Armenian,
        "georgian" => ListStyle::Georgian,
        "cjk-decimal" => ListStyle::CjkDecimal,
        "disclosure-open" => ListStyle::DisclosureOpen,
        "disclosure-closed" => ListStyle::DisclosureClosed,
        _ => return None,
    })
}

fn font_size_kw(v: &str, parent: f32) -> Option<f32> {
    Some(match v {
        "xx-small" => 9.0,
        "x-small" => 10.0,
        "small" => 13.0,
        "medium" => 16.0,
        "large" => 18.0,
        "x-large" => 24.0,
        "xx-large" => 32.0,
        "xxx-large" => 48.0,
        "smaller" => parent / 1.2,
        "larger" => parent * 1.2,
        _ => return None,
    })
}

fn parse_font_size(t: &[Tok], parent: f32, c: &Ctx) -> Option<f32> {
    if let Some(k) = ident_lower(t) {
        return font_size_kw(&k, parent);
    }
    // em and % are relative to the parent font size here
    let pc = Ctx { em: parent, ..*c };
    match parse_len(t, &pc, false)? {
        Len::Val(px, pct) => Some(px + pct * parent),
        _ => None,
    }
}

fn parse_weight(t: &[Tok], parent: u16) -> Option<u16> {
    match strip(t) {
        [Tok::Number(v, _)] => Some(clampf(*v, 1.0, 1000.0) as u16),
        [Tok::Ident(s)] => Some(match s.to_ascii_lowercase().as_str() {
            "normal" => 400,
            "bold" => 700,
            "bolder" => {
                if parent < 400 {
                    400
                } else if parent < 600 {
                    700
                } else {
                    900
                }
            }
            "lighter" => {
                if parent < 600 {
                    100
                } else if parent < 800 {
                    400
                } else {
                    700
                }
            }
            _ => return None,
        }),
        _ => None,
    }
}

pub const FAMILY_SANS: u16 = 0;
pub const FAMILY_SERIF: u16 = 1;
pub const FAMILY_MONO: u16 = 2;
/// Arial / Helvetica: drawn in Arimo, Times New Roman in Tinos, Courier New in Cousine - the same widths, so lines
/// break as in other browsers (what ChromeOS does).
pub const FAMILY_ARIAL: u16 = 3;
pub const FAMILY_TIMES: u16 = 4;
pub const FAMILY_COURIER: u16 = 5;

/// A monospaced family (`ComputedStyle::mono`; a web font family by the face behind it).
pub fn family_mono(f: u16, fb: u8) -> bool {
    let b = if f >= super::fonts::FIRST_WEB_FAMILY { fb as u16 } else { f };
    b == FAMILY_MONO || b == FAMILY_COURIER
}

/// The family a `font-family` list asks for (web-render V2): the first entry we can name - a generic family, a font
/// we know the look of (Georgia = serif, Consolas = mono, Arial = sans), or a name that says it ("... Serif",
/// "... Mono"); none = sans (a page without any font: we keep sans, Chrome's default would be serif).
pub fn family_of(t: &[Tok]) -> (u16, u8) {
    let text = super::tokenizer::serialize(t).to_ascii_lowercase();
    let names: Vec<&str> = text.split(',').map(|n| n.trim().trim_matches(|c| c == '"' || c == '\'').trim()).collect();
    // V3: a family a style sheet loads (`@font-face`) before any other name we know; the built-in face of the names
    // after it stands in until it is here and for characters it lacks
    for (i, n) in names.iter().enumerate() {
        if let Some(id) = super::fonts::family_id(n) {
            return (id, builtin_of(&names[i + 1..]) as u8);
        }
        if family_name(n).is_some() {
            break;
        }
    }
    let b = builtin_of(&names);
    (b, b as u8)
}

/// The built-in family of a list: a name we know (a font we can stand in for, a generic family) wins over a guess
/// from a name; none = sans.
fn builtin_of(names: &[&str]) -> u16 {
    for n in names {
        if let Some(f) = family_name(n) {
            return f;
        }
    }
    for n in names {
        if let Some(f) = family_guess(n) {
            return f;
        }
    }
    FAMILY_SANS
}

/// A web font's name that says what it is ("BBC Reith Serif", "Fira Mono").
fn family_guess(n: &str) -> Option<u16> {
    if n.contains(" mono") || n.ends_with("mono") || n.contains("code") || n.contains("courier") {
        Some(FAMILY_MONO)
    } else if n.contains("sans") {
        Some(FAMILY_SANS)
    } else if n.contains("serif") || n.contains("times") || n.contains("georgia") {
        Some(FAMILY_SERIF)
    } else {
        None
    }
}

pub fn family_name(n: &str) -> Option<u16> {
    match n {
        "serif" | "ui-serif" => return Some(FAMILY_SERIF),
        "monospace" | "ui-monospace" => return Some(FAMILY_MONO),
        "sans-serif" | "ui-sans-serif" | "system-ui" | "-apple-system" | "blinkmacsystemfont" | "ui-rounded" | "cursive" | "fantasy"
        | "emoji" | "math" | "fangsong" => return Some(FAMILY_SANS),
        _ => {}
    }
    match n {
        "arial" | "helvetica" | "helvetica neue" | "liberation sans" | "arimo" | "freesans" | "nimbus sans" | "nimbus sans l" | "arial nova" => {
            return Some(FAMILY_ARIAL)
        }
        "times" | "times new roman" | "liberation serif" | "tinos" | "nimbus roman" | "freeserif" | "tex gyre termes" => return Some(FAMILY_TIMES),
        "courier" | "courier new" | "liberation mono" | "cousine" | "nimbus mono" | "nimbus mono ps" | "freemono" => return Some(FAMILY_COURIER),
        _ => {}
    }
    const SERIF: [&str; 26] = [
        "georgia", "times", "times new roman", "linux libertine", "libertine", "cambria", "garamond", "palatino", "palatino linotype",
        "book antiqua", "baskerville", "didot", "bodoni", "merriweather", "lora", "playfair display", "charter", "iowan old style",
        "hoefler text", "constantia", "minion pro", "georgia pro", "tinos", "frank ruhl libre", "crimson text", "libre baskerville",
    ];
    const SANS: [&str; 22] = [
        "arial", "helvetica", "helvetica neue", "roboto", "segoe ui", "verdana", "tahoma", "trebuchet ms", "open sans", "inter",
        "lato", "ubuntu", "cantarell", "montserrat", "poppins", "nunito", "arimo", "calibri", "gill sans", "avenir", "futura", "geneva",
    ];
    const MONO: [&str; 12] = [
        "consolas", "menlo", "monaco", "lucida console", "andale mono", "sfmono-regular", "sf mono", "jetbrains mono", "fira code",
        "source code pro", "dejavu sans mono", "roboto mono",
    ];
    if MONO.contains(&n) {
        return Some(FAMILY_MONO);
    }
    if SERIF.contains(&n) || n == "roboto serif" || n == "dejavu serif" || n == "noto serif" {
        return Some(FAMILY_SERIF);
    }
    if SANS.contains(&n) || n == "noto sans" || n == "dejavu sans" || n == "source sans pro" || n == "fira sans" {
        return Some(FAMILY_SANS);
    }
    None
}

fn parse_line_height(t: &[Tok], c: &Ctx) -> Option<LineHeight> {
    let t = strip(t);
    if let [Tok::Ident(s)] = t {
        if s.eq_ignore_ascii_case("normal") {
            return Some(LineHeight::Normal);
        }
    }
    if let Some(n) = parse_number(t) {
        return Some(LineHeight::Factor(n));
    }
    match parse_len(t, c, false)? {
        Len::Val(px, pct) => Some(LineHeight::Px(px + pct * c.em)),
        _ => None,
    }
}

fn url_of(t: &[Tok]) -> Option<String> {
    for (i, tok) in t.iter().enumerate() {
        match tok {
            Tok::Url(u) => return Some(u.clone()),
            Tok::Function(f) if f == "url" => {
                if let Some(Tok::Str(u)) = t.get(i + 1) {
                    return Some(u.clone());
                }
            }
            Tok::Function(f) if f == "image-set" || f == "-webkit-image-set" => {
                if let Some(u) = t[i + 1..].iter().find_map(|x| match x {
                    Tok::Str(s) | Tok::Url(s) => Some(s.clone()),
                    _ => None,
                }) {
                    return Some(u);
                }
            }
            _ => {}
        }
    }
    None
}

fn gradient_of(t: &[Tok], current: Color) -> Option<(Color, Color, bool)> {
    let f = match t.first()? {
        Tok::Function(f) => f.as_str(),
        _ => return None,
    };
    if !f.contains("gradient") {
        return None;
    }
    let end = func_end(t)?;
    let args = comma_list(&t[1..end]);
    let mut colors = Vec::new();
    let mut horizontal = false;
    for (k, a) in args.iter().enumerate() {
        if k == 0 {
            let s = super::tokenizer::serialize(a).to_ascii_lowercase();
            if s.contains("right") || s.contains("left") || s.contains("90deg") || s.contains("270deg") {
                horizontal = true;
            }
        }
        if let Some((c, _)) = parse_color_at(strip(a), current) {
            colors.push(c);
        }
    }
    if colors.is_empty() {
        return None;
    }
    let first = colors[0];
    let last = *colors.last().unwrap();
    if f.contains("radial") || f.contains("conic") {
        return Some((first, first, false));
    }
    Some((first, last, horizontal))
}

/// An angle token in degrees (`45deg`, `.25turn`, `1rad`, `100grad`, `0`).
fn angle_deg(t: &Tok) -> Option<f32> {
    match t {
        Tok::Dimension(v, u) => match u.to_ascii_lowercase().as_str() {
            "deg" => Some(*v),
            "turn" => Some(*v * 360.0),
            "rad" => Some(*v * 180.0 / core::f32::consts::PI),
            "grad" => Some(*v * 0.9),
            _ => None,
        },
        Tok::Number(v, _) if *v == 0.0 => Some(0.0),
        _ => None,
    }
}

/// `left` / `center` / `10px` / `30%` as a position along one axis (keyword -> axis it names).
fn pos_part(comp: &[Tok], c: &Ctx) -> Option<(Len, u8)> {
    match ident_lower(comp).as_deref() {
        Some("left") => Some((Len::ZERO, 1)),
        Some("right") => Some((Len::Val(0.0, 1.0), 1)),
        Some("top") => Some((Len::ZERO, 2)),
        Some("bottom") => Some((Len::Val(0.0, 1.0), 2)),
        Some("center") => Some((Len::Val(0.0, 0.5), 0)),
        Some(_) => None,
        None => match parse_len(comp, c, true) {
            Some(l @ Len::Val(..)) => Some((l, 0)),
            _ => None,
        },
    }
}

/// A `<position>` (after `at`): (x, y), default centre.
fn parse_position(comps: &[&[Tok]], c: &Ctx) -> (Len, Len) {
    let half = Len::Val(0.0, 0.5);
    let parts: Vec<(Len, u8)> = comps.iter().filter_map(|p| pos_part(p, c)).collect();
    match parts.len() {
        0 => (half, half),
        1 => match parts[0].1 {
            2 => (half, parts[0].0),
            _ => (parts[0].0, half),
        },
        _ => {
            // "top left" names y first
            if parts[0].1 == 2 || parts[1].1 == 1 {
                (parts[1].0, parts[0].0)
            } else {
                (parts[0].0, parts[1].0)
            }
        }
    }
}

/// The whole gradient of a `*-gradient(...)` function (`t[0]` = the function token).
fn gradient_full(t: &[Tok], current: Color, c: &Ctx) -> Option<Gradient> {
    let t = strip(t);
    let name = match t.first()? {
        Tok::Function(f) => f.to_ascii_lowercase(),
        _ => return None,
    };
    let legacy = name.starts_with("-webkit-") || name.starts_with("-moz-") || name.starts_with("-o-");
    let base = name.trim_start_matches("-webkit-").trim_start_matches("-moz-").trim_start_matches("-o-");
    let repeating = base.starts_with("repeating-");
    let base = base.trim_start_matches("repeating-");
    let end = func_end(t)?;
    let args = comma_list(&t[1..end]);
    let starts_with_color = |a: &[Tok]| parse_color_at(strip(a), current).is_some();
    let mut first_stop = 0;
    let kind = match base {
        "linear-gradient" => {
            let mut dir = GradDir::To(0, 1);
            if let Some(a) = args.first().filter(|a| !starts_with_color(a)) {
                first_stop = 1;
                let comps = components(a);
                let mut to = false;
                let (mut x, mut y) = (0i8, 0i8);
                let mut named = false;
                for comp in comps.iter() {
                    if let [tok] = strip(comp) {
                        if let Some(d) = angle_deg(tok) {
                            // the old prefixed syntax measures angles anticlockwise from "to right"
                            dir = GradDir::Angle(if legacy { 90.0 - d } else { d });
                            continue;
                        }
                    }
                    match ident_lower(comp).as_deref() {
                        Some("to") => to = true,
                        Some("left") => (x, named) = (-1, true),
                        Some("right") => (x, named) = (1, true),
                        Some("top") => (y, named) = (-1, true),
                        Some("bottom") => (y, named) = (1, true),
                        // "in oklab" and other colour-space words
                        _ => {}
                    }
                }
                if named {
                    // without "to" (prefixed syntax) the words name the START side
                    dir = if to { GradDir::To(x, y) } else { GradDir::To(-x, -y) };
                }
            }
            GradKind::Linear(dir)
        }
        "radial-gradient" => {
            let mut circle = false;
            let mut shape_set = false;
            let mut size = RadialSize::FarthestCorner;
            let mut pos = (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5));
            if let Some(a) = args.first().filter(|a| !starts_with_color(a)) {
                first_stop = 1;
                let comps = components(a);
                let at = comps.iter().position(|p| ident_lower(p).as_deref() == Some("at"));
                let (shape_part, pos_part_) = match at {
                    Some(k) => (&comps[..k], &comps[k + 1..]),
                    None => (&comps[..], &comps[..0]),
                };
                let mut lens: Vec<Len> = Vec::new();
                for comp in shape_part {
                    match ident_lower(comp).as_deref() {
                        Some("circle") => (circle, shape_set) = (true, true),
                        Some("ellipse") => (circle, shape_set) = (false, true),
                        Some("closest-side") | Some("contain") => size = RadialSize::ClosestSide,
                        Some("farthest-side") => size = RadialSize::FarthestSide,
                        Some("closest-corner") => size = RadialSize::ClosestCorner,
                        Some("farthest-corner") | Some("cover") => size = RadialSize::FarthestCorner,
                        Some(_) => {}
                        None => {
                            if let Some(l @ Len::Val(..)) = parse_len(comp, c, false) {
                                lens.push(l);
                            }
                        }
                    }
                }
                match lens.len() {
                    0 => {}
                    1 => {
                        size = RadialSize::Len(lens[0], lens[0]);
                        if !shape_set {
                            circle = true;
                        }
                    }
                    _ => size = RadialSize::Len(lens[0], lens[1]),
                }
                if at.is_some() {
                    pos = parse_position(pos_part_, c);
                } else if legacy && shape_part.iter().any(|p| pos_part(p, c).is_some()) && lens.is_empty() {
                    // prefixed syntax: the position comes first, without "at"
                    pos = parse_position(shape_part, c);
                }
            }
            GradKind::Radial { circle, size, pos }
        }
        "conic-gradient" => {
            let mut from = 0.0;
            let mut pos = (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5));
            if let Some(a) = args.first().filter(|a| !starts_with_color(a)) {
                first_stop = 1;
                let comps = components(a);
                let at = comps.iter().position(|p| ident_lower(p).as_deref() == Some("at"));
                for (k, comp) in comps.iter().enumerate() {
                    if ident_lower(comp).as_deref() == Some("from") {
                        if let Some([tok]) = comps.get(k + 1).map(|p| strip(p)) {
                            from = angle_deg(tok).unwrap_or(0.0);
                        }
                    }
                }
                if let Some(k) = at {
                    pos = parse_position(&comps[k + 1..], c);
                }
            }
            GradKind::Conic { from, pos }
        }
        _ => return None,
    };
    let conic = matches!(kind, GradKind::Conic { .. });
    let mut stops: Vec<GradStop> = Vec::new();
    for a in args.iter().skip(first_stop) {
        let a = strip(a);
        let Some((color, used)) = parse_color_at(a, current) else { continue };
        let mut n = 0;
        for comp in components(&a[used..]) {
            let p = match strip(comp) {
                [tok] if conic && angle_deg(tok).is_some() && !matches!(tok, Tok::Number(..)) => Some(Len::Val(0.0, angle_deg(tok).unwrap_or(0.0) / 360.0)),
                other => match parse_len(other, c, true) {
                    Some(l @ Len::Val(..)) => Some(l),
                    _ => None,
                },
            };
            if let Some(p) = p {
                stops.push(GradStop { color, pos: Some(p) });
                n += 1;
            }
        }
        if n == 0 {
            stops.push(GradStop { color, pos: None });
        }
        if stops.len() >= 64 {
            break;
        }
    }
    if stops.is_empty() {
        return None;
    }
    if stops.len() == 1 {
        let only = stops[0];
        stops.push(GradStop { color: only.color, pos: None });
    }
    Some(Gradient { kind, stops, repeating })
}

/// `box-shadow` / `text-shadow` layers; None for `none` or nothing usable.
fn parse_shadows(value: &[Tok], current: Color, c: &Ctx, is_box: bool) -> Option<Vec<Shadow>> {
    let mut out = Vec::new();
    for layer in comma_list(value) {
        let mut sh = Shadow { dx: 0.0, dy: 0.0, blur: 0.0, spread: 0.0, color: None, inset: false };
        let mut lens = 0;
        let mut bad = false;
        for comp in components(layer) {
            match ident_lower(comp).as_deref() {
                Some("inset") if is_box => {
                    sh.inset = true;
                    continue;
                }
                Some("none") => {
                    bad = true;
                    continue;
                }
                _ => {}
            }
            if let Some(Len::Val(px, _)) = parse_len(comp, c, true) {
                match lens {
                    0 => sh.dx = px,
                    1 => sh.dy = px,
                    2 => sh.blur = fmax(px, 0.0),
                    3 if is_box => sh.spread = px,
                    _ => {}
                }
                lens += 1;
                continue;
            }
            if let Some(Tok::Ident(n)) = strip(comp).first() {
                if n.eq_ignore_ascii_case("currentcolor") {
                    sh.color = None;
                    continue;
                }
            }
            if let Some(cc) = parse_color(comp, current) {
                sh.color = Some(cc);
            }
        }
        if bad || lens < 2 {
            continue;
        }
        // a fully transparent shadow paints nothing
        if sh.color.map(|c| c.a == 0).unwrap_or(false) {
            continue;
        }
        sh.blur = fmin(sh.blur, 200.0);
        out.push(sh);
        if out.len() >= 6 {
            break;
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

fn parse_track(t: &[Tok], c: &Ctx) -> Option<Track> {
    match strip(t) {
        [Tok::Dimension(v, u)] if u == "fr" => Some(Track::Fr(*v)),
        [Tok::Ident(s)] if s.eq_ignore_ascii_case("min-content") => Some(Track::MinContent),
        [Tok::Ident(s)] if s.eq_ignore_ascii_case("auto") || s.contains("content") => Some(Track::Auto),
        [Tok::Function(f), rest @ ..] if f == "minmax" => {
            let inner = &rest[..rest.len().saturating_sub(1)];
            let parts = comma_list(inner);
            if parts.len() != 2 {
                return None;
            }
            let min = parse_len(parts[0], c, false).unwrap_or(Len::Auto);
            match parse_track(parts[1], c)? {
                Track::Fr(f) => Some(Track::MinMax(min, f)),
                Track::Len(l) if min.is_definite() && min != l => Some(Track::Clamp(min, l)),
                Track::Len(l) => Some(Track::Len(l)),
                _ => Some(Track::MinMax(min, 1.0)),
            }
        }
        [Tok::Function(f), ..] if f == "fit-content" => Some(Track::Auto),
        other => parse_len(other, c, false).map(|l| if l.is_definite() { Track::Len(l) } else { Track::Auto }),
    }
}

fn parse_grid_cols(t: &[Tok], c: &Ctx) -> Option<GridCols> {
    if let Some(k) = ident_lower(t) {
        if k == "none" {
            return Some(GridCols::None);
        }
    }
    let mut tracks = Vec::new();
    for comp in components(t) {
        match comp {
            [Tok::Function(f), rest @ ..] if f == "repeat" => {
                let inner = &rest[..rest.len().saturating_sub(1)];
                let comma = inner.iter().position(|x| matches!(x, Tok::Comma))?;
                let count = strip(&inner[..comma]);
                let list = &inner[comma + 1..];
                let sub: Vec<Track> = components(list).into_iter().filter(|x| !matches!(x, [Tok::LBracket, ..])).filter_map(|x| parse_track(x, c)).collect();
                if sub.is_empty() {
                    return None;
                }
                match count {
                    [Tok::Number(n, _)] => {
                        for _ in 0..(*n as usize).min(64) {
                            tracks.extend(sub.iter().cloned());
                        }
                    }
                    [Tok::Ident(k)] if k.eq_ignore_ascii_case("auto-fill") || k.eq_ignore_ascii_case("auto-fit") => {
                        let min = match &sub[0] {
                            Track::MinMax(Len::Val(px, _), _) => *px,
                            Track::Len(Len::Val(px, _)) => *px,
                            Track::Clamp(Len::Val(px, _), _) => *px,
                            _ => 200.0,
                        };
                        return Some(GridCols::AutoFill(fmax(min, 1.0)));
                    }
                    _ => return None,
                }
            }
            [Tok::LBracket, ..] => {}
            other => {
                // skip line names [a b]
                if let Some(tr) = parse_track(other, c) {
                    tracks.push(tr);
                }
            }
        }
    }
    if tracks.is_empty() {
        None
    } else {
        Some(GridCols::Tracks(tracks))
    }
}

/// A grid area / line name (a plain identifier that is not auto / span / a keyword).
fn grid_name(t: &[Tok]) -> Option<String> {
    match strip(t) {
        [Tok::Ident(s)] if !matches!(s.to_ascii_lowercase().as_str(), "auto" | "span" | "inherit" | "initial" | "unset" | "revert") => Some(s.clone()),
        _ => None,
    }
}

/// grid-template-areas strings -> named rectangles ('.' cells are empty). None when a
/// row has a different column count or a name is not a rectangle.
fn parse_grid_areas<'a>(rows: impl Iterator<Item = &'a str>) -> Option<GridAreas> {
    let grid: Vec<Vec<&str>> = rows.map(|r| r.split_ascii_whitespace().collect()).collect();
    if grid.is_empty() || grid.len() > 64 {
        return None;
    }
    let cols = grid[0].len();
    if cols == 0 || cols > 64 || grid.iter().any(|r| r.len() != cols) {
        return None;
    }
    let mut areas: Vec<(String, u16, u16, u16, u16)> = Vec::new();
    for (r, row) in grid.iter().enumerate() {
        for (c, &cell) in row.iter().enumerate() {
            if cell.chars().all(|ch| ch == '.') {
                continue;
            }
            if let Some(a) = areas.iter_mut().find(|a| a.0 == cell) {
                a.1 = a.1.min(r as u16);
                a.2 = a.2.min(c as u16);
                a.3 = a.3.max(r as u16 + 1);
                a.4 = a.4.max(c as u16 + 1);
            } else {
                areas.push((String::from(cell), r as u16, c as u16, r as u16 + 1, c as u16 + 1));
            }
        }
    }
    Some(GridAreas { rows: grid.len() as u16, cols: cols as u16, areas })
}

fn parse_grid_line(t: &[Tok]) -> GridLine {
    let c = components(t);
    let mut span = false;
    let mut num: Option<i32> = None;
    for x in c {
        match x {
            [Tok::Ident(s)] if s.eq_ignore_ascii_case("span") => span = true,
            [Tok::Number(v, _)] => num = Some(*v as i32),
            _ => {}
        }
    }
    match (span, num) {
        (true, Some(n)) => GridLine::Span(n.max(1) as u32),
        (true, None) => GridLine::Span(1),
        (false, Some(n)) => GridLine::Line(n),
        _ => GridLine::Auto,
    }
}

fn parse_content(t: &[Tok]) -> Option<Vec<ContentPart>> {
    if let Some(k) = ident_lower(t) {
        if k == "none" || k == "normal" {
            return None;
        }
    }
    let mut out = Vec::new();
    let t = strip(t);
    // `content: "x" / "alt text"` - drop the alt part
    let t = match t.iter().position(|x| x.is_delim('/')) {
        Some(p) => &t[..p],
        None => t,
    };
    for comp in components(t) {
        match comp {
            [Tok::Str(s)] => out.push(ContentPart::Str(s.clone())),
            [Tok::Ident(s)] => match s.to_ascii_lowercase().as_str() {
                "open-quote" => out.push(ContentPart::OpenQuote),
                "close-quote" => out.push(ContentPart::CloseQuote),
                "no-open-quote" => out.push(ContentPart::NoOpenQuote),
                "no-close-quote" => out.push(ContentPart::NoCloseQuote),
                _ => {}
            },
            [Tok::Function(f), rest @ ..] if f == "attr" => {
                if let Some(Tok::Ident(a)) = rest.iter().find(|x| !x.is_ws()) {
                    out.push(ContentPart::Attr(a.to_ascii_lowercase()));
                }
            }
            [Tok::Function(f), ..] if f == "counter" || f == "counters" => {
                let args = fn_args(comp);
                let Some(Tok::Ident(a)) = args.first().and_then(|t| strip(t).first()) else { continue };
                let style_at = |i: usize| args.get(i).and_then(|t| ident_lower(t)).and_then(|k| parse_list_style(&k)).unwrap_or(ListStyle::Decimal);
                if f == "counter" {
                    out.push(ContentPart::Counter(a.clone(), style_at(1)));
                } else {
                    let sep = args.get(1).and_then(|t| if let [Tok::Str(s)] = strip(t) { Some(s.clone()) } else { None }).unwrap_or_default();
                    out.push(ContentPart::Counters(a.clone(), sep, style_at(2)));
                }
            }
            [Tok::Url(u)] => out.push(ContentPart::Image(u.clone())),
            _ => {}
        }
    }
    Some(out)
}

fn four<T: Copy>(vals: &[T]) -> Option<[T; 4]> {
    Some(match vals.len() {
        1 => [vals[0]; 4],
        2 => [vals[0], vals[1], vals[0], vals[1]],
        3 => [vals[0], vals[1], vals[2], vals[1]],
        4 => [vals[0], vals[1], vals[2], vals[3]],
        _ => return None,
    })
}

const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];

fn side_index(s: &str) -> Option<usize> {
    match s {
        "top" | "block-start" => Some(0),
        "right" | "inline-end" => Some(1),
        "bottom" | "block-end" => Some(2),
        "left" | "inline-start" => Some(3),
        _ => None,
    }
}

/// Parses `border` / `border-side` shorthand parts.
fn parse_border_parts(t: &[Tok], s: &ComputedStyle, c: &Ctx) -> Option<(f32, BorderStyle, Option<Color>)> {
    let mut w = 3.0;
    let mut st = BorderStyle::None;
    let mut col = None;
    let mut any = false;
    for comp in components(t) {
        if let Some(k) = match comp {
            [Tok::Ident(i)] => Some(i.to_ascii_lowercase()),
            _ => None,
        } {
            if let Some(bs) = parse_border_style(&k) {
                st = bs;
                any = true;
                continue;
            }
        }
        if let Some(bw) = border_width_kw(comp, c) {
            w = bw;
            any = true;
            continue;
        }
        if let Some(cc) = parse_color(comp, s.color) {
            col = Some(cc);
            any = true;
            continue;
        }
        return None;
    }
    if any {
        Some((w, st, col))
    } else {
        None
    }
}

/// `flex-basis: 0%`: still a percentage (`Len::has_pct`), so a column of no set height takes the content as the basis
/// (a plain `Val(0, 0)` would be 0 px). Resolves to 0 against any size.
pub const FLEX_BASIS_PCT0: Len = Len::Val(0.0, f32::MIN_POSITIVE);

fn basis_pct0(value: &[Tok], l: Len) -> Len {
    match (strip(value), l) {
        ([Tok::Percentage(p)], Len::Val(px, pct)) if *p == 0.0 && px == 0.0 && pct == 0.0 => FLEX_BASIS_PCT0,
        _ => l,
    }
}

impl ComputedStyle {
    fn reset_prop(&mut self, name: &str, keyword: &str, parent: &ComputedStyle) {
        let inherit = keyword == "inherit" || (keyword == "unset" && INHERITED.contains(&name));
        let src_owned;
        let src: &ComputedStyle = if inherit {
            parent
        } else {
            src_owned = ComputedStyle::initial();
            &src_owned
        };
        match name {
            "object-fit" => self.object_fit = src.object_fit,
            "fill" | "stroke" | "stroke-width" | "stop-color" => {
                let from = src.svg.as_deref().cloned().unwrap_or_default();
                let mut v = self.svg.as_deref().cloned().unwrap_or_default();
                match name {
                    "fill" => v.fill = from.fill,
                    "stroke" => v.stroke = from.stroke,
                    "stop-color" => v.stop_color = from.stop_color,
                    _ => v.stroke_width = from.stroke_width,
                }
                self.svg = if v == SvgCss::default() { None } else { Some(Rc::new(v)) };
            }
            "display" => self.display = src.display,
            "container" | "container-type" | "container-name" => {
                if name != "container-name" {
                    self.container_type = src.container_type;
                }
                if name != "container-type" {
                    self.container_name = src.container_name.clone();
                }
            }
            "position" => self.position = src.position,
            "float" => self.float = src.float,
            "clear" => self.clear = src.clear,
            "color" => self.color = src.color,
            "background" | "background-color" => {
                self.bg_color = src.bg_color;
                if name == "background" {
                    self.bg_image = src.bg_image.clone();
                    self.bg_gradient = src.bg_gradient;
                    self.bg_grad = src.bg_grad.clone();
                }
            }
            "background-image" => {
                self.bg_image = src.bg_image.clone();
                self.bg_gradient = src.bg_gradient;
                self.bg_grad = src.bg_grad.clone();
            }
            n if n.starts_with("mask") || n.starts_with("-webkit-mask") => self.mask = src.mask.clone(),
            "box-shadow" | "-webkit-box-shadow" => {
                self.shadows = src.shadows.clone();
                self.box_shadow = src.box_shadow;
            }
            "text-shadow" => self.text_shadow = src.text_shadow.clone(),
            "outline" | "outline-width" | "outline-style" | "outline-color" | "outline-offset" => {
                if name == "outline" || name == "outline-style" {
                    self.outline_on = src.outline_on;
                    self.outline_style = src.outline_style;
                }
                if name == "outline" || name == "outline-width" {
                    self.outline_w = src.outline_w;
                }
                if name == "outline" || name == "outline-color" {
                    self.outline_color = src.outline_color;
                }
                if name == "outline-offset" {
                    self.outline_off = src.outline_off;
                }
            }
            "width" => self.width = src.width,
            "height" => self.height = src.height,
            "min-width" => self.min_width = src.min_width,
            "max-width" => self.max_width = src.max_width,
            "min-height" => self.min_height = src.min_height,
            "max-height" => self.max_height = src.max_height,
            "margin" => self.margin = src.margin,
            "padding" => self.padding = src.padding,
            "font-size" => self.font_size = src.font_size,
            "font-weight" => self.font_weight = src.font_weight,
            "font-style" => self.italic = src.italic,
            "font-family" => {
                self.mono = src.mono;
                self.family = src.family;
                self.family_fb = src.family_fb;
            }
            "font" => {
                self.font_size = src.font_size;
                self.font_weight = src.font_weight;
                self.italic = src.italic;
                self.mono = src.mono;
                self.family = src.family;
                self.family_fb = src.family_fb;
                self.line_height = src.line_height;
            }
            "line-height" => self.line_height = src.line_height,
            "text-align" => self.text_align = src.text_align,
            "visibility" => self.visible = src.visible,
            "white-space" => self.white_space = src.white_space,
            "text-decoration" | "text-decoration-line" => {
                self.underline = src.underline;
                self.line_through = src.line_through;
                self.overline = src.overline;
                if name == "text-decoration" {
                    self.deco_style = src.deco_style;
                    self.deco_color = src.deco_color;
                    self.deco_thick = src.deco_thick;
                }
            }
            "text-decoration-style" => self.deco_style = src.deco_style,
            "text-decoration-color" => self.deco_color = src.deco_color,
            "text-decoration-thickness" => self.deco_thick = src.deco_thick,
            "text-transform" => self.text_transform = src.text_transform,
            "list-style" | "list-style-type" => self.list_style = src.list_style,
            "overflow" => {
                self.overflow_x = src.overflow_x;
                self.overflow_y = src.overflow_y;
            }
            "border" => {
                self.border_width = src.border_width;
                self.border_style = src.border_style;
                self.border_color = src.border_color;
            }
            "opacity" => self.opacity = src.opacity,
            "filter" | "-webkit-filter" | "backdrop-filter" | "-webkit-backdrop-filter" | "mix-blend-mode" | "transform" | "transform-origin" | "translate" | "rotate" | "scale" | "clip-path" | "-webkit-clip-path" => {
                let from = src.fx.as_deref().cloned().unwrap_or_default();
                let e = self.fx_mut();
                match name {
                    "filter" | "-webkit-filter" => e.filters = from.filters,
                    "backdrop-filter" | "-webkit-backdrop-filter" => e.backdrop = from.backdrop,
                    "mix-blend-mode" => e.blend = from.blend,
                    "transform" => e.transform = from.transform,
                    "transform-origin" => e.origin = from.origin,
                    "translate" => e.translate = from.translate,
                    "rotate" => e.rotate = from.rotate,
                    "scale" => e.scale = from.scale,
                    _ => e.clip = from.clip,
                }
                if name == "transform" {
                    self.translate = src.translate;
                    self.transform_hidden = src.transform_hidden;
                }
                if name.ends_with("filter") && !name.contains("backdrop") {
                    self.blur = src.blur;
                }
                self.fx_settle();
            }
            "z-index" => self.z_index = src.z_index,
            "text-wrap-style" => self.wrap_style = src.wrap_style,
            "hyphens" | "-webkit-hyphens" => self.hyphens = src.hyphens,
            "text-underline-offset" => self.underline_off = src.underline_off,
            "quotes" => self.quotes = src.quotes.clone(),
            "font-variant" => {
                self.small_caps = src.small_caps;
                self.tnum = src.tnum;
            }
            "font-variant-caps" => self.small_caps = src.small_caps,
            "font-kerning" => self.no_kern = src.no_kern,
            "font-variant-numeric" | "font-feature-settings" => self.tnum = src.tnum,
            "line-clamp" | "-webkit-line-clamp" => self.line_clamp = src.line_clamp,
            "counter-reset" | "counter-increment" | "counter-set" => self.counters = src.counters.clone(),
            "content" => self.content = src.content.clone(),
            "cursor" => self.pointer = src.pointer,
            "appearance" | "-webkit-appearance" => self.appearance_none = src.appearance_none,
            "accent-color" => self.accent = src.accent,
            n if n.starts_with("animation") || n.starts_with("-webkit-animation") => self.anim = src.anim.clone(),
            n if n.starts_with("transition") || n.starts_with("-webkit-transition") => self.trans = src.trans.clone(),
            "flex-direction" => self.flex_dir = src.flex_dir,
            "justify-content" => self.justify = src.justify,
            "align-items" => self.align_items = src.align_items,
            "justify-items" => self.justify_items = src.justify_items,
            "justify-self" => self.justify_self = src.justify_self,
            "align-self" => self.align_self = src.align_self,
            "place-self" => {
                self.align_self = src.align_self;
                self.justify_self = src.justify_self;
            }
            "gap" => {
                self.row_gap = src.row_gap;
                self.col_gap = src.col_gap;
                self.col_gap_set = src.col_gap_set;
            }
            _ => {
                if let Some(side) = name.strip_prefix("margin-").and_then(side_index) {
                    self.margin[side] = src.margin[side];
                } else if let Some(side) = name.strip_prefix("padding-").and_then(side_index) {
                    self.padding[side] = src.padding[side];
                } else if let Some(side) = side_index(name) {
                    self.inset[side] = src.inset[side];
                }
            }
        }
    }

    /// Applies one declaration. Returns false if the value was invalid.
    pub fn apply(&mut self, name: &str, raw: &[Tok], cx: &ApplyCtx) -> bool {
        let owned;
        let value: &[Tok] = if has_var(raw) {
            match substitute(raw, &self.custom, 0) {
                Some(v) => {
                    owned = v;
                    &owned
                }
                None => {
                    self.reset_prop(name, "unset", cx.parent);
                    return true;
                }
            }
        } else {
            raw
        };
        let value = strip(value);
        if let Some(k) = is_global_keyword(value) {
            self.reset_prop(name, k, cx.parent);
            return true;
        }
        let c = cx.lctx(self);
        let kw = ident_lower(value);
        let kws = kw.as_deref().unwrap_or("");
        match name {
            "fill" | "stroke" => {
                let paint = if kws == "none" {
                    SvgPaint::None
                } else if kws == "currentcolor" {
                    SvgPaint::Current
                } else if let Some(col) = parse_color(value, self.color) {
                    SvgPaint::Color(col)
                } else {
                    // url(#gradient): style sheet urls were made absolute, keep the fragment
                    let text = super::tokenizer::serialize(value);
                    match (text.starts_with("url("), text.rfind('#')) {
                        (true, Some(h)) => {
                            let id: String = text[h + 1..].chars().take_while(|c| !matches!(c, ')' | '"' | '\'' | ' ')).collect();
                            SvgPaint::Raw(alloc::format!("url(#{})", id))
                        }
                        _ => return false,
                    }
                };
                let mut v = self.svg.as_deref().cloned().unwrap_or_default();
                if name == "fill" {
                    v.fill = Some(paint);
                } else {
                    v.stroke = Some(paint);
                }
                self.svg = Some(Rc::new(v));
            }
            "stop-color" => {
                let Some(col) = parse_color(value, self.color) else { return false };
                let mut v = self.svg.as_deref().cloned().unwrap_or_default();
                v.stop_color = Some(col);
                self.svg = Some(Rc::new(v));
            }
            "stroke-width" => {
                let text = super::tokenizer::serialize(value);
                let num: String = text.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
                let Ok(n) = num.parse::<f32>() else { return false };
                let rest = text.trim()[num.len()..].trim();
                let px = match rest {
                    "" | "px" => n,
                    "em" => n * self.font_size,
                    "rem" => n * cx.root_font,
                    _ => return false,
                };
                let mut v = self.svg.as_deref().cloned().unwrap_or_default();
                v.stroke_width = Some(px);
                self.svg = Some(Rc::new(v));
            }
            "display" => {
                // two-value syntax: "block flow", "inline flex", "inline flow-root"
                let comps = components(value);
                let d = if comps.len() == 2 {
                    let a = ident_lower(comps[0]).unwrap_or_default();
                    let b = ident_lower(comps[1]).unwrap_or_default();
                    match (&*a, &*b) {
                        ("inline", "flex") => Some(Display::InlineFlex),
                        ("inline", "grid") => Some(Display::InlineGrid),
                        ("inline", "flow-root") => Some(Display::InlineBlock),
                        ("inline", "flow") => Some(Display::Inline),
                        ("block", "flex") => Some(Display::Flex),
                        ("block", "grid") => Some(Display::Grid),
                        ("block", "flow") => Some(Display::Block),
                        ("block", "flow-root") => Some(Display::FlowRoot),
                        ("list-item", _) | (_, "list-item") => Some(Display::ListItem),
                        _ => None,
                    }
                } else {
                    parse_display(kws)
                };
                match d {
                    Some(d) => self.display = d,
                    None => return false,
                }
            }
            "position" => {
                self.position = match kws {
                    "static" => Position::Static,
                    "relative" => Position::Relative,
                    "absolute" => Position::Absolute,
                    "fixed" => Position::Fixed,
                    "sticky" | "-webkit-sticky" => Position::Sticky,
                    _ => return false,
                }
            }
            "float" => {
                self.float = match kws {
                    "left" | "inline-start" => Float::Left,
                    "right" | "inline-end" => Float::Right,
                    "none" => Float::None,
                    _ => return false,
                }
            }
            "clear" => {
                self.clear = match kws {
                    "left" | "inline-start" => Clear::Left,
                    "right" | "inline-end" => Clear::Right,
                    "both" => Clear::Both,
                    "none" => Clear::None,
                    _ => return false,
                }
            }
            "box-sizing" | "-webkit-box-sizing" | "-moz-box-sizing" => self.box_border = kws == "border-box",
            // V10: query containers
            "container-type" => {
                self.container_type = match kws {
                    "inline-size" => 1,
                    "size" => 2,
                    "normal" | "scroll-state" => 0,
                    _ => return false,
                }
            }
            "container-name" => self.container_name = container_names(value),
            "container" => {
                // `<name>+ [ / <type> ]`
                let slash = value.iter().position(|t| t.is_delim('/'));
                let (names, kind) = match slash {
                    Some(k) => (&value[..k], Some(strip(&value[k + 1..]))),
                    None => (value, None),
                };
                self.container_name = container_names(names);
                self.container_type = match kind.and_then(ident_lower).as_deref() {
                    Some("inline-size") => 1,
                    Some("size") => 2,
                    Some("normal") | None => 0,
                    _ => return false,
                };
            }
            "visibility" => {
                self.visible = match kws {
                    "visible" => true,
                    "hidden" | "collapse" => false,
                    _ => return false,
                }
            }
            "overflow" => {
                let comps = components(value);
                let a = comps.first().and_then(|x| ident_lower(x)).and_then(|x| parse_overflow(&x));
                let b = comps.get(1).and_then(|x| ident_lower(x)).and_then(|x| parse_overflow(&x)).or(a);
                match (a, b) {
                    (Some(a), Some(b)) => {
                        self.overflow_x = a;
                        self.overflow_y = b;
                    }
                    _ => return false,
                }
            }
            "overflow-x" | "overflow-inline" => match parse_overflow(kws) {
                Some(o) => self.overflow_x = o,
                None => return false,
            },
            "overflow-y" | "overflow-block" => match parse_overflow(kws) {
                Some(o) => self.overflow_y = o,
                None => return false,
            },
            "width" | "inline-size" => match parse_len(value, &c, false) {
                Some(Len::None) | None => return false,
                Some(l) => self.width = l,
            },
            "height" | "block-size" => match parse_len(value, &c, false) {
                Some(Len::None) | None => return false,
                Some(l) => self.height = l,
            },
            "min-width" | "min-inline-size" => match parse_len(value, &c, false) {
                Some(l) => self.min_width = if l == Len::None { Len::Auto } else { l },
                None => return false,
            },
            "min-height" | "min-block-size" => match parse_len(value, &c, false) {
                Some(l) => self.min_height = if l == Len::None { Len::Auto } else { l },
                None => return false,
            },
            "max-width" | "max-inline-size" => match parse_len(value, &c, false) {
                Some(l) => self.max_width = if l == Len::Auto { Len::None } else { l },
                None => return false,
            },
            "max-height" | "max-block-size" => match parse_len(value, &c, false) {
                Some(l) => self.max_height = if l == Len::Auto { Len::None } else { l },
                None => return false,
            },
            "aspect-ratio" => {
                let nums: Vec<f32> = value.iter().filter_map(|t| match t {
                    Tok::Number(v, _) => Some(*v),
                    _ => None,
                }).collect();
                self.aspect_ratio = match nums.len() {
                    1 if nums[0] > 0.0 => Some(nums[0]),
                    2 if nums[1] > 0.0 => Some(nums[0] / nums[1]),
                    _ => None,
                };
            }
            "margin" | "padding" | "inset" | "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline"
            | "inset-block" => {
                let neg = !name.starts_with("padding");
                let vals: Option<smallvec::SmallVec<[Len; 4]>> = components(value).into_iter().map(|x| parse_len(x, &c, neg)).collect();
                let Some(vals) = vals else { return false };
                if vals.iter().any(|v| matches!(v, Len::None | Len::MinContent | Len::MaxContent | Len::FitContent)) {
                    return false;
                }
                let target = if name.starts_with("margin") {
                    &mut self.margin
                } else if name.starts_with("padding") {
                    &mut self.padding
                } else {
                    &mut self.inset
                };
                if name.ends_with("-inline") {
                    let a = vals[0];
                    let b = *vals.get(1).unwrap_or(&a);
                    target[3] = a;
                    target[1] = b;
                } else if name.ends_with("-block") {
                    let a = vals[0];
                    let b = *vals.get(1).unwrap_or(&a);
                    target[0] = a;
                    target[2] = b;
                } else {
                    match four(&vals) {
                        Some(f) => *target = f,
                        None => return false,
                    }
                }
                if name.starts_with("padding") && target.iter().any(|l| l.is_auto()) {
                    for l in target.iter_mut() {
                        if l.is_auto() {
                            *l = Len::ZERO;
                        }
                    }
                }
            }
            "top" | "right" | "bottom" | "left" | "inset-block-start" | "inset-block-end" | "inset-inline-start" | "inset-inline-end" => {
                let side = side_index(name.trim_start_matches("inset-")).unwrap_or(0);
                match parse_len(value, &c, true) {
                    Some(l) => self.inset[side] = l,
                    None => return false,
                }
            }
            "caption-side" => self.caption_bottom = kws == "bottom",
            "column-count" => match strip(value) {
                [Tok::Number(n, _)] => self.col_count = (*n as u16).min(64),
                _ => self.col_count = 0,
            },
            "column-width" => {
                self.col_width = match parse_len(value, &c, false) {
                    Some(Len::Val(px, pct)) if pct == 0.0 => fmax(px, 0.0),
                    _ => 0.0,
                }
            }
            "columns" => {
                self.col_count = 0;
                self.col_width = 0.0;
                for comp in components(value) {
                    match strip(comp) {
                        [Tok::Number(n, _)] => self.col_count = (*n as u16).min(64),
                        other => {
                            if let Some(Len::Val(px, pct)) = parse_len(other, &c, false) {
                                if pct == 0.0 {
                                    self.col_width = fmax(px, 0.0);
                                }
                            }
                        }
                    }
                }
            }
            "column-rule" => {
                self.col_rule = match parse_border_parts(value, self, &c) {
                    Some((w, st, col)) if !matches!(st, BorderStyle::None | BorderStyle::Hidden) && w > 0.0 => Some((w, col)),
                    _ => None,
                }
            }
            "border" => match parse_border_parts(value, self, &c) {
                Some((w, st, col)) => {
                    self.border_width = [w; 4];
                    self.border_style = [st; 4];
                    self.border_color = [col; 4];
                }
                None => return false,
            },
            "border-width" => {
                let vals: Option<smallvec::SmallVec<[f32; 4]>> = components(value).into_iter().map(|x| border_width_kw(x, &c)).collect();
                match vals.and_then(|v| four(&v)) {
                    Some(f) => self.border_width = f,
                    None => return false,
                }
            }
            "border-style" => {
                let vals: Option<smallvec::SmallVec<[BorderStyle; 4]>> = components(value).into_iter().map(|x| ident_lower(x).and_then(|k| parse_border_style(&k))).collect();
                match vals.and_then(|v| four(&v)) {
                    Some(f) => self.border_style = f,
                    None => return false,
                }
            }
            "border-color" => {
                let vals: Option<smallvec::SmallVec<[Option<Color>; 4]>> = components(value).into_iter().map(|x| parse_color(x, self.color).map(Some)).collect();
                match vals.and_then(|v| four(&v)) {
                    Some(f) => self.border_color = f,
                    None => return false,
                }
            }
            "border-radius" | "-webkit-border-radius" | "-moz-border-radius" => {
                let slash = value.iter().position(|t| t.is_delim('/'));
                let before_slash = match slash {
                    Some(p) => &value[..p],
                    None => value,
                };
                let list = |t: &[Tok]| -> Option<[Len; 4]> {
                    let vals: Option<smallvec::SmallVec<[Len; 4]>> = components(t).into_iter().map(|x| parse_len(x, &c, false)).collect();
                    vals.and_then(|v| four(&v))
                };
                let Some(f) = list(before_slash) else { return false };
                let ys = match slash {
                    Some(p) => match list(&value[p + 1..]) {
                        Some(v) => Some(v),
                        None => return false,
                    },
                    None => None,
                };
                self.radius = f;
                self.radius_y = ys.filter(|v| *v != f).map(Rc::new);
            }
            "border-top-left-radius" | "border-top-right-radius" | "border-bottom-right-radius" | "border-bottom-left-radius"
            | "border-start-start-radius" | "border-start-end-radius" | "border-end-end-radius" | "border-end-start-radius" => {
                let idx = match name {
                    "border-top-left-radius" | "border-start-start-radius" => 0,
                    "border-top-right-radius" | "border-start-end-radius" => 1,
                    "border-bottom-right-radius" | "border-end-end-radius" => 2,
                    _ => 3,
                };
                let comps = components(value);
                let first = comps.first().copied().unwrap_or(&[]);
                let Some(l) = parse_len(first, &c, false) else { return false };
                // a second length: the vertical radius
                let ly = match comps.get(1) {
                    Some(x) => match parse_len(x, &c, false) {
                        Some(v) => v,
                        None => return false,
                    },
                    None => l,
                };
                let mut ys = self.radius_y.as_deref().copied().unwrap_or(self.radius);
                self.radius[idx] = l;
                ys[idx] = ly;
                self.radius_y = if ys != self.radius { Some(Rc::new(ys)) } else { None };
            }
            "outline" => {
                // width, style and colour in any order; everything not given is reset
                let (mut on, mut w, mut col, mut st) = (false, 3.0, None, BorderStyle::Solid);
                for comp in components(value) {
                    match ident_lower(comp).as_deref() {
                        Some("none") | Some("hidden") => on = false,
                        Some(k @ ("solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset")) => {
                            on = true;
                            st = parse_border_style(k).unwrap_or(BorderStyle::Solid);
                        }
                        // `auto` is the browser's own focus ring: we draw none
                        Some("auto") => on = false,
                        Some("thin") => w = 1.0,
                        Some("medium") => w = 3.0,
                        Some("thick") => w = 5.0,
                        _ => {
                            if let Some(cc) = parse_color(comp, self.color) {
                                col = Some(cc);
                            } else if let Some(Len::Val(px, _)) = parse_len(comp, &c, false) {
                                w = px;
                            }
                        }
                    }
                }
                self.outline_on = on;
                self.outline_style = st;
                self.outline_w = w;
                self.outline_color = col;
            }
            "outline-style" => {
                self.outline_on = !matches!(kws, "none" | "hidden" | "auto" | "");
                self.outline_style = parse_border_style(kws).unwrap_or(BorderStyle::Solid);
            }
            "outline-width" => match kws {
                "thin" => self.outline_w = 1.0,
                "medium" => self.outline_w = 3.0,
                "thick" => self.outline_w = 5.0,
                _ => match parse_len(value, &c, false) {
                    Some(Len::Val(px, _)) => self.outline_w = px,
                    _ => return false,
                },
            },
            "outline-color" => match parse_color(value, self.color) {
                Some(cc) => self.outline_color = Some(cc),
                None => return false,
            },
            // V9: animations and transitions (lists; the animator reads them)
            "animation" | "-webkit-animation" => match crate::anim::AnimLists::parse_shorthand(value) {
                Some(a) => self.anim = if a.any() { Some(Rc::new(a)) } else { None },
                None => return false,
            },
            n if n.starts_with("animation-") || n.starts_with("-webkit-animation-") => {
                let n = n.trim_start_matches("-webkit-");
                let mut a = self.anim.as_deref().cloned().unwrap_or_default();
                if !a.set_longhand(n, value) {
                    return false;
                }
                // (kept also before a name comes: the longhands of one rule can come in any order)
                self.anim = Some(Rc::new(a));
            }
            "transition" | "-webkit-transition" => match crate::anim::TransLists::parse_shorthand(value) {
                Some(t) => self.trans = if t.props.iter().all(|p| p == "none") { None } else { Some(Rc::new(t)) },
                None => return false,
            },
            n if n.starts_with("transition-") || n.starts_with("-webkit-transition-") => {
                let n = n.trim_start_matches("-webkit-");
                let mut t = self.trans.as_deref().cloned().unwrap_or_default();
                if !t.set_longhand(n, value) {
                    return false;
                }
                self.trans = Some(Rc::new(t));
            }
            "accent-color" => {
                if kws == "auto" {
                    self.accent = None;
                } else {
                    match parse_color(value, self.color) {
                        Some(cc) => self.accent = Some(cc),
                        None => return false,
                    }
                }
            }
            "outline-offset" => match parse_len(value, &c, true) {
                Some(Len::Val(px, _)) => self.outline_off = px,
                _ => return false,
            },
            "z-index" => {
                self.z_index = match strip(value) {
                    [Tok::Number(v, _)] => Some(*v as i32),
                    _ if kws == "auto" => None,
                    _ => return false,
                }
            }
            "opacity" => match strip(value) {
                [Tok::Number(v, _)] => self.opacity = clampf(*v, 0.0, 1.0),
                [Tok::Percentage(p)] => self.opacity = clampf(*p / 100.0, 0.0, 1.0),
                _ => return false,
            },
            "color" => match parse_color(value, cx.parent.color) {
                Some(col) => self.color = col,
                None => return false,
            },
            "background-color" => match parse_color(value, self.color) {
                Some(col) => self.bg_color = col,
                None => return false,
            },
            "background" => {
                // last layer carries the color; take the first image/gradient
                let layers = comma_list(value);
                let last = layers.last().copied().unwrap_or(&[]);
                let mut col = Color::TRANSPARENT;
                let mut img = None;
                let mut grad = None;
                let mut full = None;
                for (li, layer) in layers.iter().enumerate() {
                    for comp in components(layer) {
                        if li == layers.len() - 1 {
                            if let Some(cc) = parse_color(comp, self.color) {
                                col = cc;
                                continue;
                            }
                        }
                        if img.is_none() {
                            if let Some(u) = url_of(comp) {
                                img = Some(u);
                                continue;
                            }
                        }
                        if grad.is_none() {
                            if let Some(g) = gradient_of(comp, self.color) {
                                grad = Some(g);
                                full = gradient_full(comp, self.color, &c).map(Rc::new);
                                continue;
                            }
                        }
                    }
                }
                let _ = last;
                self.bg_color = col;
                self.bg_image = img;
                self.bg_gradient = grad;
                self.bg_grad = full;
                let s = super::tokenizer::serialize(value);
                self.bg_repeat = if s.contains("no-repeat") {
                    (false, false)
                } else if s.contains("repeat-x") {
                    (true, false)
                } else if s.contains("repeat-y") {
                    (false, true)
                } else {
                    (true, true)
                };
                if s.contains("cover") {
                    self.bg_size = BgSize::Cover;
                } else if s.contains("contain") {
                    self.bg_size = BgSize::Contain;
                } else {
                    self.bg_size = BgSize::Auto;
                }
                // position: the first run of lengths / percentages / edge keywords before any '/'
                // (Google's no-JS page: `background:#fff url(nav_logo.png) 0 -258px repeat-x`)
                let kwpos = |x: &[Tok]| -> Option<Len> {
                    match &*ident_lower(x)? {
                        "left" | "top" => Some(Len::ZERO),
                        "center" => Some(Len::Val(0.0, 0.5)),
                        "right" | "bottom" => Some(Len::Val(0.0, 1.0)),
                        _ => None,
                    }
                };
                let mut pos: Vec<Len> = Vec::new();
                'layers: for layer in &layers {
                    for comp in components(layer) {
                        if comp.iter().any(|t| t.is_delim('/')) {
                            break 'layers;
                        }
                        if let Some(l) = kwpos(comp).or_else(|| parse_len(comp, &c, true)) {
                            pos.push(l);
                        } else if !pos.is_empty() {
                            break 'layers;
                        }
                    }
                    if !pos.is_empty() {
                        break;
                    }
                }
                self.bg_pos = match pos.len() {
                    0 => (Len::ZERO, Len::ZERO),
                    1 => (pos[0], Len::Val(0.0, 0.5)),
                    _ => (pos[0], pos[1]),
                };
            }
            "mask" | "mask-image" | "mask-size" | "mask-position" | "mask-repeat" | "mask-origin" | "mask-clip" | "mask-composite" | "mask-mode" | "-webkit-mask" | "-webkit-mask-image" | "-webkit-mask-size" | "-webkit-mask-position" | "-webkit-mask-repeat" | "-webkit-mask-origin" | "-webkit-mask-clip" | "-webkit-mask-composite" => return self.apply_mask(name, value, &c),
            "background-image" => {
                let layers = comma_list(value);
                let u = layers.iter().find_map(|l| url_of(l));
                let g = layers.iter().find_map(|l| gradient_of(strip(l), self.color));
                if u.is_some() || g.is_some() {
                    self.bg_image = u;
                    self.bg_gradient = g;
                    self.bg_grad = layers.iter().find_map(|l| gradient_full(strip(l), self.color, &c)).map(Rc::new);
                } else if kws == "none" {
                    self.bg_image = None;
                    self.bg_gradient = None;
                    self.bg_grad = None;
                } else {
                    return false;
                }
            }
            "background-size" => {
                self.bg_size = match kws {
                    "cover" => BgSize::Cover,
                    "contain" => BgSize::Contain,
                    "auto" => BgSize::Auto,
                    _ => {
                        let comps = components(comma_list(value)[0]);
                        let a = comps.first().and_then(|x| parse_len(x, &c, false)).unwrap_or(Len::Auto);
                        let b = comps.get(1).and_then(|x| parse_len(x, &c, false)).unwrap_or(Len::Auto);
                        BgSize::Len(a, b)
                    }
                }
            }
            "background-repeat" => {
                self.bg_repeat = match kws {
                    "no-repeat" => (false, false),
                    "repeat-x" => (true, false),
                    "repeat-y" => (false, true),
                    _ => (true, true),
                }
            }
            "background-position" => {
                let comps = components(comma_list(value)[0]);
                let kwpos = |x: &[Tok]| -> Option<Len> {
                    match &*ident_lower(x)? {
                        "left" | "top" => Some(Len::ZERO),
                        "center" => Some(Len::Val(0.0, 0.5)),
                        "right" | "bottom" => Some(Len::Val(0.0, 1.0)),
                        _ => None,
                    }
                };
                let a = comps.first().and_then(|x| kwpos(x).or_else(|| parse_len(x, &c, true))).unwrap_or(Len::ZERO);
                let b = comps.get(1).and_then(|x| kwpos(x).or_else(|| parse_len(x, &c, true))).unwrap_or(Len::Val(0.0, 0.5));
                self.bg_pos = (a, b);
            }
            "font-size" => match parse_font_size(value, cx.parent.font_size, &c) {
                Some(px) => self.font_size = fmax(px, 0.0),
                None => return false,
            },
            "font-weight" => match parse_weight(value, cx.parent.font_weight) {
                Some(w) => self.font_weight = w,
                None => return false,
            },
            "font-style" => self.italic = kws == "italic" || kws.starts_with("oblique") || value.first().map(|t| t.is_ident("oblique")).unwrap_or(false),
            "font-family" => {
                (self.family, self.family_fb) = family_of(value);
                self.mono = family_mono(self.family, self.family_fb);
            }
            "font" => {
                // [style] [variant] [weight] size[/line-height] family
                let comps = components(value);
                if comps.len() == 1 {
                    if let Some(k) = ident_lower(comps[0]) {
                        if matches!(&*k, "caption" | "icon" | "menu" | "message-box" | "small-caption" | "status-bar") {
                            self.font_size = 13.0;
                            self.font_weight = 400;
                            return true;
                        }
                    }
                    return false;
                }
                let mut i = 0;
                let mut style_it = false;
                let mut weight = 400u16;
                let mut caps = 0u8;
                while i < comps.len() {
                    let comp = comps[i];
                    if let Some(k) = ident_lower(comp) {
                        match &*k {
                            "italic" | "oblique" => {
                                style_it = true;
                                i += 1;
                                continue;
                            }
                            "normal" => {
                                i += 1;
                                continue;
                            }
                            "small-caps" => {
                                caps = 1;
                                i += 1;
                                continue;
                            }
                            "bold" | "bolder" | "lighter" => {
                                weight = parse_weight(comp, cx.parent.font_weight).unwrap_or(400);
                                i += 1;
                                continue;
                            }
                            _ => {}
                        }
                        if font_size_kw(&k, cx.parent.font_size).is_none() {
                            // condensed / expanded etc.
                            if k.ends_with("condensed") || k.ends_with("expanded") {
                                i += 1;
                                continue;
                            }
                        }
                    }
                    if let [Tok::Number(v, _)] = comp {
                        weight = clampf(*v, 1.0, 1000.0) as u16;
                        i += 1;
                        continue;
                    }
                    break;
                }
                if i >= comps.len() {
                    return false;
                }
                // size (maybe followed by /line-height)
                let rest = comps[i..].concat();
                let slash = rest.iter().position(|t| t.is_delim('/'));
                let size_toks = match slash {
                    Some(p) => &rest[..p],
                    None => {
                        let first = components(&rest);
                        let n = first.first().map(|x| x.len()).unwrap_or(0);
                        &rest[..n]
                    }
                };
                let Some(size) = parse_font_size(size_toks, cx.parent.font_size, &c) else { return false };
                self.font_size = size;
                self.font_weight = weight;
                self.italic = style_it;
                self.small_caps = caps;
                self.tnum = false;
                self.line_height = LineHeight::Normal;
                let after_size = match slash {
                    Some(p) => {
                        let lh_and_family = &rest[p + 1..];
                        let lc = components(lh_and_family);
                        if let Some(lh) = lc.first() {
                            let c2 = Ctx { em: size, ..c };
                            if let Some(l) = parse_line_height(lh, &c2) {
                                self.line_height = l;
                            }
                        }
                        lc.get(1..).map(|x| x.concat()).unwrap_or_default()
                    }
                    None => rest[size_toks.len()..].to_vec(),
                };
                (self.family, self.family_fb) = family_of(&after_size);
                self.mono = family_mono(self.family, self.family_fb);
            }
            "line-height" => match parse_line_height(value, &c) {
                Some(l) => self.line_height = l,
                None => return false,
            },
            "text-align" | "-webkit-text-align" => {
                self.text_align = match kws {
                    "left" | "start" | "-webkit-left" | "-moz-left" => TextAlign::Left,
                    "right" | "end" | "-webkit-right" | "-moz-right" => TextAlign::Right,
                    "center" | "-webkit-center" | "-moz-center" => TextAlign::Center,
                    "justify" => TextAlign::Justify,
                    "match-parent" => cx.parent.text_align,
                    _ => return false,
                }
            }
            "text-indent" => match parse_len(components(value).first().copied().unwrap_or(&[]), &c, true) {
                Some(l) => self.text_indent = l,
                None => return false,
            },
            "text-decoration" | "text-decoration-line" | "-webkit-text-decoration" => {
                let s = super::tokenizer::serialize(value).to_ascii_lowercase();
                self.underline = s.contains("underline");
                self.line_through = s.contains("line-through");
                self.overline = s.contains("overline");
                if name != "text-decoration-line" {
                    // the shorthand also carries style, colour and thickness (reset when absent)
                    let (mut style, mut col, mut thick) = (0u8, None, 0.0f32);
                    for comp in components(value) {
                        match ident_lower(comp).as_deref() {
                            Some("solid") => style = 0,
                            Some("double") => style = 1,
                            Some("dotted") => style = 2,
                            Some("dashed") => style = 3,
                            Some("wavy") => style = 4,
                            Some("underline") | Some("overline") | Some("line-through") | Some("none") | Some("blink") | Some("auto") | Some("from-font") => {}
                            _ => {
                                if let Some(cc) = parse_color(comp, self.color) {
                                    col = Some(cc);
                                } else if let Some(Len::Val(px, pct)) = parse_len(comp, &c, false) {
                                    thick = px + pct * self.font_size;
                                }
                            }
                        }
                    }
                    self.deco_style = style;
                    self.deco_color = col;
                    self.deco_thick = thick;
                }
            }
            "text-decoration-style" => {
                self.deco_style = match kws {
                    "solid" => 0,
                    "double" => 1,
                    "dotted" => 2,
                    "dashed" => 3,
                    "wavy" => 4,
                    _ => return false,
                }
            }
            "text-decoration-color" => match parse_color(value, self.color) {
                Some(cc) => self.deco_color = Some(cc),
                None => return false,
            },
            "text-decoration-thickness" => match parse_len(value, &c, false) {
                Some(Len::Val(px, pct)) => self.deco_thick = px + pct * self.font_size,
                _ => self.deco_thick = 0.0,
            },
            "text-transform" => {
                self.text_transform = match kws {
                    "uppercase" => TextTransform::Uppercase,
                    "lowercase" => TextTransform::Lowercase,
                    "capitalize" => TextTransform::Capitalize,
                    "none" => TextTransform::None,
                    _ => return false,
                }
            }
            "white-space" | "white-space-collapse" | "text-wrap-mode" => {
                self.white_space = match kws {
                    "normal" | "collapse" | "wrap" => WhiteSpace::Normal,
                    "pre" | "preserve" => WhiteSpace::Pre,
                    "nowrap" => WhiteSpace::NoWrap,
                    "pre-wrap" | "break-spaces" | "preserve-breaks" => WhiteSpace::PreWrap,
                    "pre-line" => WhiteSpace::PreLine,
                    _ => {
                        if name == "text-wrap-mode" {
                            return false;
                        }
                        let s = super::tokenizer::serialize(value).to_ascii_lowercase();
                        if s.contains("nowrap") {
                            WhiteSpace::NoWrap
                        } else {
                            return false;
                        }
                    }
                }
            }
            "text-wrap" | "text-wrap-style" => {
                for comp in components(value) {
                    match ident_lower(comp).as_deref() {
                        Some("nowrap") if name == "text-wrap" => self.white_space = WhiteSpace::NoWrap,
                        Some("wrap") if name == "text-wrap" => {
                            if self.white_space == WhiteSpace::NoWrap {
                                self.white_space = WhiteSpace::Normal;
                            }
                        }
                        Some("balance") => self.wrap_style = 1,
                        Some("pretty") => self.wrap_style = 2,
                        Some("auto") | Some("stable") => self.wrap_style = 0,
                        _ => {}
                    }
                }
            }
            "font-variant" | "font-variant-caps" | "font-variant-numeric" => {
                let words: Vec<String> = components(value).iter().filter_map(|c| ident_lower(c).map(|k| String::from(&*k))).collect();
                if words.is_empty() {
                    return false;
                }
                if name != "font-variant-numeric" {
                    self.small_caps = if words.iter().any(|w| w == "all-small-caps" || w == "all-petite-caps") {
                        2
                    } else if words.iter().any(|w| w == "small-caps" || w == "petite-caps" || w == "unicase" || w == "titling-caps") {
                        1
                    } else {
                        0
                    };
                }
                if name != "font-variant-caps" {
                    self.tnum = words.iter().any(|w| w == "tabular-nums");
                }
            }
            "font-kerning" => {
                self.no_kern = match kws {
                    "none" => true,
                    "auto" | "normal" => false,
                    _ => return false,
                }
            }
            "font-feature-settings" => {
                // only "tnum" is drawn; `normal` or a list without it turns it off
                let mut on = false;
                let toks: Vec<&Tok> = value.iter().filter(|t| !matches!(t, Tok::Ws)).collect();
                for (i, t) in toks.iter().enumerate() {
                    if matches!(t, Tok::Str(tag) if tag == "tnum") {
                        on = !matches!(toks.get(i + 1), Some(Tok::Number(v, _)) if *v == 0.0) && !matches!(toks.get(i + 1), Some(Tok::Ident(k)) if k.eq_ignore_ascii_case("off"));
                    }
                }
                self.tnum = on;
            }
            "hyphens" | "-webkit-hyphens" => {
                self.hyphens = match kws {
                    "none" => 1,
                    "auto" => 2,
                    "manual" => 0,
                    _ => return false,
                }
            }
            "text-underline-offset" => {
                self.underline_off = if kws == "auto" {
                    None
                } else {
                    match parse_len(value, &c, true) {
                        Some(Len::Val(px, pct)) => Some(px + pct * self.font_size),
                        _ => return false,
                    }
                }
            }
            "quotes" => {
                if kws == "auto" {
                    self.quotes = None;
                } else if kws == "none" {
                    self.quotes = Some(Rc::new(Vec::new()));
                } else {
                    let strs: Vec<String> = value.iter().filter_map(|t| if let Tok::Str(s) = t { Some(s.clone()) } else { None }).collect();
                    if strs.len() < 2 || strs.len() % 2 != 0 {
                        return false;
                    }
                    self.quotes = Some(Rc::new(strs.chunks(2).map(|p| (p[0].clone(), p[1].clone())).collect()));
                }
            }
            "line-clamp" | "-webkit-line-clamp" => {
                self.line_clamp = if kws == "none" {
                    0
                } else {
                    match strip(value) {
                        [Tok::Number(v, _)] if *v >= 1.0 => (*v as u32).min(1000) as u16,
                        _ => return false,
                    }
                }
            }
            "-webkit-box-orient" | "box-orient" => {
                self.box_vertical = kws == "vertical" || kws == "block-axis";
                if self.box_vertical {
                    self.flex_dir = FlexDir::Column;
                }
            }
            "counter-reset" | "counter-increment" | "counter-set" => {
                let mut list: Vec<(String, i32)> = Vec::new();
                if kws != "none" {
                    let def = if name == "counter-increment" { 1 } else { 0 };
                    for comp in components(value) {
                        match strip(comp) {
                            [Tok::Ident(n)] => list.push((n.clone(), def)),
                            [Tok::Number(v, _)] => {
                                if let Some(l) = list.last_mut() {
                                    l.1 = *v as i32;
                                } else {
                                    return false;
                                }
                            }
                            _ => return false,
                        }
                    }
                }
                let mut ops = self.counters.as_deref().cloned().unwrap_or_default();
                match name {
                    "counter-reset" => ops.reset = list,
                    "counter-increment" => ops.increment = list,
                    _ => ops.set = list,
                }
                self.counters = if ops == CounterOps::default() { None } else { Some(Rc::new(ops)) };
            }
            "word-break" => {
                if kws == "break-all" || kws == "break-word" {
                    self.break_words = true;
                    self.break_anywhere = true;
                } else if kws == "normal" {
                    self.break_anywhere = false;
                }
            }
            "overflow-wrap" | "word-wrap" => {
                self.break_words = kws == "break-word" || kws == "anywhere";
                self.break_anywhere = kws == "anywhere";
            }
            "text-overflow" => self.text_overflow_ellipsis = kws == "ellipsis",
            "letter-spacing" => {
                self.letter_spacing = if kws == "normal" {
                    0.0
                } else {
                    match parse_len(value, &c, true) {
                        Some(Len::Val(px, _)) => px,
                        _ => return false,
                    }
                }
            }
            "word-spacing" => {
                self.word_spacing = if kws == "normal" {
                    0.0
                } else {
                    match parse_len(value, &c, true) {
                        Some(Len::Val(px, _)) => px,
                        _ => return false,
                    }
                }
            }
            "vertical-align" => {
                self.vertical_align = match kws {
                    "baseline" => VAlign::Baseline,
                    "top" => VAlign::Top,
                    "middle" => VAlign::Middle,
                    "bottom" => VAlign::Bottom,
                    "text-top" => VAlign::TextTop,
                    "text-bottom" => VAlign::TextBottom,
                    "sub" => VAlign::Sub,
                    "super" => VAlign::Super,
                    _ => match parse_len(value, &c, true) {
                        Some(Len::Val(px, pct)) => VAlign::Len(px + pct * self.line_height_px()),
                        _ => return false,
                    },
                }
            }
            "list-style-type" => match parse_list_style(kws) {
                Some(l) => self.list_style = l,
                None => {
                    if matches!(strip(value), [Tok::Str(_)]) {
                        self.list_style = ListStyle::None;
                    } else {
                        return false;
                    }
                }
            },
            "list-style-position" => self.list_inside = kws == "inside",
            "list-style-image" => self.list_image = url_of(value),
            "list-style" => {
                let mut ok = false;
                for comp in components(value) {
                    if let Some(k) = ident_lower(comp) {
                        if k == "inside" {
                            self.list_inside = true;
                            ok = true;
                        } else if k == "outside" {
                            self.list_inside = false;
                            ok = true;
                        } else if let Some(l) = parse_list_style(&k) {
                            self.list_style = l;
                            ok = true;
                        }
                    } else if let Some(u) = url_of(comp) {
                        self.list_image = Some(u);
                        ok = true;
                    }
                }
                if !ok {
                    return false;
                }
            }
            "flex-direction" | "-webkit-flex-direction" => {
                self.flex_dir = match kws {
                    "row" => FlexDir::Row,
                    "row-reverse" => FlexDir::RowReverse,
                    "column" => FlexDir::Column,
                    "column-reverse" => FlexDir::ColumnReverse,
                    _ => return false,
                }
            }
            "flex-wrap" | "-webkit-flex-wrap" => self.flex_wrap = kws == "wrap" || kws == "wrap-reverse",
            "flex-flow" => {
                for comp in components(value) {
                    let k = ident_lower(comp).unwrap_or_default();
                    match &*k {
                        "row" => self.flex_dir = FlexDir::Row,
                        "row-reverse" => self.flex_dir = FlexDir::RowReverse,
                        "column" => self.flex_dir = FlexDir::Column,
                        "column-reverse" => self.flex_dir = FlexDir::ColumnReverse,
                        "wrap" | "wrap-reverse" => self.flex_wrap = true,
                        "nowrap" => self.flex_wrap = false,
                        _ => return false,
                    }
                }
            }
            "justify-content" | "-webkit-justify-content" => match last_ident(value).and_then(|k| parse_justify(&k)) {
                Some(j) => self.justify = j,
                None => return false,
            },
            "align-content" => match last_ident(value).and_then(|k| parse_justify(&k)) {
                Some(j) => self.align_content = j,
                None => return false,
            },
            "align-items" | "-webkit-align-items" => match last_ident(value).and_then(|k| parse_align(&k)) {
                Some(a) => self.align_items = a,
                None => return false,
            },
            "align-self" => match last_ident(value).and_then(|k| parse_align(&k)) {
                Some(a) => self.align_self = a,
                None => return false,
            },
            "justify-items" => match last_ident(value).and_then(|k| parse_align(&k)) {
                Some(a) => self.justify_items = a,
                None => return false,
            },
            "justify-self" => match last_ident(value).and_then(|k| parse_align(&k)) {
                Some(a) => self.justify_self = a,
                None => return false,
            },
            "place-items" => {
                let comps = components(value);
                if let Some(a) = comps.first().and_then(|x| ident_lower(x)).and_then(|k| parse_align(&k)) {
                    self.align_items = a;
                    self.justify_items = comps.get(1).and_then(|x| ident_lower(x)).and_then(|k| parse_align(&k)).unwrap_or(a);
                }
            }
            "place-content" => {
                let comps = components(value);
                if let Some(a) = comps.first().and_then(|x| ident_lower(x)).and_then(|k| parse_justify(&k)) {
                    self.align_content = a;
                    self.justify = comps.get(1).and_then(|x| ident_lower(x)).and_then(|k| parse_justify(&k)).unwrap_or(a);
                }
            }
            "place-self" => {
                let comps = components(value);
                if let Some(a) = comps.first().and_then(|x| ident_lower(x)).and_then(|k| parse_align(&k)) {
                    self.align_self = a;
                    self.justify_self = comps.get(1).and_then(|x| ident_lower(x)).and_then(|k| parse_align(&k)).unwrap_or(a);
                }
            }
            "flex-grow" | "-webkit-flex-grow" | "-webkit-box-flex" => match parse_number(value) {
                Some(v) => self.flex_grow = fmax(v, 0.0),
                None => return false,
            },
            "flex-shrink" | "-webkit-flex-shrink" => match parse_number(value) {
                Some(v) => self.flex_shrink = fmax(v, 0.0),
                None => return false,
            },
            "flex-basis" | "-webkit-flex-basis" => match parse_len(value, &c, false) {
                Some(Len::None) | None => {
                    if kws == "content" {
                        self.flex_basis = Len::Auto;
                    } else {
                        return false;
                    }
                }
                Some(l) => self.flex_basis = basis_pct0(value, l),
            },
            "flex" | "-webkit-flex" | "-ms-flex" => {
                match kws {
                    "none" => {
                        self.flex_grow = 0.0;
                        self.flex_shrink = 0.0;
                        self.flex_basis = Len::Auto;
                        return true;
                    }
                    "auto" => {
                        self.flex_grow = 1.0;
                        self.flex_shrink = 1.0;
                        self.flex_basis = Len::Auto;
                        return true;
                    }
                    "initial" => {
                        self.flex_grow = 0.0;
                        self.flex_shrink = 1.0;
                        self.flex_basis = Len::Auto;
                        return true;
                    }
                    _ => {}
                }
                let comps = components(value);
                let mut nums = Vec::new();
                let mut basis = None;
                for comp in &comps {
                    if let Some(n) = parse_number(comp) {
                        nums.push(n);
                    } else if let Some(l) = parse_len(comp, &c, false) {
                        basis = Some(basis_pct0(comp, l));
                    } else if ident_lower(comp).as_deref() == Some("content") {
                        basis = Some(Len::Auto);
                    } else {
                        return false;
                    }
                }
                self.flex_grow = nums.first().copied().unwrap_or(1.0);
                self.flex_shrink = nums.get(1).copied().unwrap_or(1.0);
                // an omitted basis is 0% (Tailwind's `flex-1` = `1 1 0%`): against a column of no set height it
                // counts as the content (web-render B3)
                self.flex_basis = basis.unwrap_or(if nums.is_empty() { Len::Auto } else { FLEX_BASIS_PCT0 });
            }
            "order" => match parse_number(value) {
                Some(v) => self.order = v as i32,
                None => return false,
            },
            "gap" | "grid-gap" => {
                let comps = components(value);
                let r = comps.first().and_then(|x| if ident_lower(x).as_deref() == Some("normal") { Some(Len::ZERO) } else { parse_len(x, &c, false) });
                let Some(r) = r else { return false };
                let cg = comps.get(1).and_then(|x| parse_len(x, &c, false)).unwrap_or(r);
                self.row_gap = r;
                self.col_gap = cg;
                self.col_gap_set = comps.get(1).or(comps.first()).map(|x| ident_lower(x).as_deref() != Some("normal")).unwrap_or(false);
            }
            "row-gap" | "grid-row-gap" => match parse_len(value, &c, false) {
                Some(l) => self.row_gap = if l.is_definite() { l } else { Len::ZERO },
                None => {
                    if kws == "normal" {
                        self.row_gap = Len::ZERO
                    } else {
                        return false;
                    }
                }
            },
            "column-gap" | "grid-column-gap" => match parse_len(value, &c, false) {
                Some(l) => {
                    self.col_gap = if l.is_definite() { l } else { Len::ZERO };
                    self.col_gap_set = true;
                }
                None => {
                    if kws == "normal" {
                        self.col_gap = Len::ZERO;
                        self.col_gap_set = false;
                    } else {
                        return false;
                    }
                }
            },
            "grid-template-columns" => match parse_grid_cols(value, &c) {
                Some(g) => self.grid_cols = g,
                None => return false,
            },
            "grid-template-rows" => match parse_grid_cols(value, &c) {
                Some(g) => self.grid_rows = g,
                None => return false,
            },
            "grid-template-areas" => {
                if kws == "none" {
                    self.grid_areas = None;
                } else {
                    match parse_grid_areas(value.iter().filter_map(|t| if let Tok::Str(x) = t { Some(x.as_str()) } else { None })) {
                        Some(a) => self.grid_areas = Some(Rc::new(a)),
                        None => return false,
                    }
                }
            }
            "grid-template" => {
                if kws == "none" {
                    self.grid_cols = GridCols::None;
                    self.grid_rows = GridCols::None;
                    self.grid_areas = None;
                    return true;
                }
                let slash = value.iter().position(|t| t.is_delim('/'));
                let (rows_part, cols_part) = match slash {
                    Some(p) => (&value[..p], Some(&value[p + 1..])),
                    None => (value, None),
                };
                if rows_part.iter().any(|t| matches!(t, Tok::Str(_))) {
                    // 'a a' 40px 'b c' 1fr / 1fr 2fr: area rows, each optionally followed by its size
                    let mut strs: Vec<&str> = Vec::new();
                    let mut sizes: Vec<Track> = Vec::new();
                    let mut pending: Vec<Tok> = Vec::new();
                    for t in rows_part {
                        if let Tok::Str(x) = t {
                            if !strs.is_empty() {
                                sizes.push(parse_track(&pending, &c).unwrap_or(Track::Auto));
                            }
                            pending.clear();
                            strs.push(x.as_str());
                        } else {
                            pending.push(t.clone());
                        }
                    }
                    if !strs.is_empty() {
                        sizes.push(parse_track(&pending, &c).unwrap_or(Track::Auto));
                    }
                    match parse_grid_areas(strs.into_iter()) {
                        Some(a) => self.grid_areas = Some(Rc::new(a)),
                        None => return false,
                    }
                    self.grid_rows = GridCols::Tracks(sizes);
                } else if let Some(g) = parse_grid_cols(rows_part, &c) {
                    self.grid_rows = g;
                    self.grid_areas = None;
                }
                if let Some(cp) = cols_part {
                    if let Some(g) = parse_grid_cols(cp, &c) {
                        self.grid_cols = g;
                    }
                }
            }
            "grid-area" => {
                // <name> | row-start / column-start / row-end / column-end
                let parts: Vec<&[Tok]> = value.split(|t| t.is_delim('/')).collect();
                if let Some(n) = grid_name(parts[0]) {
                    self.grid_area = Some(Rc::from(n.as_str()));
                    self.grid_row = (GridLine::Auto, GridLine::Auto);
                    self.grid_col = (GridLine::Auto, GridLine::Auto);
                } else {
                    self.grid_area = None;
                    let g = |i: usize| parts.get(i).map(|p| parse_grid_line(p)).unwrap_or(GridLine::Auto);
                    self.grid_row = (g(0), g(2));
                    self.grid_col = (g(1), g(3));
                }
            }
            "grid-auto-flow" => {
                let words: Vec<String> = value.iter().filter_map(|t| if let Tok::Ident(x) = t { Some(x.to_ascii_lowercase()) } else { None }).collect();
                self.grid_flow_col = words.iter().any(|w| w == "column");
                self.grid_dense = words.iter().any(|w| w == "dense");
            }
            "grid-auto-rows" => match components(value).first().and_then(|x| parse_track(x, &c)) {
                Some(t) => self.grid_auto_rows = t,
                None => return false,
            },
            "grid-column" | "grid-row" => {
                if let Some(n) = grid_name(value.split(|t| t.is_delim('/')).next().unwrap_or(&[])) {
                    // a named area's lines on this axis: placed like grid-area
                    self.grid_area = Some(Rc::from(n.as_str()));
                    return true;
                }
                let (a, b) = match value.iter().position(|t| t.is_delim('/')) {
                    Some(p) => (parse_grid_line(&value[..p]), parse_grid_line(&value[p + 1..])),
                    None => (parse_grid_line(value), GridLine::Auto),
                };
                if name == "grid-column" {
                    self.grid_col = (a, b);
                } else {
                    self.grid_row = (a, b);
                }
            }
            "grid-column-start" => self.grid_col.0 = parse_grid_line(value),
            "grid-column-end" => self.grid_col.1 = parse_grid_line(value),
            "grid-row-start" => self.grid_row.0 = parse_grid_line(value),
            "grid-row-end" => self.grid_row.1 = parse_grid_line(value),
            "content" => self.content = parse_content(value),
            "cursor" => self.pointer = kws == "pointer" || kws == "hand",
            "border-collapse" => self.border_collapse = kws == "collapse",
            "border-spacing" => match components(value).first().and_then(|x| parse_len(x, &c, false)) {
                Some(Len::Val(px, _)) => self.border_spacing = px,
                _ => return false,
            },
            "table-layout" => self.table_fixed = kws == "fixed",
            "object-fit" => match kws {
                "cover" => self.object_fit = ObjectFit::Cover,
                "contain" => self.object_fit = ObjectFit::Contain,
                "scale-down" => self.object_fit = ObjectFit::ScaleDown,
                "fill" | "initial" | "unset" => self.object_fit = ObjectFit::Fill,
                _ => return false,
            },
            "appearance" | "-webkit-appearance" => self.appearance_none = kws == "none",
            "background-clip" | "-webkit-background-clip" => self.bg_clip_text = kws == "text",
            "box-shadow" | "-webkit-box-shadow" => {
                self.box_shadow = kws != "none";
                self.shadows = parse_shadows(value, self.color, &c, true).map(Rc::new);
            }
            "text-shadow" => self.text_shadow = parse_shadows(value, self.color, &c, false).map(Rc::new),
            "filter" | "-webkit-filter" => {
                let Some(f) = parse_filters(value, self.color, &c) else { return false };
                self.blur = f.iter().map(|f| if let Filter::Blur(b) = f { *b } else { 0.0 }).fold(0.0, fmax);
                self.fx_mut().filters = f;
                self.fx_settle();
            }
            "backdrop-filter" | "-webkit-backdrop-filter" => {
                let Some(f) = parse_filters(value, self.color, &c) else { return false };
                self.fx_mut().backdrop = f;
                self.fx_settle();
            }
            "mix-blend-mode" => {
                let Some(m) = blend_mode(kws) else { return false };
                self.fx_mut().blend = m;
                self.fx_settle();
            }
            "transform-origin" => {
                let comps: Vec<&[Tok]> = components(value).into_iter().collect();
                if comps.is_empty() || comps.len() > 3 {
                    return false;
                }
                let o = parse_position(&comps[..comps.len().min(2)], &c);
                self.fx_mut().origin = if o == (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5)) { None } else { Some(o) };
                self.fx_settle();
            }
            "translate" => {
                if kws == "none" {
                    self.fx_mut().translate = None;
                } else {
                    let comps: Vec<&[Tok]> = components(value).into_iter().collect();
                    let l = |t: &[Tok]| match parse_len(t, &c, true) {
                        Some(l @ Len::Val(..)) => Some(l),
                        _ => None,
                    };
                    let (Some(x), y) = (comps.first().and_then(|t| l(t)), comps.get(1).map(|t| l(t))) else { return false };
                    let Some(y) = y.unwrap_or(Some(Len::ZERO)) else { return false };
                    self.fx_mut().translate = if x == Len::ZERO && y == Len::ZERO { None } else { Some((x, y)) };
                }
                self.fx_settle();
            }
            "rotate" => {
                let comps: Vec<&[Tok]> = components(value).into_iter().collect();
                let deg = if kws == "none" {
                    0.0
                } else {
                    // `rotate: z 45deg` / `rotate: 0 0 1 45deg` turn about z; about x or y: not drawn
                    match comps.last().and_then(|t| angle_deg(strip(t).first()?)) {
                        Some(d) if comps.len() == 1 || matches!(ident_lower(comps[0]).as_deref(), Some("z")) || comps.len() == 4 => d,
                        Some(_) => 0.0,
                        None => return false,
                    }
                };
                self.fx_mut().rotate = deg;
                self.fx_settle();
            }
            "scale" => {
                let sc = if kws == "none" {
                    None
                } else {
                    let comps: Vec<&[Tok]> = components(value).into_iter().collect();
                    let Some(x) = comps.first().and_then(|t| amount(t)) else { return false };
                    let y = comps.get(1).and_then(|t| amount(t)).unwrap_or(x);
                    if x == 1.0 && y == 1.0 { None } else { Some((x, y)) }
                };
                self.fx_mut().scale = sc;
                self.fx_settle();
            }
            "pointer-events" => self.pointer_events = kws != "none",
            "transform" => {
                // translate far off-screen / scale(0) is a common hiding trick
                let s = super::tokenizer::serialize(value).to_ascii_lowercase();
                self.transform_hidden = s.contains("scale(0)") || s.contains("scale(0,") || s.contains("-9999") || s.contains("-100vw");
                // translations alone move the painted box (`translate`); anything else draws it through a matrix (V5)
                let fns = parse_transform_fns(value, &c).unwrap_or_default();
                let only_moves = fns.iter().all(|f| matches!(f, TransformFn::Translate(..)) || matches!(f, TransformFn::Scale(x, y) if *x == 1.0 && *y == 1.0) || matches!(f, TransformFn::Rotate(d) if *d == 0.0));
                if only_moves {
                    self.translate = parse_translate(&s, self.font_size);
                    if self.fx.as_ref().map_or(false, |e| !e.transform.is_empty()) {
                        self.fx_mut().transform = Vec::new();
                        self.fx_settle();
                    }
                } else {
                    self.translate = [(0.0, 0.0); 2];
                    self.fx_mut().transform = fns;
                }
            }
            "clip" => {
                let s = super::tokenizer::serialize(value).to_ascii_lowercase();
                if s.contains("rect(0") || s.contains("rect(1px") {
                    self.transform_hidden = true;
                }
            }
            "clip-path" | "-webkit-clip-path" => {
                let s = super::tokenizer::serialize(value).to_ascii_lowercase();
                if s.contains("inset(50%") || s.contains("inset(100%") || s.contains("circle(0") {
                    self.transform_hidden = true;
                }
                let Some(cp) = parse_clip_path(value, &c) else { return false };
                self.fx_mut().clip = cp;
                self.fx_settle();
            }
            _ => {
                // longhand box sides
                if let Some(rest) = name.strip_prefix("margin-") {
                    let Some(side) = side_index(rest) else { return false };
                    match parse_len(value, &c, true) {
                        Some(l) if matches!(l, Len::Auto | Len::Val(..)) => self.margin[side] = l,
                        _ => return false,
                    }
                } else if let Some(rest) = name.strip_prefix("padding-") {
                    let Some(side) = side_index(rest) else { return false };
                    match parse_len(value, &c, false) {
                        Some(l @ Len::Val(..)) => self.padding[side] = l,
                        _ => return false,
                    }
                } else if let Some(rest) = name.strip_prefix("border-") {
                    // border-top, border-top-width, border-left-color, border-inline-start...
                    let (side_s, prop) = match rest.find('-') {
                        Some(p) => {
                            let (a, b) = rest.split_at(p);
                            let b = &b[1..];
                            // border-inline-start-color / border-block-end
                            if a == "inline" || a == "block" {
                                match b.find('-') {
                                    Some(q) => (&rest[..p + 1 + q], &b[q + 1..]),
                                    None => (rest, ""),
                                }
                            } else {
                                (a, b)
                            }
                        }
                        None => (rest, ""),
                    };
                    let sides: Vec<usize> = match side_s {
                        "inline" => alloc::vec![1, 3],
                        "block" => alloc::vec![0, 2],
                        // top / right / bottom / left and the logical inline-start / inline-end /
                        // block-start / block-end (left-to-right, horizontal writing)
                        s => match side_index(s) {
                            Some(i) => alloc::vec![i],
                            None => return false,
                        },
                    };
                    match prop {
                        "" => match parse_border_parts(value, self, &c) {
                            Some((w, st, col)) => {
                                for &i in &sides {
                                    self.border_width[i] = w;
                                    self.border_style[i] = st;
                                    self.border_color[i] = col;
                                }
                            }
                            None => return false,
                        },
                        "width" => match border_width_kw(value, &c) {
                            Some(w) => sides.iter().for_each(|&i| self.border_width[i] = w),
                            None => return false,
                        },
                        "style" => match parse_border_style(kws) {
                            Some(st) => sides.iter().for_each(|&i| self.border_style[i] = st),
                            None => return false,
                        },
                        "color" => match parse_color(value, self.color) {
                            Some(col) => sides.iter().for_each(|&i| self.border_color[i] = Some(col)),
                            None => return false,
                        },
                        _ => return false,
                    }
                } else {
                    return false;
                }
            }
        }
        let _ = SIDES;
        true
    }
}

// ------------------------------------------------------------ presentational hints

fn html_len(v: &str) -> Option<String> {
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    if let Some(p) = v.strip_suffix('%') {
        if p.parse::<f32>().is_ok() {
            return Some(String::from(v));
        }
        return None;
    }
    let num: String = v.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    if num.is_empty() {
        return None;
    }
    let mut s = num;
    s.push_str("px");
    Some(s)
}

fn legacy_color(v: &str) -> Option<String> {
    let v = v.trim();
    if v.is_empty() {
        return None;
    }
    if v.len() == 6 && v.chars().all(|c| c.is_ascii_hexdigit()) {
        let mut s = String::from("#");
        s.push_str(v);
        return Some(s);
    }
    Some(String::from(v))
}

/// Style declarations implied by HTML attributes (bgcolor, width, align, ...).
pub fn presentational_hints(doc: &Document, el: NodeId) -> Vec<Decl> {
    let mut out = Vec::new();
    let Some(e) = doc.element(el) else { return out };
    let mut add = |name: &str, value: &str| {
        let toks = super::tokenizer::tokenize(value);
        out.push(Decl { name: String::from(name), value: toks, important: false });
    };
    let t = e.name.as_str();
    for (k, v) in &e.attrs {
        match k.as_str() {
            "bgcolor" => {
                if let Some(c) = legacy_color(v) {
                    add("background-color", &c);
                }
            }
            "text" if t == "body" => {
                if let Some(c) = legacy_color(v) {
                    add("color", &c);
                }
            }
            "color" if t == "font" => {
                if let Some(c) = legacy_color(v) {
                    add("color", &c);
                }
            }
            "size" if t == "font" => {
                let v = v.trim();
                let base: i32 = 3;
                let n = if let Some(r) = v.strip_prefix('+') {
                    base + r.parse::<i32>().unwrap_or(0)
                } else if let Some(r) = v.strip_prefix('-') {
                    base - r.parse::<i32>().unwrap_or(0)
                } else {
                    v.parse::<i32>().unwrap_or(3)
                };
                let px = match n.clamp(1, 7) {
                    1 => "10px",
                    2 => "13px",
                    3 => "16px",
                    4 => "18px",
                    5 => "24px",
                    6 => "32px",
                    _ => "48px",
                };
                add("font-size", px);
            }
            "face" if t == "font" => add("font-family", v),
            "width" if matches!(t, "table" | "td" | "th" | "col" | "img" | "hr" | "iframe" | "video" | "canvas" | "embed" | "object" | "svg" | "input" | "pre") => {
                if t == "input" {
                    continue;
                }
                if let Some(l) = html_len(v) {
                    add("width", &l);
                }
            }
            "height" if matches!(t, "table" | "td" | "th" | "tr" | "img" | "iframe" | "video" | "canvas" | "embed" | "object" | "svg") => {
                if let Some(l) = html_len(v) {
                    add("height", &l);
                }
            }
            "align" => {
                let a = v.trim().to_ascii_lowercase();
                match t {
                    "img" | "iframe" | "object" | "embed" => match a.as_str() {
                        "left" => add("float", "left"),
                        "right" => add("float", "right"),
                        "middle" | "center" | "absmiddle" => add("vertical-align", "middle"),
                        "top" => add("vertical-align", "top"),
                        _ => {}
                    },
                    "table" => match a.as_str() {
                        "center" => {
                            add("margin-left", "auto");
                            add("margin-right", "auto");
                        }
                        "left" => add("float", "left"),
                        "right" => add("float", "right"),
                        _ => {}
                    },
                    "hr" => {}
                    _ => match a.as_str() {
                        "center" | "middle" => add("text-align", "center"),
                        "left" => add("text-align", "left"),
                        "right" => add("text-align", "right"),
                        "justify" => add("text-align", "justify"),
                        _ => {}
                    },
                }
            }
            "valign" => {
                let a = v.trim().to_ascii_lowercase();
                if matches!(a.as_str(), "top" | "middle" | "bottom" | "baseline") {
                    add("vertical-align", &a);
                }
            }
            "border" if t == "table" || t == "img" => {
                let n: f32 = v.trim().parse().unwrap_or(if v.trim().is_empty() { 1.0 } else { 0.0 });
                if n > 0.0 {
                    let mut s = String::new();
                    use core::fmt::Write;
                    let _ = write!(s, "{}px outset gray", n);
                    add("border", &s);
                }
            }
            "cellspacing" if t == "table" => {
                if let Some(l) = html_len(v) {
                    add("border-spacing", &l);
                }
            }
            "nowrap" if t == "td" || t == "th" => add("white-space", "nowrap"),
            // <ol type> / <li type> (case matters: a / A, i / I) and <ul type> (V8)
            "type" if t == "ol" || t == "li" || t == "ul" => {
                let v = v.trim();
                let st = match v {
                    "1" => "decimal",
                    "a" => "lower-alpha",
                    "A" => "upper-alpha",
                    "i" => "lower-roman",
                    "I" => "upper-roman",
                    _ => match v.to_ascii_lowercase().as_str() {
                        "disc" => "disc",
                        "circle" => "circle",
                        "square" | "round" => "square",
                        "none" => "none",
                        _ => "",
                    },
                };
                if !st.is_empty() {
                    add("list-style-type", st);
                }
            }
            "hidden" => add("display", "none"),
            "background" if matches!(t, "body" | "table" | "td" | "th") => {
                let mut s = String::from("url(\"");
                s.push_str(v);
                s.push_str("\")");
                add("background-image", &s);
            }
            _ => {}
        }
    }
    // cellpadding / table border apply to the cells
    if t == "td" || t == "th" {
        let mut table = doc.parent_element(el);
        let mut k = 0;
        while table != NONE && !doc.is_tag(table, "table") && k < 4 {
            table = doc.parent_element(table);
            k += 1;
        }
        if table != NONE {
            if let Some(p) = doc.attr(table, "cellpadding").and_then(html_len) {
                add("padding", &p);
            }
            if let Some(b) = doc.attr(table, "border") {
                let n: f32 = b.trim().parse().unwrap_or(1.0);
                if n > 0.0 {
                    add("border", "1px inset gray");
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------ cascade

/// Cascade::attr_dirty result.
pub struct AttrDirty {
    /// per node: may have a different style now
    pub dirty: Vec<bool>,
    /// elements where some rule matches differently
    pub flips: usize,
    /// rules that test a changed class / id / attribute
    pub rules: usize,
    /// (element, rule) pairs evaluated
    pub elements: usize,
    /// first (element, rule) that flipped, for logs
    pub first: Option<(NodeId, u32)>,
    /// DIRTYDIAG (temporary): when many pairs were evaluated, the selectors with the most
    /// pairs and the changed attribute names.
    pub top: String,
}

/// Sibling style sharing switch (host tests compare with it off) and hit counter.
pub static SIBLING_SHARE: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);
pub static SIBLING_HITS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// Elements that took a sibling's style since the last call (and resets the count).
pub fn sibling_hits_take() -> u32 {
    SIBLING_HITS.swap(0, core::sync::atomic::Ordering::Relaxed)
}

// ---- CASCADEPROF (temporary): where the cascade time goes (uses the layout prof clock) ----
// times us: [candidates, sibling tries, matching, share lookup+hit, hints+inline+sort, cascade_decls, pseudo, finish]
// counts: [elements, candidates, matched rules, share hits, decls applied, sibling tries (siblings compared)]
pub struct CascadeProf(core::cell::UnsafeCell<([u64; 8], [u64; 6])>);
unsafe impl Sync for CascadeProf {}
pub static CASCADE_PROF: CascadeProf = CascadeProf(core::cell::UnsafeCell::new(([0; 8], [0; 6])));
#[inline(always)]
fn cp_t(i: usize, t0: u64) -> u64 {
    let now = crate::layout::prof_now();
    unsafe { (*CASCADE_PROF.0.get()).0[i] += now.saturating_sub(t0) }
    now
}
#[inline(always)]
fn cp_n(i: usize, n: u64) {
    unsafe { (*CASCADE_PROF.0.get()).1[i] += n }
}
/// Returns and clears CASCADEPROF (times us, counts).
pub fn cascade_prof_take() -> ([u64; 8], [u64; 6]) {
    unsafe { core::mem::take(&mut *CASCADE_PROF.0.get()) }
}

#[derive(Clone)]
pub struct Styles {
    pub nodes: Vec<Option<Rc<ComputedStyle>>>,
    pub before: BTreeMap<NodeId, Rc<ComputedStyle>>,
    pub after: BTreeMap<NodeId, Rc<ComputedStyle>>,
    pub marker: BTreeMap<NodeId, Rc<ComputedStyle>>,
    pub root_font: f32,
    /// Style sharing: (signature, parent style address) -> computed style. The signature
    /// hashes what decides an element's style (matched rules, tag, style-relevant
    /// attributes, root-ness); with the same parent style the result is identical, so
    /// siblings/cousins share one Rc and a later restyle reuses unchanged elements.
    pub share: BTreeMap<(u64, usize), SharedStyle>,
    /// the initial style the root inherits from (kept so a restyle can reuse the root)
    pub initial: Option<Rc<ComputedStyle>>,
    /// viewport (width, height, dark) the styles were computed for
    pub env_key: (f32, f32, bool),
}

/// One style-sharing entry (keeps its parent alive so the address key stays unique).
#[derive(Clone)]
pub struct SharedStyle {
    parent: Rc<ComputedStyle>,
    style: Rc<ComputedStyle>,
    before: Option<Rc<ComputedStyle>>,
    after: Option<Rc<ComputedStyle>>,
    marker: Option<Rc<ComputedStyle>>,
}

/// Attributes that never change a style on their own (selectors that test them are
/// already part of the matched-rule signature).
fn style_neutral_attr(k: &str) -> bool {
    matches!(k, "id" | "class" | "href" | "src" | "srcset" | "sizes" | "alt" | "title" | "rel" | "target" | "tabindex" | "role" | "loading" | "decoding" | "crossorigin" | "referrerpolicy" | "name" | "for" | "download" | "itemprop" | "itemscope" | "itemtype" | "translate" | "spellcheck" | "autocomplete" | "draggable")
        || k.starts_with("data-")
        || k.starts_with("aria-")
        || k.starts_with("on")
}

impl Styles {
    pub fn get(&self, id: NodeId) -> Option<&Rc<ComputedStyle>> {
        self.nodes.get(id as usize).and_then(|s| s.as_ref())
    }

    /// The style sharing table only grows while restyles start from earlier styles (partial,
    /// in place - a page that is never cascaded whole again keeps every entry and the parent
    /// styles they hold): beyond twice the nodes it starts again (it is only a cache).
    pub fn trim_share(&mut self) {
        if self.share.len() > 4096 && self.share.len() > 2 * self.nodes.len() {
            self.share.clear();
        }
    }
}

struct Applied<'a> {
    key: u64,
    decl: &'a Decl,
    /// decl lives in the rule index for the whole compute (address usable as a cache key);
    /// presentational hints / inline style decls are per-element temporaries
    rule: bool,
}

#[inline]
fn sig_mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x0000_0100_0000_01b3)
}

fn sig_str(mut h: u64, s: &str) -> u64 {
    for &b in s.as_bytes() {
        h = sig_mix(h, b as u64);
    }
    sig_mix(h, 0x1F)
}

/// Custom-property maps already built, keyed by the addresses of the `--*` decls
/// (in cascade order) that produced them. Lives for one Cascade::compute.
type CustomCache = BTreeMap<Vec<usize>, Rc<BTreeMap<String, Rc<Vec<Tok>>>>>;

pub struct Cascade<'a> {
    pub index: &'a RuleIndex,
    pub env: MediaEnv,
    pub state: State,
    /// Document URL (for url() in style attributes).
    pub base: &'a str,
}

/// A background or border property (V8: set by the page, a form control drops its built-in look; corners alone do
/// not, like Blink).
fn author_box_prop(n: &str) -> bool {
    matches!(n, "background" | "background-color" | "background-image")
        || (n.starts_with("border") && !n.contains("radius") && n != "border-collapse" && n != "border-spacing")
}

fn level_key(origin: Origin, important: bool, spec: u32, order: u32) -> u64 {
    let level: u64 = match (origin, important) {
        (Origin::Ua, false) => 0,
        (Origin::Author, false) => 1,
        (Origin::Author, true) => 2,
        (Origin::Ua, true) => 3,
    };
    (level << 60) | ((spec as u64 & 0x3FFF_FFFF) << 26) | (order as u64 & 0x3FF_FFFF)
}

/// `Cascade::restyle_in_place` gives up beyond this many separate subtrees to restyle (the
/// whole walk of `compute_partial` is cheaper then).
pub const IN_PLACE_MAX_STARTS: usize = 4096;

impl<'a> Cascade<'a> {
    pub fn compute(&self, doc: &Document) -> Styles {
        self.compute_reusing(doc, None)
    }

    /// Like `compute`, but an element whose matched rules, tag, attributes and parent
    /// style are unchanged since `prev` keeps its previous style (no decl apply, no
    /// pseudo cascade). `prev` must come from the same rule index and viewport.
    pub fn compute_reusing(&self, doc: &Document, prev: Option<&Styles>) -> Styles {
        let prev = prev.filter(|p| p.env_key == (self.env.width, self.env.height, self.env.dark));
        let mut styles = Styles {
            nodes: alloc::vec![None; doc.nodes.len()],
            before: BTreeMap::new(),
            after: BTreeMap::new(),
            marker: BTreeMap::new(),
            root_font: 16.0,
            share: BTreeMap::new(),
            initial: None,
            env_key: (self.env.width, self.env.height, self.env.dark),
        };
        let root = doc.document_element();
        if root == NONE {
            return styles;
        }
        let initial = prev.and_then(|p| p.initial.clone()).unwrap_or_else(|| Rc::new(ComputedStyle::initial()));
        styles.initial = Some(initial.clone());
        let mut cand = Vec::new();
        let mut cc: CustomCache = BTreeMap::new();
        // iterative pre-order walk with parent styles + ancestor bloom
        let mut stack: Vec<(NodeId, Rc<ComputedStyle>, selectors::Bloom)> = alloc::vec![(root, initial, [0u32; 8])];
        while let Some((el, parent_style, bloom)) = stack.pop() {
            let st = self.compute_one(doc, el, &parent_style, &mut styles, &mut cand, &bloom, &mut cc, prev);
            let mut kb = bloom;
            if let Some(e) = doc.element(el) {
                selectors::bloom_add(&mut kb, selectors::bloom_hash(b't', &e.name));
                if !e.id.is_empty() {
                    selectors::bloom_add(&mut kb, selectors::bloom_hash(b'#', &e.id));
                }
                for c in &e.classes {
                    selectors::bloom_add(&mut kb, selectors::bloom_hash(b'.', c));
                }
            }
            let kids: Vec<NodeId> = doc.element_children(el).collect();
            for k in kids.into_iter().rev() {
                stack.push((k, st.clone(), kb));
            }
        }
        styles
    }

    /// Cascades a frame's child-document subtree (rooted at its document element `root_el`)
    /// into an existing `Styles`, using this cascade's own rule index + media env (the
    /// frame's sheets and size). `styles` must already have `initial` set and a slot for
    /// every node (it is sized at the main pass, after frames were parsed into the arena).
    /// Nodes outside the subtree are left untouched.
    pub fn compute_subtree(&self, doc: &Document, root_el: NodeId, styles: &mut Styles) {
        if root_el == NONE || doc.element(root_el).is_none() {
            return;
        }
        let initial = styles.initial.clone().unwrap_or_else(|| Rc::new(ComputedStyle::initial()));
        // `rem` in the frame is relative to the frame's own root element: its root font size
        // replaces the page's while the subtree is cascaded
        let page_root_font = styles.root_font;
        styles.root_font = 16.0;
        // style sharing keys on matched-rule numbers of one rule index: the page's entries
        // must not be found for the frame's elements (another index, the same numbers)
        let page_share = core::mem::take(&mut styles.share);
        let mut cand = Vec::new();
        let mut cc: CustomCache = BTreeMap::new();
        let mut stack: Vec<(NodeId, Rc<ComputedStyle>, selectors::Bloom)> = alloc::vec![(root_el, initial, [0u32; 8])];
        while let Some((el, parent_style, bloom)) = stack.pop() {
            let st = self.compute_one(doc, el, &parent_style, styles, &mut cand, &bloom, &mut cc, None);
            let mut kb = bloom;
            if let Some(e) = doc.element(el) {
                selectors::bloom_add(&mut kb, selectors::bloom_hash(b't', &e.name));
                if !e.id.is_empty() {
                    selectors::bloom_add(&mut kb, selectors::bloom_hash(b'#', &e.id));
                }
                for c in &e.classes {
                    selectors::bloom_add(&mut kb, selectors::bloom_hash(b'.', c));
                }
            }
            let kids: Vec<NodeId> = doc.element_children(el).collect();
            for k in kids.into_iter().rev() {
                stack.push((k, st.clone(), kb));
            }
        }
        styles.root_font = page_root_font;
        styles.share = page_share;
    }

    /// One element's style computed on demand (with its ancestors, from scratch): for
    /// getComputedStyle on nodes added since the last restyle. (element, ::before, ::after)
    pub fn compute_chain(&self, doc: &Document, el: NodeId) -> Option<(Rc<ComputedStyle>, Option<Rc<ComputedStyle>>, Option<Rc<ComputedStyle>>)> {
        doc.element(el)?;
        let mut chain = Vec::new();
        let mut n = el;
        while n != NONE && chain.len() < 256 {
            if doc.element(n).is_some() {
                chain.push(n);
            }
            n = doc.node(n).parent;
        }
        chain.reverse();
        let mut styles = Styles {
            nodes: alloc::vec![None; doc.nodes.len()],
            before: BTreeMap::new(),
            after: BTreeMap::new(),
            marker: BTreeMap::new(),
            root_font: 16.0,
            share: BTreeMap::new(),
            initial: None,
            env_key: (self.env.width, self.env.height, self.env.dark),
        };
        let initial = Rc::new(ComputedStyle::initial());
        styles.initial = Some(initial.clone());
        let mut cand = Vec::new();
        let mut cc: CustomCache = BTreeMap::new();
        let mut parent = initial;
        let mut bloom: selectors::Bloom = [0u32; 8];
        for &c in &chain {
            let st = self.compute_one(doc, c, &parent, &mut styles, &mut cand, &bloom, &mut cc, None);
            if let Some(e) = doc.element(c) {
                selectors::bloom_add(&mut bloom, selectors::bloom_hash(b't', &e.name));
                if !e.id.is_empty() {
                    selectors::bloom_add(&mut bloom, selectors::bloom_hash(b'#', &e.id));
                }
                for k in &e.classes {
                    selectors::bloom_add(&mut bloom, selectors::bloom_hash(b'.', k));
                }
            }
            parent = st;
        }
        let b = styles.before.remove(&el);
        let a = styles.after.remove(&el);
        Some((parent, b, a))
    }

    /// Which elements can change style after attribute-only DOM changes (`log`, oldest
    /// first, already applied to `doc`). Only rules testing a changed class / id /
    /// attribute can match differently, so those rules are evaluated on every element
    /// with the old values (temporarily restored) and the new ones. None = can't tell
    /// cheaply (layout-affecting attribute, :target, too many rules): restyle fully.
    pub fn attr_dirty(&self, doc: &mut Document, log: &[AttrChange]) -> Option<AttrDirty> {
        let idx = self.index;
        refuse(0);
        if log.is_empty() || idx.mentions.contains("*") {
            refuse(if log.is_empty() { 1 } else { 2 });
            return None;
        }
        // (element, rule) pairs whose match can flip: a rule is only re-evaluated where the
        // changed element can influence it (selectors::inval_scope) instead of on every
        // element (was up to 256 rules x all elements x 2 = 60-200 ms per React commit)
        const MAX_PAIRS: usize = 120_000;
        let mut pairs: Vec<(NodeId, u32)> = Vec::new();
        let mut rule_set: Vec<u32> = Vec::new();
        // attributes read by layout / presentational hints / inline style: that element
        // itself is recomputed (its subtree follows when its style changes)
        let mut forced: Vec<NodeId> = Vec::new();
        let root = doc.document_element();
        if root == NONE {
            refuse(3);
            return None;
        }
        // elements whose own attributes change match differently before / after: they
        // are always paired; any other element must carry the rule's subject key already
        // (a class flip on <body> used to pair 30 rules x 3000 elements = 90k full matches,
        // ~100 ms, for rules whose subject never was on those elements)
        let mut changed: Vec<NodeId> = log.iter().map(|c| c.node).collect();
        changed.sort_unstable();
        changed.dedup();
        // ancestor bloom filter as in the full cascade: a rule needing `.prose` above the
        // element is skipped where no ancestor has it (Tailwind typography's
        // `.prose :where(p):not(...)` paired every element of a 2300-element page, 43 ms).
        // The old AND new class / id of every changed node are added, so a rule that
        // matched before the change is still evaluated.
        let mut extra: BTreeMap<NodeId, Vec<u32>> = BTreeMap::new();
        for c in log {
            let n = c.name.to_ascii_lowercase();
            if n == "class" {
                for v in [&c.old, &c.new].into_iter().flatten() {
                    for t in v.split_ascii_whitespace() {
                        extra.entry(c.node).or_default().push(selectors::bloom_hash(b'.', t));
                    }
                }
            } else if n == "id" {
                for v in [&c.old, &c.new].into_iter().flatten() {
                    extra.entry(c.node).or_default().push(selectors::bloom_hash(b'#', v));
                }
            }
        }
        let add_keys = |doc: &Document, el: NodeId, b: &mut selectors::Bloom| {
            if let Some(e) = doc.element(el) {
                selectors::bloom_add(b, selectors::bloom_hash(b't', &e.name));
                if !e.id.is_empty() {
                    selectors::bloom_add(b, selectors::bloom_hash(b'#', &e.id));
                }
                for c in &e.classes {
                    selectors::bloom_add(b, selectors::bloom_hash(b'.', c));
                }
            }
            if let Some(v) = extra.get(&el) {
                for &h in v {
                    selectors::bloom_add(b, h);
                }
            }
        };
        let push_subtree = |doc: &Document, from: NodeId, rules: &[u32], pairs: &mut Vec<(NodeId, u32)>| -> bool {
            let mut root_bloom: selectors::Bloom = [0; 8];
            let mut a = doc.node(from).parent;
            while a != NONE {
                add_keys(doc, a, &mut root_bloom);
                a = doc.node(a).parent;
            }
            let mut stack = alloc::vec![(from, root_bloom)];
            while let Some((el, bloom)) = stack.pop() {
                if doc.element(el).is_some() {
                    let any = changed.binary_search(&el).is_ok();
                    for &r in rules {
                        let ir = &idx.rules[r as usize];
                        let anc_ok = ir.anc_n == 0 || ir.anc[..ir.anc_n as usize].iter().all(|&h| selectors::bloom_has(&bloom, h));
                        if anc_ok && (any || selectors::subject_key_ok(doc, el, &ir.sel)) {
                            pairs.push((el, r));
                        }
                    }
                    if pairs.len() > MAX_PAIRS {
                        return false;
                    }
                    let mut kb = bloom;
                    add_keys(doc, el, &mut kb);
                    for k in doc.element_children(el) {
                        stack.push((k, kb));
                    }
                }
            }
            true
        };
        let mut deep: [Vec<u32>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
        for c in log {
            let n = c.name.to_ascii_lowercase();
            if !super::attr_style_neutral(&n) {
                forced.push(c.node);
            }
            let mut keys: Vec<String> = alloc::vec![alloc::format!("[{}", n)];
            if n == "class" {
                let o: Vec<&str> = c.old.as_deref().unwrap_or("").split_ascii_whitespace().collect();
                let w: Vec<&str> = c.new.as_deref().unwrap_or("").split_ascii_whitespace().collect();
                for t in o.iter().filter(|t| !w.contains(t)).chain(w.iter().filter(|t| !o.contains(t))) {
                    keys.push(alloc::format!(".{}", t));
                }
            } else if n == "id" {
                for v in [c.old.as_deref(), c.new.as_deref()].iter().flatten() {
                    if !v.is_empty() {
                        keys.push(alloc::format!("#{}", v));
                    }
                }
            }
            for d in deep.iter_mut() {
                d.clear();
            }
            for k in keys {
                if let Some(v) = idx.rule_keys.get(&k) {
                    for &r in v {
                        let sc = idx.rules[r as usize].scope.min(3) as usize;
                        deep[sc].push(r);
                        rule_set.push(r);
                    }
                }
            }
            if doc.element(c.node).is_none() {
                continue;
            }
            for &r in &deep[0] {
                pairs.push((c.node, r));
            }
            let parent = doc.node(c.node).parent;
            let roots = [NONE, c.node, if parent != NONE { parent } else { c.node }, root];
            for sc in 1..4 {
                if !deep[sc].is_empty() && !push_subtree(doc, roots[sc], &deep[sc], &mut pairs) {
                    refuse(4);
                    return None;
                }
            }
            if pairs.len() > MAX_PAIRS {
                refuse(4);
                return None;
            }
        }
        pairs.sort_unstable();
        pairs.dedup();
        rule_set.sort_unstable();
        rule_set.dedup();
        let eval = |doc: &Document, out: &mut Vec<bool>| {
            out.clear();
            for &(el, ri) in &pairs {
                out.push(selectors::matches(doc, el, &idx.rules[ri as usize].sel, &self.state));
            }
        };
        // old values (undo newest first), then the new ones again
        for c in log.iter().rev() {
            if let Some(e) = doc.element_mut(c.node) {
                match &c.old {
                    Some(v) => e.set_attr(&c.name, v),
                    None => {
                        e.remove_attr(&c.name);
                    }
                }
            }
        }
        let mut before = Vec::new();
        eval(doc, &mut before);
        for c in log.iter() {
            if let Some(e) = doc.element_mut(c.node) {
                match &c.new {
                    Some(v) => e.set_attr(&c.name, v),
                    None => {
                        e.remove_attr(&c.name);
                    }
                }
            }
        }
        let mut after = Vec::new();
        eval(doc, &mut after);
        let mut dirty = alloc::vec![false; doc.nodes.len()];
        let mut flips = 0usize;
        let mut first = None;
        for (i, &(el, r)) in pairs.iter().enumerate() {
            if before[i] != after[i] {
                if !dirty[el as usize] {
                    flips += 1;
                }
                dirty[el as usize] = true;
                if first.is_none() {
                    first = Some((el, r));
                }
            }
        }
        for n in forced {
            if let Some(d) = dirty.get_mut(n as usize) {
                if !*d {
                    flips += 1;
                }
                *d = true;
            }
        }
        // a pseudo-element may show the changed attribute (content: attr(x))
        if idx.content_attr {
            for c in log {
                if let Some(d) = dirty.get_mut(c.node as usize) {
                    *d = true;
                }
            }
        }
        let mut top = String::new();
        if pairs.len() > 3000 {
            let mut per: BTreeMap<u32, usize> = BTreeMap::new();
            for &(_, r) in &pairs {
                *per.entry(r).or_insert(0) += 1;
            }
            let mut v: Vec<(usize, u32)> = per.into_iter().map(|(r, n)| (n, r)).collect();
            v.sort_unstable_by(|a, b| b.cmp(a));
            let sels: Vec<String> = v.iter().take(4).map(|(n, r)| alloc::format!("{}x `{}` (scope {})", n, selectors::summary(&idx.rules[*r as usize].sel), idx.rules[*r as usize].scope)).collect();
            let mut names: Vec<String> = log.iter().map(|c| c.name.clone()).collect();
            names.sort();
            names.dedup();
            top = alloc::format!("attrs {:?} | top rules: {}", names, sels.join(", "));
        }
        Some(AttrDirty { dirty, flips, rules: rule_set.len(), elements: pairs.len(), first, top })
    }

    /// Adds what tree / text / form-state changes (`log`: (parent, node)) can restyle to
    /// `dirty`: the node (and its subtree when it existed before: it may have moved), its
    /// parent (:empty), and with sibling-dependent selectors the parent's other children
    /// (their subtrees too for `.a + .b .c`). False = can't tell (`:has()`): restyle fully.
    pub fn struct_dirty(&self, doc: &Document, log: &[(NodeId, NodeId)], prev: &Styles, dirty: &mut Vec<bool>) -> bool {
        if log.is_empty() {
            return true;
        }
        if self.index.struct_has {
            if let Some((arg, node)) = self.has_blocker(doc, log) {
                HAS_BLOCK_ARG.store(arg, core::sync::atomic::Ordering::Relaxed);
                HAS_BLOCK_NODE.store(node, core::sync::atomic::Ordering::Relaxed);
                refuse(6);
                return false;
            }
            // no changed node can match any :has() argument: they all keep their result
        }
        dirty.resize(doc.nodes.len(), false);
        let mut sub_done = alloc::vec![false; doc.nodes.len()];
        let mark_sub = |doc: &Document, n: NodeId, dirty: &mut Vec<bool>, done: &mut Vec<bool>| {
            let mut stack = alloc::vec![n];
            while let Some(x) = stack.pop() {
                if (x as usize) >= done.len() || done[x as usize] {
                    continue;
                }
                done[x as usize] = true;
                dirty[x as usize] = true;
                stack.extend(doc.element_children(x));
            }
        };
        let mut parents: Vec<NodeId> = Vec::new();
        for &(p, n) in log {
            if (n as usize) < doc.nodes.len() && doc.element(n).is_some() && doc.node(n).parent != NONE {
                let existed = prev.nodes.get(n as usize).map(|o| o.is_some()).unwrap_or(false);
                if existed {
                    mark_sub(doc, n, dirty, &mut sub_done);
                } else {
                    dirty[n as usize] = true;
                }
            }
            if p != NONE && (p as usize) < doc.nodes.len() {
                parents.push(p);
            }
        }
        parents.sort_unstable();
        parents.dedup();
        for p in parents {
            if doc.element(p).is_some() {
                dirty[p as usize] = true;
            }
            if self.index.struct_sibling || self.index.struct_deep {
                let kids: Vec<NodeId> = doc.element_children(p).collect();
                for k in kids {
                    if self.index.struct_deep {
                        mark_sub(doc, k, dirty, &mut sub_done);
                    } else {
                        dirty[k as usize] = true;
                    }
                }
            }
        }
        true
    }

    /// The first `:has()` argument a DOM change could flip, with the node that could flip
    /// it (NONE = the argument depends on siblings: any change may): (arg index, node).
    fn has_blocker(&self, doc: &Document, log: &[(NodeId, NodeId)]) -> Option<(u32, NodeId)> {
        let args = &self.index.has_args;
        if args.is_empty() {
            // struct_has without digested arguments (should not happen): be safe
            return Some((u32::MAX, NONE));
        }
        let mut parents: Vec<NodeId> = log.iter().map(|&(p, _)| p).filter(|&p| p != NONE && (p as usize) < doc.nodes.len()).collect();
        parents.sort_unstable();
        parents.dedup();
        // Only an element like the compound holding the `:has()` (its anchor) can change its
        // result: for `:has(x)` / `:has(> x)` a changed parent or one of its ancestors, for
        // `:has(+ x)` / `:has(~ x)` a child of those. No such element near the change = the
        // argument keeps its result whatever it tests.
        let anchor_near = |a: &selectors::HasArg| -> bool {
            let Some(key) = a.anchor.as_ref() else { return true };
            let sib_rel = matches!(a.sel.relative, Some(selectors::Comb::Next) | Some(selectors::Comb::Subsequent));
            for &p in parents.iter() {
                let mut x = p;
                let mut guard = 0;
                while x != NONE && (x as usize) < doc.nodes.len() && guard < 4096 {
                    if selectors::key_may_match(doc, x, key) {
                        return true;
                    }
                    if sib_rel && doc.element_children(x).any(|c| selectors::key_may_match(doc, c, key)) {
                        return true;
                    }
                    x = doc.node(x).parent;
                    guard += 1;
                }
            }
            false
        };
        let live: Vec<bool> = args.iter().map(|a| anchor_near(a)).collect();
        if let Some(i) = (0..args.len()).find(|&i| live[i] && args[i].any) {
            return Some((i as u32, NONE));
        }
        let mut seen = alloc::vec![false; doc.nodes.len()];
        for &(_, n) in log {
            let mut stack = alloc::vec![n];
            while let Some(x) = stack.pop() {
                if (x as usize) >= seen.len() || seen[x as usize] {
                    continue;
                }
                seen[x as usize] = true;
                if doc.element(x).is_none() {
                    continue;
                }
                if let Some(i) = (0..args.len()).find(|&i| live[i] && selectors::has_arg_may_match(doc, x, &args[i])) {
                    return Some((i as u32, x));
                }
                stack.extend(doc.element_children(x));
            }
        }
        // sibling-dependent arguments: the changed parent and its children change position
        if (0..args.len()).any(|i| live[i] && args[i].sib) {
            for &p in parents.iter() {
                for x in core::iter::once(p).chain(doc.element_children(p)) {
                    if doc.element(x).is_none() {
                        continue;
                    }
                    if let Some(i) = (0..args.len()).find(|&i| live[i] && args[i].sib && selectors::has_arg_may_match(doc, x, &args[i])) {
                        return Some((i as u32, x));
                    }
                }
            }
        }
        None
    }

    /// MUTDIAG (temporary): which `:has()` argument / node blocked the last partial restyle.
    pub fn has_block_detail(&self, doc: &Document) -> String {
        let arg = HAS_BLOCK_ARG.load(core::sync::atomic::Ordering::Relaxed);
        let node = HAS_BLOCK_NODE.load(core::sync::atomic::Ordering::Relaxed);
        let Some(a) = self.index.has_args.get(arg as usize) else { return String::from("-") };
        let who = match doc.element(node) {
            Some(e) => alloc::format!("<{}{}{}>", e.name, if e.id.is_empty() { String::new() } else { alloc::format!("#{}", e.id) }, e.classes.iter().map(|c| alloc::format!(".{}", c)).collect::<String>()),
            None => String::from("any change (sibling / structural)"),
        };
        alloc::format!(":has({}) in `{}` of {} args, flipped by {}", selectors::summary(&a.sel), a.rule, self.index.has_args.len(), who)
    }

    /// Restyle after attribute-only changes: elements not marked dirty whose parent kept
    /// its previous style keep theirs (no matching); dirty ones and their subtrees
    /// go through the normal (reusing) path. `prev` must be from the same index/viewport.
    pub fn compute_partial(&self, doc: &Document, prev: &Styles, dirty: &[bool]) -> Styles {
        let env_key = (self.env.width, self.env.height, self.env.dark);
        if prev.nodes.len() > doc.nodes.len() || dirty.len() != doc.nodes.len() || prev.env_key != env_key {
            return self.compute_reusing(doc, Some(prev));
        }
        let mut styles = Styles {
            nodes: alloc::vec![None; doc.nodes.len()],
            before: BTreeMap::new(),
            after: BTreeMap::new(),
            marker: BTreeMap::new(),
            root_font: 16.0,
            share: prev.share.clone(),
            initial: None,
            env_key,
        };
        let root = doc.document_element();
        if root == NONE {
            return styles;
        }
        let initial = prev.initial.clone().unwrap_or_else(|| Rc::new(ComputedStyle::initial()));
        styles.initial = Some(initial.clone());
        let mut cand = Vec::new();
        let mut cc: CustomCache = BTreeMap::new();
        let mut stack: Vec<(NodeId, Rc<ComputedStyle>, selectors::Bloom, bool)> = alloc::vec![(root, initial, [0u32; 8], true)];
        while let Some((el, parent_style, bloom, parent_same)) = stack.pop() {
            let i = el as usize;
            let old = prev.nodes.get(i).and_then(|o| o.clone());
            let st = match old.as_ref() {
                Some(o) if parent_same && !dirty[i] => {
                    if doc.node(el).parent == doc.root {
                        styles.root_font = o.font_size;
                    }
                    if let Some(b) = prev.before.get(&el) {
                        styles.before.insert(el, b.clone());
                    }
                    if let Some(a) = prev.after.get(&el) {
                        styles.after.insert(el, a.clone());
                    }
                    if let Some(m) = prev.marker.get(&el) {
                        styles.marker.insert(el, m.clone());
                    }
                    styles.nodes[i] = Some(o.clone());
                    o.clone()
                }
                _ => self.compute_one(doc, el, &parent_style, &mut styles, &mut cand, &bloom, &mut cc, Some(prev)),
            };
            let same = old.as_ref().map(|o| Rc::ptr_eq(o, &st)).unwrap_or(false);
            let mut kb = bloom;
            if let Some(e) = doc.element(el) {
                selectors::bloom_add(&mut kb, selectors::bloom_hash(b't', &e.name));
                if !e.id.is_empty() {
                    selectors::bloom_add(&mut kb, selectors::bloom_hash(b'#', &e.id));
                }
                for c in &e.classes {
                    selectors::bloom_add(&mut kb, selectors::bloom_hash(b'.', c));
                }
            }
            let kids: Vec<NodeId> = doc.element_children(el).collect();
            for k in kids.into_iter().rev() {
                stack.push((k, st.clone(), kb, same));
            }
        }
        styles
    }

    /// `compute_partial` done in place (web-speed-3 L1.3): `styles` are the document's styles
    /// from before the changes that marked `dirty`; only the subtrees of the topmost dirty
    /// elements are visited (in document order, so sibling sharing sees what a whole walk
    /// would), instead of every element of the page. `gone`: nodes the changes took out of
    /// the tree - their subtrees lose their styles, as a new cascade would never reach them.
    /// False = not done (styles untouched): too many places to start from, or styles that do
    /// not fit; use `compute_partial`.
    pub fn restyle_in_place(&self, doc: &Document, styles: &mut Styles, dirty: &[bool], gone: &[NodeId]) -> bool {
        let env_key = (self.env.width, self.env.height, self.env.dark);
        if styles.nodes.len() > doc.nodes.len() || dirty.len() != doc.nodes.len() || styles.env_key != env_key {
            return false;
        }
        let root = doc.document_element();
        if root == NONE {
            return false;
        }
        // the dirty elements of the document with no dirty element above them
        let mut starts: Vec<NodeId> = Vec::new();
        for (i, &d) in dirty.iter().enumerate() {
            if !d {
                continue;
            }
            let n = i as NodeId;
            if doc.element(n).is_none() {
                continue;
            }
            let mut a = doc.node(n).parent;
            let mut top = n;
            let mut covered = false;
            while a != NONE {
                if dirty[a as usize] && doc.element(a).is_some() {
                    covered = true;
                    break;
                }
                top = a;
                a = doc.node(a).parent;
            }
            if covered || top != doc.root {
                continue;
            }
            // (every start's parent keeps its style: it must have one)
            if n != root {
                let p = doc.node(n).parent;
                if doc.element(p).is_none() || styles.nodes.get(p as usize).map(|s| s.is_none()).unwrap_or(true) {
                    return false;
                }
            }
            starts.push(n);
            if starts.len() > IN_PLACE_MAX_STARTS {
                return false;
            }
        }
        // document order: by the path of child positions from the top
        let mut keyed: Vec<(Vec<u32>, NodeId)> = starts
            .iter()
            .map(|&n| {
                let mut path = Vec::new();
                let mut x = n;
                while x != NONE && doc.node(x).parent != NONE {
                    let mut k = 0u32;
                    let mut p = doc.node(x).prev;
                    while p != NONE {
                        k += 1;
                        p = doc.node(p).prev;
                    }
                    path.push(k);
                    x = doc.node(x).parent;
                }
                path.reverse();
                (path, n)
            })
            .collect();
        keyed.sort_unstable();
        styles.nodes.resize(doc.nodes.len(), None);
        // what left the tree loses its styles (put back somewhere else = dirty: done below)
        let mut stack: Vec<NodeId> = Vec::new();
        for &g in gone {
            if (g as usize) >= doc.nodes.len() || doc.is_connected(g) {
                continue;
            }
            stack.push(g);
            while let Some(x) = stack.pop() {
                let i = x as usize;
                if styles.nodes[i].is_none() && !styles.before.contains_key(&x) && !styles.after.contains_key(&x) && !styles.marker.contains_key(&x) {
                    // never styled (a text node, a subtree built while out of the tree)
                    continue;
                }
                styles.nodes[i] = None;
                styles.before.remove(&x);
                styles.after.remove(&x);
                styles.marker.remove(&x);
                stack.extend(doc.element_children(x));
            }
        }
        let initial = styles.initial.clone().unwrap_or_else(|| Rc::new(ComputedStyle::initial()));
        if styles.initial.is_none() {
            styles.initial = Some(initial.clone());
        }
        let mut cand = Vec::new();
        let mut cc: CustomCache = BTreeMap::new();
        let mut walk: Vec<(NodeId, Rc<ComputedStyle>, selectors::Bloom, bool)> = Vec::new();
        for (_, start) in keyed {
            let parent_style = if start == root {
                initial.clone()
            } else {
                match styles.nodes[doc.node(start).parent as usize].clone() {
                    Some(s) => s,
                    None => continue,
                }
            };
            // the ancestors' keys, as a whole walk would carry them down
            let mut bloom: selectors::Bloom = [0u32; 8];
            let mut a = doc.node(start).parent;
            while a != NONE {
                if let Some(e) = doc.element(a) {
                    selectors::bloom_add(&mut bloom, selectors::bloom_hash(b't', &e.name));
                    if !e.id.is_empty() {
                        selectors::bloom_add(&mut bloom, selectors::bloom_hash(b'#', &e.id));
                    }
                    for c in &e.classes {
                        selectors::bloom_add(&mut bloom, selectors::bloom_hash(b'.', c));
                    }
                }
                a = doc.node(a).parent;
            }
            walk.push((start, parent_style, bloom, true));
            while let Some((el, parent_style, bloom, parent_same)) = walk.pop() {
                let i = el as usize;
                let old = styles.nodes[i].clone();
                let st = match old.as_ref() {
                    Some(o) if parent_same && !dirty[i] => o.clone(),
                    _ => {
                        styles.before.remove(&el);
                        styles.after.remove(&el);
                        styles.marker.remove(&el);
                        self.compute_one_with(doc, el, &parent_style, styles, &mut cand, &bloom, &mut cc, None, old.clone())
                    }
                };
                let same = old.as_ref().map(|o| Rc::ptr_eq(o, &st)).unwrap_or(false);
                let mut kb = bloom;
                if let Some(e) = doc.element(el) {
                    selectors::bloom_add(&mut kb, selectors::bloom_hash(b't', &e.name));
                    if !e.id.is_empty() {
                        selectors::bloom_add(&mut kb, selectors::bloom_hash(b'#', &e.id));
                    }
                    for c in &e.classes {
                        selectors::bloom_add(&mut kb, selectors::bloom_hash(b'.', c));
                    }
                }
                let kids: Vec<NodeId> = doc.element_children(el).collect();
                for k in kids.into_iter().rev() {
                    walk.push((k, st.clone(), kb, same));
                }
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    /// Sibling style sharing: an element with the same tag, attributes and form state as one
    /// of its previous element siblings (same parent, so same ancestors) matches the same
    /// rules, except rules that depend on its own position / state (`reval`), which are
    /// checked on both. Then it takes that sibling's style without any selector matching.
    fn sibling_share(&self, doc: &Document, el: NodeId, e: &crate::dom::Element, styles: &mut Styles, cand: &[u32], bloom: &selectors::Bloom) -> Option<Rc<ComputedStyle>> {
        if !SIBLING_SHARE.load(core::sync::atomic::Ordering::Relaxed) || doc.is_root_element(el) {
            return None;
        }
        if matches!(e.name.as_str(), "td" | "th" | "input" | "select" | "textarea" | "option" | "button" | "body") {
            return None;
        }
        let mut s = doc.prev_element(el);
        let mut tries = 0;
        while s != NONE && tries < 4 {
            tries += 1;
            cp_n(5, 1);
            if let (Some(se), Some(Some(st))) = (doc.element(s), styles.nodes.get(s as usize)) {
                if se.name == e.name && se.attrs == e.attrs && se.value == e.value && se.checked == e.checked && se.foreign == e.foreign {
                    let same = cand.iter().all(|&ri| {
                        let r = &self.index.rules[ri as usize];
                        if !r.reval || (r.anc_n > 0 && !r.anc[..r.anc_n as usize].iter().all(|&h| selectors::bloom_has(bloom, h))) {
                            return true;
                        }
                        selectors::matches(doc, s, &r.sel, &self.state) == selectors::matches(doc, el, &r.sel, &self.state)
                    });
                    if same {
                        let st = st.clone();
                        if let Some(b) = styles.before.get(&s).cloned() {
                            styles.before.insert(el, b);
                        }
                        if let Some(a) = styles.after.get(&s).cloned() {
                            styles.after.insert(el, a);
                        }
                        if let Some(m) = styles.marker.get(&s).cloned() {
                            styles.marker.insert(el, m);
                        }
                        styles.nodes[el as usize] = Some(st.clone());
                        SIBLING_HITS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                        return Some(st);
                    }
                }
            }
            s = doc.prev_element(s);
        }
        None
    }

    fn compute_one(&self, doc: &Document, el: NodeId, parent: &Rc<ComputedStyle>, styles: &mut Styles, cand: &mut Vec<u32>, bloom: &selectors::Bloom, cc: &mut CustomCache, prev: Option<&Styles>) -> Rc<ComputedStyle> {
        let old = prev.and_then(|p| p.nodes.get(el as usize)).and_then(|o| o.clone());
        self.compute_one_with(doc, el, parent, styles, cand, bloom, cc, prev.map(|p| &p.share), old)
    }

    /// `compute_one` given the earlier style sharing table to look in (besides `styles.share`)
    /// and the element's earlier style (kept when the new one comes out the same).
    #[allow(clippy::too_many_arguments)]
    fn compute_one_with(&self, doc: &Document, el: NodeId, parent: &Rc<ComputedStyle>, styles: &mut Styles, cand: &mut Vec<u32>, bloom: &selectors::Bloom, cc: &mut CustomCache, prev_share: Option<&BTreeMap<(u64, usize), SharedStyle>>, old: Option<Rc<ComputedStyle>>) -> Rc<ComputedStyle> {
        let e = doc.element(el).unwrap();
        let t = crate::layout::prof_now();
        cp_n(0, 1);
        self.index.candidates(e, cand);
        cp_n(1, cand.len() as u64);
        let t = cp_t(0, t);
        let shared = self.sibling_share(doc, el, e, styles, cand, bloom);
        let t = cp_t(1, t);
        if let Some(st) = shared {
            return st;
        }
        // matched rules first; their declarations are only collected when the style
        // can't be shared (most elements share, and Tailwind's `*` rule alone has ~30 decls)
        let mut matched: smallvec::SmallVec<[u32; 32]> = smallvec::SmallVec::new();
        let mut pseudo: smallvec::SmallVec<[(PseudoEl, u32); 8]> = smallvec::SmallVec::new();
        let mut sig: u64 = 0xcbf2_9ce4_8422_2325;
        for &ri in cand.iter() {
            let r = &self.index.rules[ri as usize];
            if r.anc_n > 0 && !r.anc[..r.anc_n as usize].iter().all(|&h| selectors::bloom_has(bloom, h)) {
                continue;
            }
            if !selectors::matches(doc, el, &r.sel, &self.state) {
                continue;
            }
            if let Some(c) = r.cont.as_deref() {
                if !super::container_ok(doc, el, c) {
                    continue;
                }
            }
            sig = sig_mix(sig, ri as u64);
            if let Some(pe) = r.sel.pseudo_el {
                pseudo.push((pe, ri));
                continue;
            }
            matched.push(ri);
        }
        cp_n(2, matched.len() as u64);
        let t = cp_t(2, t);
        // style sharing: same rules + tag + style-relevant attributes + parent style => same style
        // the main document's root element or a frame document's (own root font, :root)
        let is_root = doc.is_root_element(el);
        sig = sig_mix(sig, 0xFFFF_FFFF);
        sig = sig_str(sig, &e.name);
        // a pseudo-element may show an attribute (content: attr(x)): then every attribute counts
        let all_attrs = pseudo.iter().any(|&(_, ri)| {
            self.index.rules[ri as usize].decls.iter().any(|d| d.name == "content" && d.value.iter().any(|t| matches!(t, Tok::Function(f) if f.eq_ignore_ascii_case("attr"))))
        });
        for (k, v) in &e.attrs {
            if all_attrs || !style_neutral_attr(k) {
                sig = sig_str(sig_str(sig, k), v);
            }
        }
        sig = sig_mix(sig, is_root as u64);
        // V10: `cq*` units are worked out against the element's query container
        let cq = if self.index.has_cq { super::cq_sizes(doc, el, &self.env) } else { (self.env.width, self.env.height) };
        if self.index.has_cq {
            sig = sig_mix(sig, (cq.0.to_bits() as u64) << 32 | cq.1.to_bits() as u64);
        }
        let key = (sig, Rc::as_ptr(parent) as usize);
        let i = el as usize;
        // table cells also take hints from their <table> attributes: never shared
        let shareable = !(e.name == "td" || e.name == "th");
        if shareable {
            let hit = match styles.share.get(&key) {
                Some(h) if Rc::ptr_eq(&h.parent, parent) => Some(h.clone()),
                _ => match prev_share.and_then(|m| m.get(&key)) {
                    Some(h) if Rc::ptr_eq(&h.parent, parent) => {
                        styles.share.insert(key, h.clone());
                        Some(h.clone())
                    }
                    _ => None,
                },
            };
            if let Some(h) = hit {
                let s = h.style.clone();
                if is_root {
                    styles.root_font = s.font_size;
                }
                if let Some(b) = h.before {
                    styles.before.insert(el, b);
                }
                if let Some(a) = h.after {
                    styles.after.insert(el, a);
                }
                if let Some(m) = h.marker {
                    styles.marker.insert(el, m);
                }
                styles.nodes[i] = Some(s.clone());
                cp_n(3, 1);
                cp_t(3, t);
                return s;
            }
        }
        let t = cp_t(3, t);
        // Cascade order without sorting every declaration: sort the ~10-20 sources (rules,
        // hints, inline style) instead, emit their normal decls, then their !important ones.
        // Same order as a stable sort of all decls by level_key (every normal level is below
        // every important one, and equal keys keep push order).
        let hints = presentational_hints(doc, el);
        let inline;
        let mut groups: smallvec::SmallVec<[(u64, u64, &[Decl], bool); 32]> = smallvec::SmallVec::new();
        for &ri in matched.iter() {
            let r = &self.index.rules[ri as usize];
            groups.push((level_key(r.origin, false, r.spec, r.order), level_key(r.origin, true, r.spec, r.order), &r.decls[..], true));
        }
        if !hints.is_empty() {
            let k = level_key(Origin::Author, false, 0, 0);
            groups.push((k, k, &hints[..], false));
        }
        if let Some(st) = e.attr("style") {
            inline = if self.base.is_empty() { super::parse_inline_style(st) } else { super::parse_inline_style_at(st, self.base) };
            groups.push((level_key(Origin::Author, false, 0x3FFF_FFFF, 0x3FF_FFFF), level_key(Origin::Author, true, 0x3FFF_FFFF, 0x3FF_FFFF), &inline[..], false));
        }
        let mut applied: Vec<Applied> = Vec::with_capacity(64);
        groups.sort_by_key(|g| g.0);
        for g in groups.iter() {
            for d in g.2.iter().filter(|d| !d.important) {
                applied.push(Applied { key: g.0, decl: d, rule: g.3 });
            }
        }
        if groups.iter().any(|g| g.2.iter().any(|d| d.important)) {
            groups.sort_by_key(|g| g.1);
            for g in groups.iter() {
                for d in g.2.iter().filter(|d| d.important) {
                    applied.push(Applied { key: g.1, decl: d, rule: g.3 });
                }
            }
        }
        cp_n(4, applied.len() as u64);
        let t = cp_t(4, t);
        let mut s = self.cascade_decls(&applied, parent, styles.root_font, cc, cq);
        // `::placeholder` and `::file-selector-button` (V8): kept in the element's own style (its matched rules are
        // in the sharing signature, so a shared style has the same ones)
        if pseudo.iter().any(|&(p, _)| matches!(p, PseudoEl::Placeholder | PseudoEl::FileButton)) {
            for pe in [PseudoEl::Placeholder, PseudoEl::FileButton] {
                let mut pa: Vec<Applied> = Vec::new();
                for &(p, ri) in &pseudo {
                    if p != pe {
                        continue;
                    }
                    let r = &self.index.rules[ri as usize];
                    for d in r.decls.iter() {
                        pa.push(Applied { key: level_key(r.origin, d.important, r.spec, r.order), decl: d, rule: true });
                    }
                }
                if pa.is_empty() {
                    continue;
                }
                pa.sort_by_key(|a| a.key);
                let ps = self.cascade_decls(&pa, &s, styles.root_font, cc, cq);
                if pe == PseudoEl::Placeholder {
                    if pa.iter().any(|a| a.decl.name == "color") {
                        s.placeholder_color = Some(ps.color);
                    }
                } else {
                    s.file_button = Some(Rc::new(ps));
                }
            }
        }
        let t = cp_t(5, t);
        if is_root {
            styles.root_font = s.font_size;
        }
        // display fixups
        if is_root || s.float != Float::None || s.is_out_of_flow() {
            s.display = s.display.blockified();
        }
        if matches!(parent.display, Display::Flex | Display::InlineFlex | Display::Grid | Display::InlineGrid) && !is_root {
            s.display = s.display.blockified();
            if s.float != Float::None {
                s.float = Float::None;
            }
        }
        // an element whose attributes changed but whose style came out the same keeps
        // the previous Rc, so its children can still be reused (e.g. html.platform-win)
        let s = match old {
            Some(old) if *old == s => old,
            _ => Rc::new(s),
        };
        let t = cp_t(7, t);
        if !pseudo.is_empty() {
            let mut pa: Vec<Applied> = Vec::new();
            for pe in [PseudoEl::Before, PseudoEl::After, PseudoEl::Marker] {
                // ::before/::after only generate a box when a rule sets `content` (content is not
                // inherited); skip the whole cascade otherwise. Tailwind's `*,::before,::after{--tw-..}`
                // matches every element: checked before collecting anything (no allocation).
                let wanted = pseudo.iter().any(|&(p, ri)| p == pe && (pe == PseudoEl::Marker || self.index.rules[ri as usize].decls.iter().any(|d| d.name == "content")));
                if !wanted {
                    continue;
                }
                pa.clear();
                for &(p, ri) in &pseudo {
                    if p != pe {
                        continue;
                    }
                    let r = &self.index.rules[ri as usize];
                    for d in r.decls.iter() {
                        pa.push(Applied { key: level_key(r.origin, d.important, r.spec, r.order), decl: d, rule: true });
                    }
                }
                pa.sort_by_key(|a| a.key);
                let mut ps = self.cascade_decls(&pa, &s, styles.root_font, cc, cq);
                if pe == PseudoEl::Marker {
                    styles.marker.insert(el, Rc::new(ps));
                    continue;
                }
                if ps.content.as_ref().map(|c| c.is_empty()).unwrap_or(true) && ps.display != Display::None {
                    // content: "" still generates a box (used for icons, clearfix)
                    if ps.content.is_none() {
                        continue;
                    }
                }
                if ps.float != Float::None || ps.is_out_of_flow() {
                    ps.display = ps.display.blockified();
                }
                let rc = Rc::new(ps);
                if pe == PseudoEl::Before {
                    styles.before.insert(el, rc);
                } else {
                    styles.after.insert(el, rc);
                }
            }
        }
        if shareable {
            styles.share.insert(
                key,
                SharedStyle { parent: parent.clone(), style: s.clone(), before: styles.before.get(&el).cloned(), after: styles.after.get(&el).cloned(), marker: styles.marker.get(&el).cloned() },
            );
        }
        styles.nodes[el as usize] = Some(s.clone());
        cp_t(6, t);
        s
    }

    fn cascade_decls(&self, applied: &[Applied], parent: &ComputedStyle, root_font: f32, cc: &mut CustomCache, cq: (f32, f32)) -> ComputedStyle {
        let mut s = ComputedStyle::inherit_from(parent);
        // custom properties first: identical decl sets share one map (built once per
        // compute); an element re-setting exactly its parent's map inherits it as is.
        let mut key: smallvec::SmallVec<[usize; 64]> = smallvec::SmallVec::new();
        let mut cacheable = true;
        for a in applied {
            if a.decl.name.starts_with("--") {
                key.push(a.decl as *const Decl as usize);
                cacheable &= a.rule;
            }
        }
        if !key.is_empty() {
            let cached = if cacheable { cc.get(&key[..]).cloned() } else { None };
            let own = match cached {
                Some(m) => m,
                None => {
                    let mut m = BTreeMap::new();
                    for a in applied {
                        if a.decl.name.starts_with("--") {
                            m.insert(a.decl.name.clone(), Rc::new(a.decl.value.clone()));
                        }
                    }
                    let m = Rc::new(m);
                    if cacheable {
                        cc.insert(key.to_vec(), m.clone());
                    }
                    m
                }
            };
            let same_as_parent = parent.custom.as_ref().map(|p| Rc::ptr_eq(&p.own, &own)).unwrap_or(false);
            if same_as_parent {
            } else {
                let depth = parent.custom.as_ref().map(|c| c.depth + 1).unwrap_or(0);
                let node = if depth > 24 {
                    let mut flat = BTreeMap::new();
                    if let Some(p) = &parent.custom {
                        p.flatten_into(&mut flat);
                    }
                    for (k, v) in own.iter() {
                        flat.insert(k.clone(), v.clone());
                    }
                    CustomVars { own: Rc::new(flat), parent: None, depth: 0 }
                } else {
                    CustomVars { own, parent: parent.custom.clone(), depth }
                };
                s.custom = Some(Rc::new(node));
            }
        }
        let cx = ApplyCtx { parent, root_font, env: &self.env, cq };
        // font-size first: every em below depends on it
        for a in applied {
            let n = a.decl.name.as_str();
            if n == "font-size" || n == "font" {
                let saved = s.clone();
                if !s.apply(n, &a.decl.value, &cx) {
                    s = saved;
                }
            }
        }
        // then `color`: `currentColor` anywhere else is the element's final colour (Codex icons: `.icon {
        // background-color: currentColor }` before `.search { color: #36c }` of the same specificity)
        for a in applied {
            if a.decl.name == "color" {
                s.apply("color", &a.decl.value, &cx);
            }
        }
        for a in applied {
            let n = a.decl.name.as_str();
            if n.starts_with("--") || n == "font-size" || n == "color" {
                continue;
            }
            if n == "font" {
                // the size is final after the first loop: a later `font-size` may have beaten this shorthand
                // (`h2 { font: inherit }` of a reset + `.title { font-size: 28px }`), the rest still comes in order
                let size = s.font_size;
                s.apply(n, &a.decl.value, &cx);
                s.font_size = size;
                continue;
            }
            if s.apply(n, &a.decl.value, &cx) && matches!(a.key >> 60, 1 | 2) && author_box_prop(n) {
                s.author_box = true;
            }
        }
        // CSS Overflow 3: when one axis scrolls or hides, `visible` on the other axis computes to
        // `auto` (so `overflow-y: scroll` alone still makes a clipping box)
        let boxy = |o: Overflow| !matches!(o, Overflow::Visible | Overflow::Clip);
        if boxy(s.overflow_x) != boxy(s.overflow_y) {
            if s.overflow_x == Overflow::Visible {
                s.overflow_x = Overflow::Auto;
            }
            if s.overflow_y == Overflow::Visible {
                s.overflow_y = Overflow::Auto;
            }
        }
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::{parse_stylesheet, RuleIndex};

    fn styles_for(html: &str, css: &str) -> (Document, Styles) {
        let doc = crate::html::parse(html);
        let env = MediaEnv { width: 1000.0, height: 800.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(super::super::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        let st = Cascade { index: &idx, env, state: State::none(), base: "" }.compute(&doc);
        (doc, st)
    }

    fn style_of(html: &str, css: &str, id: &str) -> ComputedStyle {
        let (doc, st) = styles_for(html, css);
        let n = doc.get_element_by_id(id);
        (**st.get(n).expect("style")).clone()
    }

    #[test]
    fn v7_text_props() {
        let css = ".ul { text-decoration: underline; text-decoration-color: #d02060; text-underline-offset: 4px }
                   .sc { font-variant: small-caps } .asc { font-variant-caps: all-small-caps } .tn { font-variant-numeric: tabular-nums }
                   .ff { font-feature-settings: \"tnum\" 1, \"kern\" } .ff0 { font-feature-settings: \"tnum\" 0 }
                   .f { font: small-caps 600 18px/1.4 serif }";
        let html = "<span id=a class=ul>x<b id=b>y</b></span><p id=c class=sc>s</p><p id=d class=asc>s</p><p id=e class=tn>1</p><p id=f class=ff>1</p><p id=g class='ff ff0'>1</p><p id=h class='sc f'>1</p>";
        let a = style_of(html, css, "a");
        assert!(a.underline);
        assert_eq!(a.deco_color.map(|c| (c.r, c.g, c.b)), Some((0xd0, 0x20, 0x60)));
        assert_eq!(a.underline_off, Some(4.0));
        let b = style_of(html, css, "b");
        assert_eq!(b.deco_color.map(|c| (c.r, c.g, c.b)), Some((0xd0, 0x20, 0x60)));
        assert_eq!(style_of(html, css, "c").small_caps, 1);
        assert_eq!(style_of(html, css, "d").small_caps, 2);
        assert!(style_of(html, css, "e").tnum);
        assert!(style_of(html, css, "f").tnum);
        assert!(!style_of(html, css, "g").tnum);
        let h = style_of(html, css, "h");
        assert_eq!((h.small_caps, h.font_weight), (1, 600));
    }

    #[test]
    fn current_color_is_the_final_color() {
        // web-render V4: Wikipedia's icons (`background-color: currentColor` in a rule before the one setting `color`)
        let s = style_of("<span class='icon search' id=i></span>", ".icon { background-color: currentColor } .search { color: #3366cc }", "i");
        assert_eq!(s.bg_color, crate::css::values::Color::rgb(0x33, 0x66, 0xcc));
    }

    #[test]
    fn masks_parse() {
        use super::MaskImage;
        let s = style_of("<b id=i></b>", "#i { -webkit-mask: url(a.svg) no-repeat center / contain; mask-composite: exclude }", "i");
        let m = s.mask.as_ref().expect("mask");
        let l = &m.layers()[0];
        assert!(matches!(&l.image, MaskImage::Url(u) if u.ends_with("a.svg")));
        assert_eq!(l.repeat, (false, false));
        assert!(matches!(l.size, BgSize::Contain));
        assert_eq!(l.pos, (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5)));
        assert_eq!(l.op, 3);
        let s = style_of("<b id=i></b>", "#i { mask: linear-gradient(#fff 0 0) content-box, linear-gradient(#fff 0 0); -webkit-mask-composite: xor }", "i");
        let ls = s.mask.as_ref().unwrap().layers();
        assert_eq!(ls.len(), 2);
        assert_eq!((ls[0].origin, ls[0].clip, ls[0].op), (2, 2, 3));
        assert_eq!((ls[1].origin, ls[1].clip), (0, 0));
        assert!(matches!(ls[1].image, MaskImage::Grad(_)));
        let s = style_of("<b id=i></b>", "#i { mask-image: url(a.svg), none; mask-size: 20px 10px; mask-position: right top; mask-repeat: repeat-x; mask-mode: luminance }", "i");
        let ls = s.mask.as_ref().unwrap().layers();
        assert!(matches!(ls[1].image, MaskImage::None));
        assert!(matches!(ls[0].size, BgSize::Len(Len::Val(a, _), Len::Val(b, _)) if a == 20.0 && b == 10.0));
        assert_eq!(ls[1].pos, (Len::Val(0.0, 1.0), Len::ZERO));
        assert_eq!(ls[0].repeat, (true, false));
        assert!(ls[0].luminance);
        assert!(style_of("<b id=i></b>", "#i { mask-image: none }", "i").mask.map(|m| !m.on()).unwrap_or(true));
    }

    #[test]
    fn font_shorthand_of_a_reset_does_not_beat_a_later_font_size() {
        // web-render B1: bbc.com's `h2 { font: inherit }` reset + `.goCKSV { font-size: 28px }`
        let s = style_of("<h2 class=a id=h>x</h2>", "h2 { font: inherit } .a { font-size: 28px; line-height: 32px }", "h");
        assert_eq!(s.font_size, 28.0);
        let s = style_of("<h2 class=a id=h>x</h2>", ".a { font-size: 28px } div, h2 { font-size: 100%; font: inherit }", "h");
        assert_eq!(s.font_size, 28.0, "specificity, not order, decides");
        // the shorthand still sets the rest, and still wins when it is the later one
        let s = style_of("<p class=a id=p>x</p>", ".a { font-size: 28px } p.a { font: italic bold 12px/2 serif }", "p");
        assert_eq!((s.font_size, s.italic, s.font_weight), (12.0, true, 700));
        let s = style_of("<p class=a id=p>x</p>", "p { font: italic 12px serif } .a { font-size: 20px }", "p");
        assert_eq!((s.font_size, s.italic), (20.0, true));
    }

    #[test]
    fn chrome_pseudo_elements_keep_their_list() {
        // web-render B6: Tailwind v4's reset lists ::backdrop and ::file-selector-button
        let s = style_of("<button class=b id=b>x</button>", "*, ::after, ::before, ::backdrop, ::file-selector-button { border: 0 solid; padding: 0; margin: 0 }", "b");
        assert!(matches!(s.padding[1], Len::Val(px, pct) if px == 0.0 && pct == 0.0), "the reset applies to the button: {:?}", s.padding);
        let s = style_of("<button id=b>x</button>", "button, ::file-selector-button { font-size: 12px } ::selection, ::-webkit-scrollbar, ::part(x), ::view-transition-old(root) { color: red } button::-webkit-scrollbar-thumb:hover { color: red }", "b");
        assert_eq!(s.font_size, 12.0);
        assert_ne!(s.color, Color::rgb(255, 0, 0), "they match nothing we draw");
        // what Chrome drops whole, we drop too
        let s = style_of("<button id=b>x</button>", "button, ::-moz-selection { font-size: 12px }", "b");
        assert_ne!(s.font_size, 12.0);
        let s = style_of("<button id=b>x</button>", "button, ::nonsense { font-size: 12px }", "b");
        assert_ne!(s.font_size, 12.0);
    }

    #[test]
    fn font_families_by_name() {
        // web-render V2: the first entry we can name decides
        let fam = |css: &str| style_of("<p id=p>x</p>", css, "p").family;
        assert_eq!(fam("p { font-family: 'Linux Libertine', Georgia, Times, serif }"), FAMILY_SERIF);
        assert_eq!(fam("p { font-family: BBC Reith Serif, BBCReithSerif-fallback, serif }"), FAMILY_SERIF);
        assert_eq!(fam("p { font-family: ReithSans, Helvetica, Arial, freesans, sans-serif }"), FAMILY_ARIAL);
        assert_eq!(fam("p { font-family: -apple-system, BlinkMacSystemFont, 'Segoe UI', Roboto }"), FAMILY_SANS);
        assert_eq!(fam("p { font-family: 'Times New Roman' }"), FAMILY_TIMES);
        assert_eq!(fam("p { font-family: Menlo, Consolas, monospace }"), FAMILY_MONO);
        assert_eq!(fam("p { font-family: 'Courier New', monospace }"), FAMILY_COURIER);
        assert_eq!(fam("p { font-family: Onest, ui-sans-serif, system-ui }"), FAMILY_SANS);
        assert_eq!(fam("p { font: italic 700 12px/1 'Source Code Pro', monospace }"), FAMILY_MONO);
        assert!(style_of("<p id=p>x</p>", "p { font-family: Courier New }", "p").mono);
        // inherited, and back by `inherit`
        let s = style_of("<div style='font-family:serif'><p id=p style='font-family:inherit'>x</p></div>", "", "p");
        assert_eq!(s.family, FAMILY_SERIF);
        let s = style_of("<div style='font-family:serif'><p id=p>x</p></div>", "", "p");
        assert_eq!(s.family, FAMILY_SERIF);
    }

    #[test]
    fn appearance_none() {
        let s = style_of("<select id=s></select>", "select { -webkit-appearance: none; appearance: none }", "s");
        assert!(s.appearance_none);
        let s = style_of("<select id=s></select>", "select { appearance: auto }", "s");
        assert!(!s.appearance_none);
    }

    /// Partial restyle after DOM changes (attr_dirty + struct_dirty + compute_partial)
    /// must give exactly the full restyle's styles.
    fn partial_matches_full(html: &str, css: &str, mutate: &dyn Fn(&mut Document)) {
        let mut doc = crate::html::parse(html);
        let env = MediaEnv { width: 1000.0, height: 800.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(super::super::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
        let prev = cas.compute(&doc);
        doc.attr_log.clear();
        doc.struct_log.clear();
        doc.log_full = false;
        mutate(&mut doc);
        assert!(!doc.log_full);
        let log = core::mem::take(&mut doc.attr_log);
        let slog = core::mem::take(&mut doc.struct_log);
        let mut dirty = if log.is_empty() { alloc::vec![false; doc.nodes.len()] } else { cas.attr_dirty(&mut doc, &log).expect("attr_dirty").dirty };
        assert!(cas.struct_dirty(&doc, &slog, &prev, &mut dirty));
        let part = cas.compute_partial(&doc, &prev, &dirty);
        let full = cas.compute(&doc);
        for i in 0..doc.nodes.len() {
            let a = part.nodes.get(i).cloned().flatten();
            let b = full.nodes.get(i).cloned().flatten();
            assert_eq!(a.as_deref(), b.as_deref(), "node {} <{}>", i, doc.tag(i as NodeId));
            assert_eq!(part.before.get(&(i as NodeId)).map(|x| (**x).clone()), full.before.get(&(i as NodeId)).map(|x| (**x).clone()), "::before of {}", i);
        }
        // the same in place (web-speed-3 L1.3): only the dirty subtrees visited
        let mut inp = prev.clone();
        let gone: Vec<NodeId> = slog.iter().map(|&(_, n)| n).collect();
        assert!(cas.restyle_in_place(&doc, &mut inp, &dirty, &gone), "in place refused");
        assert_eq!(inp.root_font, full.root_font);
        for i in 0..doc.nodes.len() {
            let n = i as NodeId;
            assert_eq!(inp.nodes.get(i).cloned().flatten().as_deref(), full.nodes.get(i).cloned().flatten().as_deref(), "in place: node {} <{}>", i, doc.tag(n));
            for (a, b, what) in [(&inp.before, &full.before, "::before"), (&inp.after, &full.after, "::after"), (&inp.marker, &full.marker, "::marker")] {
                assert_eq!(a.get(&n).map(|x| (**x).clone()), b.get(&n).map(|x| (**x).clone()), "in place: {} of {}", what, i);
            }
        }
    }

    /// struct_dirty refusal only when a change could flip a :has() argument.
    fn struct_ok(html: &str, css: &str, mutate: &dyn Fn(&mut Document)) -> bool {
        let mut doc = crate::html::parse(html);
        let env = MediaEnv { width: 1000.0, height: 800.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(super::super::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        let cas = Cascade { index: &idx, env, state: State::none(), base: "" };
        let prev = cas.compute(&doc);
        doc.attr_log.clear();
        doc.struct_log.clear();
        mutate(&mut doc);
        let slog = core::mem::take(&mut doc.struct_log);
        let mut dirty = alloc::vec![false; doc.nodes.len()];
        cas.struct_dirty(&doc, &slog, &prev, &mut dirty)
    }


    #[test]
    fn gradients_shadows_outline() {
        let (doc, st) = styles_for(
            "<div id=a></div><div id=b></div><div id=c></div><div id=d></div><div id=e><span id=f>x</span></div><div id=g></div>",
            "#a { background: linear-gradient(135deg, #667eea 0%, #764ba2 100%) }              #b { background-image: radial-gradient(circle at 20% 30%, red, yellow 60%, blue) }              #c { background: repeating-linear-gradient(to right, #000 0 10px, #fff 10px 20px) }              #d { background: conic-gradient(from 90deg at 50% 50%, red, blue); box-shadow: 0 2px 4px rgba(0,0,0,.2), inset 1px 1px 0 2px red; outline: 2px solid blue; outline-offset: 3px }              #e { text-shadow: 1px 2px 3px #000; box-shadow: none }              #g { background: -webkit-linear-gradient(left, red, blue); outline: none }",
        );
        let of = |id: &str| st.get(doc.get_element_by_id(id)).unwrap().clone();
        let a = of("a");
        let g = a.bg_grad.as_ref().expect("gradient");
        assert_eq!(g.kind, GradKind::Linear(GradDir::Angle(135.0)));
        assert_eq!(g.stops.len(), 2);
        assert_eq!(g.stops[1].pos, Some(Len::Val(0.0, 1.0)));
        assert!(a.bg_gradient.is_some(), "the two-colour summary stays");
        let b = of("b");
        let g = b.bg_grad.as_ref().unwrap();
        assert_eq!(g.kind, GradKind::Radial { circle: true, size: RadialSize::FarthestCorner, pos: (Len::Val(0.0, 0.2), Len::Val(0.0, 0.3)) });
        assert_eq!(g.stops.len(), 3);
        assert_eq!(g.stops[1].pos, Some(Len::Val(0.0, 0.6)));
        let c = of("c");
        let g = c.bg_grad.as_ref().unwrap();
        assert!(g.repeating);
        assert_eq!(g.kind, GradKind::Linear(GradDir::To(1, 0)));
        // "#000 0 10px" = two stops
        assert_eq!(g.stops.len(), 4);
        assert_eq!(g.stops[1].pos, Some(Len::Val(10.0, 0.0)));
        let d = of("d");
        assert_eq!(d.bg_grad.as_ref().unwrap().kind, GradKind::Conic { from: 90.0, pos: (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5)) });
        let sh = d.shadows.as_ref().expect("shadows");
        assert_eq!(sh.len(), 2);
        assert_eq!((sh[0].dx, sh[0].dy, sh[0].blur, sh[0].spread, sh[0].inset), (0.0, 2.0, 4.0, 0.0, false));
        assert_eq!(sh[0].color.map(|c| c.a), Some(51));
        assert_eq!((sh[1].dx, sh[1].blur, sh[1].spread, sh[1].inset), (1.0, 0.0, 2.0, true));
        assert_eq!((d.outline_on, d.outline_w, d.outline_off, d.outline_color), (true, 2.0, 3.0, Some(Color::rgb(0, 0, 255))));
        let e = of("e");
        assert!(e.shadows.is_none());
        let ts = of("f").text_shadow.clone().expect("text-shadow is inherited");
        assert_eq!((ts[0].dx, ts[0].dy, ts[0].blur), (1.0, 2.0, 3.0));
        // prefixed syntax: "left" is where it starts
        let gg = of("g");
        assert_eq!(gg.bg_grad.as_ref().unwrap().kind, GradKind::Linear(GradDir::To(1, 0)));
        assert!(!gg.outline_on);
    }
    #[test]
    fn has_rules_allow_unrelated_tree_changes() {
        let html = "<div id=r><section id=s class=card><span class=c>t</span></section><ul id=u><li>a</li></ul><div id=pics></div></div>";
        let css = "section:has(.z) { color: gold } .card:has(> img.hero) span { color: red } .z { width: 3px } li { color: blue } li + li { color: green }";
        // a <picture> swap (lazy images) under an element: no :has() argument can match it
        partial_matches_full(html, css, &|d| {
            let p = d.get_element_by_id("pics");
            let pic = d.create_element("picture");
            let src = d.create_element("source");
            d.append_child(pic, src);
            d.append_child(p, pic);
            let u = d.get_element_by_id("u");
            let li = d.create_element("li");
            d.append_child(u, li);
        });
        // a node that matches a :has() argument: refused (full restyle)
        assert!(!struct_ok(html, css, &|d| {
            let s = d.get_element_by_id("s");
            let z = d.create_element("b");
            d.set_attr(z, "class", "z");
            d.append_child(s, z);
        }));
        // ...also when it arrives inside a keyless wrapper
        assert!(!struct_ok(html, css, &|d| {
            let s = d.get_element_by_id("s");
            let w = d.create_element("div");
            let img = d.create_element("img");
            d.set_attr(img, "class", "hero");
            d.append_child(w, img);
            d.append_child(s, w);
        }));
        // an unrelated insertion is allowed
        assert!(struct_ok(html, css, &|d| {
            let s = d.get_element_by_id("s");
            let img = d.create_element("img");
            d.append_child(s, img);
        }));
        // a sibling-relative :has() argument: only a change next to a possible match flips it
        assert!(struct_ok(html, "p:has(+ .q) { color: red }", &|d| {
            let s = d.get_element_by_id("s");
            let b = d.create_element("b");
            d.append_child(s, b);
        }));
        assert!(!struct_ok(html, "section:has(+ .c) { color: red }", &|d| {
            let s = d.get_element_by_id("s");
            let b = d.create_element("b");
            d.append_child(s, b);
        }));
        // :has(.x:only-child) (apple.com: `.visuallyhidden:only-child`)
        let html3 = "<div id=r><h2 id=h><span class=vh>t</span></h2><div id=pics><picture><img></picture></div></div>";
        let css3 = "h2:has(.vh:only-child) { color: red } img { width: 5px }";
        partial_matches_full(html3, css3, &|d| {
            let p = d.get_element_by_id("pics");
            let pic = d.create_element("picture");
            d.append_child(p, pic);
        });
        assert!(!struct_ok(html3, css3, &|d| {
            let h = d.get_element_by_id("h");
            let b = d.create_element("b");
            d.append_child(h, b);
        }));
        // keyless argument (apple.com: `:has(:nth-child(..))`) on a keyed anchor: only a
        // change under / next to a possible anchor can flip it
        let html4 = "<div id=r><ul id=g class=gal><li>1</li><li>2</li></ul><div id=pics><picture></picture></div></div>";
        let css4 = ".gal:has(> :nth-child(3)) { color: red } li { color: blue }";
        partial_matches_full(html4, css4, &|d| {
            let p = d.get_element_by_id("pics");
            let pic = d.create_element("picture");
            d.append_child(p, pic);
        });
        assert!(!struct_ok(html4, css4, &|d| {
            let g = d.get_element_by_id("g");
            let li = d.create_element("li");
            d.append_child(g, li);
        }));
        // structural test inside :is(): still any change
        assert!(!struct_ok(html3, "div:has(img:is(:first-child)) { color: red }", &|d| {
            let r = d.get_element_by_id("r");
            let b = d.create_element("b");
            d.append_child(r, b);
        }));
    }

    #[test]
    fn attr_dirty_scopes_match_full() {
        let html = "<div id=r><div id=a class=x><p id=p1>1</p><p id=p2 class=y>2</p><p id=p3>3</p></div><ul id=u><li id=l1>a</li><li id=l2 class=k>b</li><li id=l3>c</li></ul><section id=s><em>e</em></section></div>";
        let css = ".x { color: red } .on { color: blue } .on p { color: green } .on > p { margin: 1px } .y + p { color: teal } .y ~ p { padding: 2px } li:nth-child(2 of .k) { color: navy } p:not(.on p) { font-weight: bold } section:has(.z) { color: gold } .z { width: 3px } :is(.on) em { color: pink } [data-q=\"1\"] ~ li { color: olive }";
        // subject-only class (scope 0)
        partial_matches_full(html, css, &|d| { let a = d.get_element_by_id("a"); d.set_attr(a, "class", "x on"); });
        // sibling scope: class moves between siblings
        partial_matches_full(html, css, &|d| { let p = d.get_element_by_id("p2"); d.set_attr(p, "class", ""); let q = d.get_element_by_id("p1"); d.set_attr(q, "class", "y"); });
        // nth-child of S, attribute + sibling
        partial_matches_full(html, css, &|d| { let l = d.get_element_by_id("l1"); d.set_attr(l, "class", "k"); d.set_attr(l, "data-q", "1"); });
        // :has() on an ancestor
        partial_matches_full(html, css, &|d| { let e = d.node(d.get_element_by_id("s")).first_child; d.set_attr(e, "class", "z"); });
        // :is() / :not() with combinators
        partial_matches_full(html, css, &|d| { let s = d.get_element_by_id("s"); d.set_attr(s, "class", "on"); let r = d.get_element_by_id("r"); d.set_attr(r, "class", "on"); });
        // ancestor bloom prefilter: the ancestor class is REMOVED (old value must still count),
        // keyless subjects (`.prose :where(p):not(...)`), and an ancestor class added higher up
        let html2 = "<div id=r class=prose><div id=a><p id=p1>1</p><p id=p2 class=y>2</p></div><section id=s><p id=p3>3</p></section></div>";
        let css2 = ".prose :where(p):not(:where(.np *)) { color: red } .prose > div p { margin: 1px } .np p { color: blue } .y { width: 1px }";
        partial_matches_full(html2, css2, &|d| { let r = d.get_element_by_id("r"); d.set_attr(r, "class", ""); });
        partial_matches_full(html2, css2, &|d| { let r = d.get_element_by_id("r"); d.set_attr(r, "class", "prose np"); });
        partial_matches_full(html2, css2, &|d| { let a = d.get_element_by_id("a"); d.set_attr(a, "class", "np"); let p = d.get_element_by_id("p2"); d.set_attr(p, "class", ""); });
        partial_matches_full(html2, css2, &|d| { let s = d.get_element_by_id("s"); d.set_attr(s, "id", "prose2"); d.set_attr(s, "class", "prose"); });
    }

    #[test]
    fn partial_restyle_after_dom_changes() {
        let html = "<div id=list><p class=a>1</p><p class=a>2</p><p class=b>3</p></div><ul id=u><li>x</li><li>y</li></ul><div id=e></div><section id=s><span class=c>t</span></section>";
        let css = "p { color: red } p + p { color: blue } .a ~ .b { font-weight: bold } li:first-child { margin-left: 5px } li:last-child { padding: 3px } li:nth-child(2n) { color: green } #e:empty { height: 10px } .on .c { color: purple } .on > span::before { content: 'x' } [data-x] { width: 7px } .a + .b span { color: teal }";
        // insert at the front of a sibling list
        partial_matches_full(html, css, &|d| {
            let list = d.get_element_by_id("list");
            let first = d.node(list).first_child;
            let n = d.create_element("p");
            d.set_attr(n, "class", "b");
            d.insert_before(list, n, first);
        });
        // remove a list item (first/last/nth change)
        partial_matches_full(html, css, &|d| {
            let u = d.get_element_by_id("u");
            let li = d.node(u).first_child;
            d.detach(li);
        });
        // :empty flips by adding text, class toggle affecting descendants, attribute selector
        partial_matches_full(html, css, &|d| {
            let e = d.get_element_by_id("e");
            let t = d.create_text("hi");
            d.append_child(e, t);
            let s = d.get_element_by_id("s");
            d.set_attr(s, "class", "on");
            let l = d.get_element_by_id("list");
            d.set_attr(l, "data-x", "1");
            d.set_attr(l, "style", "margin-top: 3px");
        });
        // move a node between parents, set text, new subtree with nested elements
        partial_matches_full(html, css, &|d| {
            let s = d.get_element_by_id("s");
            let span = d.node(s).first_child;
            let list = d.get_element_by_id("list");
            d.append_child(list, span);
            let e = d.get_element_by_id("e");
            let w = d.create_element("div");
            d.set_attr(w, "class", "on");
            let sp = d.create_element("span");
            d.set_attr(sp, "class", "c");
            d.append_child(w, sp);
            d.append_child(e, w);
            let u = d.get_element_by_id("u");
            let li = d.node(u).first_child;
            let t = d.node(li).first_child;
            d.set_text(t, "changed");
        });
    }

    fn by_id<'a>(d: &Document, s: &'a Styles, id: &str) -> &'a ComputedStyle {
        s.get(d.get_element_by_id(id)).unwrap()
    }

    #[test]
    fn cascade_basics() {
        let (d, s) = styles_for(
            "<div id=a class=x><p id=p style='color: green'>t</p><span id=s>u</span></div>",
            "div { color: red; font-size: 20px } .x { color: blue } #a { margin: 10px auto } p { color: red !important } span { font-size: 1.5em; padding: 2px 4px }",
        );
        let a = by_id(&d, &s, "a");
        assert_eq!(a.color, Color::rgb(0, 0, 255));
        assert_eq!(a.margin[0], Len::px(10.0));
        assert_eq!(a.margin[1], Len::Auto);
        assert_eq!(a.display, Display::Block);
        let p = by_id(&d, &s, "p");
        assert_eq!(p.color, Color::rgb(255, 0, 0));
        assert_eq!(p.font_size, 20.0);
        let sp = by_id(&d, &s, "s");
        assert_eq!(sp.font_size, 30.0);
        assert_eq!(sp.padding[1], Len::px(4.0));
        assert_eq!(sp.display, Display::Inline);
    }

    #[test]
    fn vars_and_calc() {
        let (d, s) = styles_for(
            "<div id=a><b id=b>x</b></div>",
            ":root { --gap: 12px; --c: #00ff00 } #a { padding: calc(var(--gap) * 2); color: var(--c); width: var(--missing, 50%) } #b { margin-left: var(--gap) }",
        );
        let a = by_id(&d, &s, "a");
        assert_eq!(a.padding[0], Len::px(24.0));
        assert_eq!(a.color, Color::rgb(0, 255, 0));
        assert_eq!(a.width, Len::Val(0.0, 0.5));
        assert_eq!(by_id(&d, &s, "b").margin[3], Len::px(12.0));
    }

    #[test]
    fn tailwind_v4_gradient_chain() {
        // @property initial values + `--x: initial` (guaranteed-invalid -> var() fallback)
        let (d, s) = styles_for(
            "<div id=a class='bg-gradient-to-br from-gray-950 to-purple-950'>x</div><div id=b style='--v: initial; background-image: linear-gradient(var(--v, to right, red, blue))'>y</div>",
            ":root{--color-gray-950:oklch(13% .028 261.692);--color-purple-950:oklch(29.1% .149 302.717)}              @property --tw-gradient-from-position{syntax:'<length-percentage>';inherits:false;initial-value:0%}              @property --tw-gradient-to-position{syntax:'<length-percentage>';inherits:false;initial-value:100%}              @property --tw-gradient-via-stops{syntax:'*';inherits:false}              .bg-gradient-to-br{--tw-gradient-position:to bottom right in oklab;background-image:linear-gradient(var(--tw-gradient-stops))}              .from-gray-950{--tw-gradient-from:var(--color-gray-950);--tw-gradient-stops:var(--tw-gradient-via-stops,var(--tw-gradient-position), var(--tw-gradient-from) var(--tw-gradient-from-position), var(--tw-gradient-to) var(--tw-gradient-to-position))}              .to-purple-950{--tw-gradient-to:var(--color-purple-950);--tw-gradient-stops:var(--tw-gradient-via-stops,var(--tw-gradient-position), var(--tw-gradient-from) var(--tw-gradient-from-position), var(--tw-gradient-to) var(--tw-gradient-to-position))}",
        );
        let a = by_id(&d, &s, "a");
        let (from, to, _) = a.bg_gradient.expect("gradient from the var chain");
        assert!(from.r < 10 && from.b < 30, "{:?}", from);
        assert!(to.b > 90 && to.g < 10, "{:?}", to);
        let b = by_id(&d, &s, "b");
        assert_eq!(b.bg_gradient.map(|g| g.0), Some(Color::rgb(255, 0, 0)));
    }

    #[test]
    fn transform_translate_parts() {
        assert_eq!(super::parse_translate("translate(-50%)", 16.0), [(0.0, -50.0), (0.0, 0.0)]);
        assert_eq!(super::parse_translate("translate(-50%, 10px) scale(1.2)", 16.0), [(0.0, -50.0), (10.0, 0.0)]);
        assert_eq!(super::parse_translate("translatey(2em) translatex(3px)", 10.0), [(3.0, 0.0), (20.0, 0.0)]);
        assert_eq!(super::parse_translate("translate3d(0,-100%,0)", 16.0), [(0.0, 0.0), (0.0, -100.0)]);
        assert_eq!(super::parse_translate("none", 16.0), [(0.0, 0.0), (0.0, 0.0)]);
    }

    #[test]
    fn background_shorthand_position_and_repeat() {
        let (d, s) = styles_for(
            "<input id=a type=submit><div id=b>x</div><div id=c>y</div>",
            "#a { background: #fff url(/images/nav_logo229.png) 0 -258px repeat-x } #b { background: url(a.png) right 10px no-repeat } #c { background: url(a.png) center / cover }",
        );
        let a = by_id(&d, &s, "a");
        assert_eq!(a.bg_pos, (Len::ZERO, Len::px(-258.0)));
        assert_eq!(a.bg_repeat, (true, false));
        assert_eq!(a.bg_color, Color::rgb(255, 255, 255));
        let b = by_id(&d, &s, "b");
        assert_eq!(b.bg_pos, (Len::Val(0.0, 1.0), Len::px(10.0)));
        assert_eq!(b.bg_repeat, (false, false));
        let c = by_id(&d, &s, "c");
        assert_eq!(c.bg_pos, (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5)));
        assert!(matches!(c.bg_size, BgSize::Cover));
    }

    #[test]
    fn ua_defaults() {
        let (d, s) = styles_for("<h1 id=h>x</h1><a id=l href=#>y</a><ul><li id=li>z</li></ul>", "");
        let h = by_id(&d, &s, "h");
        assert_eq!(h.font_size, 32.0);
        assert!(h.bold());
        let l = by_id(&d, &s, "l");
        assert!(l.underline);
        assert_eq!(by_id(&d, &s, "li").display, Display::ListItem);
    }

    #[test]
    fn shorthands() {
        let (d, s) = styles_for(
            "<div id=a>x</div><div id=b>y</div>",
            "#a { border: 2px solid red; font: italic bold 12px/30px Georgia, serif; background: url(x.png) no-repeat center / cover, #123456 } #b { flex: 1; border-top: 1px dashed; display: flex }",
        );
        let a = by_id(&d, &s, "a");
        assert_eq!(a.border_width[2], 2.0);
        assert_eq!(a.border_color[1], Some(Color::rgb(255, 0, 0)));
        assert!(a.italic && a.bold());
        assert_eq!(a.font_size, 12.0);
        assert_eq!(a.line_height, LineHeight::Px(30.0));
        assert_eq!(a.bg_color, Color::rgb(0x12, 0x34, 0x56));
        assert_eq!(a.bg_image.as_deref(), Some("x.png"));
        let b = by_id(&d, &s, "b");
        assert_eq!(b.flex_grow, 1.0);
        assert_eq!(b.flex_basis, FLEX_BASIS_PCT0, "flex: 1 = 1 1 0%");
        assert_eq!(b.border_style[0], BorderStyle::Dashed);
        assert_eq!(b.border(2), 0.0);
    }

    #[test]
    fn hints() {
        let (d, s) = styles_for("<table id=t width=80% bgcolor=ff0000 align=center><tr><td id=c width=100 nowrap>x</table>", "");
        let t = by_id(&d, &s, "t");
        assert_eq!(t.width, Len::Val(0.0, 0.8));
        assert_eq!(t.bg_color, Color::rgb(255, 0, 0));
        assert_eq!(t.margin[1], Len::Auto);
        let c = by_id(&d, &s, "c");
        assert_eq!(c.width, Len::px(100.0));
        assert_eq!(c.white_space, WhiteSpace::NoWrap);
    }

    #[test]
    fn pseudo_elements() {
        let (d, s) = styles_for("<p id=p class=q>x</p>", ".q::before { content: '>> '; color: red } .q::after { content: attr(id) }");
        let p = d.get_element_by_id("p");
        assert_eq!(s.before.get(&p).unwrap().content, Some(alloc::vec![ContentPart::Str(String::from(">> "))]));
        assert_eq!(s.after.get(&p).unwrap().content, Some(alloc::vec![ContentPart::Attr(String::from("id"))]));
    }
}

/// Sum of the translate() / translateX / translateY / translate3d functions in a
/// serialized `transform` value: per axis (px, percent). Other functions are skipped.
pub fn parse_translate(s: &str, font_size: f32) -> [(f32, f32); 2] {
    fn len(v: &str, fs: f32) -> (f32, f32) {
        let v = v.trim();
        let num_end = v.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e')).unwrap_or(v.len());
        // "1e" would swallow the unit of "1em": back off an 'e' followed by 'm'
        let num_end = if v[..num_end].ends_with('e') && v[num_end..].starts_with('m') { num_end - 1 } else { num_end };
        let n: f32 = v[..num_end].parse().unwrap_or(0.0);
        match v[num_end..].trim() {
            "%" => (0.0, n),
            "em" => (n * fs, 0.0),
            "rem" => (n * 16.0, 0.0),
            _ => (n, 0.0),
        }
    }
    let mut out = [(0.0f32, 0.0f32); 2];
    let mut rest = s;
    while let Some(p) = rest.find("translate") {
        let after = &rest[p + 9..];
        let Some(open) = after.find('(') else { break };
        let Some(close) = after[open..].find(')') else { break };
        let name = after[..open].trim();
        let args: alloc::vec::Vec<&str> = after[open + 1..open + close].split(',').collect();
        let add = |out: &mut [(f32, f32); 2], axis: usize, a: &str| {
            let (px, pct) = len(a, font_size);
            out[axis].0 += px;
            out[axis].1 += pct;
        };
        match name {
            "x" | "X" => add(&mut out, 0, args[0]),
            "y" | "Y" => add(&mut out, 1, args[0]),
            "" | "3d" => {
                add(&mut out, 0, args[0]);
                if let Some(y) = args.get(1) {
                    add(&mut out, 1, y);
                }
            }
            _ => {}
        }
        rest = &after[open + close..];
    }
    out
}

// MUTDIAG (temporary): the :has() argument (index) / node that refused the last struct_dirty
static HAS_BLOCK_ARG: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);
static HAS_BLOCK_NODE: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(u32::MAX);

// MUTDIAG (temporary): why the last attr_dirty / struct_dirty refused a partial restyle
static REFUSAL: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

fn refuse(r: u8) {
    REFUSAL.store(r, core::sync::atomic::Ordering::Relaxed);
}

/// Why the last partial-restyle check refused (MUTDIAG).
pub fn partial_refusal() -> &'static str {
    match REFUSAL.load(core::sync::atomic::Ordering::Relaxed) {
        0 => "-",
        1 => "empty attr log",
        2 => "a rule tests any attribute ([*])",
        3 => "no root element",
        4 => "too many (element, rule) pairs",
        6 => "tree changed + structural selectors (:nth-child/:has/+/~ ...)",
        _ => "?",
    }
}
