//! Layers (web-render V5): what is painted between `Item::LayerStart` and its `LayerEnd` is put down as one
//! picture - group opacity, filters, blending, transforms, clip-paths, backdrop filters. Whole numbers per pixel,
//! everything from page coordinates: the same pixels painted whole or in pieces.

use super::*;
use crate::layout::paint::{blur_factor, filter_need, ClipPaint, FilterPaint, LayerPaint};
use core::sync::atomic::{AtomicU32, Ordering};

/// The canvas colour of the page being painted (0x00RRGGBB): a backdrop filter starts from it.
pub(super) static CANVAS: AtomicU32 = AtomicU32::new(0x00ff_ffff);

/// > 0 while the backdrop of a box is painted: a backdrop filter inside it is not done again. One per core (S5:
/// bands of one paint run on several cores at once).
#[allow(clippy::declare_interior_mutable_const)]
const DEPTH0: AtomicU32 = AtomicU32::new(0);
static BACKDROP_DEPTH: [AtomicU32; 16] = [DEPTH0; 16];

fn depth() -> &'static AtomicU32 {
    &BACKDROP_DEPTH[super::core_id() & 15]
}

/// No backdrop filters while `on` (the kernel's cached fixed layer, painted without the page under it).
pub(super) fn without_backdrops(on: bool) {
    if on {
        depth().fetch_add(1, Ordering::Relaxed);
    } else {
        depth().fetch_sub(1, Ordering::Relaxed);
    }
}

/// Pictures of layers kept between paints (V5): a blurred glow, a turned card is made once and copied while its
/// items stay the same (whatever band or frame is painted). Key = the layer and its items' signatures.
struct Kept {
    key: u64,
    /// the picture's area (page) and size
    at: (i32, i32),
    w: usize,
    h: usize,
    /// (shared: a paint copies it out of the cache's lock and puts it down after, S5)
    img: alloc::sync::Arc<Vec<u8>>,
    used: u32,
}

struct KeptCache {
    kept: Vec<Kept>,
    bytes: usize,
    tick: u32,
    max: usize,
    hits: u32,
    made: u32,
    /// pictures a band on another core is making now (S5): the other bands make only their own part meanwhile
    making: Vec<u64>,
}

struct CacheLock {
    busy: core::sync::atomic::AtomicBool,
    c: core::cell::UnsafeCell<KeptCache>,
}

// (a spin lock: pages are painted on core 0, bands of one paint may run on other cores later - S5)
unsafe impl Sync for CacheLock {}

static KEPT: CacheLock = CacheLock { busy: core::sync::atomic::AtomicBool::new(false), c: core::cell::UnsafeCell::new(KeptCache { kept: Vec::new(), bytes: 0, tick: 0, max: 24 << 20, hits: 0, made: 0, making: Vec::new() }) };

fn kept<R>(f: impl FnOnce(&mut KeptCache) -> R) -> R {
    while KEPT.busy.compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        core::hint::spin_loop();
    }
    let r = f(unsafe { &mut *KEPT.c.get() });
    KEPT.busy.store(false, Ordering::Release);
    r
}

/// How many bytes of layer pictures may be kept (0 = none; the kernel sets 8 MB in low-memory mode).
pub fn set_kept_max(bytes: usize) {
    kept(|c| {
        c.max = bytes;
        trim(c, 0);
    });
}

/// Drops kept layer pictures to free `need` bytes (or all with `usize::MAX`); returns the bytes freed.
pub fn release_kept(need: usize) -> usize {
    kept(|c| {
        let before = c.bytes;
        let keep = if need == usize::MAX { 0 } else { c.bytes.saturating_sub(need) };
        while c.bytes > keep && !c.kept.is_empty() {
            drop_oldest(c);
        }
        before - c.bytes
    })
}

/// (pictures kept, bytes, paints that took one, pictures made) since the last call.
pub fn kept_stats() -> (usize, usize, u32, u32) {
    kept(|c| {
        let r = (c.kept.len(), c.bytes, c.hits, c.made);
        c.hits = 0;
        c.made = 0;
        r
    })
}

fn drop_oldest(c: &mut KeptCache) {
    if let Some(i) = (0..c.kept.len()).min_by_key(|&i| c.kept[i].used) {
        let k = c.kept.swap_remove(i);
        c.bytes -= k.img.len();
    }
}

fn trim(c: &mut KeptCache, room: usize) {
    while c.bytes + room > c.max && !c.kept.is_empty() {
        drop_oldest(c);
    }
}

/// The key of a layer's picture: the layer, where it lies, and every item in it. None = not kept (it shows a
/// picture or a form field: those change without the items changing).
fn kept_key(inner: &[Item], layer: &LayerPaint, dest: (i32, i32, i32, i32), ui: &UiState) -> Option<u64> {
    if layer.live {
        return None;
    }
    if inner.iter().any(|it| matches!(it, Item::Image { .. } | Item::BgImage { .. } | Item::Widget { .. } | Item::PinStart)) {
        return None;
    }
    if inner.iter().any(|it| matches!(it, Item::MaskStart { mask, .. } if mask.layers.iter().any(|l| l.url.is_some()))) {
        return None;
    }
    let mut sigs: Vec<(u64, (i32, i32, i32, i32))> = Vec::new();
    sigs_impl(inner, ui, 0, &|_, _| 0, &mut sigs);
    let mut h = 0xcbf2_9ce4_8422_2325u64 ^ layer.sig;
    let mut mix = |v: u64| h = (h ^ v).wrapping_mul(0x100_0000_01b3);
    for v in [dest.0, dest.1, dest.2, dest.3, layer.src.0, layer.src.1, layer.src.2, layer.src.3] {
        mix(v as u32 as u64);
    }
    mix(inner.len() as u64);
    for (s, r) in &sigs {
        mix(*s);
        mix((r.0 as u32 as u64) << 32 | r.1 as u32 as u64);
    }
    Some(h)
}

/// The biggest picture a layer gets (pixels); a bigger one paints its items without effects.
static MAX_LAYER_PX: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(4 << 20);

fn max_layer_px() -> usize {
    MAX_LAYER_PX.load(Ordering::Relaxed)
}

/// A host that paints at more than one device pixel per CSS pixel needs bigger pictures for the same page.
pub fn set_layer_max(pixels: usize) {
    MAX_LAYER_PX.store(pixels, Ordering::Relaxed);
}

/// The page painted under a list of fixed items (a backdrop filter of a fixed box sees it): its items and offsets.
#[derive(Clone, Copy)]
pub(super) struct Under<'a> {
    pub items: &'a [Item],
    pub ox: i32,
    pub oy: i32,
}

/// The index of the `LayerEnd` that closes the layer whose items start at `from` (`items.len()`: none).
pub(super) fn layer_end(items: &[Item], from: usize) -> usize {
    let mut depth = 1usize;
    for (k, it) in items.iter().enumerate().skip(from) {
        match it {
            Item::LayerStart { .. } => depth += 1,
            Item::LayerEnd => {
                depth -= 1;
                if depth == 0 {
                    return k;
                }
            }
            _ => {}
        }
    }
    items.len()
}

/// x / 255 for x <= 65535 + 255 (rounded).
#[inline(always)]
fn div255(x: u32) -> u32 {
    (x + 128 + ((x + 128) >> 8)) >> 8
}

fn try_vec(n: usize, v: u8) -> Option<Vec<u8>> {
    let mut b: Vec<u8> = Vec::new();
    b.try_reserve_exact(n).ok()?;
    b.resize(n, v);
    Some(b)
}

// ------------------------------------------------------------------ coverage of a clip-path

/// Coverage (0..=255) of a clip-path for pixels x0..x1 of row `py` (page coordinates).
pub(super) fn clip_row(c: &ClipPaint, py: i32, x0: i32, x1: i32, out: &mut [u8]) {
    match c {
        ClipPaint::RRect(r, rad) => {
            let rad = fit_radii(*rad, r.2, r.3);
            rrect_row(py, x0, x1, *r, &rad, out);
        }
        ClipPaint::Poly(pts, eo) => poly_row(pts, *eo, py, x0, x1, out),
    }
}

/// Coverage of a polygon (points in 1/16 px) for pixels x0..x1 of row `py`: four sub-rows, each crossed exactly.
fn poly_row(pts: &[(i32, i32)], evenodd: bool, py: i32, x0: i32, x1: i32, out: &mut [u8]) {
    let n = (x1 - x0).max(0) as usize;
    let out = &mut out[..n];
    out.fill(0);
    if pts.len() < 3 || n == 0 {
        return;
    }
    let mut acc: Vec<u16> = alloc::vec![0; n];
    let mut xs: Vec<(i64, i32)> = Vec::new();
    for k in 0..4 {
        // the sub-row's middle, 1/16 px
        let ys = py as i64 * 16 + 2 + 4 * k as i64;
        xs.clear();
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let (ay, by) = (a.1 as i64, b.1 as i64);
            if ay == by {
                continue;
            }
            let (lo, hi, dir) = if ay < by { (ay, by, 1) } else { (by, ay, -1) };
            if ys < lo || ys >= hi {
                continue;
            }
            let x = a.0 as i64 + (ys - ay) * (b.0 as i64 - a.0 as i64) / (by - ay);
            xs.push((x, dir));
        }
        if xs.len() < 2 {
            continue;
        }
        xs.sort_by(|p, q| p.0.cmp(&q.0));
        let mut wind = 0;
        for j in 0..xs.len() - 1 {
            wind += xs[j].1;
            let inside = if evenodd { (j % 2) == 0 } else { wind != 0 };
            if !inside {
                continue;
            }
            // the span xs[j] .. xs[j + 1] (1/16 px) onto the pixels
            let (sa, sb) = (xs[j].0, xs[j + 1].0);
            let pa = (sa.div_euclid(16)).max(x0 as i64);
            let pb = ((sb + 15).div_euclid(16)).min(x1 as i64);
            let mut p = pa;
            while p < pb {
                let l = (p * 16).max(sa);
                let r = (p * 16 + 16).min(sb);
                if r > l {
                    acc[(p - x0 as i64) as usize] += (r - l) as u16;
                }
                p += 1;
            }
        }
    }
    for (o, a) in out.iter_mut().zip(acc.iter()) {
        *o = ((*a as u32).min(64) * 255 / 64) as u8;
    }
}

// ------------------------------------------------------------------ filters on a picture

/// Box blur of one line of `n` premultiplied BGRA pixels: `out[i]` = mean of `src[i - lo ..= i - lo + size - 1]`
/// (outside = transparent).
fn box_line(src: &[u8], out: &mut [u8], n: usize, size: usize, lo: usize) {
    if size <= 1 || n == 0 {
        out[..n * 4].copy_from_slice(&src[..n * 4]);
        return;
    }
    let inv = ((1u64 << 32) + size as u64 / 2) / size as u64;
    let mut sum = [0u32; 4];
    let first = size.saturating_sub(lo).min(n);
    for j in 0..first {
        for c in 0..4 {
            sum[c] += src[j * 4 + c] as u32;
        }
    }
    for i in 0..n {
        for c in 0..4 {
            out[i * 4 + c] = ((sum[c] as u64 * inv) >> 32).min(255) as u8;
        }
        if i >= lo {
            let r = i - lo;
            for c in 0..4 {
                sum[c] -= src[r * 4 + c] as u32;
            }
        }
        let a = i + size - lo;
        if a < n {
            for c in 0..4 {
                sum[c] += src[a * 4 + c] as u32;
            }
        }
    }
}

/// Three box blurs each way: a Gaussian of standard deviation `s16` / 16 px (Filter Effects 1, `feGaussianBlur`).
fn box3(img: &mut [u8], w: usize, h: usize, s16: i32) {
    let d = ((s16 as i64 * 1880 / 1000 + 8) / 16) as usize;
    if d == 0 || w == 0 || h == 0 {
        return;
    }
    let passes: [(usize, usize); 3] = if d % 2 == 1 { [(d, d / 2), (d, d / 2), (d, d / 2)] } else { [(d, d / 2), (d, d / 2 - 1), (d + 1, d / 2)] };
    // rows, then columns; a big picture in jobs on all cores (S5): each job its own rows / columns and lines
    let len = img.len();
    let sh = super::Shared::new(img);
    let n = blur_jobs(w * h, h);
    super::run_jobs(n, &|j| {
        let (y0, y1) = super::split_range(0, h as i32, n, j);
        let img = unsafe { sh.whole() };
        let (mut a, mut b) = (alloc::vec![0u8; w * 4], alloc::vec![0u8; w * 4]);
        for y in y0 as usize..y1 as usize {
            a.copy_from_slice(&img[y * w * 4..(y + 1) * w * 4]);
            for &(size, lo) in &passes {
                box_line(&a, &mut b, w, size, lo);
                core::mem::swap(&mut a, &mut b);
            }
            img[y * w * 4..(y + 1) * w * 4].copy_from_slice(&a);
        }
    });
    let n = blur_jobs(w * h, w);
    super::run_jobs(n, &|j| {
        let (x0, x1) = super::split_range(0, w as i32, n, j);
        let img = unsafe { sh.whole() };
        debug_assert_eq!(img.len(), len);
        let (mut a, mut b) = (alloc::vec![0u8; h * 4], alloc::vec![0u8; h * 4]);
        for x in x0 as usize..x1 as usize {
            for y in 0..h {
                a[y * 4..y * 4 + 4].copy_from_slice(&img[(y * w + x) * 4..(y * w + x) * 4 + 4]);
            }
            for &(size, lo) in &passes {
                box_line(&a, &mut b, h, size, lo);
                core::mem::swap(&mut a, &mut b);
            }
            for y in 0..h {
                img[(y * w + x) * 4..(y * w + x) * 4 + 4].copy_from_slice(&a[y * 4..y * 4 + 4]);
            }
        }
    });
}

/// How many jobs a blur of `px` pixels over `lines` rows or columns gets (S5): 1 for a small one.
fn blur_jobs(px: usize, lines: usize) -> usize {
    let c = super::cores();
    if c <= 1 || px < 64 * 1024 {
        1
    } else {
        (c * 2).min(lines / 8).max(1)
    }
}

/// Bilinear sample of a BGRA picture at (u, v) in 16.16 (integer = a pixel's middle); outside = transparent.
#[inline]
fn sample(img: &[u8], w: usize, h: usize, u: i64, v: i64) -> [u32; 4] {
    let (x0, y0) = (u >> 16, v >> 16);
    let (fx, fy) = (((u >> 8) & 0xff) as u32, ((v >> 8) & 0xff) as u32);
    let px = |x: i64, y: i64| -> [u32; 4] {
        if x < 0 || y < 0 || x >= w as i64 || y >= h as i64 {
            return [0; 4];
        }
        let o = (y as usize * w + x as usize) * 4;
        [img[o] as u32, img[o + 1] as u32, img[o + 2] as u32, img[o + 3] as u32]
    };
    let (p00, p10, p01, p11) = (px(x0, y0), px(x0 + 1, y0), px(x0, y0 + 1), px(x0 + 1, y0 + 1));
    let mut out = [0u32; 4];
    for c in 0..4 {
        let top = p00[c] * (256 - fx) + p10[c] * fx;
        let bot = p01[c] * (256 - fx) + p11[c] * fx;
        out[c] = (top * (256 - fy) + bot * fy + 32768) >> 16;
    }
    out
}

/// A Gaussian blur of a premultiplied BGRA picture. Big blurs (8 px and more) are worked out on a picture 2-8
/// times smaller and stretched back (as Chrome does).
fn blur_rgba(img: &mut [u8], w: usize, h: usize, s16: i32) {
    let f = blur_factor(s16) as usize;
    if f == 1 {
        box3(img, w, h, s16);
        return;
    }
    // the shrinking and the stretching blur too (about f^2 / 4 px^2): the small blur is that much less
    let sf = s16 as i64 * s16 as i64 - (16 * 16 * f as i64 * f as i64) / 4;
    let small_s16 = (isqrt64(sf.max(0) as u64) as i64 / f as i64) as i32;
    let (sw, sh) = ((w + f - 1) / f, (h + f - 1) / f);
    let mut small = alloc::vec![0u8; sw * sh * 4];
    // (big pictures in jobs on all cores, S5: each job its own rows)
    {
        let img: &[u8] = img;
        let out = super::Shared::new(&mut small);
        let n = blur_jobs(w * h, sh);
        super::run_jobs(n, &|j| {
            let (r0, r1) = super::split_range(0, sh as i32, n, j);
            let small = unsafe { out.whole() };
            for sy in r0 as usize..r1 as usize {
                for sx in 0..sw {
                    let mut sum = [0u32; 4];
                    for y in sy * f..((sy + 1) * f).min(h) {
                        for x in sx * f..((sx + 1) * f).min(w) {
                            let o = (y * w + x) * 4;
                            for c in 0..4 {
                                sum[c] += img[o + c] as u32;
                            }
                        }
                    }
                    // a block cut by the edge counts the missing part as transparent
                    let n = (f * f) as u32;
                    let o = (sy * sw + sx) * 4;
                    for c in 0..4 {
                        small[o + c] = ((sum[c] + n / 2) / n) as u8;
                    }
                }
            }
        });
    }
    box3(&mut small, sw, sh, small_s16);
    let small: &[u8] = &small;
    let out = super::Shared::new(img);
    let n = blur_jobs(w * h, h);
    super::run_jobs(n, &|j| {
        let (r0, r1) = super::split_range(0, h as i32, n, j);
        let img = unsafe { out.whole() };
        for y in r0 as usize..r1 as usize {
            expand_blur_row(&mut img[y * w * 4..(y + 1) * w * 4], small, sw, sh, y, f);
        }
    });
}

// Bilinear expansion at pixel centres. Each pair of source columns
// covers f output pixels. Reuse the vertical sums, rounding only once.
// f is 2, 4 or 8, so these weights are exact in the sampler's 8.8 grid.
fn expand_blur_row(out: &mut [u8], src: &[u8], w: usize, h: usize, y: usize, f: usize) {
    let den = (2 * f) as u32;
    let shift = 2 * den.trailing_zeros();
    let v = y + f / 2;
    let bottom = v / f;
    let fy = (2 * (v % f) + 1) as u32;
    let column = |x: usize| {
        let mut sum = [0u32; 4];
        if x < w {
            let off = (bottom * w + x) * 4;
            if bottom > 0 {
                for c in 0..4 {
                    sum[c] = src[off - w * 4 + c] as u32 * (den - fy);
                }
            }
            if bottom < h {
                for c in 0..4 {
                    sum[c] += src[off + c] as u32 * fy;
                }
            }
        }
        sum
    };
    let mut left = [0; 4];
    let mut pixels = out.chunks_exact_mut(4);
    for x in 0..=w {
        let right = column(x);
        for i in (if x == 0 { f / 2 } else { 0 })..f {
            let Some(dst) = pixels.next() else { return };
            let fx = (2 * i + 1) as u32;
            let value = |c: usize| ((left[c] * (den - fx) + right[c] * fx + den * den / 2) >> shift) as u8;
            let a = value(3);
            dst.copy_from_slice(&[value(0).min(a), value(1).min(a), value(2).min(a), a]);
        }
        left = right;
    }
}

#[test]
fn blur_expansion_matches_sampler() {
    for f in [2usize, 4, 8] {
        for (w, h) in [(1usize, 1usize), (5, 7), (29, 18), (64, 32)] {
            let (sw, sh) = (w.div_ceil(f), h.div_ceil(f));
            let src: Vec<u8> = (0..sw * sh * 4).map(|i| (i * 137 + 17) as u8).collect();
            let coord = |p: usize| ((2 * p + 1) * 32768 / f) as i64 - 32768;
            for y in 0..h {
                let mut row = alloc::vec![0; w * 4];
                expand_blur_row(&mut row, &src, sw, sh, y, f);
                for (x, dst) in row.chunks_exact(4).enumerate() {
                    let p = sample(&src, sw, sh, coord(x), coord(y));
                    for c in 0..4 {
                        assert_eq!(dst[c], p[c].min(p[3]) as u8);
                    }
                }
            }
        }
    }
}

/// A colour matrix (rows r g b a, columns r g b a 1, 1/4096) over a premultiplied BGRA picture.
fn color_matrix(img: &mut [u8], q: &[i32; 20]) {
    for px in img.chunks_exact_mut(4) {
        let a = px[3] as i32;
        // straight colour (r g b), from premultiplied b g r
        let (r, g, b) = if a == 0 {
            (0, 0, 0)
        } else {
            ((px[2] as i32 * 255 + a / 2) / a, (px[1] as i32 * 255 + a / 2) / a, (px[0] as i32 * 255 + a / 2) / a)
        };
        let row = |i: usize| -> i32 { ((q[i * 5] * r + q[i * 5 + 1] * g + q[i * 5 + 2] * b + q[i * 5 + 3] * a + q[i * 5 + 4] * 255 + 2048) >> 12).clamp(0, 255) };
        let (nr, ng, nb, na) = (row(0), row(1), row(2), row(3));
        px[3] = na as u8;
        px[2] = div255((nr * na) as u32) as u8;
        px[1] = div255((ng * na) as u32) as u8;
        px[0] = div255((nb * na) as u32) as u8;
    }
}

/// `drop-shadow()`: the picture over its own alpha, moved by (dx, dy), blurred and painted in `col`.
fn drop_shadow(img: &mut [u8], w: usize, h: usize, dx: i32, dy: i32, s16: i32, col: Color) {
    let mut sh = alloc::vec![0u8; w * h * 4];
    for y in 0..h as i32 {
        let sy = y - dy;
        if sy < 0 || sy >= h as i32 {
            continue;
        }
        for x in 0..w as i32 {
            let sx = x - dx;
            if sx < 0 || sx >= w as i32 {
                continue;
            }
            let a = img[(sy as usize * w + sx as usize) * 4 + 3] as u32;
            let ca = div255(a * col.a as u32);
            let o = (y as usize * w + x as usize) * 4;
            sh[o] = div255(col.b as u32 * ca) as u8;
            sh[o + 1] = div255(col.g as u32 * ca) as u8;
            sh[o + 2] = div255(col.r as u32 * ca) as u8;
            sh[o + 3] = ca as u8;
        }
    }
    if s16 > 0 {
        blur_rgba(&mut sh, w, h, s16);
    }
    for (p, s) in img.chunks_exact_mut(4).zip(sh.chunks_exact(4)) {
        let ia = 255 - p[3] as u32;
        for c in 0..4 {
            p[c] = (p[c] as u32 + div255(s[c] as u32 * ia)).min(255) as u8;
        }
    }
}

fn apply_filters(img: &mut [u8], w: usize, h: usize, fs: &[FilterPaint]) {
    for f in fs {
        match f {
            FilterPaint::Blur(s) => blur_rgba(img, w, h, *s),
            FilterPaint::Color(q) => color_matrix(img, q),
            FilterPaint::Shadow(dx, dy, s, c) => drop_shadow(img, w, h, *dx, *dy, *s, *c),
        }
    }
}

// ------------------------------------------------------------------ blending

/// The blend function of `mix-blend-mode` for one channel: backdrop `b`, source `s` (0..=255).
#[inline]
fn blend_ch(mode: u8, b: i32, s: i32) -> i32 {
    let mul = |x: i32, y: i32| (x * y + 127) / 255;
    let screen = |x: i32, y: i32| x + y - mul(x, y);
    let hard = |b: i32, s: i32| if s <= 127 { mul(b, 2 * s) } else { screen(b, 2 * s - 255) };
    match mode {
        1 => mul(b, s),
        2 => screen(b, s),
        3 => hard(s, b),
        4 => b.min(s),
        5 => b.max(s),
        6 => {
            if b == 0 {
                0
            } else if s >= 255 {
                255
            } else {
                (b * 255 / (255 - s)).min(255)
            }
        }
        7 => {
            if b >= 255 {
                255
            } else if s == 0 {
                0
            } else {
                255 - ((255 - b) * 255 / s).min(255)
            }
        }
        8 => hard(b, s),
        9 => {
            // soft-light (W3C), in 1/255 steps
            if s <= 127 {
                b - mul(mul(255 - 2 * s, b), 255 - b)
            } else {
                let d = if b <= 63 { ((16 * b - 12 * 255) * b / 255 + 4 * 255) * b / 255 } else { isqrt((b * 255) as u32) as i32 };
                b + mul(2 * s - 255, d - b)
            }
        }
        10 => (b - s).abs(),
        11 => b + s - 2 * mul(b, s),
        _ => s,
    }
}

/// The light of a colour (W3C `Lum`, 0..=255 x 100).
fn lum(c: [i32; 3]) -> i32 {
    30 * c[0] + 59 * c[1] + 11 * c[2]
}

fn clip_color(c: [i32; 3]) -> [i32; 3] {
    let l = lum(c) / 100;
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    let mut o = c;
    if n < 0 && l != n {
        for v in o.iter_mut() {
            *v = l + (*v - l) * l / (l - n);
        }
    }
    if x > 255 && x != l {
        for v in o.iter_mut() {
            *v = l + (*v - l) * (255 - l) / (x - l);
        }
    }
    o.map(|v| v.clamp(0, 255))
}

fn set_lum(c: [i32; 3], l100: i32) -> [i32; 3] {
    let d = (l100 - lum(c)) / 100;
    clip_color(c.map(|v| v + d))
}

fn set_sat(c: [i32; 3], s: i32) -> [i32; 3] {
    let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
    if x == n {
        return [0; 3];
    }
    c.map(|v| (v - n) * s / (x - n))
}

/// The non-separable modes (hue, saturation, color, luminosity) on straight colours r g b.
fn blend_hsl(mode: u8, b: [i32; 3], s: [i32; 3]) -> [i32; 3] {
    let sat = |c: [i32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    match mode {
        12 => set_lum(set_sat(s, sat(b)), lum(b)),
        13 => set_lum(set_sat(b, sat(s)), lum(b)),
        14 => set_lum(s, lum(b)),
        _ => set_lum(b, lum(s)),
    }
}

/// Puts a premultiplied BGRA pixel `p` over the buffer pixel at `o` with blend mode `mode`.
#[inline]
fn put(buf: &mut [u8], o: usize, p: [u32; 4], mode: u8) {
    let a = p[3].min(255);
    if a == 0 && mode != 16 {
        return;
    }
    let ia = 255 - a;
    match mode {
        0 => {
            for c in 0..3 {
                buf[o + c] = (p[c].min(a) + div255(buf[o + c] as u32 * ia)).min(255) as u8;
            }
        }
        16 => {
            for c in 0..3 {
                buf[o + c] = (buf[o + c] as u32 + p[c]).min(255) as u8;
            }
        }
        _ => {
            // straight source colour
            let sc = [p[2], p[1], p[0]].map(|v| (v.min(a) * 255 + a / 2).checked_div(a).unwrap_or(0) as i32);
            let bc = [buf[o + 2] as i32, buf[o + 1] as i32, buf[o] as i32];
            let mixed = if mode >= 12 { blend_hsl(mode, bc, sc) } else { [blend_ch(mode, bc[0], sc[0]), blend_ch(mode, bc[1], sc[1]), blend_ch(mode, bc[2], sc[2])] };
            for (k, c) in [2usize, 1, 0].iter().enumerate() {
                let v = div255(bc[k] as u32 * ia) + div255(mixed[k].clamp(0, 255) as u32 * a);
                buf[o + c] = v.min(255) as u8;
            }
        }
    }
}

// ------------------------------------------------------------------ the layers

/// What was under an open layer that is put down by mixing (opacity, clip-path): restored towards it at the end.
pub(super) fn lerp_end(t: &mut Target, r: Clip, back: &[u8], layer: &LayerPaint, ox: i32, oy: i32) {
    let (bpp, stride) = (t.bpp, t.stride);
    let rw = (r.2 - r.0) as usize;
    let mut cov = alloc::vec![255u8; rw];
    for y in r.1..r.3 {
        match &layer.clip {
            Some(c) => clip_row(c, y - oy, r.0 - ox, r.2 - ox, &mut cov),
            None => cov.fill(255),
        }
        let row = (y as usize * stride + r.0 as usize) * bpp;
        let brow = (y - r.1) as usize * rw * bpp;
        for x in 0..rw {
            let mv = ((cov[x] as u32 * layer.opacity.min(256)) >> 8) as i32;
            if mv >= 255 {
                continue;
            }
            for c in 0..bpp.min(3) {
                let i = row + x * bpp + c;
                let b = back[brow + x * bpp + c] as i32;
                let cur = t.buf[i] as i32;
                t.buf[i] = (b + ((cur - b) * mv + if cur >= b { 127 } else { -127 }) / 255) as u8;
            }
        }
    }
}

/// The source point (16.16 page px) of buffer pixel (bx, by) through the layer's inverse matrix, as a picture
/// coordinate of a picture whose top-left pixel lies at page (`org`).
struct Inverse {
    m: [i64; 6],
    /// the start of every row is worked out from this base point (the layer's own corner): exact, whatever piece
    /// is painted
    base: (i64, i64),
    c: (i64, i64),
}

impl Inverse {
    fn new(inv: &[i64; 6], base: (i32, i32), org: (i32, i32)) -> Inverse {
        let (bx, by) = (base.0 as i64, base.1 as i64);
        let cx = inv[0] * bx + inv[2] * by + inv[4] - org.0 as i64 * 65536 - 32768;
        let cy = inv[1] * bx + inv[3] * by + inv[5] - org.1 as i64 * 65536 - 32768;
        Inverse { m: *inv, base: (bx, by), c: (cx, cy) }
    }

    /// (u, v) 16.16 for page pixel (px, py) (its middle).
    #[inline]
    fn at(&self, px: i32, py: i32) -> (i64, i64) {
        let (qx, qy) = (2 * (px as i64 - self.base.0) + 1, 2 * (py as i64 - self.base.1) + 1);
        (self.c.0 + (self.m[0] * qx + self.m[2] * qy).div_euclid(2), self.c.1 + (self.m[1] * qx + self.m[3] * qy).div_euclid(2))
    }
}

/// Paints a layer that needs a picture of its own (filters, blending, a transform): its items over black and over
/// white give its colour and alpha, then the filters, the clip-path and the opacity, then it is put down through
/// its matrix with its blend mode. `dest` = where it can paint (page), `inner` = its items.
#[allow(clippy::too_many_arguments)]
pub(super) fn paint_isolated(t: &mut Target, clip: Clip, inner: &[Item], layer: &LayerPaint, dest: (i32, i32, i32, i32), doc: &Document, images: &mut dyn Images, ui: &UiState, ox: i32, oy: i32, pin: (i32, i32), under: Option<Under>) {
    let d = inter(clip, (dest.0 + ox, dest.1 + oy, dest.0 + dest.2 + ox, dest.1 + dest.3 + oy));
    if empty(d) {
        return;
    }
    let src = layer.src;
    // a kept picture of the whole layer, or one made now (the whole layer when it is small enough to keep)
    let key = kept_key(inner, layer, dest, ui);
    if let Some(k) = key {
        let hit = kept(|c| {
            c.tick = c.tick.wrapping_add(1);
            let tick = c.tick;
            let e = c.kept.iter_mut().find(|e| e.key == k)?;
            e.used = tick;
            c.hits += 1;
            Some((e.img.clone(), e.w, e.h, e.at))
        });
        if let Some((img, w, h, at)) = hit {
            compose(t, d, &img, w, h, at, layer, dest, ox, oy);
            return;
        }
    }
    let whole = (src.0.div_euclid(8) * 8, src.1.div_euclid(8) * 8, (src.0 + src.2 + 7).div_euclid(8) * 8, (src.1 + src.3 + 7).div_euclid(8) * 8);
    let whole_px = ((whole.2 - whole.0) as usize) * ((whole.3 - whole.1) as usize);
    // (one band makes the whole picture; a band on another core that meets it meanwhile paints its own part)
    let keep = key.is_some() && whole_px * 4 <= kept(|c| c.max) / 3 && whole_px <= max_layer_px() && {
        let k = key.unwrap_or(0);
        kept(|c| {
            if c.making.contains(&k) {
                false
            } else {
                c.making.push(k);
                true
            }
        })
    };
    let done_making = |k: Option<u64>| {
        if let Some(k) = k {
            kept(|c| c.making.retain(|&m| m != k));
        }
    };
    let r = if keep {
        whole
    } else {
        // the part of the picture these pixels need (page): through the inverse matrix, plus the filters' reach
        let need0 = match &layer.matrix {
            Some((_, inv)) => {
                let iv = Inverse::new(inv, (0, 0), (0, 0));
                let corners = [(d.0 - ox, d.1 - oy), (d.2 - ox, d.1 - oy), (d.0 - ox, d.3 - oy), (d.2 - ox, d.3 - oy)];
                let mut b = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
                for (px, py) in corners {
                    let (u, v) = iv.at(px, py);
                    b = (b.0.min(u), b.1.min(v), b.2.max(u), b.3.max(v));
                }
                ((b.0 >> 16) as i32 - 2, (b.1 >> 16) as i32 - 2, (b.2 >> 16) as i32 + 3, (b.3 >> 16) as i32 + 3)
            }
            None => (d.0 - ox, d.1 - oy, d.2 - ox, d.3 - oy),
        };
        // the content the filters need around these pixels (a shadow: its offset, and its blur where it lies)
        let nd = filter_need(&layer.filters);
        let need = (need0.0 - nd.0, need0.1 - nd.1, need0.2 + nd.2, need0.3 + nd.3);
        let r = inter(need, (src.0, src.1, src.0 + src.2, src.1 + src.3));
        if empty(r) {
            return;
        }
        // on a grid of 8 page px: a blur's smaller picture has the same blocks whatever piece is painted
        (r.0.div_euclid(8) * 8, r.1.div_euclid(8) * 8, (r.2 + 7).div_euclid(8) * 8, (r.3 + 7).div_euclid(8) * 8)
    };
    let (rw, rh) = ((r.2 - r.0) as usize, (r.3 - r.1) as usize);
    let made = if rw * rh > max_layer_px() { None } else { make_picture(inner, layer, r, doc, images, ui, pin) };
    let Some(img) = made else {
        if keep {
            done_making(key);
        }
        // too big or no memory: the items without the effects
        let mut sub = Target { buf: &mut *t.buf, stride: t.stride, bpp: t.bpp, clip, ox, oy };
        render_items_under(inner, doc, &mut sub, images, ui, None, pin, under);
        return;
    };
    match (keep, key) {
        (true, Some(k)) => {
            let n = img.len();
            let img = alloc::sync::Arc::new(img);
            kept(|c| {
                c.making.retain(|&m| m != k);
                trim(c, n);
                c.tick = c.tick.wrapping_add(1);
                let used = c.tick;
                c.made += 1;
                if c.bytes + n <= c.max {
                    c.bytes += n;
                    c.kept.push(Kept { key: k, at: (r.0, r.1), w: rw, h: rh, img: img.clone(), used });
                }
            });
            compose(t, d, &img, rw, rh, (r.0, r.1), layer, dest, ox, oy);
        }
        _ => compose(t, d, &img, rw, rh, (r.0, r.1), layer, dest, ox, oy),
    }
}

/// Puts a layer's picture (`img`, `w` x `h`, its top-left pixel at page `at`) down on buffer area `d` through the
/// layer's matrix with its blend mode.
#[allow(clippy::too_many_arguments)]
fn compose(t: &mut Target, d: Clip, img: &[u8], rw: usize, rh: usize, at: (i32, i32), layer: &LayerPaint, dest: (i32, i32, i32, i32), ox: i32, oy: i32) {
    let (bpp, stride) = (t.bpp, t.stride);
    if bpp < 3 {
        return;
    }
    match &layer.matrix {
        Some((_, inv)) => {
            let iv = Inverse::new(inv, (dest.0, dest.1), at);
            for by in d.1..d.3 {
                for bx in d.0..d.2 {
                    let (u, v) = iv.at(bx - ox, by - oy);
                    let p = sample(img, rw, rh, u, v);
                    if p[3] == 0 && layer.blend != 16 {
                        continue;
                    }
                    put(t.buf, (by as usize * stride + bx as usize) * bpp, p, layer.blend);
                }
            }
        }
        None => {
            for by in d.1..d.3 {
                let sy = by - oy - at.1;
                if sy < 0 || sy >= rh as i32 {
                    continue;
                }
                for bx in d.0..d.2 {
                    let sx = bx - ox - at.0;
                    if sx < 0 || sx >= rw as i32 {
                        continue;
                    }
                    let o = (sy as usize * rw + sx as usize) * 4;
                    let p = [img[o] as u32, img[o + 1] as u32, img[o + 2] as u32, img[o + 3] as u32];
                    put(t.buf, (by as usize * stride + bx as usize) * bpp, p, layer.blend);
                }
            }
        }
    }
}

/// A layer's picture over area `r` (page): its items over black and over white give colour and alpha, then the
/// filters, the clip-path and the opacity. Premultiplied BGRA, `r`'s size.
#[allow(clippy::too_many_arguments)]
fn make_picture(inner: &[Item], layer: &LayerPaint, r: (i32, i32, i32, i32), doc: &Document, images: &mut dyn Images, ui: &UiState, pin: (i32, i32)) -> Option<Vec<u8>> {
    let (rw, rh) = ((r.2 - r.0) as usize, (r.3 - r.1) as usize);
    let mut k = try_vec(rw * rh * 4, 0)?;
    let mut wb = try_vec(rw * rh * 4, 255)?;
    for buf in [&mut k, &mut wb] {
        let mut st = Target { buf: buf.as_mut_slice(), stride: rw, bpp: 4, clip: (0, 0, rw as i32, rh as i32), ox: -r.0, oy: -r.1 };
        render_items_under(inner, doc, &mut st, images, ui, None, pin, None);
    }
    for (p, q) in k.chunks_exact_mut(4).zip(wb.chunks_exact(4)) {
        let a = 255 - (q[1] as i32 - p[1] as i32).clamp(0, 255);
        p[3] = a as u8;
        for c in 0..3 {
            if p[c] as i32 > a {
                p[c] = a as u8;
            }
        }
    }
    drop(wb);
    let mut img = k;
    apply_filters(&mut img, rw, rh, &layer.filters);
    if layer.clip.is_some() || layer.opacity < 256 {
        let mut cov = alloc::vec![255u8; rw];
        for y in 0..rh {
            if let Some(c) = &layer.clip {
                clip_row(c, r.1 + y as i32, r.0, r.2, &mut cov);
            }
            for x in 0..rw {
                let m = (cov[x] as u32 * layer.opacity.min(256)) >> 8;
                if m >= 255 {
                    continue;
                }
                let o = (y * rw + x) * 4;
                for c in 0..4 {
                    img[o + c] = div255(img[o + c] as u32 * m) as u8;
                }
            }
        }
    }
    Some(img)
}

/// `backdrop-filter`: what is behind the box (the items before it, and the page under a fixed box) painted again,
/// filtered, and put down inside the box's rounded shape. Done before the box's own items.
#[allow(clippy::too_many_arguments)]
pub(super) fn backdrop(t: &mut Target, clip: Clip, before: &[Item], layer: &LayerPaint, doc: &Document, images: &mut dyn Images, ui: &UiState, ox: i32, oy: i32, pin: (i32, i32), under: Option<Under>) {
    if depth().load(Ordering::Relaxed) > 0 || t.bpp < 3 {
        return;
    }
    let bb = layer.backdrop_box;
    let d = inter(clip, (bb.0 + ox, bb.1 + oy, bb.0 + bb.2 + ox, bb.1 + bb.3 + oy));
    if empty(d) {
        return;
    }
    let sp = filter_need(&layer.backdrop);
    // on a grid of 8 page px (see paint_isolated)
    let g = |v: i32, o: i32, up: bool| if up { (v - o + 7).div_euclid(8) * 8 + o } else { (v - o).div_euclid(8) * 8 + o };
    let need = (g(d.0 - sp.0, ox, false), g(d.1 - sp.1, oy, false), g(d.2 + sp.2, ox, true), g(d.3 + sp.3, oy, true));
    let (rw, rh) = ((need.2 - need.0) as usize, (need.3 - need.1) as usize);
    if rw * rh > max_layer_px() {
        return;
    }
    let canvas = CANVAS.load(Ordering::Relaxed);
    // a backdrop worked out before for the same things behind, the same place and filters
    let key = {
        let mut h = 0xcbf2_9ce4_8422_2325u64 ^ layer.sig;
        let mut mix = |v: u64| h = (h ^ v).wrapping_mul(0x100_0000_01b3);
        mix(canvas as u64);
        for v in [need.0 - ox, need.1 - oy, need.2 - ox, need.3 - oy] {
            mix(v as u32 as u64);
        }
        let mut sigs: Vec<(u64, (i32, i32, i32, i32))> = Vec::new();
        sigs_impl(before, ui, 0, &|_, _| 0, &mut sigs);
        let area = (need.0 - ox, need.1 - oy, need.2 - ox, need.3 - oy);
        for (sg, r) in &sigs {
            if !empty(inter(*r, area)) {
                mix(*sg);
            }
        }
        if let Some(u) = under {
            mix(0x5eed);
            sigs.clear();
            sigs_impl(u.items, ui, 0, &|_, _| 0, &mut sigs);
            let area = (need.0 - u.ox, need.1 - u.oy, need.2 - u.ox, need.3 - u.oy);
            for (sg, r) in &sigs {
                if !empty(inter(*r, area)) {
                    mix(*sg);
                }
            }
        }
        h
    };
    let mut img: Option<alloc::sync::Arc<Vec<u8>>> = None;
    kept(|c| {
        c.tick = c.tick.wrapping_add(1);
        let tick = c.tick;
        if let Some(e) = c.kept.iter_mut().find(|e| e.key == key && e.w == rw && e.h == rh) {
            e.used = tick;
            c.hits += 1;
            img = Some(e.img.clone());
        }
    });
    let img = match img {
        Some(i) => i,
        None => {
            let Some(mut img) = try_vec(rw * rh * 4, 0) else { return };
            for p in img.chunks_exact_mut(4) {
                p[0] = canvas as u8;
                p[1] = (canvas >> 8) as u8;
                p[2] = (canvas >> 16) as u8;
                p[3] = 255;
            }
            depth().fetch_add(1, Ordering::Relaxed);
            {
                // buffer -> scratch: the scratch's (0, 0) is buffer (need.0, need.1)
                if let Some(u) = under {
                    let mut st = Target { buf: img.as_mut_slice(), stride: rw, bpp: 4, clip: (0, 0, rw as i32, rh as i32), ox: u.ox - need.0, oy: u.oy - need.1 };
                    render_items_under(u.items, doc, &mut st, images, ui, None, pin, None);
                }
                let mut st = Target { buf: img.as_mut_slice(), stride: rw, bpp: 4, clip: (0, 0, rw as i32, rh as i32), ox: ox - need.0, oy: oy - need.1 };
                render_items_under(before, doc, &mut st, images, ui, None, pin, None);
            }
            depth().fetch_sub(1, Ordering::Relaxed);
            for p in img.chunks_exact_mut(4) {
                p[3] = 255;
            }
            apply_filters(&mut img, rw, rh, &layer.backdrop);
            let img = alloc::sync::Arc::new(img);
            let n = img.len();
            if n * 3 <= kept(|c| c.max) {
                kept(|c| {
                    trim(c, n);
                    c.tick = c.tick.wrapping_add(1);
                    let used = c.tick;
                    c.made += 1;
                    if c.bytes + n <= c.max {
                        c.bytes += n;
                        c.kept.push(Kept { key, at: (0, 0), w: rw, h: rh, img: img.clone(), used });
                    }
                });
            }
            img
        }
    };
    let (bpp, stride) = (t.bpp, t.stride);
    let rad = fit_radii(layer.backdrop_radii, bb.2, bb.3);
    let n = (d.2 - d.0) as usize;
    let mut cov = alloc::vec![0u8; n];
    for by in d.1..d.3 {
        rrect_row(by - oy, d.0 - ox, d.2 - ox, bb, &rad, &mut cov);
        for bx in d.0..d.2 {
            let m = cov[(bx - d.0) as usize] as u32;
            if m == 0 {
                continue;
            }
            let s = (((by - need.1) as usize) * rw + (bx - need.0) as usize) * 4;
            let o = (by as usize * stride + bx as usize) * bpp;
            let a = img[s + 3] as u32;
            let p = [div255(img[s] as u32 * m), div255(img[s + 1] as u32 * m), div255(img[s + 2] as u32 * m), div255(a * m)];
            put(t.buf, o, p, 0);
        }
    }
}
