//! A display list for a denser screen: the same page, every length `k` times as long.
//!
//! Layout, hit testing, scrolling and selection stay in CSS pixels. Only what is painted is
//! scaled, so text and corners are drawn at the screen's own resolution.

use super::paint::{BgMode, ClipPaint, FilterPaint, GradGeom, GradSpec, Item, LayerPaint, MaskPaint, UOFF_AUTO};
use super::{DisplayList, LayoutResult};
use alloc::sync::Arc;
use alloc::vec::Vec;

type Area = (i32, i32, i32, i32);

fn area(r: Area, k: i32) -> Area {
    (r.0 * k, r.1 * k, r.2 * k, r.3 * k)
}

fn radii(r: &[(i32, i32); 4], k: i32) -> [(i32, i32); 4] {
    r.map(|(a, b)| (a * k, b * k))
}

/// Signatures name cached pictures: the same thing at another scale is another picture.
fn sig(s: u64, k: i32) -> u64 {
    (s ^ k as u64).wrapping_mul(0x100_0000_01b3)
}

fn px(v: u16, k: i32) -> u16 {
    (v as i32 * k).min(u16::MAX as i32) as u16
}

fn short(v: i16, k: i32) -> i16 {
    (v as i32 * k).clamp(i16::MIN as i32, i16::MAX as i32) as i16
}

fn byte(v: u8, k: i32) -> u8 {
    (v as i32 * k).min(255) as u8
}

/// The top of a text run is its baseline less 4/5 of its size, rounded down. Scale the baseline:
/// scaling the rounded top would move the text.
fn text_top(y: i32, size: u16, k: i32) -> i32 {
    let up = |s: u16| s as i32 * 4 / 5;
    (y + up(size)) * k - up(px(size, k))
}

fn mode(m: BgMode, k: i32) -> BgMode {
    match m {
        BgMode::Size(w, h) => BgMode::Size(w * k, h * k),
        m => m,
    }
}

fn gradient(g: &GradSpec, k: i32) -> Arc<GradSpec> {
    let f = k as f32;
    let mut g = g.clone();
    g.geom = match g.geom {
        GradGeom::Linear { x0, y0, ux, uy } => GradGeom::Linear { x0: x0 * f, y0: y0 * f, ux: ux / f, uy: uy / f },
        GradGeom::Radial { cx, cy, irx, iry } => GradGeom::Radial { cx: cx * f, cy: cy * f, irx: irx / f, iry: iry / f },
        GradGeom::Conic { cx, cy, from } => GradGeom::Conic { cx: cx * f, cy: cy * f, from },
    };
    g.sig = sig(g.sig, k);
    Arc::new(g)
}

fn mask(m: &MaskPaint, k: i32) -> Arc<MaskPaint> {
    let mut m = m.clone();
    for l in &mut m.layers {
        l.spec = l.spec.as_ref().map(|s| gradient(s, k));
        l.area = area(l.area, k);
        l.clip = l.clip.map(|c| area(c, k));
        l.mode = mode(l.mode, k);
        l.px *= k;
        l.py *= k;
        l.shape = l.shape.as_ref().map(|r| radii(r, k));
    }
    m.sig = sig(m.sig, k);
    Arc::new(m)
}

fn layer(l: &LayerPaint, k: i32) -> Arc<LayerPaint> {
    let mut l = l.clone();
    let filters = |v: &mut Vec<FilterPaint>| {
        for f in v {
            match f {
                FilterPaint::Blur(s) => *s *= k,
                FilterPaint::Shadow(x, y, s, _) => {
                    *x *= k;
                    *y *= k;
                    *s *= k;
                }
                FilterPaint::Color(_) => {}
            }
        }
    };
    l.src = area(l.src, k);
    filters(&mut l.filters);
    filters(&mut l.backdrop);
    l.backdrop_box = area(l.backdrop_box, k);
    l.backdrop_radii = radii(&l.backdrop_radii, k);
    if let Some((a, b)) = &mut l.matrix {
        // only the translation is a length
        for m in [a, b] {
            m[4] *= k as i64;
            m[5] *= k as i64;
        }
    }
    match &mut l.clip {
        Some(ClipPaint::RRect(r, c)) => {
            *r = area(*r, k);
            *c = radii(c, k);
        }
        Some(ClipPaint::Poly(points, _)) => {
            for p in points {
                *p = (p.0 * k, p.1 * k);
            }
        }
        None => {}
    }
    l.spread = area(l.spread, k);
    l.sig = sig(l.sig, k);
    l.rest = sig(l.rest, k);
    Arc::new(l)
}

fn scaled(item: &Item, k: i32) -> Item {
    let mut item = item.clone();
    match &mut item {
        Item::PopClip | Item::MaskEnd | Item::LayerEnd | Item::PinStart | Item::PinEnd => return item,
        Item::Rect { x, y, w, h, .. }
        | Item::Gradient { x, y, w, h, .. }
        | Item::Grad { x, y, w, h, .. }
        | Item::Shadow { x, y, w, h, .. }
        | Item::Border { x, y, w, h, .. }
        | Item::Image { x, y, w, h, .. }
        | Item::BgImage { x, y, w, h, .. }
        | Item::Widget { x, y, w, h, .. }
        | Item::PushClip { x, y, w, h }
        | Item::MaskStart { x, y, w, h, .. }
        | Item::LayerStart { x, y, w, h, .. } => {
            for v in [x, y, w, h] {
                *v *= k;
            }
        }
        Item::Text { x, y, w, px, .. } | Item::TextShadow { x, y, w, px, .. } => {
            *x *= k;
            *y = text_top(*y, *px, k);
            *w *= k;
        }
        Item::Bullet { x, y, size, .. } => {
            for v in [x, y, size] {
                *v *= k;
            }
        }
    }
    match &mut item {
        Item::Rect { radius, .. } | Item::Gradient { radius, .. } | Item::Image { radius, .. } => *radius *= k,
        Item::Grad { spec, radius, .. } => {
            *spec = gradient(spec, k);
            *radius *= k;
        }
        Item::Shadow { radius, blur, hx, hy, hw, hh, hr, .. } => {
            for v in [radius, blur, hx, hy, hw, hh, hr] {
                *v *= k;
            }
        }
        Item::TextShadow { px: size, blur, spacing, sub, size4, .. } => {
            *size = px(*size, k);
            *size4 = px(*size4, k);
            *blur *= k;
            *spacing = short(*spacing, k);
            *sub = byte(*sub, k);
        }
        Item::Border { widths, radius, radii: corners, .. } => {
            for w in widths {
                *w *= k;
            }
            *radius *= k;
            *corners = corners.as_ref().map(|r| Arc::new(radii(r, k)));
        }
        Item::Text { px: size, fx, .. } => {
            *size = px(*size, k);
            fx.size4 = px(fx.size4, k);
            fx.spacing = short(fx.spacing, k);
            fx.sub = byte(fx.sub, k);
            fx.deco_thick = byte(fx.deco_thick, k);
            fx.asc = byte(fx.asc, k);
            if fx.uoff != UOFF_AUTO {
                fx.uoff = (fx.uoff as i32 * k).clamp(-127, 127) as i8;
            }
        }
        Item::BgImage { mode: m, px, py, .. } => {
            *m = mode(*m, k);
            *px *= k;
            *py *= k;
        }
        Item::Widget { px: size, look, .. } => {
            let mut l = (**look).clone();
            *size = px(*size, k);
            l.scale = k as u8;
            l.size4 = px(l.size4, k);
            l.base = short(l.base, k);
            l.frame = l.frame.map(|v| short(v, k));
            if let Some(b) = &mut l.button {
                b.rect = (short(b.rect.0, k), short(b.rect.1, k), short(b.rect.2, k), short(b.rect.3, k));
                for v in [&mut b.text_x, &mut b.base, &mut b.border_w, &mut b.radius, &mut b.gap] {
                    *v = short(*v, k);
                }
                b.size4 = px(b.size4, k);
                b.px = px(b.px, k);
            }
            *look = Arc::new(l);
        }
        Item::MaskStart { mask: m, .. } => *m = mask(m, k),
        Item::LayerStart { layer: l, .. } => *l = layer(l, k),
        _ => {}
    }
    item
}

/// What `render_page` needs to paint `lr` at `k` device pixels per CSS pixel. It has no boxes or hit areas.
pub fn for_paint(lr: &LayoutResult, k: i32) -> LayoutResult {
    let all = |items: &[Item]| items.iter().map(|i| scaled(i, k)).collect();
    let list = DisplayList { items: all(&lr.list.items), fixed: all(&lr.list.fixed), pins: lr.list.pins, ..Default::default() };
    LayoutResult { boxes: Vec::new(), root: 0, width: lr.width * k as f32, height: lr.height * k as f32, list, rects: Vec::new(), canvas_bg: lr.canvas_bg, doc_gen: lr.doc_gen, measure_gen: lr.measure_gen }
}
