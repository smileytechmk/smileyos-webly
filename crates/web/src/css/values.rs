//! CSS value types and parsers: colors, lengths (with calc/min/max/clamp), numbers.

use super::tokenizer::Tok;
use alloc::vec::Vec;
use alloc::borrow::Cow;

/// Top-level components of a value; values rarely have more than 6, so no allocation.
pub type Comps<'a> = smallvec::SmallVec<[&'a [Tok]; 6]>;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color { r, g, b, a: 255 }
    }
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const WHITE: Color = Color::rgb(255, 255, 255);

    pub fn is_transparent(&self) -> bool {
        self.a == 0
    }
}

pub fn fmin(a: f32, b: f32) -> f32 {
    if a < b { a } else { b }
}

pub fn fmax(a: f32, b: f32) -> f32 {
    if a > b { a } else { b }
}

pub fn fabs(a: f32) -> f32 {
    if a < 0.0 { -a } else { a }
}

pub fn clampf(v: f32, lo: f32, hi: f32) -> f32 {
    fmax(lo, fmin(v, hi))
}

pub fn round_i(v: f32) -> i32 {
    if v >= 0.0 { (v + 0.5) as i32 } else { (v - 0.5) as i32 }
}

/// The whole number at or below `v` (|v| < 2^31).
pub fn floorf(v: f32) -> f32 {
    let t = v as i32 as f32;
    if t > v { t - 1.0 } else { t }
}

static NAMED: &[(&str, u32)] = &[
    ("aliceblue", 0xf0f8ff), ("antiquewhite", 0xfaebd7), ("aqua", 0x00ffff), ("aquamarine", 0x7fffd4), ("azure", 0xf0ffff),
    ("beige", 0xf5f5dc), ("bisque", 0xffe4c4), ("black", 0x000000), ("blanchedalmond", 0xffebcd), ("blue", 0x0000ff),
    ("blueviolet", 0x8a2be2), ("brown", 0xa52a2a), ("burlywood", 0xdeb887), ("cadetblue", 0x5f9ea0), ("chartreuse", 0x7fff00),
    ("chocolate", 0xd2691e), ("coral", 0xff7f50), ("cornflowerblue", 0x6495ed), ("cornsilk", 0xfff8dc), ("crimson", 0xdc143c),
    ("cyan", 0x00ffff), ("darkblue", 0x00008b), ("darkcyan", 0x008b8b), ("darkgoldenrod", 0xb8860b), ("darkgray", 0xa9a9a9),
    ("darkgreen", 0x006400), ("darkgrey", 0xa9a9a9), ("darkkhaki", 0xbdb76b), ("darkmagenta", 0x8b008b), ("darkolivegreen", 0x556b2f),
    ("darkorange", 0xff8c00), ("darkorchid", 0x9932cc), ("darkred", 0x8b0000), ("darksalmon", 0xe9967a), ("darkseagreen", 0x8fbc8f),
    ("darkslateblue", 0x483d8b), ("darkslategray", 0x2f4f4f), ("darkslategrey", 0x2f4f4f), ("darkturquoise", 0x00ced1),
    ("darkviolet", 0x9400d3), ("deeppink", 0xff1493), ("deepskyblue", 0x00bfff), ("dimgray", 0x696969), ("dimgrey", 0x696969),
    ("dodgerblue", 0x1e90ff), ("firebrick", 0xb22222), ("floralwhite", 0xfffaf0), ("forestgreen", 0x228b22), ("fuchsia", 0xff00ff),
    ("gainsboro", 0xdcdcdc), ("ghostwhite", 0xf8f8ff), ("gold", 0xffd700), ("goldenrod", 0xdaa520), ("gray", 0x808080),
    ("green", 0x008000), ("greenyellow", 0xadff2f), ("grey", 0x808080), ("honeydew", 0xf0fff0), ("hotpink", 0xff69b4),
    ("indianred", 0xcd5c5c), ("indigo", 0x4b0082), ("ivory", 0xfffff0), ("khaki", 0xf0e68c), ("lavender", 0xe6e6fa),
    ("lavenderblush", 0xfff0f5), ("lawngreen", 0x7cfc00), ("lemonchiffon", 0xfffacd), ("lightblue", 0xadd8e6), ("lightcoral", 0xf08080),
    ("lightcyan", 0xe0ffff), ("lightgoldenrodyellow", 0xfafad2), ("lightgray", 0xd3d3d3), ("lightgreen", 0x90ee90), ("lightgrey", 0xd3d3d3),
    ("lightpink", 0xffb6c1), ("lightsalmon", 0xffa07a), ("lightseagreen", 0x20b2aa), ("lightskyblue", 0x87cefa), ("lightslategray", 0x778899),
    ("lightslategrey", 0x778899), ("lightsteelblue", 0xb0c4de), ("lightyellow", 0xffffe0), ("lime", 0x00ff00), ("limegreen", 0x32cd32),
    ("linen", 0xfaf0e6), ("magenta", 0xff00ff), ("maroon", 0x800000), ("mediumaquamarine", 0x66cdaa), ("mediumblue", 0x0000cd),
    ("mediumorchid", 0xba55d3), ("mediumpurple", 0x9370db), ("mediumseagreen", 0x3cb371), ("mediumslateblue", 0x7b68ee),
    ("mediumspringgreen", 0x00fa9a), ("mediumturquoise", 0x48d1cc), ("mediumvioletred", 0xc71585), ("midnightblue", 0x191970),
    ("mintcream", 0xf5fffa), ("mistyrose", 0xffe4e1), ("moccasin", 0xffe4b5), ("navajowhite", 0xffdead), ("navy", 0x000080),
    ("oldlace", 0xfdf5e6), ("olive", 0x808000), ("olivedrab", 0x6b8e23), ("orange", 0xffa500), ("orangered", 0xff4500),
    ("orchid", 0xda70d6), ("palegoldenrod", 0xeee8aa), ("palegreen", 0x98fb98), ("paleturquoise", 0xafeeee), ("palevioletred", 0xdb7093),
    ("papayawhip", 0xffefd5), ("peachpuff", 0xffdab9), ("peru", 0xcd853f), ("pink", 0xffc0cb), ("plum", 0xdda0dd),
    ("powderblue", 0xb0e0e6), ("purple", 0x800080), ("rebeccapurple", 0x663399), ("red", 0xff0000), ("rosybrown", 0xbc8f8f),
    ("royalblue", 0x4169e1), ("saddlebrown", 0x8b4513), ("salmon", 0xfa8072), ("sandybrown", 0xf4a460), ("seagreen", 0x2e8b57),
    ("seashell", 0xfff5ee), ("sienna", 0xa0522d), ("silver", 0xc0c0c0), ("skyblue", 0x87ceeb), ("slateblue", 0x6a5acd),
    ("slategray", 0x708090), ("slategrey", 0x708090), ("snow", 0xfffafa), ("springgreen", 0x00ff7f), ("steelblue", 0x4682b4),
    ("tan", 0xd2b48c), ("teal", 0x008080), ("thistle", 0xd8bfd8), ("tomato", 0xff6347), ("turquoise", 0x40e0d0),
    ("violet", 0xee82ee), ("wheat", 0xf5deb3), ("white", 0xffffff), ("whitesmoke", 0xf5f5f5), ("yellow", 0xffff00),
    ("yellowgreen", 0x9acd32),
];

fn named_color(n: &str) -> Option<Color> {
    let l = n.to_ascii_lowercase();
    // system colors
    let sys = match l.as_str() {
        "canvas" | "field" | "window" => Some(0xffffff),
        "canvastext" | "fieldtext" | "windowtext" | "buttontext" => Some(0x000000),
        "linktext" => Some(0x0000ee),
        "visitedtext" => Some(0x551a8b),
        "buttonface" | "buttonborder" => Some(0xefefef),
        "graytext" => Some(0x808080),
        "highlight" | "accentcolor" => Some(0x3367d6),
        "highlighttext" | "accentcolortext" => Some(0xffffff),
        "mark" => Some(0xffff00),
        "marktext" => Some(0x000000),
        _ => None,
    };
    let v = match sys {
        Some(v) => v,
        None => NAMED.binary_search_by(|e| e.0.cmp(l.as_str())).ok().map(|i| NAMED[i].1)?,
    };
    Some(Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8))
}

fn hex_color(h: &str) -> Option<Color> {
    if h.len() > 8 {
        return None;
    }
    let mut d = [0u8; 8];
    for (i, c) in h.bytes().enumerate() {
        d[i] = (c as char).to_digit(16)? as u8;
    }
    Some(match h.len() {
        3 => Color::rgb(d[0] * 17, d[1] * 17, d[2] * 17),
        4 => Color { r: d[0] * 17, g: d[1] * 17, b: d[2] * 17, a: d[3] * 17 },
        6 => Color::rgb(d[0] * 16 + d[1], d[2] * 16 + d[3], d[4] * 16 + d[5]),
        8 => Color { r: d[0] * 16 + d[1], g: d[2] * 16 + d[3], b: d[4] * 16 + d[5], a: d[6] * 16 + d[7] },
        _ => return None,
    })
}

fn chan(t: &Tok) -> Option<f32> {
    match t {
        Tok::Number(v, _) => Some(clampf(*v, 0.0, 255.0)),
        Tok::Percentage(p) => Some(clampf(*p * 2.55, 0.0, 255.0)),
        Tok::Ident(s) if s.eq_ignore_ascii_case("none") => Some(0.0),
        _ => None,
    }
}

fn alpha(t: &Tok) -> Option<f32> {
    match t {
        Tok::Number(v, _) => Some(clampf(*v, 0.0, 1.0)),
        Tok::Percentage(p) => Some(clampf(*p / 100.0, 0.0, 1.0)),
        _ => None,
    }
}

fn hue(t: &Tok) -> Option<f32> {
    match t {
        Tok::Number(v, _) => Some(*v),
        Tok::Dimension(v, u) => Some(match u.as_str() {
            "deg" => *v,
            "rad" => *v * 57.29578,
            "grad" => *v * 0.9,
            "turn" => *v * 360.0,
            _ => return None,
        }),
        _ => None,
    }
}

fn to_u8(v: f32) -> u8 {
    (clampf(v, 0.0, 1.0) * 255.0 + 0.5) as u8
}

/// Linear-light sRGB component -> gamma-encoded (0..1, clamped).
fn gamma_encode(c: f32) -> f32 {
    let c = clampf(c, 0.0, 1.0);
    if c <= 0.0031308 {
        12.92 * c
    } else {
        1.055 * libm::powf(c, 1.0 / 2.4) - 0.055
    }
}

fn linear_to_rgb(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    (gamma_encode(r), gamma_encode(g), gamma_encode(b))
}

/// OKLab (L 0..1) -> sRGB 0..1 (Björn Ottosson's matrices).
pub fn oklab_to_rgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    linear_to_rgb(
        4.0767416621 * l3 - 3.3077115913 * m3 + 0.2309699292 * s3,
        -1.2684380046 * l3 + 2.6097574011 * m3 - 0.3413193965 * s3,
        -0.0041960863 * l3 - 0.7034186147 * m3 + 1.7076147010 * s3,
    )
}

/// CIE Lab (D50, L 0..100) -> sRGB 0..1.
pub fn lab_to_rgb(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let fy = (l + 16.0) / 116.0;
    let fx = fy + a / 500.0;
    let fz = fy - b / 200.0;
    let inv = |f: f32| {
        let f3 = f * f * f;
        if f3 > 216.0 / 24389.0 {
            f3
        } else {
            (116.0 * f - 16.0) / (24389.0 / 27.0)
        }
    };
    xyz_d50_to_rgb(inv(fx) * 0.96422, inv(fy), inv(fz) * 0.82521)
}

fn xyz_d50_to_rgb(x: f32, y: f32, z: f32) -> (f32, f32, f32) {
    linear_to_rgb(
        3.1338561 * x - 1.6168667 * y - 0.4906146 * z,
        -0.9787684 * x + 1.9161415 * y + 0.0334540 * z,
        0.0719453 * x - 0.2289914 * y + 1.4052427 * z,
    )
}

fn xyz_d65_to_rgb(x: f32, y: f32, z: f32) -> (f32, f32, f32) {
    linear_to_rgb(
        3.2404542 * x - 1.5371385 * y - 0.4985314 * z,
        -0.9692660 * x + 1.8760108 * y + 0.0415560 * z,
        0.0556434 * x - 0.2040259 * y + 1.0572252 * z,
    )
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let h = libm::fmodf(libm::fmodf(h, 360.0) + 360.0, 360.0) / 360.0;
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let f = |t: f32| {
        let mut t = t;
        if t < 0.0 {
            t += 1.0;
        }
        if t > 1.0 {
            t -= 1.0;
        }
        if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        }
    };
    (f(h + 1.0 / 3.0), f(h), f(h - 1.0 / 3.0))
}

/// Arguments of a color function: numbers split by commas, spaces or '/'.
fn fn_args(args: &[Tok]) -> Vec<Tok> {
    args.iter().filter(|t| !matches!(t, Tok::Ws | Tok::Comma | Tok::Delim('/'))).cloned().collect()
}

/// Parses one color from the start of `t`; returns (color, tokens used).
/// `current` resolves `currentColor`.
pub fn parse_color_at(t: &[Tok], current: Color) -> Option<(Color, usize)> {
    match t.first()? {
        Tok::Ident(n) => {
            if n.eq_ignore_ascii_case("transparent") {
                return Some((Color::TRANSPARENT, 1));
            }
            if n.eq_ignore_ascii_case("currentcolor") {
                return Some((current, 1));
            }
            Some((named_color(n)?, 1))
        }
        Tok::Hash(h, _) => Some((hex_color(h)?, 1)),
        Tok::Function(f) => {
            let end = func_end(t)?;
            let a = fn_args(&t[1..end]);
            let c = match f.as_str() {
                "rgb" | "rgba" => {
                    if a.len() < 3 {
                        return None;
                    }
                    let al = a.get(3).and_then(alpha).unwrap_or(1.0);
                    Color { r: chan(&a[0])? as u8, g: chan(&a[1])? as u8, b: chan(&a[2])? as u8, a: (al * 255.0 + 0.5) as u8 }
                }
                "hsl" | "hsla" => {
                    if a.len() < 3 {
                        return None;
                    }
                    let h = hue(&a[0])?;
                    let pct = |t: &Tok| match t {
                        Tok::Percentage(p) => Some(clampf(*p / 100.0, 0.0, 1.0)),
                        Tok::Number(v, _) => Some(clampf(*v / 100.0, 0.0, 1.0)),
                        _ => None,
                    };
                    let (r, g, b) = hsl_to_rgb(h, pct(&a[1])?, pct(&a[2])?);
                    let al = a.get(3).and_then(alpha).unwrap_or(1.0);
                    Color { r: (r * 255.0 + 0.5) as u8, g: (g * 255.0 + 0.5) as u8, b: (b * 255.0 + 0.5) as u8, a: (al * 255.0 + 0.5) as u8 }
                }
                "hwb" => {
                    let h = hue(a.first()?)?;
                    let pct = |t: Option<&Tok>| match t {
                        Some(Tok::Percentage(p)) => clampf(*p / 100.0, 0.0, 1.0),
                        Some(Tok::Number(v, _)) => clampf(*v / 100.0, 0.0, 1.0),
                        _ => 0.0,
                    };
                    let (mut wh, mut bl) = (pct(a.get(1)), pct(a.get(2)));
                    if wh + bl > 1.0 {
                        let s = wh + bl;
                        wh /= s;
                        bl /= s;
                    }
                    let (r, g, b) = hsl_to_rgb(h, 1.0, 0.5);
                    let mix = |c: f32| c * (1.0 - wh - bl) + wh;
                    let al = a.get(3).and_then(alpha).unwrap_or(1.0);
                    Color { r: to_u8(mix(r)), g: to_u8(mix(g)), b: to_u8(mix(b)), a: (al * 255.0 + 0.5) as u8 }
                }
                "color-mix" => {
                    // color-mix(in srgb, A p%, B): average the first two colors found
                    let inner = &t[1..end];
                    let mut cols: Vec<(Color, f32)> = Vec::new();
                    let mut i = 0;
                    while i < inner.len() {
                        if let Some((c, used)) = parse_color_at(&inner[i..], current) {
                            let mut w = -1.0;
                            let mut k = i + used;
                            while k < inner.len() && inner[k].is_ws() {
                                k += 1;
                            }
                            if let Some(Tok::Percentage(p)) = inner.get(k) {
                                w = *p / 100.0;
                            }
                            cols.push((c, w));
                            i += used;
                        } else {
                            i += 1;
                        }
                    }
                    if cols.len() < 2 {
                        return cols.first().map(|c| (c.0, end + 1));
                    }
                    let w0 = if cols[0].1 >= 0.0 { cols[0].1 } else if cols[1].1 >= 0.0 { 1.0 - cols[1].1 } else { 0.5 };
                    let (c0, c1) = (cols[0].0, cols[1].0);
                    // premultiplied interpolation: mixing with `transparent` keeps the colour
                    // and scales the alpha (Tailwind's `bg-indigo-500/25`)
                    let (a0, a1) = (c0.a as f32 / 255.0 * w0, c1.a as f32 / 255.0 * (1.0 - w0));
                    let at = a0 + a1;
                    let mix = |a: u8, b: u8| if at <= 0.0 { 0 } else { ((a as f32 * a0 + b as f32 * a1) / at + 0.5) as u8 };
                    Color { r: mix(c0.r, c1.r), g: mix(c0.g, c1.g), b: mix(c0.b, c1.b), a: (at * 255.0 + 0.5) as u8 }
                }
                "oklch" | "oklab" | "lch" | "lab" => {
                    if a.len() < 3 {
                        return None;
                    }
                    let num = |t: &Tok, pct_is: f32| match t {
                        Tok::Number(v, _) => Some(*v),
                        Tok::Percentage(p) => Some(*p / 100.0 * pct_is),
                        Tok::Ident(s) if s.eq_ignore_ascii_case("none") => Some(0.0),
                        _ => None,
                    };
                    let ok = f.starts_with("ok");
                    // L: 0..1 (oklab) or 0..100 (lab); a/b: 100% = 0.4 (ok) / 125; C: 100% = 0.4 (ok) / 150
                    let l = num(&a[0], if ok { 1.0 } else { 100.0 })?;
                    let (x, y) = if f.ends_with("ch") {
                        let c = num(&a[1], if ok { 0.4 } else { 150.0 })?;
                        let h = hue(&a[2]).or_else(|| if matches!(&a[2], Tok::Ident(s) if s.eq_ignore_ascii_case("none")) { Some(0.0) } else { None })?;
                        let hr = h * 0.017453292;
                        (c * libm::cosf(hr), c * libm::sinf(hr))
                    } else {
                        (num(&a[1], if ok { 0.4 } else { 125.0 })?, num(&a[2], if ok { 0.4 } else { 125.0 })?)
                    };
                    let (r, g, b) = if ok { oklab_to_rgb(l, x, y) } else { lab_to_rgb(l, x, y) };
                    let al = a.get(3).and_then(alpha).unwrap_or(1.0);
                    Color { r: to_u8(r), g: to_u8(g), b: to_u8(b), a: (al * 255.0 + 0.5) as u8 }
                }
                "color" => {
                    // color(<space> r g b [/ a]): sRGB-like spaces taken as sRGB, linear ones encoded
                    let space = match a.first()? {
                        Tok::Ident(s) => s.to_ascii_lowercase(),
                        _ => return None,
                    };
                    if a.len() < 4 {
                        return None;
                    }
                    let num = |t: &Tok| match t {
                        Tok::Number(v, _) => Some(*v),
                        Tok::Percentage(p) => Some(*p / 100.0),
                        Tok::Ident(s) if s.eq_ignore_ascii_case("none") => Some(0.0),
                        _ => None,
                    };
                    let (mut r, mut g, mut b) = (num(&a[1])?, num(&a[2])?, num(&a[3])?);
                    if space == "srgb-linear" {
                        r = gamma_encode(r);
                        g = gamma_encode(g);
                        b = gamma_encode(b);
                    } else if space == "xyz" || space == "xyz-d65" || space == "xyz-d50" {
                        let (rr, gg, bb) = if space == "xyz-d50" { xyz_d50_to_rgb(r, g, b) } else { xyz_d65_to_rgb(r, g, b) };
                        r = rr;
                        g = gg;
                        b = bb;
                    }
                    let al = a.get(4).and_then(alpha).unwrap_or(1.0);
                    Color { r: to_u8(r), g: to_u8(g), b: to_u8(b), a: (al * 255.0 + 0.5) as u8 }
                }
                "var" | "env" => return None,
                _ => return None,
            };
            Some((c, end + 1))
        }
        _ => None,
    }
}

pub fn parse_color(t: &[Tok], current: Color) -> Option<Color> {
    let t = strip(t);
    let (c, used) = parse_color_at(t, current)?;
    if strip(&t[used..]).is_empty() {
        Some(c)
    } else {
        None
    }
}

pub fn strip(t: &[Tok]) -> &[Tok] {
    let mut a = 0;
    let mut b = t.len();
    while a < b && t[a].is_ws() {
        a += 1;
    }
    while b > a && t[b - 1].is_ws() {
        b -= 1;
    }
    &t[a..b]
}

/// Index of the ')' closing the function whose name token is `t[0]`.
pub fn func_end(t: &[Tok]) -> Option<usize> {
    let mut depth = 0;
    for (i, tok) in t.iter().enumerate() {
        match tok {
            Tok::Function(_) | Tok::LParen => depth += 1,
            Tok::RParen => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits a value into top-level space-separated components (functions kept whole).
pub fn components(t: &[Tok]) -> Comps<'_> {
    let mut out = Comps::new();
    let mut i = 0;
    while i < t.len() {
        if t[i].is_ws() {
            i += 1;
            continue;
        }
        let start = i;
        match &t[i] {
            Tok::Function(_) | Tok::LParen => {
                let e = func_end(&t[i..]).map(|e| i + e + 1).unwrap_or(t.len());
                i = e;
            }
            _ => i += 1,
        }
        out.push(&t[start..i]);
    }
    out
}

/// Splits a value on top-level commas.
pub fn comma_list(t: &[Tok]) -> Vec<&[Tok]> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, tok) in t.iter().enumerate() {
        match tok {
            Tok::Function(_) | Tok::LParen | Tok::LBracket => depth += 1,
            Tok::RParen | Tok::RBracket => depth -= 1,
            Tok::Comma if depth == 0 => {
                out.push(strip(&t[start..i]));
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(strip(&t[start..]));
    out
}

// ------------------------------------------------------------ lengths

/// A length that may still depend on the containing block: `px + pct% of base`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Len {
    Auto,
    None,
    Val(f32, f32),
    MinContent,
    MaxContent,
    FitContent,
}

impl Len {
    pub const ZERO: Len = Len::Val(0.0, 0.0);

    pub fn px(v: f32) -> Len {
        Len::Val(v, 0.0)
    }

    pub fn is_auto(&self) -> bool {
        matches!(self, Len::Auto)
    }

    pub fn is_definite(&self) -> bool {
        matches!(self, Len::Val(..))
    }

    pub fn has_pct(&self) -> bool {
        matches!(self, Len::Val(_, p) if *p != 0.0)
    }

    /// Resolves against `base` (the containing block size); None for auto/none/content.
    pub fn resolve(&self, base: f32) -> Option<f32> {
        match self {
            Len::Val(px, pct) => Some(*px + *pct * base),
            _ => None,
        }
    }

    pub fn resolve_or(&self, base: f32, dflt: f32) -> f32 {
        self.resolve(base).unwrap_or(dflt)
    }
}

/// Context for resolving relative units.
#[derive(Clone, Copy, Debug)]
pub struct Ctx {
    pub em: f32,
    pub rem: f32,
    pub vw: f32,
    pub vh: f32,
    /// Line height in px (for `lh`).
    pub lh: f32,
    /// The query container's width and height (`cq*` units, V10; the viewport's without one).
    pub cqw: f32,
    pub cqh: f32,
}

pub fn unit_px(v: f32, u: &str, c: &Ctx) -> Option<f32> {
    Some(match u {
        "px" => v,
        "em" => v * c.em,
        "rem" => v * c.rem,
        "ex" => v * c.em * 0.5,
        "ch" => v * c.em * 0.55,
        "rch" | "rex" => v * c.rem * 0.5,
        "cap" => v * c.em * 0.7,
        "ic" => v * c.em,
        "lh" => v * c.lh,
        "rlh" => v * c.rem * 1.2,
        "vw" | "svw" | "lvw" | "dvw" => v * c.vw / 100.0,
        "vh" | "svh" | "lvh" | "dvh" => v * c.vh / 100.0,
        "vmin" | "svmin" | "dvmin" | "lvmin" => v * fmin(c.vw, c.vh) / 100.0,
        "vmax" | "svmax" | "dvmax" | "lvmax" => v * fmax(c.vw, c.vh) / 100.0,
        "cqw" | "cqi" => v * c.cqw / 100.0,
        "cqh" | "cqb" => v * c.cqh / 100.0,
        "cqmin" => v * fmin(c.cqw, c.cqh) / 100.0,
        "cqmax" => v * fmax(c.cqw, c.cqh) / 100.0,
        "vi" => v * c.vw / 100.0,
        "vb" => v * c.vh / 100.0,
        "pt" => v * 4.0 / 3.0,
        "pc" => v * 16.0,
        "in" => v * 96.0,
        "cm" => v * 96.0 / 2.54,
        "mm" => v * 96.0 / 25.4,
        "q" => v * 96.0 / 101.6,
        "fr" => return None,
        _ => return None,
    })
}

/// Linear value px + pct (fraction of base) + plain number.
#[derive(Clone, Copy, Debug, Default)]
struct Lin {
    px: f32,
    pct: f32,
    num: f32,
    has_len: bool,
}

fn lin_add(a: Lin, b: Lin, sign: f32) -> Lin {
    Lin { px: a.px + sign * b.px, pct: a.pct + sign * b.pct, num: a.num + sign * b.num, has_len: a.has_len || b.has_len }
}

fn lin_scale(a: Lin, k: f32) -> Lin {
    Lin { px: a.px * k, pct: a.pct * k, num: a.num * k, has_len: a.has_len }
}

struct CalcP<'a> {
    t: &'a [Tok],
    i: usize,
    c: &'a Ctx,
    /// Used when min()/max() must compare values with percentages.
    base_guess: f32,
}

impl<'a> CalcP<'a> {
    fn ws(&mut self) {
        while matches!(self.t.get(self.i), Some(Tok::Ws)) {
            self.i += 1;
        }
    }

    fn sum(&mut self) -> Option<Lin> {
        let mut v = self.product()?;
        loop {
            self.ws();
            match self.t.get(self.i) {
                Some(Tok::Delim('+')) => {
                    self.i += 1;
                    let r = self.product()?;
                    v = lin_add(v, r, 1.0);
                }
                Some(Tok::Delim('-')) => {
                    self.i += 1;
                    let r = self.product()?;
                    v = lin_add(v, r, -1.0);
                }
                // "10px -5px" tokenizes the sign into the number
                Some(Tok::Dimension(x, _)) | Some(Tok::Number(x, _)) if *x < 0.0 => {
                    let r = self.product()?;
                    v = lin_add(v, r, 1.0);
                }
                _ => return Some(v),
            }
        }
    }

    fn product(&mut self) -> Option<Lin> {
        let mut v = self.atom()?;
        loop {
            self.ws();
            match self.t.get(self.i) {
                Some(Tok::Delim('*')) => {
                    self.i += 1;
                    let r = self.atom()?;
                    v = if !r.has_len && r.pct == 0.0 {
                        lin_scale(v, r.num)
                    } else if !v.has_len && v.pct == 0.0 {
                        lin_scale(r, v.num)
                    } else {
                        return None;
                    };
                }
                Some(Tok::Delim('/')) => {
                    self.i += 1;
                    let r = self.atom()?;
                    if r.has_len || r.num == 0.0 {
                        return None;
                    }
                    v = lin_scale(v, 1.0 / r.num);
                }
                _ => return Some(v),
            }
        }
    }

    fn list(&mut self) -> Option<Vec<Lin>> {
        let mut out = Vec::new();
        loop {
            out.push(self.sum()?);
            self.ws();
            match self.t.get(self.i) {
                Some(Tok::Comma) => self.i += 1,
                Some(Tok::RParen) => {
                    self.i += 1;
                    return Some(out);
                }
                _ => return None,
            }
        }
    }

    fn eval_px(&self, l: &Lin) -> f32 {
        l.px + l.pct * self.base_guess + l.num
    }

    fn atom(&mut self) -> Option<Lin> {
        self.ws();
        let t = self.t.get(self.i)?.clone();
        self.i += 1;
        Some(match t {
            Tok::Number(v, _) => Lin { num: v, ..Default::default() },
            Tok::Percentage(p) => Lin { pct: p / 100.0, has_len: true, ..Default::default() },
            Tok::Dimension(v, u) => Lin { px: unit_px(v, &u, self.c)?, has_len: true, ..Default::default() },
            Tok::Ident(n) => {
                let v = match n.to_ascii_lowercase().as_str() {
                    "pi" => core::f32::consts::PI,
                    "e" => core::f32::consts::E,
                    "infinity" => 1e30,
                    "-infinity" => -1e30,
                    _ => return None,
                };
                Lin { num: v, ..Default::default() }
            }
            Tok::LParen => {
                let v = self.sum()?;
                self.ws();
                if !matches!(self.t.get(self.i), Some(Tok::RParen)) {
                    return None;
                }
                self.i += 1;
                v
            }
            Tok::Function(f) => match f.as_str() {
                "calc" | "-webkit-calc" | "-moz-calc" => {
                    let v = self.sum()?;
                    self.ws();
                    if !matches!(self.t.get(self.i), Some(Tok::RParen)) {
                        return None;
                    }
                    self.i += 1;
                    v
                }
                "min" | "max" => {
                    let l = self.list()?;
                    let mut best = l[0];
                    for x in &l[1..] {
                        let (a, b) = (self.eval_px(&best), self.eval_px(x));
                        if (f == "min" && b < a) || (f == "max" && b > a) {
                            best = *x;
                        }
                    }
                    best
                }
                "clamp" => {
                    let l = self.list()?;
                    if l.len() != 3 {
                        return None;
                    }
                    let (lo, v, hi) = (self.eval_px(&l[0]), self.eval_px(&l[1]), self.eval_px(&l[2]));
                    if v < lo {
                        l[0]
                    } else if v > hi {
                        l[2]
                    } else {
                        l[1]
                    }
                }
                "abs" => {
                    let l = self.list()?;
                    let v = l[0];
                    if self.eval_px(&v) < 0.0 {
                        lin_scale(v, -1.0)
                    } else {
                        v
                    }
                }
                "round" => {
                    let l = self.list()?;
                    *l.last()?
                }
                _ => return None,
            },
            _ => return None,
        })
    }
}

/// Parses a length-percentage (with calc & friends). `allow_number` accepts a
/// bare number as px (quirks / unitless zero).
pub fn parse_len(t: &[Tok], c: &Ctx, allow_negative: bool) -> Option<Len> {
    let t = strip(t);
    if t.len() == 1 {
        let l = match &t[0] {
            Tok::Ident(n) => {
                return match n.to_ascii_lowercase().as_str() {
                    "auto" => Some(Len::Auto),
                    "none" => Some(Len::None),
                    "min-content" | "-webkit-min-content" | "-moz-min-content" => Some(Len::MinContent),
                    "max-content" | "-webkit-max-content" | "-moz-max-content" => Some(Len::MaxContent),
                    "fit-content" | "-webkit-fit-content" | "-moz-fit-content" | "stretch" | "-webkit-fill-available" | "-moz-available" => {
                        Some(Len::FitContent)
                    }
                    _ => None,
                };
            }
            Tok::Number(v, _) if *v == 0.0 => Len::ZERO,
            Tok::Percentage(p) => Len::Val(0.0, *p / 100.0),
            Tok::Dimension(v, u) => Len::Val(unit_px(*v, u, c)?, 0.0),
            _ => return None,
        };
        if !allow_negative {
            if let Len::Val(px, pct) = l {
                if px < 0.0 || pct < 0.0 {
                    return None;
                }
            }
        }
        return Some(l);
    }
    if let Some(Tok::Function(f)) = t.first() {
        if matches!(f.as_str(), "calc" | "-webkit-calc" | "min" | "max" | "clamp" | "-moz-calc") {
            let mut p = CalcP { t, i: 0, c, base_guess: c.vw };
            let v = p.atom()?;
            if p.i < t.len() && !strip(&t[p.i..]).is_empty() {
                return None;
            }
            if !v.has_len && v.num != 0.0 {
                return None;
            }
            return Some(Len::Val(v.px + v.num, v.pct));
        }
        if f == "fit-content" {
            return Some(Len::FitContent);
        }
    }
    None
}

/// A plain number (with calc support).
pub fn parse_number(t: &[Tok]) -> Option<f32> {
    let t = strip(t);
    match t {
        [Tok::Number(v, _)] => Some(*v),
        [Tok::Function(f), ..] if f == "calc" => {
            let c = Ctx { em: 16.0, rem: 16.0, vw: 0.0, vh: 0.0, lh: 19.2, cqw: 0.0, cqh: 0.0 };
            let mut p = CalcP { t, i: 0, c: &c, base_guess: 0.0 };
            let v = p.atom()?;
            if v.has_len {
                None
            } else {
                Some(v.num)
            }
        }
        _ => None,
    }
}

/// The value as a lowercase keyword; borrows when it is lowercase already (almost always).
pub fn ident_lower(t: &[Tok]) -> Option<Cow<'_, str>> {
    match strip(t) {
        [Tok::Ident(s)] => Some(lower_cow(s)),
        _ => None,
    }
}

pub fn lower_cow(s: &str) -> Cow<'_, str> {
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::tokenizer::tokenize;

    const C: Ctx = Ctx { em: 20.0, rem: 16.0, vw: 1000.0, vh: 800.0, lh: 24.0, cqw: 1000.0, cqh: 800.0 };

    #[test]
    fn colors() {
        let c = |s: &str| parse_color(&tokenize(s), Color::BLACK);
        assert_eq!(c("red"), Some(Color::rgb(255, 0, 0)));
        assert_eq!(c("#0f0"), Some(Color::rgb(0, 255, 0)));
        assert_eq!(c("#11223380").unwrap().a, 0x80);
        assert_eq!(c("rgb(1, 2, 3)"), Some(Color::rgb(1, 2, 3)));
        assert_eq!(c("rgb(1 2 3 / 50%)").unwrap().a, 128);
        assert_eq!(c("rgba(0,0,0,.5)").unwrap().a, 128);
        assert_eq!(c("hsl(120, 100%, 50%)"), Some(Color::rgb(0, 255, 0)));
        assert_eq!(c("transparent"), Some(Color::TRANSPARENT));
        assert_eq!(c("nonsense"), None);
    }

    #[test]
    fn modern_color_spaces() {
        let c = |s: &str| parse_color(&tokenize(s), Color::BLACK).unwrap();
        let near = |a: Color, r: u8, g: u8, b: u8| (a.r as i32 - r as i32).abs() <= 2 && (a.g as i32 - g as i32).abs() <= 2 && (a.b as i32 - b as i32).abs() <= 2;
        // Tailwind v4 palette entries and their sRGB values
        assert!(near(c("oklch(58.5% .233 277.117)"), 0x61, 0x5f, 0xff), "indigo-500 {:?}", c("oklch(58.5% .233 277.117)"));
        assert!(near(c("oklch(13% .028 261.692)"), 3, 7, 18), "gray-950 {:?}", c("oklch(13% .028 261.692)"));
        assert!(near(c("oklch(29.1% .149 302.717)"), 0x3c, 0x03, 0x66), "purple-950 {:?}", c("oklch(29.1% .149 302.717)"));
        assert!(near(c("oklch(100% 0 0)"), 255, 255, 255));
        assert_eq!(c("oklch(50% 0.1 20 / 25%)").a, 64);
        assert!(near(c("oklab(0.628 0.225 0.126)"), 255, 0, 0), "red via oklab {:?}", c("oklab(0.628 0.225 0.126)"));
        assert!(near(c("lab(54.29 80.81 69.89)"), 255, 0, 0), "red via lab {:?}", c("lab(54.29 80.81 69.89)"));
        assert!(near(c("lch(87.82 113.34 134.39)"), 0, 255, 0), "lime via lch {:?}", c("lch(87.82 113.34 134.39)"));
        assert!(near(c("color(srgb 0.5 0.25 1)"), 128, 64, 255));
        assert!(near(c("color(srgb-linear 1 0 0)"), 255, 0, 0));
        assert!(near(c("hwb(120 20% 20%)"), 51, 204, 51), "hwb {:?}", c("hwb(120 20% 20%)"));
        // mixing with transparent keeps the colour, scales the alpha
        let m = c("color-mix(in oklab, oklch(58.5% .233 277.117) 25%, transparent)");
        assert!(near(m, 0x61, 0x5f, 0xff) && m.a == 64, "mix {:?}", m);
    }

    #[test]
    fn lengths() {
        let l = |s: &str| parse_len(&tokenize(s), &C, true);
        assert_eq!(l("10px"), Some(Len::Val(10.0, 0.0)));
        assert_eq!(l("2em"), Some(Len::Val(40.0, 0.0)));
        assert_eq!(l("50%"), Some(Len::Val(0.0, 0.5)));
        assert_eq!(l("calc(100% - 20px)"), Some(Len::Val(-20.0, 1.0)));
        assert_eq!(l("calc(2 * (1rem + 4px))"), Some(Len::Val(40.0, 0.0)));
        assert_eq!(l("min(100px, 50vw)"), Some(Len::Val(100.0, 0.0)));
        assert_eq!(l("clamp(1rem, 10vw, 3rem)"), Some(Len::Val(48.0, 0.0)));
        assert_eq!(l("auto"), Some(Len::Auto));
        assert_eq!(l("0"), Some(Len::ZERO));
        assert_eq!(l("12"), None);
    }
}
