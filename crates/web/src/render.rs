//! Rasterizes display lists into BGRA using the installed paint port.

use crate::css::values::Color;
use crate::paint::{host, Color as AColor, Weight};
use crate::dom::{Document, NodeId, NONE};
use crate::layout::paint::{BgMode, Item};
use crate::layout::ReplacedKind;
use alloc::string::String;
use alloc::vec::Vec;

#[path = "render_layers.rs"]
mod layers;

/// web-render S4: pixel rows 4 at a time (SSE2 on the PC, NEON on the Pi), each with its plain loop as the reference
/// and the fallback; the first use checks every kind against the plain loop and switches the SIMD off on any
/// difference (`simd::state`). The same pixels either way.
pub mod simd {
    use super::Color;
    use core::sync::atomic::{AtomicU8, Ordering};

    /// 0 = not checked yet, 1 = on, 2 = off (a difference, or switched off), 3 = none on this machine
    static STATE: AtomicU8 = AtomicU8::new(0);

    /// "on" / "off" / "none" (no SIMD on this target) / "unchecked".
    pub fn state() -> &'static str {
        match STATE.load(Ordering::Relaxed) {
            1 => "on",
            2 => "off",
            3 => "none",
            _ => "unchecked",
        }
    }

    /// Switches the SIMD rows off (or on again: checked again at the next use).
    pub fn set(on: bool) {
        STATE.store(if on { 0 } else { 2 }, Ordering::Relaxed);
    }

    fn on() -> bool {
        match STATE.load(Ordering::Relaxed) {
            1 => true,
            0 => {
                let ok = available() && self_test();
                STATE.store(if !available() { 3 } else if ok { 1 } else { 2 }, Ordering::Relaxed);
                ok
            }
            _ => false,
        }
    }

    const fn available() -> bool {
        cfg!(any(all(any(target_arch = "x86", target_arch = "x86_64"), target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon")))
    }

    /// `c` with alpha `a` (0..=256) over a row of 4-byte BGRA pixels (the destination's 4th byte is kept).
    pub fn blend_row(row: &mut [u8], c: Color, a: u32) {
        let n4 = if on() { row.len() / 16 * 16 } else { 0 };
        if n4 > 0 {
            fast_blend(&mut row[..n4], c, a);
        }
        plain_blend(&mut row[n4..], c, a);
    }

    /// The reference: two channels per multiply (packed R / B lanes).
    pub fn plain_blend(row: &mut [u8], c: Color, a: u32) {
        let ia = 256 - a;
        let src_rb = ((c.r as u32 * a) << 16) | (c.b as u32 * a);
        let src_g = c.g as u32 * a;
        for px in row.chunks_exact_mut(4) {
            let d = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
            let rb = (((d & 0x00ff_00ff) * ia + src_rb) >> 8) & 0x00ff_00ff;
            let g = ((((d >> 8) & 0xff) * ia + src_g) >> 8) & 0xff;
            let o = rb | (g << 8) | (d & 0xff00_0000);
            px.copy_from_slice(&o.to_le_bytes());
        }
    }

    /// 4 pixels a step: every channel as a 16-bit lane, `(d * ia + s * a) >> 8`, the 4th byte as `(d * 256) >> 8`.
    #[cfg(all(any(target_arch = "x86", target_arch = "x86_64"), target_feature = "sse2"))]
    fn fast_blend(row: &mut [u8], c: Color, a: u32) {
        #[cfg(target_arch = "x86")]
        use core::arch::x86::*;
        #[cfg(target_arch = "x86_64")]
        use core::arch::x86_64::*;
        let ia = (256 - a) as i16;
        let (sb, sg, sr) = ((c.b as u32 * a) as i16, (c.g as u32 * a) as i16, (c.r as u32 * a) as i16);
        unsafe {
            // (lanes of the 16-bit numbers: B G R A B G R A; the products fit in 16 bits unsigned)
            let mul = _mm_setr_epi16(ia, ia, ia, 256, ia, ia, ia, 256);
            let add = _mm_setr_epi16(sb, sg, sr, 0, sb, sg, sr, 0);
            let zero = _mm_setzero_si128();
            for chunk in row.chunks_exact_mut(16) {
                let p = chunk.as_mut_ptr() as *mut __m128i;
                let d = _mm_loadu_si128(p);
                let lo = _mm_unpacklo_epi8(d, zero);
                let hi = _mm_unpackhi_epi8(d, zero);
                let lo = _mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(lo, mul), add), 8);
                let hi = _mm_srli_epi16(_mm_add_epi16(_mm_mullo_epi16(hi, mul), add), 8);
                _mm_storeu_si128(p, _mm_packus_epi16(lo, hi));
            }
        }
    }

    #[cfg(all(target_arch = "aarch64", target_feature = "neon"))]
    fn fast_blend(row: &mut [u8], c: Color, a: u32) {
        use core::arch::aarch64::*;
        let ia = (256 - a) as u16;
        let (sb, sg, sr) = ((c.b as u32 * a) as u16, (c.g as u32 * a) as u16, (c.r as u32 * a) as u16);
        unsafe {
            let mul_a = [ia, ia, ia, 256, ia, ia, ia, 256];
            let add_a = [sb, sg, sr, 0, sb, sg, sr, 0];
            let mul = vld1q_u16(mul_a.as_ptr());
            let add = vld1q_u16(add_a.as_ptr());
            for chunk in row.chunks_exact_mut(16) {
                let p = chunk.as_mut_ptr();
                let d = vld1q_u8(p);
                let lo = vmovl_u8(vget_low_u8(d));
                let hi = vmovl_u8(vget_high_u8(d));
                let lo = vshrq_n_u16::<8>(vaddq_u16(vmulq_u16(lo, mul), add));
                let hi = vshrq_n_u16::<8>(vaddq_u16(vmulq_u16(hi, mul), add));
                vst1q_u8(p, vcombine_u8(vmovn_u16(lo), vmovn_u16(hi)));
            }
        }
    }

    #[cfg(not(any(all(any(target_arch = "x86", target_arch = "x86_64"), target_feature = "sse2"), all(target_arch = "aarch64", target_feature = "neon"))))]
    fn fast_blend(row: &mut [u8], c: Color, a: u32) {
        plain_blend(row, c, a);
    }

    /// Every alpha with a spread of colours and destination bytes: the fast row must give the plain row's bytes.
    fn self_test() -> bool {
        let mut seed = 0x9E37_79B9u32;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed
        };
        let mut a_buf = [0u8; 64];
        let mut b_buf = [0u8; 64];
        for a in 0..=256u32 {
            let v = next();
            let c = Color { r: v as u8, g: (v >> 8) as u8, b: (v >> 16) as u8, a: 255 };
            for k in 0..64 {
                let x = (next() >> 8) as u8;
                a_buf[k] = x;
                b_buf[k] = x;
            }
            fast_blend(&mut a_buf, c, a);
            plain_blend(&mut b_buf, c, a);
            if a_buf != b_buf {
                return false;
            }
        }
        true
    }

    #[cfg(test)]
    mod tests {
        #[test]
        fn fast_rows_equal_plain() {
            assert!(super::self_test());
            assert!(matches!(super::state(), "unchecked" | "on" | "none"));
        }
    }
}
pub use layers::{kept_stats, release_kept, set_kept_max, set_layer_max};

/// (x0, y0, x1, y1) in buffer pixels, x1/y1 exclusive.
pub type Clip = (i32, i32, i32, i32);

/// S5 (web-render): the host's job system - runs `f(0)` .. `f(jobs - 1)` on all its cores and returns when every
/// one is done (a nested call may run them in a row).
pub type JobsFn = fn(jobs: usize, f: &(dyn Fn(usize) + Sync));

static JOBS_FN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static CORE_FN: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);
static CORE_COUNT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1);

/// The host's job system and which core runs the caller (both None = one core: everything in a row, the way
/// before). `cores` = how many there are.
pub fn set_cores(jobs: Option<JobsFn>, core: Option<fn() -> usize>, cores: usize) {
    use core::sync::atomic::Ordering;
    JOBS_FN.store(jobs.map(|f| f as usize).unwrap_or(0), Ordering::Release);
    CORE_FN.store(core.map(|f| f as usize).unwrap_or(0), Ordering::Release);
    CORE_COUNT.store(if jobs.is_some() { cores.max(1) } else { 1 }, Ordering::Release);
}

/// The cores bands of one paint may use (1 = no job system).
pub fn cores() -> usize {
    CORE_COUNT.load(core::sync::atomic::Ordering::Acquire)
}

/// The core running this code (0 without a hook).
pub(crate) fn core_id() -> usize {
    match CORE_FN.load(core::sync::atomic::Ordering::Acquire) {
        0 => 0,
        // (stored from a `fn() -> usize` by `set_cores`)
        f => unsafe { core::mem::transmute::<usize, fn() -> usize>(f)() },
    }
}

/// Runs `f(0..n)` through the host's job system, or in a row without one.
pub(crate) fn run_jobs(n: usize, f: &(dyn Fn(usize) + Sync)) {
    match JOBS_FN.load(core::sync::atomic::Ordering::Acquire) {
        0 => (0..n).for_each(f),
        // (stored from a `JobsFn` by `set_cores`)
        p if n > 1 => unsafe { core::mem::transmute::<usize, JobsFn>(p)(n, f) },
        _ => (0..n).for_each(f),
    }
}

/// A buffer shared by the jobs of one paint: each job writes only its own rows / columns (S5).
#[derive(Clone, Copy)]
pub(crate) struct Shared {
    ptr: *mut u8,
    len: usize,
}

unsafe impl Send for Shared {}
unsafe impl Sync for Shared {}

impl Shared {
    pub(crate) fn new(b: &mut [u8]) -> Shared {
        Shared { ptr: b.as_mut_ptr(), len: b.len() }
    }

    /// The whole buffer for one job (it writes only its own part of it).
    #[allow(clippy::mut_from_ref)]
    pub(crate) unsafe fn whole(&self) -> &mut [u8] {
        core::slice::from_raw_parts_mut(self.ptr, self.len)
    }
}

/// The rows of band `i` of `bands` of a clip (`render_page_bands` splits it this way).
pub fn band_rows(clip: Clip, bands: usize, i: usize) -> (i32, i32) {
    split_range(clip.1, clip.3, bands.max(1), i)
}

/// Part `i` of `n` of `a..b` (whole numbers, the same split every time).
pub(crate) fn split_range(a: i32, b: i32, n: usize, i: usize) -> (i32, i32) {
    let len = (b - a).max(0) as i64;
    let s = a + (len * i as i64 / n as i64) as i32;
    let e = a + (len * (i as i64 + 1) / n as i64) as i32;
    (s, e)
}

pub struct Target<'a> {
    pub buf: &'a mut [u8],
    /// Row length in pixels.
    pub stride: usize,
    pub bpp: usize,
    /// Buffer area that may be drawn.
    pub clip: Clip,
    /// Buffer position of document (0, 0) (scroll offsets are folded in here).
    pub ox: i32,
    pub oy: i32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ImgFit {
    /// Stretch to exactly w x h.
    Fill,
    /// Scale to cover w x h (cropped).
    Cover,
}

/// The renderer asks the host for pixels of images.
pub trait Images {
    /// Draw `url` into the box (buffer coordinates) clipped to `clip`.
    /// Returns false if the picture is not available (yet).
    fn draw(&mut self, t: &mut Target, url: &str, x: i32, y: i32, w: i32, h: i32, clip: Clip, fit: ImgFit) -> bool;
    /// Draws a background image: natural size (or `size`) tiled/positioned inside the box.
    fn draw_bg(&mut self, t: &mut Target, url: &str, bx: i32, by: i32, bw: i32, bh: i32, clip: Clip, mode: BgMode, pos: (i32, i32, f32, f32), repeat: (bool, bool)) -> bool;
}

pub struct NoImages;

impl Images for NoImages {
    fn draw(&mut self, _t: &mut Target, _url: &str, _x: i32, _y: i32, _w: i32, _h: i32, _clip: Clip, _fit: ImgFit) -> bool {
        false
    }
    fn draw_bg(&mut self, _t: &mut Target, _u: &str, _x: i32, _y: i32, _w: i32, _h: i32, _c: Clip, _m: BgMode, _p: (i32, i32, f32, f32), _r: (bool, bool)) -> bool {
        false
    }
}

#[path = "render_field.rs"]
pub mod field;

/// What the renderer needs to know about interactive state.
#[derive(Clone, Copy)]
pub struct UiState {
    pub focus: NodeId,
    pub caret: bool,
    /// The caret and the other end of the selection in the focused field: byte offsets, past the end = the end.
    pub at: usize,
    pub anchor: usize,
    pub hover_link: NodeId,
    pub accent: Color,
}

impl Default for UiState {
    fn default() -> Self {
        UiState { focus: NONE, caret: false, at: usize::MAX, anchor: usize::MAX, hover_link: NONE, accent: Color::rgb(0x2f, 0x6f, 0xe0) }
    }
}

fn ac(c: Color) -> AColor {
    AColor::new(c.r, c.g, c.b)
}

fn inter(a: Clip, b: Clip) -> Clip {
    (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3))
}

fn empty(c: Clip) -> bool {
    c.0 >= c.2 || c.1 >= c.3
}

/// Pixels of the four r x r corner squares of a box (row-major per corner, clipped
/// pixels skipped the same way on save and restore).
fn corner_pixels(clip: Clip, x: i32, y: i32, w: i32, h: i32, r: i32, mut f: impl FnMut(i32, i32, bool)) {
    let corners = [(x, y), (x + w - r, y), (x, y + h - r), (x + w - r, y + h - r)];
    for (ci, &(cx0, cy0)) in corners.iter().enumerate() {
        // circle centre for this corner
        let (ccx, ccy) = match ci {
            0 => (x + r, y + r),
            1 => (x + w - r, y + r),
            2 => (x + r, y + h - r),
            _ => (x + w - r, y + h - r),
        };
        for py in cy0..cy0 + r {
            if py < clip.1 || py >= clip.3 {
                continue;
            }
            for px in cx0..cx0 + r {
                if px < clip.0 || px >= clip.2 {
                    continue;
                }
                let dx = (px * 2 + 1) - ccx * 2;
                let dy = (py * 2 + 1) - ccy * 2;
                let outside = dx * dx + dy * dy > 4 * r * r;
                f(px, py, outside);
            }
        }
    }
}

fn save_corners(t: &Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, r: i32) -> Vec<u8> {
    let mut out = Vec::new();
    let bpp = t.bpp;
    corner_pixels(clip, x, y, w, h, r, |px, py, outside| {
        if outside {
            let o = (py as usize * t.stride + px as usize) * bpp;
            if o + bpp <= t.buf.len() {
                out.extend_from_slice(&t.buf[o..o + bpp]);
            }
        }
    });
    out
}

fn restore_corners(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, r: i32, saved: &[u8]) {
    let bpp = t.bpp;
    let stride = t.stride;
    let mut i = 0;
    let buf = &mut *t.buf;
    corner_pixels(clip, x, y, w, h, r, |px, py, outside| {
        if outside {
            let o = (py as usize * stride + px as usize) * bpp;
            if o + bpp <= buf.len() && i + bpp <= saved.len() {
                buf[o..o + bpp].copy_from_slice(&saved[i..i + bpp]);
                i += bpp;
            }
        }
    });
}

pub fn rect(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, c: Color) {
    if c.a == 0 || w <= 0 || h <= 0 {
        return;
    }
    let r = inter(clip, (x, y, x + w, y + h));
    if empty(r) {
        return;
    }
    if c.a == 255 {
        (host().fill_rect)(t.buf, t.stride, t.bpp, r.0 as usize, r.1 as usize, (r.2 - r.0) as usize, (r.3 - r.1) as usize, &ac(c));
    } else {
        for yy in r.1..r.3 {
            blend_span(t, r.0, r.2, yy, c);
        }
    }
}

/// Blends `c` (with its alpha) over pixels x0..x1 of row y (already clipped).
/// Whole-row slice + packed R/B lanes: no per-pixel call, bounds check or divide.
fn blend_span(t: &mut Target, x0: i32, x1: i32, y: i32, c: Color) {
    if x1 <= x0 || y < 0 || x0 < 0 {
        return;
    }
    let a = c.a as u32 + (c.a as u32 >> 7);
    if a == 0 {
        return;
    }
    let bpp = t.bpp;
    let start = (y as usize * t.stride + x0 as usize) * bpp;
    let end = (y as usize * t.stride + x1 as usize) * bpp;
    if end > t.buf.len() {
        return;
    }
    let row = &mut t.buf[start..end];
    let ia = 256 - a;
    if bpp == 4 {
        simd::blend_row(row, c, a);
    } else {
        let (sb, sg, sr) = (c.b as u32 * a, c.g as u32 * a, c.r as u32 * a);
        for px in row.chunks_exact_mut(bpp) {
            px[0] = ((px[0] as u32 * ia + sb) >> 8) as u8;
            if bpp > 1 {
                px[1] = ((px[1] as u32 * ia + sg) >> 8) as u8;
            }
            if bpp > 2 {
                px[2] = ((px[2] as u32 * ia + sr) >> 8) as u8;
            }
        }
    }
}

fn rounded(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, radius: i32, c: Color) {
    let inside = x >= clip.0 && y >= clip.1 && x + w <= clip.2 && y + h <= clip.3;
    let radius = if (host().use_rounded_corners)() { radius } else { 0 };
    if radius > 0 && inside && c.a == 255 && w > 0 && h > 0 {
        if let Some(fill) = host().fill_rounded_rect {
            fill(t.buf, t.stride, t.bpp, x as usize, y as usize, w as usize, h as usize, radius as usize, &ac(c));
            return;
        }
    }
    if radius > 0 && c.a == 255 && w > 0 && h > 0 {
        // partially clipped (viewport edge, repaint band, overflow): the same anti-aliased
        // pixels as the unclipped fill_rounded_rect, or partial and full repaints differ
        rrect_aa(t, clip, x, y, w, h, radius, 0, c);
    } else if radius > 0 && w > 0 && h > 0 {
        // translucent or partially clipped: row spans inset by the corner circle
        // (Tailwind's `rounded-full bg-indigo-500/25` decoration blobs)
        rounded_spans(t, clip, x, y, w, h, radius, c);
    } else {
        rect(t, clip, x, y, w, h, c);
    }
}

/// Coverage (0..=256) of a disc at a pixel: `dx`, `dy` = doubled offsets of the pixel
/// centre from the circle centre (appkit's disc_coverage, same integer math).
fn disc_cov(dx: i32, dy: i32, r: i32) -> u32 {
    if r > 0 && r < 4096 && dx > -16384 && dx < 16384 && dy > -16384 && dy < 16384 {
        let d = dx * dx + dy * dy;
        let rr4 = 4 * r * r;
        if d >= rr4 + 4 * r {
            return 0;
        }
        if d <= rr4 - 4 * r {
            return 256;
        }
        let val = 128 + (32 * (rr4 - d)) / r;
        return if val <= 0 { 0 } else if val >= 256 { 256 } else { val as u32 };
    }
    let (dx, dy, r) = (dx as i64, dy as i64, r.max(1) as i64);
    let val = 128 + (32 * (4 * r * r - (dx * dx + dy * dy))) / r;
    if val <= 0 { 0 } else if val >= 256 { 256 } else { val as u32 }
}

/// Coverage of a filled rounded rect at a pixel (appkit's rounded_rect_coverage).
fn rr_cov(px: i32, py: i32, x: i32, y: i32, w: i32, h: i32, r: i32) -> u32 {
    if px < x || py < y || px >= x + w || py >= y + h {
        return 0;
    }
    let r = r.min(w / 2).min(h / 2);
    if r <= 0 {
        return 256;
    }
    let (l, rt, tp, bt) = (px < x + r, px >= x + w - r, py < y + r, py >= y + h - r);
    let (cx2, cy2) = match (l, rt, tp, bt) {
        (true, _, true, _) => (2 * (x + r), 2 * (y + r)),
        (_, true, true, _) => (2 * (x + w - r), 2 * (y + r)),
        (true, _, _, true) => (2 * (x + r), 2 * (y + h - r)),
        (_, true, _, true) => (2 * (x + w - r), 2 * (y + h - r)),
        _ => return 256,
    };
    disc_cov(2 * px + 1 - cx2, 2 * py + 1 - cy2, r)
}

/// Anti-aliased rounded rect cut to `clip`: filled (`ring` = 0) or a ring `ring` px thick.
/// For a box inside the clip these are exactly the pixels of appkit's fill_rounded_rect /
/// draw_rounded_rect_thick, so a box painted whole and one painted in clipped pieces (the
/// scroll / changed-rows repaint bands) look the same. Translucent colours scale coverage.
#[allow(clippy::too_many_arguments)]
fn rrect_aa(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, radius: i32, ring: i32, c: Color) {
    let cl = inter(clip, (x, y, x + w, y + h));
    if empty(cl) || c.a == 0 {
        return;
    }
    let r = radius.min(w / 2).min(h / 2).max(0);
    let tk = if ring > 0 { ring.max(1).min(w / 2).min(h / 2).max(1) } else { 0 };
    let inner_r = (r - tk).max(0);
    let has_inner = ring > 0 && w > 2 * tk && h > 2 * tk;
    let m = if ring > 0 { r.max(tk) } else { r };
    let band = if ring > 0 { (r + tk).min(h) } else { r };
    let col = ac(c);
    let alpha = c.a as u32 + 1;
    let (buf, stride, bpp) = (&mut *t.buf, t.stride, t.bpp);
    let cov = |px: i32, py: i32| -> u32 {
        let o = rr_cov(px, py, x, y, w, h, r);
        if ring == 0 || o == 0 || !has_inner {
            return o;
        }
        o.saturating_sub(rr_cov(px, py, x + tk, y + tk, w - 2 * tk, h - 2 * tk, inner_r))
    };
    let put = |buf: &mut [u8], px: i32, py: i32, a: u32| {
        let a = if alpha >= 256 { a } else { (a * alpha) >> 8 };
        if a > 0 {
            (host().blend_over)(buf, stride, bpp, px as usize, py as usize, &col, a);
        }
    };
    for py in cl.1..cl.3 {
        let k = py - y;
        let edge = k < band || k >= h - band;
        // (x0, x1, per pixel) spans of this row
        let mut spans: [(i32, i32, bool); 3] = [(0, 0, false); 3];
        if !edge {
            if ring == 0 || !has_inner {
                spans[0] = (x, x + w, false);
            } else {
                spans[0] = (x, x + tk, false);
                spans[1] = (x + w - tk, x + w, false);
            }
        } else if 2 * m < w {
            spans[0] = (x, x + m, true);
            spans[1] = (x + m, x + w - m, false);
            spans[2] = (x + w - m, x + w, true);
        } else {
            spans[0] = (x, x + w, true);
        }
        for &(a0, a1, per_px) in spans.iter() {
            let (s0, s1) = (a0.max(cl.0), a1.min(cl.2));
            if s1 <= s0 {
                continue;
            }
            if per_px {
                for px in s0..s1 {
                    put(buf, px, py, cov(px, py));
                }
            } else {
                // straight part: one coverage for the whole run
                let a = cov(a0, py);
                if a >= 256 && alpha >= 256 {
                    (host().fill_rect)(buf, stride, bpp, s0 as usize, py as usize, (s1 - s0) as usize, 1, &col);
                } else {
                    for px in s0..s1 {
                        put(buf, px, py, a);
                    }
                }
            }
        }
    }
}

fn rounded_spans(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, radius: i32, c: Color) {
    if c.a == 0 {
        return;
    }
    let r = radius.min(w / 2).min(h / 2);
    let cl = inter(clip, (x, y, x + w, y + h));
    if empty(cl) {
        return;
    }
    // inset per corner row, from the circle x² + y² = r² at the row's middle
    let mut inset = Vec::with_capacity(r as usize);
    for i in 0..r {
        let dy = (r - i) as f32 - 0.5;
        let dx = libm::sqrtf((r as f32) * (r as f32) - dy * dy);
        inset.push((r as f32 - dx + 0.5) as i32);
    }
    for yy in cl.1..cl.3 {
        let k = yy - y;
        let ins = if k < r { inset[k as usize] } else if k >= h - r { inset[(h - 1 - k).max(0) as usize] } else { 0 };
        let (x0, x1) = ((x + ins).max(cl.0), (x + w - ins).min(cl.2));
        if x1 > x0 {
            if c.a == 255 {
                (host().fill_rect)(t.buf, t.stride, t.bpp, x0 as usize, yy as usize, (x1 - x0) as usize, 1, &ac(c));
            } else {
                blend_span(t, x0, x1, yy, c);
            }
        }
    }
}

fn lerp(a: u8, b: u8, k: i32, n: i32) -> u8 {
    if n <= 0 {
        return a;
    }
    (a as i32 + (b as i32 - a as i32) * k / n) as u8
}

fn gradient(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, from: Color, to: Color, horizontal: bool) {
    let r = inter(clip, (x, y, x + w, y + h));
    if empty(r) {
        return;
    }
    if horizontal {
        // colours per column once (premultiplied, packed R/B lanes), then row by row
        // in memory order; the old code drew one 1 px column rect per x (vertical walk)
        let (bpp, stride) = (t.bpp, t.stride);
        let cols: Vec<(u32, u32, u32)> = (r.0..r.2)
            .map(|xx| {
                let k = xx - x;
                let (cr, cg, cb, ca) = (lerp(from.r, to.r, k, w) as u32, lerp(from.g, to.g, k, w) as u32, lerp(from.b, to.b, k, w) as u32, lerp(from.a, to.a, k, w) as u32);
                let a = ca + (ca >> 7);
                (((cr * a) << 16) | (cb * a), cg * a, 256 - a)
            })
            .collect();
        if bpp == 4 && from.a == 255 && to.a == 255 {
            // opaque: the first row is just the column colours, every other row a copy of it
            let first = (r.1 as usize * stride + r.0 as usize) * 4;
            let len = (r.2 - r.0) as usize * 4;
            if first + len > t.buf.len() {
                return;
            }
            for (px, &(src_rb, src_g, _)) in t.buf[first..first + len].chunks_exact_mut(4).zip(cols.iter()) {
                // a = 256: the packed lanes are colour << 8
                let o = ((src_rb >> 8) & 0x00ff_00ff) | (((src_g >> 8) & 0xff) << 8) | 0xff00_0000;
                px.copy_from_slice(&o.to_le_bytes());
            }
            for yy in (r.1 + 1)..r.3 {
                let start = (yy as usize * stride + r.0 as usize) * 4;
                if start + len > t.buf.len() {
                    break;
                }
                t.buf.copy_within(first..first + len, start);
            }
            return;
        }
        for yy in r.1..r.3 {
            let start = (yy as usize * stride + r.0 as usize) * bpp;
            let end = (yy as usize * stride + r.2 as usize) * bpp;
            if end > t.buf.len() {
                break;
            }
            let row = &mut t.buf[start..end];
            for (px, &(src_rb, src_g, ia)) in row.chunks_exact_mut(bpp).zip(cols.iter()) {
                if bpp == 4 {
                    let d = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
                    let rb = (((d & 0x00ff_00ff) * ia + src_rb) >> 8) & 0x00ff_00ff;
                    let g = ((((d >> 8) & 0xff) * ia + src_g) >> 8) & 0xff;
                    px.copy_from_slice(&(rb | (g << 8) | (d & 0xff00_0000)).to_le_bytes());
                } else {
                    px[0] = ((px[0] as u32 * ia + (src_rb & 0xffff)) >> 8) as u8;
                    if bpp > 1 {
                        px[1] = ((px[1] as u32 * ia + src_g) >> 8) as u8;
                    }
                    if bpp > 2 {
                        px[2] = ((px[2] as u32 * ia + (src_rb >> 16)) >> 8) as u8;
                    }
                }
            }
        }
    } else {
        for yy in r.1..r.3 {
            let k = yy - y;
            let c = Color { r: lerp(from.r, to.r, k, h), g: lerp(from.g, to.g, k, h), b: lerp(from.b, to.b, k, h), a: lerp(from.a, to.a, k, h) };
            rect(t, r, r.0, yy, r.2 - r.0, 1, c);
        }
    }
}

/// The face size (1/4 px) of a run: its own (`TextFx::size4`) or `px`.
fn px4_of(px: usize, size4: u16) -> usize {
    if size4 > 0 { size4 as usize } else { px * 4 }
}

/// Width of a run in whole pixels (rounded up): in its face when it has one (`face` != 0, web-render V2), else in the UI
/// font of `bold`.
fn run_width(s: &str, px: usize, bold: bool, face: u32, size4: u16) -> i32 {
    if face != 0 {
        (((host().measure_face_w256)(s.as_bytes(), px4_of(px, size4), face, weight(bold)) + 255) >> 8) as i32
    } else {
        (host().measure_text_prop_w)(s.as_bytes(), px, weight(bold)) as i32
    }
}

/// Draws a run from `pen256` (1/256 px) on `baseline`, in its face when it has one.
#[allow(clippy::too_many_arguments)]
fn run_draw(buf: &mut [u8], stride: usize, bpp: usize, pen256: i64, baseline: usize, s: &str, c: &AColor, px: usize, bold: bool, face: u32, size4: u16, spacing256: i64) {
    if face != 0 {
        (host().draw_face_pen)(buf, stride, bpp, pen256, baseline, s.as_bytes(), c, px4_of(px, size4), face, weight(bold), spacing256);
    } else {
        (host().draw_text_prop_pen_w)(buf, stride, bpp, pen256, baseline, s.as_bytes(), c, px, weight(bold), spacing256);
    }
}

/// The face draws its own italic (a real italic face): no slanting.
fn real_italic(face: u32) -> bool {
    face != 0 && (host().face_info)(face) & 1 != 0
}

/// Text through its glyph coverage: drawn white on black into a scratch strip, then mixed
/// in with colour `c`. Used for what the plain font drawer cannot do: `spacing` (letter
/// spacing, 1/16 px per character), `italic` (rows sheared to the right above the baseline,
/// a synthetic oblique) and `blur` (text shadows: three box passes ~ a Gaussian).
#[allow(clippy::too_many_arguments)]
fn text_fx(t: &mut Target, clip: Clip, x: i32, sub: u8, y: i32, s: &str, px: u16, bold: bool, face: u32, size4: u16, c: Color, italic: bool, spacing: i16, blur: i32) {
    let px = px.max(4) as usize;
    let italic = italic && !real_italic(face);
    let blur = blur.clamp(0, 40);
    let chars = s.chars().count() as i32;
    let width = run_width(s, px, bold, face, size4) + (spacing as i32 * chars) / 16;
    // room for the blur and for the slant (about 1/5 of the height, both ways)
    let slant = if italic { px as i32 / 3 + 2 } else { 0 };
    let vpad = blur + 2;
    let pad = vpad + slant;
    let top = y - px as i32 / 4 - vpad;
    let rows = ((px as i32 * 5) / 4 + px as i32 / 2 + 2 * vpad) as usize;
    let ws = (width.max(1) + px as i32 + 2 * pad) as usize;
    let left = x - pad;
    if c.a == 0 || width <= 0 || ws > 8192 || rows > 2048 || empty(inter(clip, (left, top, left + ws as i32, top + rows as i32))) {
        return;
    }
    // white text on black: the green byte is the glyph coverage
    let mut sb = alloc::vec![0u8; ws * rows * 4];
    let base = (y + (px as i32 * 4) / 5 - top).max(0) as usize;
    run_draw(&mut sb, ws, 4, ((pad as i64) << 8) + sub as i64 * 4, base, s, &AColor::new(255, 255, 255), px, bold, face, size4, spacing as i64 * 16);
    let mut cov: Vec<u16> = sb.chunks_exact(4).map(|p| p[1] as u16).collect();
    drop(sb);
    if blur > 0 {
        // box blur of radius r, rows then columns, three times
        let r = ((blur + 1) / 3).max(1) as usize;
        let n = (2 * r + 1) as u32;
        let mut tmp = alloc::vec![0u16; cov.len()];
        for _ in 0..3 {
            for row in 0..rows {
                let line = &cov[row * ws..(row + 1) * ws];
                let out = &mut tmp[row * ws..(row + 1) * ws];
                let mut sum: u32 = 0;
                for i in 0..ws.min(r + 1) {
                    sum += line[i] as u32;
                }
                for i in 0..ws {
                    out[i] = (sum / n) as u16;
                    if i + r + 1 < ws {
                        sum += line[i + r + 1] as u32;
                    }
                    if i >= r {
                        sum -= line[i - r] as u32;
                    }
                }
            }
            for col in 0..ws {
                let mut sum: u32 = 0;
                for i in 0..rows.min(r + 1) {
                    sum += tmp[i * ws + col] as u32;
                }
                for i in 0..rows {
                    cov[i * ws + col] = (sum / n) as u16;
                    if i + r + 1 < rows {
                        sum += tmp[(i + r + 1) * ws + col] as u32;
                    }
                    if i >= r {
                        sum -= tmp[(i - r) * ws + col] as u32;
                    }
                }
            }
        }
    }
    let (bpp, stride) = (t.bpp, t.stride);
    let buf_h = (t.buf.len() / (stride * bpp)) as i32;
    let col = ac(c);
    let src = ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;
    let alpha = c.a as u32 + (c.a as u32 >> 7);
    for row in 0..rows {
        let py = top + row as i32;
        if py < clip.1.max(0) || py >= clip.3.min(buf_h) {
            continue;
        }
        // italic: this row moves right above the baseline, left below it (13/64 ~ 11.5 degrees)
        let shift = if italic { ((base as i32 - row as i32) * 13) >> 6 } else { 0 };
        let row_left = left + shift;
        let (x0, x1) = (row_left.max(clip.0).max(0), (row_left + ws as i32).min(clip.2).min(stride as i32));
        if x1 <= x0 {
            continue;
        }
        let o = (py as usize * stride + x0 as usize) * bpp;
        let line = &cov[row * ws + (x0 - row_left) as usize..row * ws + (x1 - row_left) as usize];
        for (pxl, &cv) in t.buf[o..o + (x1 - x0) as usize * bpp].chunks_exact_mut(bpp).zip(line.iter()) {
            let a = ((cv as u32 + (cv as u32 >> 7)) * alpha) >> 8;
            if a == 0 {
                continue;
            }
            if bpp == 4 {
                px_blend(pxl, src, a);
            } else {
                let ia = 256 - a;
                pxl[0] = ((pxl[0] as u32 * ia + col.b as u32 * a) >> 8) as u8;
                if bpp > 1 {
                    pxl[1] = ((pxl[1] as u32 * ia + col.g as u32 * a) >> 8) as u8;
                }
                if bpp > 2 {
                    pxl[2] = ((pxl[2] as u32 * ia + col.r as u32 * a) >> 8) as u8;
                }
            }
        }
    }
}

/// An underline / line-through / overline: `style` 0 solid, 1 double, 2 dotted, 3 dashed,
/// 4 wavy (the pattern starts at `x`, so a clipped repaint draws the same pixels).
#[allow(clippy::too_many_arguments)]
fn deco_line(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, thick: i32, c: Color, style: u8) {
    let th = thick.max(1);
    if w <= 0 || y + 4 * th + 4 < clip.1 || y - 2 * th - 4 > clip.3 {
        return;
    }
    match style {
        1 => {
            rect(t, clip, x, y, w, th, c);
            rect(t, clip, x, y + 2 * th, w, th, c);
        }
        2 | 3 => {
            let (on, off) = if style == 2 { (th, th) } else { (3 * th + 1, 2 * th) };
            let mut k = 0;
            while k < w {
                rect(t, clip, x + k, y, on.min(w - k), th, c);
                k += on + off;
            }
        }
        4 => {
            // a zigzag: `amp` px up and down, one px column at a time
            let amp = th + 1;
            let half = 2 * amp;
            let (i0, i1) = ((clip.0 - x).max(0), (clip.2 - x).min(w));
            for i in i0..i1 {
                let ph = i % (2 * half);
                let tri = if ph < half { ph } else { 2 * half - ph };
                rect(t, clip, x + i, y + tri * 2 * amp / half - amp + amp / 2, 1, th + 1, c);
            }
        }
        _ => rect(t, clip, x, y, w, th, c),
    }
}

/// One pixel of a 32-bit row: `src` = 0x00RRGGBB, `a` = 0..=256.
#[inline(always)]
fn px_blend(px: &mut [u8], src: u32, a: u32) {
    if a >= 256 {
        px.copy_from_slice(&(src | 0xff00_0000).to_le_bytes());
        return;
    }
    let ia = 256 - a;
    let d = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
    let rb = (((d & 0x00ff_00ff) * ia + (src & 0x00ff_00ff) * a) >> 8) & 0x00ff_00ff;
    let g = ((((d >> 8) & 0xff) * ia + ((src >> 8) & 0xff) * a) >> 8) & 0xff;
    px.copy_from_slice(&(rb | (g << 8) | (d & 0xff00_0000)).to_le_bytes());
}

/// Integer square root (floor). Per-pixel painters use it instead of f32 sqrt: the i686
/// target has no SSE, and under QEMU every x87 operation is emulated (a 170x96 conic
/// gradient took 42 ms with atan2f, a blurred shadow ring 5 ms with sqrtf).
#[inline]
fn isqrt(n: u32) -> u32 {
    n.isqrt()
}

/// Clockwise angle of (right, down) from straight up, 0..65536 = one turn. Integer:
/// atan(z) ~ z * (pi/4 + 0.273 * (1 - z)) on one octant (off by < 0.25 degrees).
#[inline]
fn turn16(right: i32, down: i32) -> u32 {
    let (xu, yr) = (-down, right);
    let (ax, ay) = (xu.unsigned_abs(), yr.unsigned_abs());
    let (lo, hi) = if ax >= ay { (ay, ax) } else { (ax, ay) };
    if hi == 0 {
        return 0;
    }
    // keep lo << 12 inside u32
    let (lo, hi) = if hi > 0x000f_ffff { (lo >> 12, (hi >> 12).max(1)) } else { (lo, hi) };
    let z = (lo << 12) / hi;
    let a = (z * (8192 + ((2847 * (4096 - z)) >> 12))) >> 12;
    let phi = if ax >= ay { a } else { 16384 - a };
    match (xu >= 0, yr >= 0) {
        (true, true) => phi,
        (false, true) => 32768 - phi,
        (false, false) => 32768 + phi,
        (true, false) => (65536 - phi) & 0xffff,
    }
}

/// Any CSS gradient (layout::paint::GradSpec) into the box, cut to `radius` corners.
#[allow(clippy::too_many_arguments)]
fn grad_paint(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, spec: &crate::layout::paint::GradSpec, radius: i32) {
    use crate::layout::paint::GradGeom;
    let r = inter(clip, (x, y, x + w, y + h));
    if empty(r) || spec.lut.is_empty() || w <= 0 || h <= 0 {
        return;
    }
    let radius = if (host().use_rounded_corners)() { radius.min(w / 2).min(h / 2).max(0) } else { 0 };
    let n = spec.lut.len() as i64;
    let (bpp, stride) = (t.bpp, t.stride);
    // table index of a gradient position, in 16.16 fixed point over the whole table
    let scale = spec.inv * n as f32 * 65536.0;
    let to_fix = |v: f32| -> i64 {
        // far outside: clamp before the cast (the table clamps / wraps anyway)
        if v > 1.0e12 {
            1_000_000_000_000
        } else if v < -1.0e12 {
            -1_000_000_000_000
        } else {
            v as i64
        }
    };
    let index = |tt: f32| -> i64 { to_fix((tt - spec.t0) * scale) };
    // index = t * mul + add, for the integer paths (t in 1/1024 or 1/65536 units)
    let (mul, add) = (to_fix(scale), to_fix(-spec.t0 * scale));
    // Beyond the final transparent stop a non-repeating glow contributes
    // nothing. Invert the same fixed-point lookup once, rounding up, so
    // even clipped paints skip exactly the same pixels.
    let radial_end = if matches!(spec.geom, GradGeom::Radial { .. })
        && !spec.repeat && mul > 0 && spec.lut[n as usize - 1] >> 24 == 0
    {
        let limit = (((n - 1) << 16) - add).max(0);
        let distance = ((limit * 1024 + mul - 1) / mul).min(65535) as u32;
        distance * distance
    } else {
        u32::MAX
    };
    let pick = |fix: i64| -> u32 {
        let i = fix >> 16;
        let i = if spec.repeat { i.rem_euclid(n) } else if i < 0 { 0 } else if i >= n { n - 1 } else { i };
        spec.lut[i as usize]
    };
    let small = |v: f32| -> i32 {
        if v > 32000.0 {
            32000
        } else if v < -32000.0 {
            -32000
        } else {
            v as i32
        }
    };
    for py in r.1..r.3 {
        let start = (py as usize * stride + r.0 as usize) * bpp;
        let end = (py as usize * stride + r.2 as usize) * bpp;
        if end > t.buf.len() {
            break;
        }
        let k = py - y;
        let band = radius > 0 && (k < radius || k >= h - radius);
        let fy = (py - y) as f32 + 0.5;
        // the box's first column: every pixel is that + whole steps, so a paint cut by a
        // clip (repaint bands and boxes) gives exactly the pixels of the whole paint
        let fx0 = 0.5f32;
        // per row: where the first pixel is, and the step to the next one
        //   linear: table index (16.16) + step
        //   radial: (u, v) = offset from the centre in radii, x 1024, + the step of u
        //   conic:  (right, down) = offset from the centre in 1/16 px
        let (mut fix, step, v2, from16) = match spec.geom {
            GradGeom::Linear { x0, y0, ux, uy } => (index((fx0 - x0) * ux + (fy - y0) * uy), to_fix(ux * scale), 0u32, 0u32),
            GradGeom::Radial { cx, cy, irx, iry } => {
                let v = small((fy - cy) * iry * 1024.0);
                (to_fix((fx0 - cx) * irx * 1024.0 * 65536.0), to_fix(irx * 1024.0 * 65536.0), (v * v) as u32, 0)
            }
            GradGeom::Conic { cx, cy, from } => {
                let f = from / 360.0;
                (small((fx0 - cx) * 16.0) as i64, 16, small((fy - cy) * 16.0) as u32, (((f - libm::floorf(f)) * 65536.0) as u32) & 0xffff)
            }
        };
        if matches!(spec.geom, GradGeom::Radial { .. }) && v2 >= radial_end {
            continue;
        }
        fix += (r.0 - x) as i64 * step;
        let row = &mut t.buf[start..end];
        for (i, px) in row.chunks_exact_mut(bpp).enumerate() {
            let pxi = r.0 + i as i32;
            let c = match spec.geom {
                GradGeom::Linear { .. } => pick(fix),
                GradGeom::Radial { .. } => {
                    let u = (fix >> 16).clamp(-32000, 32000) as i32;
                    // t x 1024
                    let distance2 = (u * u) as u32 + v2;
                    if distance2 >= radial_end {
                        fix += step;
                        continue;
                    }
                    let tt = isqrt(distance2) as i64;
                    pick(((tt * mul) >> 10) + add)
                }
                GradGeom::Conic { .. } => {
                    let a = turn16(fix as i32, v2 as i32).wrapping_sub(from16) & 0xffff;
                    pick(((a as i64 * mul) >> 16) + add)
                }
            };
            fix += step;
            let mut a = c >> 24;
            if a == 0 {
                continue;
            }
            a += a >> 7;
            if band && (pxi < x + radius || pxi >= x + w - radius) {
                a = (a * rr_cov(pxi, py, x, y, w, h, radius)) >> 8;
                if a == 0 {
                    continue;
                }
            }
            if bpp == 4 {
                px_blend(px, c & 0x00ff_ffff, a);
            } else {
                let ia = 256 - a;
                let (cr, cg, cb) = ((c >> 16) & 0xff, (c >> 8) & 0xff, c & 0xff);
                px[0] = ((px[0] as u32 * ia + cb * a) >> 8) as u8;
                if bpp > 1 {
                    px[1] = ((px[1] as u32 * ia + cg * a) >> 8) as u8;
                }
                if bpp > 2 {
                    px[2] = ((px[2] as u32 * ia + cr * a) >> 8) as u8;
                }
            }
        }
    }
}

/// Coverage (0..=256) of a rounded rect blurred by `blur` px at a pixel centre: 256 well
/// inside, 0 well outside, an S-curve across the edge (2 * blur wide; `blur` 0 = a 1 px
/// anti-aliased edge). The distance to the shape gives the rounded look of real blur.
/// Integer math in 1/8 px.
#[inline]
fn soft_cov(px: i32, py: i32, s: (i32, i32, i32, i32, i32), blur: i32) -> u32 {
    let (x, y, w, h, r) = s;
    let r8 = 8 * r.min(w / 2).min(h / 2).max(0);
    let qx = (8 * (px - x) + 4 - 4 * w).abs() - (4 * w - r8);
    let qy = (8 * (py - y) + 4 - 4 * h).abs() - (4 * h - r8);
    let b8 = 8 * blur;
    let lim = if blur > 0 { b8 } else { 4 };
    // the distance is at least max(qx, qy) - r
    if qx - r8 >= lim || qy - r8 >= lim {
        return 0;
    }
    let d8 = if qx > 0 && qy > 0 { isqrt((qx * qx + qy * qy) as u32) as i32 - r8 } else { qx.max(qy) - r8 };
    if blur <= 0 {
        return ((4 - d8).clamp(0, 8) * 32) as u32;
    }
    if d8 >= b8 {
        return 0;
    }
    if d8 <= -b8 {
        return 256;
    }
    // smoothstep of u = 0..256
    let u = ((b8 - d8) * 128 / b8) as u32;
    (u * u * (768 - 2 * u)) >> 16
}

/// `box-shadow` (see Item::Shadow): `shape` blurred, outside the `hole` box (outer shadow),
/// or everything but the blurred shape inside the hole box (inset shadow).
fn shadow_paint(t: &mut Target, clip: Clip, shape: (i32, i32, i32, i32, i32), blur: i32, c: Color, inset: bool, hole: (i32, i32, i32, i32, i32)) {
    if c.a == 0 {
        return;
    }
    let (sx, sy, sw, sh, _) = shape;
    let (hx, hy, hw, hh, hr) = hole;
    let hr = hr.min(hw / 2).min(hh / 2).max(0);
    let area = if inset { (hx, hy, hx + hw, hy + hh) } else { (sx - blur, sy - blur, sx + sw + blur, sy + sh + blur) };
    let r = inter(clip, area);
    if empty(r) {
        return;
    }
    let (bpp, stride) = (t.bpp, t.stride);
    let col = ac(c);
    let src = ((c.r as u32) << 16) | ((c.g as u32) << 8) | c.b as u32;
    let alpha = c.a as u32 + (c.a as u32 >> 7);
    for py in r.1..r.3 {
        // spans of this row that can get shadow: (x0, x1)
        let mut spans: [(i32, i32); 2] = [(r.0, r.2), (0, 0)];
        if inset {
            // deep inside the light shape nothing is drawn
            if py >= sy + blur && py < sy + sh - blur && sw > 2 * blur {
                spans = [(r.0, (sx + blur).min(r.2)), ((sx + sw - blur).max(r.0), r.2)];
            }
        } else if py >= hy + hr && py < hy + hh - hr {
            // the straight part of the box covers everything between its sides
            spans = [(r.0, hx.min(r.2)), ((hx + hw).max(r.0), r.2)];
        }
        for &(x0, x1) in spans.iter() {
            if x1 <= x0 {
                continue;
            }
            let start = (py as usize * stride + x0 as usize) * bpp;
            let end = (py as usize * stride + x1 as usize) * bpp;
            if end > t.buf.len() {
                return;
            }
            let row = &mut t.buf[start..end];
            for (i, px) in row.chunks_exact_mut(bpp).enumerate() {
                let pxi = x0 + i as i32;
                let cov = soft_cov(pxi, py, shape, blur);
                let mut a = if inset { 256 - cov } else { cov };
                if a == 0 {
                    continue;
                }
                let inside = rr_cov(pxi, py, hx, hy, hw, hh, hr);
                a = if inset { (a * inside) >> 8 } else { (a * (256 - inside)) >> 8 };
                a = (a * alpha) >> 8;
                if a == 0 {
                    continue;
                }
                if bpp == 4 {
                    px_blend(px, src, a);
                } else {
                    let ia = 256 - a;
                    px[0] = ((px[0] as u32 * ia + col.b as u32 * a) >> 8) as u8;
                    if bpp > 1 {
                        px[1] = ((px[1] as u32 * ia + col.g as u32 * a) >> 8) as u8;
                    }
                    if bpp > 2 {
                        px[2] = ((px[2] as u32 * ia + col.r as u32 * a) >> 8) as u8;
                    }
                }
            }
        }
    }
}

fn weight(bold: bool) -> Weight {
    if bold {
        Weight::Bold
    } else {
        Weight::Regular
    }
}

/// Draws one line of text with its top at `y`, clipped to `clip` by whole characters.
pub fn text(t: &mut Target, clip: Clip, x: i32, y: i32, s: &str, px: u16, bold: bool, c: Color) -> i32 {
    text_sub(t, clip, x, 0, y, s, px, bold, c)
}

/// `text` starting `sub` / 64 px right of `x` (a run laid out between two pixels: drawn from its exact pen).
#[allow(clippy::too_many_arguments)]
pub fn text_sub(t: &mut Target, clip: Clip, x: i32, sub: u8, y: i32, s: &str, px: u16, bold: bool, c: Color) -> i32 {
    text_face(t, clip, x, sub, y, s, px, bold, 0, 0, c)
}

/// `text_sub` in text face `face` (`layout::font_key`; 0 = the UI font of `bold`) at `size4` (1/4 px, 0 = `px`).
#[allow(clippy::too_many_arguments)]
pub fn text_face(t: &mut Target, clip: Clip, x: i32, sub: u8, y: i32, s: &str, px: u16, bold: bool, face: u32, size4: u16, c: Color) -> i32 {
    let px = px.max(4) as usize;
    let h = (px as i32 * 5) / 4;
    if y + h + px as i32 / 4 <= clip.1 || y - px as i32 / 4 >= clip.3 || c.a == 0 || s.is_empty() {
        return 0;
    }
    let wt = weight(bold);
    let (bpp, stride) = (t.bpp, t.stride);
    let buf_h = (t.buf.len() / (stride * bpp)) as i32;
    let width = run_width(s, px, bold, face, size4);
    let pad = px as i32;
    if x >= clip.2 || x + width + pad <= clip.0 {
        return 0;
    }
    // translucent text (rgba() colours, text inside an `opacity` box) is drawn solid into
    // a scratch copy and mixed back by its alpha (it used to be all or nothing)
    let translucent = c.a < 250;
    let baseline = y + (px as i32 * 4) / 5;
    let top = y - px as i32 / 4;
    let bottom = y + h + px as i32 / 4;
    // the font drawer cannot clip: a line that crosses a clip edge (a heading scrolling in,
    // a repaint band or box through its middle, the right edge of the view) is drawn whole
    // into a scratch strip and only the pixels inside the clip are copied back - the same
    // pixels as an unclipped draw, wherever the clip cuts it
    let cut = top < clip.1 || bottom > clip.3 || top < 0 || bottom > buf_h || x < clip.0 || x < 0 || x + width + pad / 2 > clip.2 || x + width + pad > stride as i32;
    if !cut && !translucent {
        if baseline < 0 {
            return 0;
        }
        run_draw(t.buf, stride, bpp, ((x as i64) << 8) + sub as i64 * 4, baseline as usize, s, &ac(c), px, bold, face, size4, 0);
        return width;
    }
    // a line far wider than any screen: only the part around the clip is drawn (whole
    // characters, the old way), so the strip stays small
    let (mut x, mut s, mut width) = (x, s, width);
    if width > 4096 {
        let left = clip.0.max(0);
        let mut skip = 0;
        for (i, ch) in s.char_indices() {
            let mut b = [0u8; 4];
            let cw = (host().measure_text_prop_w)(ch.encode_utf8(&mut b).as_bytes(), px, wt) as i32;
            if x + cw > left - pad {
                break;
            }
            x += cw;
            skip = i + ch.len_utf8();
        }
        s = &s[skip..];
        let room = (clip.2 + pad - x).max(0) as usize;
        s = &s[..(host().fit_prefix_px_w)(s.as_bytes(), px, room, wt)];
        if s.is_empty() {
            return 0;
        }
        width = run_width(s, px, bold, face, size4);
    }
    let rows = (bottom - top) as usize;
    let ws = (width + pad) as usize;
    // the strip starts as a copy of what is on screen under it (so glyph edges blend)
    let mut sb = alloc::vec![0u8; ws * rows * bpp];
    let (b0, b1) = (x.max(0), (x + ws as i32).min(stride as i32));
    if b1 <= b0 {
        return width;
    }
    let (off, len) = ((b0 - x) as usize, (b1 - b0) as usize);
    for r in 0..rows {
        let py = top + r as i32;
        if py >= 0 && py < buf_h {
            let o = (py as usize * stride + b0 as usize) * bpp;
            sb[(r * ws + off) * bpp..(r * ws + off + len) * bpp].copy_from_slice(&t.buf[o..o + len * bpp]);
        }
    }
    run_draw(&mut sb, ws, bpp, sub as i64 * 4, (baseline - top).max(0) as usize, s, &ac(c), px, bold, face, size4, 0);
    // columns / rows of the strip inside the clip (and the buffer)
    let (c0, c1) = (clip.1.max(0), clip.3.min(buf_h));
    let (k0, k1) = (clip.0.max(b0), clip.2.min(b1));
    if k1 <= k0 {
        return width;
    }
    let (koff, klen) = ((k0 - x) as usize, (k1 - k0) as usize);
    let a = c.a as i32 + (c.a as i32 >> 7);
    for r in 0..rows {
        let py = top + r as i32;
        if py < c0 || py >= c1 {
            continue;
        }
        let o = (py as usize * stride + k0 as usize) * bpp;
        let src = &sb[(r * ws + koff) * bpp..(r * ws + koff + klen) * bpp];
        let dst = &mut t.buf[o..o + klen * bpp];
        if !translucent {
            dst.copy_from_slice(src);
        } else {
            for (d, s) in dst.iter_mut().zip(src.iter()) {
                if *d != *s {
                    *d = (*d as i32 + (((*s as i32 - *d as i32) * a) >> 8)) as u8;
                }
            }
        }
    }
    width
}

/// The text measure of the device (Webly and the host tools): the appkit font through its outline hook, characters it
/// lacks mapped like they are drawn (`normalize_text`), widths in fractions (1/256 px) so a line measured word by
/// word is as wide as it is drawn.
pub struct FontMeasure;

impl crate::layout::TextMeasure for FontMeasure {
    fn width(&self, s: &str, px: f32, bold: bool) -> f32 {
        let px = ((px + 0.5) as usize).max(1);
        let n = normalize_text(s);
        let s = n.as_deref().unwrap_or(s);
        (host().measure_text_prop_w256)(s.as_bytes(), px, weight(bold)) as f32 / 256.0
    }
    fn width_face(&self, s: &str, px: f32, face: u32) -> f32 {
        let px4 = crate::layout::paint::size4(px) as usize;
        let n = normalize_text(s);
        let s = n.as_deref().unwrap_or(s);
        let bold = crate::layout::face_weight(face) >= 600;
        (host().measure_face_w256)(s.as_bytes(), px4, face, weight(bold)) as f32 / 256.0
    }
    fn generation(&self) -> u32 {
        crate::css::fonts::measure_gen()
    }
    fn line_metrics(&self, face: u32) -> Option<(f32, f32, f32)> {
        (host().face_metrics)(face).map(|(a, d, g)| (a as f32 / 65536.0, d as f32 / 65536.0, g as f32 / 65536.0))
    }
    fn kern(&self, face: u32, l: char, r: char, px: f32) -> f32 {
        let px4 = crate::layout::paint::size4(px) as usize;
        (host().face_kern)(face, l as u32, r as u32, px4) as f32 / 256.0
    }
    fn char_widths(&self, face: u32) -> Option<(f32, f32)> {
        (host().face_widths)(face).map(|(a, b)| (a as f32 / 65536.0, b as f32 / 65536.0))
    }
}

/// Maps characters the UI font does not have to close equivalents.
pub fn normalize_text(s: &str) -> Option<String> {
    if s.is_ascii() {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    for c in s.chars() {
        let cp = c as u32;
        // ASCII and Cyrillic: always in the font
        if cp < 0x80 || (0x0400..0x0460).contains(&cp) {
            out.push(c);
            continue;
        }
        let rep: Option<&str> = match c {
            // every kind of space is a plain space
            '\u{00A0}' | '\u{2000}'..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}' => Some(" "),
            // invisible: zero width, direction marks, soft hyphen, variation selectors, combining accents
            '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}' | '\u{FEFF}' | '\u{00AD}' | '\u{FE00}'..='\u{FE0F}' | '\u{0300}'..='\u{036F}' => Some(""),
            _ if (host().has_glyph)(cp) => None,
            // not in the font: the nearest thing that is
            '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}' | '\u{2032}' | '\u{00B4}' | '\u{02BC}' => Some("'"),
            '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{201F}' | '\u{2033}' => Some("\""),
            '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{2043}' => Some("-"),
            '\u{2026}' => Some("..."),
            '\u{2022}' | '\u{00B7}' | '\u{2027}' | '\u{25CF}' | '\u{2219}' | '\u{2023}' => Some("*"),
            '\u{2190}' | '\u{2B05}' | '\u{27F5}' => Some("<-"),
            '\u{2192}' | '\u{27A1}' | '\u{27F6}' | '\u{2794}' => Some("->"),
            '\u{00A9}' => Some("(c)"),
            '\u{00AE}' => Some("(R)"),
            '\u{2122}' => Some("TM"),
            '\u{00D7}' | '\u{2715}' | '\u{2716}' | '\u{274C}' | '\u{2573}' => Some("x"),
            '\u{2039}' => Some("<"),
            '\u{203A}' => Some(">"),
            // symbols the font draws in another shape
            '\u{2B50}' | '\u{2728}' | '\u{1F31F}' => Some("\u{2605}"),
            '\u{2705}' | '\u{2611}' => Some("\u{2714}"),
            '\u{1F642}' | '\u{1F60A}' => Some("\u{263A}"),
            '\u{1F641}' => Some("\u{2639}"),
            '\u{1F44D}' => Some("+1"),
            '\u{2764}' | '\u{1F9E1}' | '\u{1F49B}' | '\u{1F49A}' | '\u{1F499}' | '\u{1F49C}' => Some("\u{2665}"),
            _ => None,
        };
        match rep {
            // (a replacement the font also lacks falls back once more)
            Some(r) => {
                let ok = r.chars().all(|x| (x as u32) < 0x80 || (host().has_glyph)(x as u32));
                out.push_str(if ok { r } else { "*" });
                changed = true;
            }
            None => out.push(c),
        }
    }
    if changed {
        Some(out)
    } else {
        None
    }
}

/// Border line kinds, numbered as `BorderStyle` (V6).
const BS_SOLID: u8 = 2;
const BS_DASHED: u8 = 3;
const BS_DOTTED: u8 = 4;
const BS_DOUBLE: u8 = 5;
const BS_GROOVE: u8 = 6;
const BS_RIDGE: u8 = 7;
const BS_INSET: u8 = 8;
const BS_OUTSET: u8 = 9;

#[allow(clippy::too_many_arguments)]
fn border(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, wd: [i32; 4], col: [Color; 4], radius: i32, radii: Option<&[(i32, i32); 4]>, st: [u8; 4]) {
    if w <= 0 || h <= 0 {
        return;
    }
    let on = [0, 1, 2, 3].map(|i| wd[i] > 0 && col[i].a > 0 && st[i] >= BS_SOLID);
    if !on.iter().any(|&b| b) {
        return;
    }
    let solid = (0..4).all(|i| !on[i] || st[i] == BS_SOLID);
    if let Some(r) = radii {
        border_any(t, clip, x, y, w, h, wd, col, *r, st, on);
        return;
    }
    let uniform = wd.iter().all(|&v| v == wd[0]) && col.iter().all(|&c| c == col[0]) && on.iter().all(|&b| b);
    let inside = x >= clip.0 && y >= clip.1 && x + w <= clip.2 && y + h <= clip.3;
    if uniform && solid && radius > 0 && inside && col[0].a == 255 {
        if let Some(draw) = host().draw_rounded_rect_thick {
            draw(t.buf, t.stride, t.bpp, x as usize, y as usize, w as usize, h as usize, radius as usize, wd[0] as usize, &ac(col[0]));
            return;
        }
    }
    if uniform && solid && radius > 0 {
        // clipped or translucent: the same ring, cut to the clip (was 4 straight segments
        // without corners: Apple's pill "Buy" button lost its round ends at a clip edge)
        rrect_aa(t, clip, x, y, w, h, radius, wd[0], col[0]);
        return;
    }
    // square corners, solid lines, and where two sides meet they look the same: four rects (the corners go
    // with the top and the bottom); anything else is worked out per pixel
    let meet = [(0usize, 3usize), (0, 1), (2, 1), (2, 3)];
    let plain = radius <= 0 && solid && meet.iter().all(|&(a, b)| wd[a] <= 0 || wd[b] <= 0 || (on[a] == on[b] && (!on[a] || col[a] == col[b])));
    if !plain {
        let r = radius.max(0);
        border_any(t, clip, x, y, w, h, wd, col, [(r, r); 4], st, on);
        return;
    }
    let (tw, rw, bw, lw) = (wd[0].max(0), wd[1].max(0), wd[2].max(0), wd[3].max(0));
    if on[0] {
        rect(t, clip, x, y, w, tw, col[0]);
    }
    if on[2] {
        rect(t, clip, x, y + h - bw, w, bw, col[2]);
    }
    let mid = h - tw - bw;
    if on[3] && mid > 0 {
        rect(t, clip, x, y + tw, lw, mid, col[3]);
    }
    if on[1] && mid > 0 {
        rect(t, clip, x + w - rw, y + tw, rw, mid, col[1]);
    }
}

/// Integer square root of a u64 (floor).
fn isqrt64(n: u64) -> u64 {
    n.isqrt()
}

/// The darker or lighter side of a 3D border (`inset` / `outset` / `groove` / `ridge`): Blink's `Color::Dark` /
/// `Light` (the brightest channel 0.33 down or up, the others in step), black as Chrome paints it (#545454 dark,
/// #a8a8a8 light; measured), in whole numbers.
fn shade3d(c: Color, darker: bool) -> Color {
    let (r, g, b) = (c.r as i64, c.g as i64, c.b as i64);
    let v = r.max(g).max(b);
    if v == 0 {
        let k = if darker { 0x54 } else { 0xa8 };
        return Color { r: k, g: k, b: k, a: c.a };
    }
    let (num, den) = if darker { ((100 * v - 8415).max(0), 100 * v) } else { ((100 * v + 8415).min(25500), 100 * v) };
    let f = |ch: i64| ((ch * num * 256) / (den * 255)).clamp(0, 255) as u8;
    Color { r: f(r), g: f(g), b: f(b), a: c.a }
}

/// The corner radii made to fit the box (CSS Backgrounds 5.5: all of them smaller together when two on a side
/// would overlap), each at most 4000 px.
fn fit_radii(rad: [(i32, i32); 4], w: i32, h: i32) -> [(i32, i32); 4] {
    let mut r = rad.map(|(a, b)| if a > 0 && b > 0 { (a.min(4000), b.min(4000)) } else { (0, 0) });
    // the smallest of side / (sum of its two radii), as num / den
    let (mut num, mut den) = (1i64, 1i64);
    for (len, a, b) in [(w, r[0].0, r[1].0), (w, r[3].0, r[2].0), (h, r[0].1, r[3].1), (h, r[1].1, r[2].1)] {
        let sum = (a + b) as i64;
        if sum > len as i64 && (len as i64) * den < num * sum {
            num = len.max(0) as i64;
            den = sum;
        }
    }
    if num < den {
        for v in r.iter_mut() {
            *v = ((v.0 as i64 * num / den) as i32, (v.1 as i64 * num / den) as i32);
            if v.0 <= 0 || v.1 <= 0 {
                *v = (0, 0);
            }
        }
    }
    r
}

/// Coverage (0..=255) of the rounded rect `a` (x, y, w, h) with the corner radii `rad` (top-left first; an ellipse
/// each) for pixels x0..x1 of row `py`, into `out`: whole numbers, four sub-rows per pixel, the curve's edge cut
/// exactly across a pixel (V6: borders, rounded backgrounds and clips). The same pixels whichever piece is painted.
fn rrect_row(py: i32, x0: i32, x1: i32, a: (i32, i32, i32, i32), rad: &[(i32, i32); 4], out: &mut [u8]) {
    let (ax, ay, aw, ah) = a;
    let n = (x1 - x0).max(0) as usize;
    let out = &mut out[..n];
    if aw <= 0 || ah <= 0 || py < ay || py >= ay + ah {
        out.fill(0);
        return;
    }
    let lo = (ax - x0).clamp(0, n as i32) as usize;
    let hi = (ax + aw - x0).clamp(0, n as i32) as usize;
    out[..lo].fill(0);
    out[lo..hi].fill(255);
    out[hi..].fill(0);
    for (i, &(rx, ry)) in rad.iter().enumerate() {
        if rx <= 0 || ry <= 0 {
            continue;
        }
        let top = i < 2;
        let left = i == 0 || i == 3;
        let (zy0, zy1) = if top { (ay, ay + ry) } else { (ay + ah - ry, ay + ah) };
        if py < zy0 || py >= zy1 {
            continue;
        }
        let (zx0, zx1) = if left { (ax, ax + rx) } else { (ax + aw - rx, ax + aw) };
        let (s0, s1) = (zx0.max(x0), zx1.min(x1));
        if s1 <= s0 {
            continue;
        }
        let cx = (if left { ax + rx } else { ax + aw - rx }) as i64 * 64;
        let cy = (if top { ay + ry } else { ay + ah - ry }) as i64 * 64;
        let (rx64, ry64) = (rx as i64 * 64, ry as i64 * 64);
        // where the curve crosses each sub-row (None = the sub-row is past the curve)
        let mut edge = [None; 4];
        for (k, e) in edge.iter_mut().enumerate() {
            let dy = (cy - (py as i64 * 64 + 8 + 16 * k as i64)).abs();
            if dy < ry64 {
                let half = rx64 * isqrt64((ry64 * ry64 - dy * dy) as u64) as i64 / ry64;
                *e = Some(if left { cx - half } else { cx + half });
            }
        }
        for px in s0..s1 {
            let p = px as i64 * 64;
            let mut sum = 0i64;
            for e in edge.iter().flatten() {
                sum += if left { (p + 64 - e).clamp(0, 64) } else { (e - p).clamp(0, 64) };
            }
            let v = (sum * 255 / 256) as u8;
            let o = &mut out[(px - x0) as usize];
            if v < *o {
                *o = v;
            }
        }
    }
}

/// Where the dashes (or dots) of a border side lie (Blink's dash and gap lengths, the gap stretched so the side
/// starts and ends with one): `n` of them, `d64` long (1/64 px), one every `p64`.
struct Dashes {
    n: i64,
    d64: i64,
    p64: i64,
    round: bool,
    /// square dots (thin `dotted`): on whole pixels
    dots: bool,
    th: i64,
}

fn dash_plan(len: i32, th: i32, dotted: bool) -> Option<Dashes> {
    let th = th.max(1) as i64;
    let len64 = len.max(0) as i64 * 64;
    let (d, g) = if dotted { (th, th) } else { (th * if th >= 3 { 2 } else { 3 }, th * if (3..6).contains(&th) { 1 } else { 2 }) };
    let (d64, g64) = (d * 64, g * 64);
    if len64 <= 2 * d64 {
        // too short for two: one line
        return None;
    }
    let n0 = ((len64 + g64) / (d64 + g64)).max(2);
    let gap = |n: i64| (len64 - n * d64) / (n - 1);
    let (g0, g1) = (gap(n0), gap(n0 + 1));
    let n = if g1 > 0 && (g1 - g64).abs() < (g0 - g64).abs() { n0 + 1 } else { n0 };
    Some(Dashes { n, d64, p64: d64 + gap(n).max(0), round: dotted && th >= 3, dots: dotted && th < 3, th })
}

impl Dashes {
    /// Coverage (0..=256) at a pixel `along` the side and `depth` into it.
    fn cov(&self, along: i32, depth: i32) -> u32 {
        let a = along as i64 * 64;
        if self.round {
            // round dots of the line's width: the nearest one's disc
            let mid = a + 32;
            let k = ((mid - self.d64 / 2 + self.p64 / 2) / self.p64).clamp(0, self.n - 1);
            let dx = mid - (k * self.p64 + self.d64 / 2);
            let dy = depth as i64 * 64 + 32 - self.th * 32;
            let d = isqrt64((dx * dx + dy * dy) as u64) as i64;
            return (128 + (self.th * 32 - d) * 4).clamp(0, 256) as u32;
        }
        if self.dots {
            // thin dots sit on whole pixels (as Chrome's): one gap a pixel longer here and there
            let k0 = (a / self.p64).max(0);
            for k in k0.saturating_sub(1)..(k0 + 2).min(self.n) {
                let s = (k * self.p64 + 32) / 64;
                if (along as i64) >= s && (along as i64) < s + self.th {
                    return 256;
                }
            }
            return 0;
        }
        let b = a + 64;
        let k0 = (a / self.p64).max(0);
        let mut c = 0;
        for k in k0..(k0 + 2).min(self.n) {
            let s = k * self.p64;
            c += (b.min(s + self.d64) - a.max(s)).max(0);
        }
        (c * 4).min(256) as u32
    }
}

/// A border of any kind (V6): square or rounded (elliptical) corners, sides of their own widths, colours and line
/// kinds (dashed, dotted, double, groove, ridge, inset, outset), and where two sides meet the corner is cut along
/// the line from the outer corner to the inner one, smoothed. Worked out per pixel of the ring only, from page
/// coordinates: the same pixels painted whole or in pieces.
#[allow(clippy::too_many_arguments)]
fn border_any(t: &mut Target, clip: Clip, x: i32, y: i32, w: i32, h: i32, wd: [i32; 4], col: [Color; 4], rad: [(i32, i32); 4], st: [u8; 4], on: [bool; 4]) {
    let cl = inter(clip, (x, y, x + w, y + h));
    if empty(cl) {
        return;
    }
    let wd = wd.map(|v| v.clamp(0, 4000));
    let rad = fit_radii(rad, w, h);
    // the box inset by k/6 of every side's width (k = 0 the outer edge, 6 the inner one), its radii less the insets
    const LEVELS: [i32; 5] = [0, 2, 3, 4, 6];
    let shape = |k: i32| -> ((i32, i32, i32, i32), [(i32, i32); 4]) {
        let d = wd.map(|v| (v * k + 3) / 6);
        let r = (x + d[3], y + d[0], (w - d[1] - d[3]).max(0), (h - d[0] - d[2]).max(0));
        let side = [(3, 0), (1, 0), (1, 2), (3, 2)];
        let mut rr = rad;
        for i in 0..4 {
            let (a, b) = (rad[i].0 - d[side[i].0], rad[i].1 - d[side[i].1]);
            rr[i] = if a > 0 && b > 0 { (a, b) } else { (0, 0) };
        }
        (r, rr)
    };
    let shapes = LEVELS.map(shape);
    let (inner, irad) = shapes[4];
    let need_thirds = (0..4).any(|i| on[i] && st[i] == BS_DOUBLE && wd[i] >= 3);
    let need_half = (0..4).any(|i| on[i] && matches!(st[i], BS_GROOVE | BS_RIDGE));
    // the two sides of each corner (top-left, top-right, bottom-right, bottom-left) and the length of its cut
    let meet = [(0usize, 3usize), (0, 1), (2, 1), (2, 3)];
    let cut = meet.map(|(a, b)| {
        let (ta, tb) = (wd[a] as i64, wd[b] as i64);
        isqrt64((256 * (ta * ta + tb * tb)) as u64) as i64
    });
    // a 3D side as `inset` paints it ([0]) and as `outset` ([1]): top and left darker in `inset`
    let mut shade = [[Color::TRANSPARENT; 2]; 4];
    for i in 0..4 {
        if on[i] && st[i] >= BS_GROOVE {
            let tl = i == 0 || i == 3;
            shade[i] = [shade3d(col[i], tl), shade3d(col[i], !tl)];
        }
    }
    let dashes = [0usize, 1, 2, 3].map(|i| if on[i] && matches!(st[i], BS_DASHED | BS_DOTTED) { dash_plan(if i % 2 == 0 { w } else { h }, wd[i], st[i] == BS_DOTTED) } else { None });
    let n = (cl.2 - cl.0) as usize;
    let mut rows: Vec<u8> = Vec::new();
    if rows.try_reserve_exact(n * 5).is_err() {
        return;
    }
    rows.resize(n * 5, 0);
    let (buf, stride, bpp) = (&mut *t.buf, t.stride, t.bpp);
    for py in cl.1..cl.3 {
        // the parts of the row the ring can reach: the whole row above and below the inner box, else from the
        // edges to the inner box (and into it as far as its rounded corners reach on this row)
        let mut spans = [(x, x + w), (0, 0)];
        if inner.2 > 0 && inner.3 > 0 && py >= inner.1 && py < inner.1 + inner.3 {
            let zone = |i: usize| -> i32 {
                let (rx, ry) = irad[i];
                let hit = if i < 2 { py < inner.1 + ry } else { py >= inner.1 + inner.3 - ry };
                if hit { rx } else { 0 }
            };
            let le = inner.0 + zone(0).max(zone(3));
            let rs = inner.0 + inner.2 - zone(1).max(zone(2));
            if le < rs {
                spans = [(x, le), (rs, x + w)];
            }
        }
        for &(a0, a1) in &spans {
            let (s0, s1) = (a0.max(cl.0), a1.min(cl.2));
            if s1 <= s0 {
                continue;
            }
            let m = (s1 - s0) as usize;
            for (li, &k) in LEVELS.iter().enumerate() {
                if ((k == 2 || k == 4) && !need_thirds) || (k == 3 && !need_half) {
                    continue;
                }
                let (r, rr) = &shapes[li];
                rrect_row(py, s0, s1, *r, rr, &mut rows[li * n..li * n + m]);
            }
            for px in s0..s1 {
                let i = (px - s0) as usize;
                let lv = |l: usize| rows[l * n + i] as u32;
                let band = |a: usize, b: usize| lv(a) * (255 - lv(b)) / 255;
                let ring = band(0, 4);
                if ring == 0 {
                    continue;
                }
                // which side the pixel is on: a side owns what lies on its side of the cuts at both its ends (the
                // line from each outer corner to the inner one; smoothed across the pixel)
                let (l, t2, r2, b2) = ((px - x) as i64, (py - y) as i64, (x + w - 1 - px) as i64, (y + h - 1 - py) as i64);
                let m = [(l, t2), (r2, t2), (r2, b2), (l, b2)];
                let mut part = [0i64; 4];
                // a corner's cut only splits its own corner square (and the inner box's rounded corner beside it);
                // the straight bands belong to their side (V8: a wide outset button had its top band mixed with the
                // bottom colour, both bottom cuts "seeing" it)
                let corner = |c: usize, part: &mut [i64; 4]| {
                    let (u, v) = m[c];
                    // how much of the pixel lies on the top / bottom side of corner c's cut
                    let (hs, vs) = meet[c];
                    let (th, tv) = (wd[hs] as i64, wd[vs] as i64);
                    let k = if tv == 0 {
                        256
                    } else if th == 0 {
                        0
                    } else {
                        let num = 2048 * ((2 * u + 1) * th - (2 * v + 1) * tv);
                        let lim = 128 * cut[c].max(1);
                        if num >= lim {
                            256
                        } else if num <= -lim {
                            0
                        } else {
                            128 + num / cut[c].max(1)
                        }
                    };
                    part[hs] = k;
                    part[vs] = 256 - k;
                };
                let (il, it, ir, ib) = (x + wd[3], y + wd[0], x + w - wd[1], y + h - wd[2]);
                if px < il && py < it {
                    corner(0, &mut part);
                } else if px >= ir && py < it {
                    corner(1, &mut part);
                } else if px >= ir && py >= ib {
                    corner(2, &mut part);
                } else if px < il && py >= ib {
                    corner(3, &mut part);
                } else if py < it {
                    part[0] = 256;
                } else if py >= ib {
                    part[2] = 256;
                } else if px < il {
                    part[3] = 256;
                } else if px >= ir {
                    part[1] = 256;
                } else {
                    // inside the inner box: a rounded inner corner's ring
                    let c = match (2 * px < il + ir, 2 * py < it + ib) {
                        (true, true) => 0,
                        (false, true) => 1,
                        (false, false) => 2,
                        (true, false) => 3,
                    };
                    corner(c, &mut part);
                }
                let sum: i64 = part.iter().sum();
                if sum <= 0 {
                    continue;
                }
                let mut acc = [0u64; 4];
                let mut add = |c: Color, cov: u32, wgt: u64| {
                    if cov > 0 && c.a > 0 {
                        let pa = c.a as u64 * cov.min(255) as u64 * wgt;
                        acc[0] += c.r as u64 * pa;
                        acc[1] += c.g as u64 * pa;
                        acc[2] += c.b as u64 * pa;
                        acc[3] += pa;
                    }
                };
                for sd in 0..4 {
                    let wgt = (part[sd] * 256 / sum) as u64;
                    if wgt == 0 || !on[sd] {
                        continue;
                    }
                    match st[sd] {
                        BS_DASHED | BS_DOTTED => match &dashes[sd] {
                            Some(p) => {
                                let along = if sd % 2 == 0 { px - x } else { py - y };
                                let depth = match sd {
                                    0 => py - y,
                                    1 => x + w - 1 - px,
                                    2 => y + h - 1 - py,
                                    _ => px - x,
                                };
                                add(col[sd], ring * p.cov(along, depth) / 256, wgt);
                            }
                            None => add(col[sd], ring, wgt),
                        },
                        BS_DOUBLE if wd[sd] >= 3 => add(col[sd], band(0, 1) + band(3, 4), wgt),
                        BS_GROOVE | BS_RIDGE => {
                            let (outer, inner_c) = if st[sd] == BS_GROOVE { (shade[sd][0], shade[sd][1]) } else { (shade[sd][1], shade[sd][0]) };
                            add(outer, band(0, 2), wgt);
                            add(inner_c, band(2, 4), wgt);
                        }
                        BS_INSET => add(shade[sd][0], ring, wgt),
                        BS_OUTSET => add(shade[sd][1], ring, wgt),
                        _ => add(col[sd], ring, wgt),
                    }
                }
                if acc[3] == 0 {
                    continue;
                }
                let a = (acc[3] / (255 * 255)).min(256) as u32;
                let c = Color { r: (acc[0] / acc[3]) as u8, g: (acc[1] / acc[3]) as u8, b: (acc[2] / acc[3]) as u8, a: 255 };
                (host().blend_over)(buf, stride, bpp, px as usize, py as usize, &ac(c), a);
            }
        }
    }
}

/// Paints `inside` (sample points in 1/8 px) anti-aliased over the pixels of `bx` (x0, y0, x1, y1) within `clip`:
/// 4 x 4 samples a pixel (V8: the small round parts of form controls - check marks, radio dots, slider thumbs).
fn aa_shape(t: &mut Target, clip: Clip, bx: Clip, c: Color, inside: impl Fn(i32, i32) -> bool) {
    let r = inter(clip, bx);
    if empty(r) || c.a == 0 {
        return;
    }
    let buf_h = (t.buf.len() / (t.stride * t.bpp)) as i32;
    let col = ac(c);
    for py in r.1.max(0)..r.3.min(buf_h) {
        for px in r.0.max(0)..r.2.min(t.stride as i32) {
            let mut n = 0u32;
            for sy in [1, 3, 5, 7] {
                for sx in [1, 3, 5, 7] {
                    if inside(px * 8 + sx, py * 8 + sy) {
                        n += 1;
                    }
                }
            }
            if n > 0 {
                let a = n * 16 * c.a as u32 / 255;
                (host().blend_over)(t.buf, t.stride, t.bpp, px as usize, py as usize, &col, a);
            }
        }
    }
}

/// A disc of radius `r8` around (`cx8`, `cy8`), all in 1/8 px.
fn aa_disc(t: &mut Target, clip: Clip, cx8: i32, cy8: i32, r8: i32, c: Color) {
    let bx = ((cx8 - r8) >> 3, (cy8 - r8) >> 3, ((cx8 + r8) >> 3) + 1, ((cy8 + r8) >> 3) + 1);
    let rr = r8 as i64 * r8 as i64;
    aa_shape(t, clip, bx, c, |x, y| {
        let (dx, dy) = ((x - cx8) as i64, (y - cy8) as i64);
        dx * dx + dy * dy <= rr
    });
}

/// A line through `pts` (1/8 px) `w8` / 8 px wide with round joins.
fn aa_polyline(t: &mut Target, clip: Clip, pts: &[(i32, i32)], w8: i32, c: Color) {
    if pts.len() < 2 {
        return;
    }
    let hw = w8 / 2;
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for &(x, y) in pts {
        x0 = x0.min(x - hw);
        y0 = y0.min(y - hw);
        x1 = x1.max(x + hw);
        y1 = y1.max(y + hw);
    }
    let hh = hw as i64 * hw as i64;
    aa_shape(t, clip, (x0 >> 3, y0 >> 3, (x1 >> 3) + 1, (y1 >> 3) + 1), c, |x, y| {
        pts.windows(2).any(|s| {
            let ((ax, ay), (bx, by)) = (s[0], s[1]);
            let (vx, vy) = ((bx - ax) as i64, (by - ay) as i64);
            let (wx, wy) = ((x - ax) as i64, (y - ay) as i64);
            let len2 = vx * vx + vy * vy;
            let (dx, dy) = if len2 == 0 {
                (wx, wy)
            } else {
                // the nearest point of the segment (in 1/8 px; t in 1/1024)
                let tt = ((wx * vx + wy * vy) * 1024 / len2).clamp(0, 1024);
                (wx - vx * tt / 1024, wy - vy * tt / 1024)
            };
            dx * dx + dy * dy <= hh
        })
    });
}

/// `a` mixed into `b` by `k` / 256.
fn mix(a: Color, b: Color, k: u32) -> Color {
    let m = |x: u8, y: u8| ((x as u32 * k + y as u32 * (256 - k)) >> 8) as u8;
    Color { r: m(a.r, b.r), g: m(a.g, b.g), b: m(a.b, b.b), a: m(a.a, b.a) }
}

/// A slider / progress / meter track (V8: Chrome's look): 8 px tall in the middle of the box, round ends, a 1 px
/// edge; the part up to `split` (x) filled with `fill` and its own edge.
#[allow(clippy::too_many_arguments)]
fn track(t: &mut Target, clip: Clip, k: i32, x: i32, y: i32, w: i32, h: i32, split: Option<(i32, Color, Color)>, rest: Color, edge: Color) {
    let th = (8 * k).min(h).max(2);
    let ty = y + (h - th) / 2;
    let r = th / 2;
    let (sx, fill, fedge) = split.unwrap_or((x, rest, edge));
    // the rest
    let right = inter(clip, (sx, ty, x + w, ty + th));
    if !empty(right) {
        rounded(t, right, x, ty, w, th, r, edge);
        rounded(t, right, x + k, ty + k, w - 2 * k, th - 2 * k, (r - k).max(0), rest);
    }
    let left = inter(clip, (x, ty, sx, ty + th));
    if !empty(left) {
        rounded(t, left, x, ty, w, th, r, fedge);
        rounded(t, left, x + k, ty + k, w - 2 * k, th - 2 * k, (r - k).max(0), fill);
    }
}

/// A form control (V8): its value text in its own face at its baseline, and the built-in parts in Chrome's look
/// (check box, radio, slider, select arrow, progress, meter, colour swatch, file button) with the accent colour.
#[allow(clippy::too_many_arguments)]
fn widget(t: &mut Target, clip: Clip, doc: &Document, ui: &UiState, x: i32, y: i32, w: i32, h: i32, node: NodeId, kind: ReplacedKind, px: u16, color: Color, bare: bool, look: &crate::layout::paint::WidgetLook) {
    let fr = look.frame;
    // device pixels per CSS pixel: the built-in parts below are given in CSS pixels
    let k = look.scale.max(1) as i32;
    // the border box (the focus ring and the controls drawn whole)
    let (bx, by, bw, bh) = (x - fr[0] as i32, y - fr[1] as i32, w + (fr[0] + fr[2]) as i32, h + (fr[1] + fr[3]) as i32);
    let c = inter(clip, (bx - 2 * k, by - 2 * k, bx + bw + 2 * k, by + bh + 2 * k));
    if empty(c) {
        return;
    }
    let el = if node != NONE { doc.element(node) } else { None };
    let value = |d: &str| -> String { el.and_then(|e| e.value.clone().or_else(|| e.attr("value").map(String::from))).unwrap_or_else(|| String::from(d)) };
    let num = |name: &str| -> Option<f32> { el.and_then(|e| e.attr(name)).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()) };
    let focused = node != NONE && ui.focus == node;
    let accent = look.accent.unwrap_or(ui.accent);
    let grey = Color::rgb(0x76, 0x76, 0x76);
    let pxz = px.max(4) as usize;
    let gtop = (px.max(1) as i32 * 4) / 5;
    let ty = y + look.base as i32 - gtop;
    // the text box: the content box (a value never spills into the border)
    let tc = inter(clip, (x, by, x + w, by + bh));
    let txt = |t: &mut Target, cl: Clip, tx: i32, yy: i32, s: &str, col: Color| -> i32 { text_face(t, cl, tx, 0, yy, s, px, look.bold, look.face, look.size4, col) };
    let width = |s: &str| -> i32 { run_width(s, pxz, look.bold, look.face, look.size4) };
    let ring = |t: &mut Target| {
        // keyboard focus on a field: the accent ring around it (the caret alone is easy to miss)
        if focused && !bare {
            rrect_aa(t, clip, bx - k, by - k, bw + 2 * k, bh + 2 * k, 4 * k, 2 * k, accent);
        }
    };
    match kind {
        ReplacedKind::TextInput | ReplacedKind::Password | ReplacedKind::TextArea => {
            let multi = kind == ReplacedKind::TextArea;
            let v = if multi { el.and_then(|e| e.value.clone()).unwrap_or_else(|| doc.text_content(node)) } else { value("") };
            let (mut at, mut anchor) = (ui.at.min(v.len()), ui.anchor.min(v.len()));
            let empty_v = v.is_empty();
            let (s, col) = if empty_v {
                (String::from(el.and_then(|e| e.attr("placeholder")).unwrap_or("")), look.placeholder.unwrap_or(Color::rgb(0x75, 0x75, 0x75)))
            } else if kind == ReplacedKind::Password {
                // the caret counts letters of the value: three bytes for each bullet
                let bullets = |i: usize| v.char_indices().take_while(|(j, _)| *j < i).count() * 3;
                (at, anchor) = (bullets(at), bullets(anchor));
                (v.chars().map(|_| '\u{2022}').collect::<String>(), color)
            } else {
                (v, color)
            };
            let on_edge = |i: usize| (0..=i).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0);
            (at, anchor) = if empty_v { (0, 0) } else { (on_edge(at), on_edge(anchor)) };
            let view = field::rows(&s, multi, w, h, px, look, focused.then_some(at));
            let lh = if multi { field::line_height(px) } else { 0 };
            let (from, to) = (at.min(anchor), at.max(anchor));
            for (i, &(a, b)) in view.rows.iter().enumerate().skip(view.top) {
                let yy = ty + (i - view.top) as i32 * lh;
                if yy > ty && yy + lh > y + h + lh / 3 {
                    break;
                }
                let top = if multi { yy } else { (ty - px as i32 / 8).max(by + 1) };
                let bottom = if multi { yy + lh } else { (ty + (px as i32 * 5) / 4 + px as i32 / 8).min(by + bh - 1) };
                let place = |i: usize| if i == a { x - view.shift } else { x - view.shift + width(&s[a..i]) };
                if focused && from < to && from <= b && to > a {
                    let (l, r) = (place(from.max(a)), place(to.min(b)));
                    // a selected line break shows as a little space
                    let r = if to > b && multi { r + 4 * k } else { r };
                    rect(t, tc, l, top, r - l, bottom - top, Color::rgb(0xb4, 0xd5, 0xfe));
                }
                txt(t, tc, x - view.shift, yy, &s[a..b], col);
                let last = view.rows.get(i + 1).is_none_or(|n| at < n.0);
                if focused && ui.caret && at >= a && last {
                    rect(t, c, place(at).min(x + w - k), top, k, bottom - top, color);
                }
            }
            // Chrome's resize grip: two short slanted lines in the corner
            if multi && !bare && bw >= 20 * k && bh >= 20 * k {
                let (gx8, gy8) = ((bx + bw - 3 * k) * 8, (by + bh - 3 * k) * 8);
                let g = Color::rgb(0x76, 0x76, 0x76);
                aa_polyline(t, c, &[(gx8 - 48 * k, gy8), (gx8, gy8 - 48 * k)], 8 * k, g);
                aa_polyline(t, c, &[(gx8 - 22 * k, gy8), (gx8, gy8 - 22 * k)], 8 * k, g);
            }
            ring(t);
        }
        ReplacedKind::Checkbox => {
            let on = el.map(|e| e.checked.unwrap_or_else(|| e.has_attr("checked"))).unwrap_or(false);
            let (sx, sy, s) = (bx, by, bw.min(bh));
            if on {
                rounded(t, c, sx, sy, s, s, 2 * k, accent);
                // Chrome's check mark, scaled with the box
                let p = |a: i32, b: i32| (sx * 8 + a * s * 8 / 130, sy * 8 + b * s * 8 / 130);
                aa_polyline(t, c, &[p(29, 64), p(55, 90), p(102, 27)], (s * 8 * 18 / 130).max(10), Color::WHITE);
            } else {
                rounded(t, c, sx, sy, s, s, 2 * k, grey);
                rounded(t, c, sx + k, sy + k, s - 2 * k, s - 2 * k, k, Color::WHITE);
            }
        }
        ReplacedKind::Radio => {
            let on = el.map(|e| e.checked.unwrap_or_else(|| e.has_attr("checked"))).unwrap_or(false);
            let s = bw.min(bh);
            let (cx8, cy8, r8) = (bx * 8 + s * 4, by * 8 + s * 4, s * 4);
            if on {
                aa_disc(t, c, cx8, cy8, r8, accent);
                aa_disc(t, c, cx8, cy8, r8 - 8 * k, Color::WHITE);
                aa_disc(t, c, cx8, cy8, r8 - 20 * k, accent);
            } else {
                aa_disc(t, c, cx8, cy8, r8, grey);
                aa_disc(t, c, cx8, cy8, r8 - 8 * k, Color::WHITE);
            }
        }
        ReplacedKind::Select => {
            let mut label = String::new();
            if node != NONE {
                let chosen = el.and_then(|e| e.value.clone());
                let mut first = None;
                for d in doc.descendants(node) {
                    if doc.is_tag(d, "option") {
                        let txt = crate::dom::collapse_ws(&doc.text_content(d));
                        let val = doc.attr(d, "value").map(String::from).unwrap_or_else(|| txt.clone());
                        if first.is_none() {
                            first = Some(txt.clone());
                        }
                        let sel = match &chosen {
                            Some(cv) => *cv == val,
                            None => doc.attr(d, "selected").is_some(),
                        };
                        if sel {
                            label = txt;
                            break;
                        }
                    }
                }
                if label.is_empty() {
                    label = first.unwrap_or_default();
                }
            }
            // Chrome: the label 4 px in, the arrow 4 px from the right edge (`appearance: none` = the page draws its own)
            let inset = if bare { 0 } else { 4 * k };
            let right = if bare { x + w } else { x + w - 16 * k };
            txt(t, inter(tc, (x, by, right, by + bh)), x + inset, ty, &label, color);
            if !bare {
                let (ax8, ay8) = ((x + w) * 8 - 68 * k, (by * 8 + bh * 4) - 4 * k);
                aa_polyline(t, c, &[(ax8 - 28 * k, ay8 - 16 * k), (ax8, ay8 + 12 * k), (ax8 + 28 * k, ay8 - 16 * k)], 12 * k, color);
            }
            ring(t);
        }
        ReplacedKind::SubmitButton => {
            let v = value(if el.and_then(|e| e.attr("type")).map(|t| t.eq_ignore_ascii_case("reset")).unwrap_or(false) { "Reset" } else { "Submit" });
            let tw = width(&v);
            txt(t, tc, x + (w - tw) / 2, ty, &v, color);
        }
        ReplacedKind::Range => {
            let (lo, hi) = (num("min").unwrap_or(0.0), num("max").unwrap_or(100.0));
            let hi = if hi < lo { lo } else { hi };
            let v = value("").trim().parse::<f32>().ok().filter(|v| v.is_finite()).unwrap_or((lo + hi) / 2.0);
            let f = if hi > lo { ((v - lo) / (hi - lo)).clamp_f(0.0, 1.0) } else { 0.0 };
            let d = (16 * k).min(bh).max(4);
            let tx8 = bx * 8 + d * 4 + ((bw - d) as f32 * 8.0 * f) as i32;
            track(t, c, k, bx, by, bw, bh, Some((tx8 >> 3, accent, mix(accent, grey, 128))), Color::rgb(0xef, 0xef, 0xef), Color::rgb(0xb2, 0xb2, 0xb2));
            aa_disc(t, c, tx8, by * 8 + bh * 4, d * 4, accent);
        }
        ReplacedKind::Progress => {
            let max = num("max").filter(|m| *m > 0.0).unwrap_or(1.0);
            let split = num("value").map(|v| {
                let f = (v / max).clamp_f(0.0, 1.0);
                (bx + (bw as f32 * f) as i32, accent, mix(accent, grey, 128))
            });
            track(t, c, k, bx, by, bw, bh, split, Color::rgb(0xef, 0xef, 0xef), Color::rgb(0xb2, 0xb2, 0xb2));
        }
        ReplacedKind::Meter => {
            let min = num("min").unwrap_or(0.0);
            let max = num("max").map(|m| if m < min { min } else { m }).unwrap_or(if min > 1.0 { min } else { 1.0 });
            let v = num("value").unwrap_or(0.0).clamp_f(min, max);
            let low = num("low").unwrap_or(min).clamp_f(min, max);
            let high = num("high").unwrap_or(max).clamp_f(low, max);
            let opt = num("optimum").unwrap_or((min + max) / 2.0).clamp_f(min, max);
            // HTML's gauge regions: 0 optimum, 1 suboptimal, 2 even less good
            let region = if opt < low {
                if v <= low { 0 } else if v <= high { 1 } else { 2 }
            } else if high < opt {
                if high <= v { 0 } else if low <= v { 1 } else { 2 }
            } else if low <= v && v <= high {
                0
            } else {
                1
            };
            let fill = [Color::rgb(0x10, 0x7c, 0x10), Color::rgb(0xff, 0xb9, 0x00), Color::rgb(0xd8, 0x3b, 0x01)][region];
            let f = if max > min { (v - min) / (max - min) } else { 0.0 };
            let edge = Color::rgb(0xcb, 0xcb, 0xcb);
            // the value bar inside the edge
            let th = (8 * k).min(bh).max(2);
            let ty8 = by + (bh - th) / 2;
            track(t, c, k, bx, by, bw, bh, None, Color::rgb(0xef, 0xef, 0xef), edge);
            let fx = bx + k + ((bw - 2 * k) as f32 * f) as i32;
            let left = inter(c, (bx + k, ty8 + k, fx, ty8 + th - k));
            if !empty(left) {
                rounded(t, left, bx + k, ty8 + k, bw - 2 * k, th - 2 * k, (th / 2 - k).max(0), fill);
            }
        }
        ReplacedKind::Color => {
            let v = value("#000000");
            let col = crate::css::values::parse_color(&crate::css::tokenizer::tokenize(&v), Color::rgb(0, 0, 0)).unwrap_or(Color::rgb(0, 0, 0));
            // Chrome's swatch: the content box less 2 px at the sides and 4 px above and below, a 1 px grey edge
            let (sx, sy, sw, sh) = (x + 2 * k, y + 4 * k, w - 4 * k, h - 8 * k);
            if sw > 2 * k && sh > 2 * k {
                rect(t, c, sx, sy, sw, sh, Color::rgb(0x77, 0x77, 0x77));
                rect(t, c, sx + k, sy + k, sw - 2 * k, sh - 2 * k, Color { a: 255, ..col });
            }
        }
        ReplacedKind::File => {
            let Some(b) = look.button.as_ref() else { return };
            let (rx, ry, rw, rh) = (x + b.rect.0 as i32, y + b.rect.1 as i32, b.rect.2 as i32, b.rect.3 as i32);
            let r = b.radius as i32;
            if b.border_w > 0 {
                rounded(t, c, rx, ry, rw, rh, r, b.border);
                rounded(t, c, rx + b.border_w as i32, ry + b.border_w as i32, rw - 2 * b.border_w as i32, rh - 2 * b.border_w as i32, (r - b.border_w as i32).max(0), b.fill);
            } else {
                rounded(t, c, rx, ry, rw, rh, r, b.fill);
            }
            let bpx = b.px.max(1);
            let label = "Choose File";
            let lw = run_width(label, bpx.max(4) as usize, false, b.face, b.size4);
            let lx = if b.text_x > 0 { rx + b.text_x as i32 } else { rx + (rw - lw) / 2 };
            text_face(t, inter(c, (rx, ry, rx + rw, ry + rh)), lx, 0, ry + b.base as i32 - (bpx as i32 * 4) / 5, label, bpx, false, b.face, b.size4, b.color);
            let name = el.and_then(|e| e.value.clone()).filter(|v| !v.is_empty()).unwrap_or_else(|| String::from("No file chosen"));
            txt(t, tc, rx + rw + b.gap as i32, ty, &name, color);
        }
        _ => {}
    }
}

trait ClampF {
    fn clamp_f(self, lo: f32, hi: f32) -> f32;
}

impl ClampF for f32 {
    fn clamp_f(self, lo: f32, hi: f32) -> f32 {
        if self < lo {
            lo
        } else if self > hi {
            hi
        } else {
            self
        }
    }
}

/// Paints `items` (document coordinates) into the target.
/// PAINTPROF (temporary): time (us) and count per display item kind for one paint, and
/// the slowest single item. Kinds: rect, gradient, border, text, image, bg-image, bullet, widget.
#[derive(Default, Clone, Debug)]
pub struct PaintProf {
    pub us: [u64; 8],
    pub n: [u32; 8],
    /// (kind, x, y, w, h, radius or alpha, us)
    pub worst: (u8, i32, i32, i32, i32, i32, u64),
}

pub const PAINT_KINDS: [&str; 8] = ["rect", "gradient", "border", "text", "image", "bg-image", "bullet", "widget"];

pub fn render(items: &[Item], doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState) {
    render_items(items, doc, t, images, ui, None)
}

fn item_info(it: &Item) -> (u8, i32, i32, i32, i32, i32) {
    match it {
        Item::Rect { x, y, w, h, color, radius } => (0, *x, *y, *w, *h, if color.a < 255 { -(color.a as i32) } else { *radius }),
        // PAINTPROF r/a for gradients: 1000 = horizontal, + the lower of the two alphas
        Item::Gradient { x, y, w, h, from, to, horizontal, .. } => (1, *x, *y, *w, *h, (*horizontal as i32) * 1000 + from.a.min(to.a) as i32),
        Item::Border { x, y, w, h, radius, .. } => (2, *x, *y, *w, *h, *radius),
        Item::Text { x, y, w, px, .. } => (3, *x, *y, *w, *px as i32, 0),
        // counted with the gradients / rects / text in PAINTPROF
        Item::Grad { x, y, w, h, radius, .. } => (1, *x, *y, *w, *h, *radius),
        Item::Shadow { x, y, w, h, blur, inset, hx, hy, hw, hh, .. } => {
            if *inset {
                (0, *hx, *hy, *hw, *hh, *blur)
            } else {
                (0, x - blur, y - blur, w + 2 * blur, h + 2 * blur, *blur)
            }
        }
        Item::TextShadow { x, y, w, px, blur, .. } => (3, x - blur, y - blur, w + 2 * blur, *px as i32, *blur),
        Item::Image { x, y, w, h, radius, .. } => (4, *x, *y, *w, *h, *radius),
        Item::BgImage { x, y, w, h, .. } => (5, *x, *y, *w, *h, 0),
        // the mask's work is at its MaskEnd; counted with the background pictures
        Item::MaskStart { x, y, w, h, .. } => (5, *x, *y, *w, *h, 0),
        // a layer: where it can paint (its work is counted with the background pictures)
        Item::LayerStart { x, y, w, h, .. } => (5, *x, *y, *w, *h, 0),
        Item::Bullet { x, y, size, .. } => (6, *x, *y, *size, *size, 0),
        Item::Widget { x, y, w, h, look, .. } => {
            let f = look.frame;
            (7, x - f[0] as i32 - 2, y - f[1] as i32 - 2, w + (f[0] + f[2]) as i32 + 4, h + (f[1] + f[3]) as i32 + 4, 0)
        }
        _ => (255, 0, 0, 0, 0, 0),
    }
}

/// Box an item paints into (x, y, w, h), None for clip push / pop.
pub fn item_bounds(it: &Item) -> Option<(i32, i32, i32, i32)> {
    let (k, x, y, w, h, extra) = item_info(it);
    match k {
        255 => None,
        // a text shadow: the text box grown by the blur all around
        3 if matches!(it, Item::TextShadow { .. }) => Some((x, y, w, (h * 5) / 4 + 2 + 2 * extra)),
        3 => Some((x, y, w, (h * 5) / 4 + 2)),
        _ => Some((x, y, w, h)),
    }
}

struct Fnv(u64);
impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
    fn b(&mut self, v: &[u8]) {
        for &x in v {
            self.0 = (self.0 ^ x as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    fn i(&mut self, v: i32) {
        self.b(&v.to_le_bytes());
    }
    fn c(&mut self, c: Color) {
        self.b(&[c.r, c.g, c.b, c.a]);
    }
}

/// Hash of everything form widgets in `items` read from the document (values, checked,
/// attributes) plus focus / caret when one of them is focused. Use as the `nonce` of
/// `item_sigs` when comparing two paints that are both cached (the fixed layer): equal
/// hashes = the widgets would paint the same pixels.
pub fn widget_nonce(items: &[Item], doc: &Document, ui: &UiState) -> u64 {
    let mut h = Fnv::new();
    for it in items {
        let Item::Widget { node, .. } = it else { continue };
        h.i(*node as i32);
        if let Some(e) = if *node != NONE { doc.element(*node) } else { None } {
            match &e.value {
                Some(v) => {
                    h.b(&[1]);
                    h.b(v.as_bytes());
                }
                None => h.b(&[0]),
            }
            h.b(&[e.checked.map(|c| c as u8 + 1).unwrap_or(0)]);
            for (k, v) in &e.attrs {
                h.b(k.as_bytes());
                h.b(&[0]);
                h.b(v.as_bytes());
                h.b(&[0]);
            }
        }
        if *node == ui.focus {
            h.b(&[2, ui.caret as u8]);
            h.b(&ui.at.to_le_bytes());
            h.b(&ui.anchor.to_le_bytes());
        }
    }
    h.0
}

/// For every item a paint of `items` touches: a signature of everything that decides its
/// pixels (fields, clip, hover / focus / caret, picture generation) and the box it can
/// paint into (x0, y0, x1, y1), in the list's coordinates. Two paints differ only where
/// signatures differ. Form widgets read the document, so they get `nonce` (always new).
pub fn item_sigs(items: &[Item], ui: &UiState, img_gen: u32, nonce: u64, out: &mut Vec<(u64, (i32, i32, i32, i32))>) {
    sigs_impl(items, ui, img_gen, &|_, k| nonce ^ (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15), out)
}

/// `item_sigs` where every form widget hashes its own state (value, attributes, focus +
/// caret) instead of a shared nonce: a typed key or a caret blink changes only that
/// widget's signature (FixedLayer::rebuild_rows repaints just its rows).
pub fn item_sigs_doc(items: &[Item], doc: &Document, ui: &UiState, img_gen: u32, out: &mut Vec<(u64, (i32, i32, i32, i32))>) {
    sigs_impl(items, ui, img_gen, &|node, k| widget_state_hash(doc, ui, node) ^ (k as u64), out)
}

fn widget_state_hash(doc: &Document, ui: &UiState, node: NodeId) -> u64 {
    let mut h = Fnv::new();
    h.i(node as i32);
    if let Some(e) = if node != NONE { doc.element(node) } else { None } {
        match &e.value {
            Some(v) => {
                h.b(&[1]);
                h.b(v.as_bytes());
            }
            None => h.b(&[0]),
        }
        h.b(&[e.checked.map(|c| c as u8 + 1).unwrap_or(0)]);
        for (k, v) in &e.attrs {
            h.b(k.as_bytes());
            h.b(&[0]);
            h.b(v.as_bytes());
            h.b(&[0]);
        }
        // a textarea shows its text content until it has a value; a select shows its
        // (selected) option
        if (e.value.is_none() && e.name == "textarea") || e.name == "select" {
            for d in doc.descendants(node) {
                match &doc.node(d).data {
                    crate::dom::NodeData::Text(t) => h.b(t.as_bytes()),
                    crate::dom::NodeData::Element(de) => {
                        h.b(&[3, de.checked.map(|c| c as u8 + 1).unwrap_or(0)]);
                        for (k, v) in &de.attrs {
                            h.b(k.as_bytes());
                            h.b(&[0]);
                            h.b(v.as_bytes());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    if node == ui.focus {
        h.b(&[2, ui.caret as u8]);
        h.b(&ui.at.to_le_bytes());
        h.b(&ui.anchor.to_le_bytes());
    }
    h.0
}

/// Text in a page's web font changes its signature when such text looks different (`css::fonts::paint_gen`).
fn web_text_gen(face: u32) -> u32 {
    if crate::layout::face_family(face) >= crate::css::fonts::FIRST_WEB_FAMILY { crate::css::fonts::paint_gen() } else { 0 }
}

fn sigs_impl(items: &[Item], ui: &UiState, img_gen: u32, widget: &dyn Fn(NodeId, usize) -> u64, out: &mut Vec<(u64, (i32, i32, i32, i32))>) {
    const BIG: i32 = 1 << 28;
    let mut stack: Vec<Clip> = Vec::new();
    let mut clip: Clip = (-BIG, -BIG, BIG, BIG);
    let mut next = 0usize;
    while next < items.len() {
        let k = next;
        let it = &items[k];
        next += 1;
        let mut h = Fnv::new();
        match it {
            Item::PushClip { x, y, w, h: hh } => {
                stack.push(clip);
                clip = inter(clip, (*x, *y, x + w, y + hh));
                continue;
            }
            Item::PopClip => {
                clip = stack.pop().unwrap_or((-BIG, -BIG, BIG, BIG));
                continue;
            }
            // (a list with pins is always repainted whole: `DisplayList::pins`)
            Item::PinStart | Item::PinEnd => continue,
            Item::Rect { x, y, w, h: hh, color, radius } => {
                h.b(&[1]);
                for v in [*x, *y, *w, *hh, *radius] {
                    h.i(v);
                }
                h.c(*color);
            }
            Item::Gradient { x, y, w, h: hh, from, to, horizontal, radius } => {
                h.b(&[2, *horizontal as u8]);
                for v in [*x, *y, *w, *hh, *radius] {
                    h.i(v);
                }
                h.c(*from);
                h.c(*to);
            }
            Item::Grad { x, y, w, h: hh, spec, radius } => {
                h.b(&[9]);
                for v in [*x, *y, *w, *hh, *radius] {
                    h.i(v);
                }
                h.b(&spec.sig.to_le_bytes());
            }
            Item::Shadow { x, y, w, h: hh, radius, blur, color, inset, hx, hy, hw, hh: hh2, hr } => {
                h.b(&[10, *inset as u8]);
                for v in [*x, *y, *w, *hh, *radius, *blur, *hx, *hy, *hw, *hh2, *hr] {
                    h.i(v);
                }
                h.c(*color);
            }
            Item::TextShadow { x, y, w, text, px, bold, color, blur, italic, spacing, sub, face, size4 } => {
                h.b(&[11, *bold as u8, *italic as u8, *sub]);
                h.i(*face as i32);
                h.i(*size4 as i32);
                h.i(web_text_gen(*face) as i32);
                for v in [*x, *y, *w, *px as i32, *blur, *spacing as i32] {
                    h.i(v);
                }
                h.c(*color);
                h.b(text.as_bytes());
            }
            Item::Border { x, y, w, h: hh, widths, colors, radius, radii, styles } => {
                h.b(&[3, styles[0], styles[1], styles[2], styles[3]]);
                for v in [*x, *y, *w, *hh, *radius] {
                    h.i(v);
                }
                if let Some(r) = radii {
                    for (a, b) in r.iter() {
                        h.i(*a);
                        h.i(*b);
                    }
                }
                for v in widths {
                    h.i(*v);
                }
                for c in colors {
                    h.c(*c);
                }
            }
            Item::Text { x, y, w, text, px, bold, italic, mono, color, underline, strike, link, fx, .. } => {
                h.b(&[4, *bold as u8, *italic as u8, *mono as u8, *underline as u8, *strike as u8, (*link != NONE && *link == ui.hover_link) as u8, fx.deco_style, fx.deco_thick, fx.overline as u8, fx.sub, fx.uoff as u8, fx.asc]);
                for v in [*x, *y, *w, *px as i32, fx.spacing as i32, fx.face as i32, fx.size4 as i32, web_text_gen(fx.face) as i32] {
                    h.i(v);
                }
                h.c(*color);
                h.c(fx.deco_color);
                h.b(text.as_bytes());
            }
            Item::Image { x, y, w, h: hh, url, radius, cover } => {
                h.b(&[5, *cover as u8]);
                for v in [*x, *y, *w, *hh, *radius, img_gen as i32] {
                    h.i(v);
                }
                h.b(url.as_bytes());
            }
            Item::BgImage { x, y, w, h: hh, url, mode, px, py, pos_pct, repeat } => {
                h.b(&[6, repeat.0 as u8 | (repeat.1 as u8) << 1]);
                let m = match mode {
                    BgMode::Natural => (0, 0, 0),
                    BgMode::Cover => (1, 0, 0),
                    BgMode::Contain => (2, 0, 0),
                    BgMode::Size(a, b) => (3, *a, *b),
                };
                for v in [*x, *y, *w, *hh, *px, *py, m.0, m.1, m.2, pos_pct.0.to_bits() as i32, pos_pct.1.to_bits() as i32, img_gen as i32] {
                    h.i(v);
                }
                h.b(url.as_bytes());
            }
            Item::Bullet { x, y, size, kind, color } => {
                h.b(&[7, *kind]);
                for v in [*x, *y, *size] {
                    h.i(v);
                }
                h.c(*color);
            }
            Item::Widget { x, y, w, h: hh, px, color, node, bare, look, .. } => {
                h.b(&[8, *bare as u8]);
                for v in [*x, *y, *w, *hh, *px as i32, look.face as i32, look.size4 as i32, look.base as i32] {
                    h.i(v);
                }
                for f in look.frame {
                    h.i(f as i32);
                }
                h.c(look.accent.unwrap_or(Color::TRANSPARENT));
                h.c(look.placeholder.unwrap_or(Color::TRANSPARENT));
                if let Some(b) = &look.button {
                    for v in [b.rect.0, b.rect.1, b.rect.2, b.rect.3, b.text_x, b.base, b.border_w, b.radius, b.gap] {
                        h.i(v as i32);
                    }
                    h.c(b.fill);
                    h.c(b.border);
                    h.c(b.color);
                }
                h.c(*color);
                h.b(&widget(*node, k).to_le_bytes());
            }
            Item::MaskStart { x, y, w, h: hh, mask } => {
                // (a mask picture that arrives changes what the box shows: `img_gen`)
                h.b(&[12]);
                for v in [*x, *y, *w, *hh, img_gen as i32] {
                    h.i(v);
                }
                h.b(&mask.sig.to_le_bytes());
            }
            Item::MaskEnd => continue,
            Item::LayerStart { x, y, w, h: hh, layer } => {
                h.b(&[13]);
                for v in [*x, *y, *w, *hh] {
                    h.i(v);
                }
                h.b(&layer.sig.to_le_bytes());
                if layer.moves_pixels() || !layer.backdrop.is_empty() {
                    // its pixels land away from its items' own boxes (a transform, a blur, what is behind it): the
                    // items count as this layer only - any change in them repaints the whole layer
                    let end = layers::layer_end(items, k + 1);
                    let mut inner: Vec<(u64, (i32, i32, i32, i32))> = Vec::new();
                    let base = k + 1;
                    sigs_impl(&items[base..end], ui, img_gen, &|n, j| widget(n, base + j), &mut inner);
                    for (sg, _) in &inner {
                        h.b(&sg.to_le_bytes());
                    }
                    next = (end + 1).min(items.len());
                }
            }
            Item::LayerEnd => continue,
        }
        h.i(clip.0);
        h.i(clip.1);
        h.i(clip.2);
        h.i(clip.3);
        let Some((bx, by, bw, bh)) = item_bounds(it) else { continue };
        let r = if matches!(it, Item::Text { .. } | Item::TextShadow { .. }) { (bx, by, bx + bw, by + bh) } else { inter(clip, (bx, by, bx + bw, by + bh)) };
        if r.2 <= r.0 || r.3 <= r.1 {
            continue;
        }
        out.push((h.0, r));
    }
}

/// Viewport rows [start, end) that can look different between a paint of the `old` and
/// one of the `new` signatures (item_sigs): page items are shifted by `scroll_y`, fixed
/// ones (`*_fixed`) are already in viewport coordinates. Unmerged, clamped to 0..vh.
#[allow(clippy::too_many_arguments)]
pub fn changed_rows(old: &[(u64, (i32, i32, i32, i32))], new: &[(u64, (i32, i32, i32, i32))], old_fixed: &[(u64, (i32, i32, i32, i32))], new_fixed: &[(u64, (i32, i32, i32, i32))], scroll_y: i32, vh: i32) -> Vec<(i32, i32)> {
    use alloc::collections::BTreeMap;
    let mut out = Vec::new();
    // web-speed-4 F2: the usual change is a few items changed where they stand (an animation frame, a caret, a
    // hover): then the items that differ place by place are all that can differ as sets, and no map of every
    // signature is needed (it was built four times a call: ~8000 entries each on a big page, every frame)
    let in_place = |a: &[(u64, (i32, i32, i32, i32))], b: &[(u64, (i32, i32, i32, i32))], dy: i32, out: &mut Vec<(i32, i32)>| -> bool {
        if a.len() != b.len() {
            return false;
        }
        let at = out.len();
        let mut n = 0usize;
        for (x, y) in a.iter().zip(b.iter()) {
            if x.0 != y.0 {
                n += 1;
                if n > 64 {
                    out.truncate(at);
                    return false;
                }
                for r in [x.1, y.1] {
                    let (y0, y1) = ((r.1 - dy).max(0), (r.3 - dy).min(vh));
                    if y1 > y0 {
                        out.push((y0, y1));
                    }
                }
            }
        }
        true
    };
    let diff = |a: &[(u64, (i32, i32, i32, i32))], b: &[(u64, (i32, i32, i32, i32))], dy: i32, out: &mut Vec<(i32, i32)>| {
        let mut have: BTreeMap<u64, u32> = BTreeMap::new();
        for (s, _) in a {
            *have.entry(*s).or_insert(0) += 1;
        }
        for (s, r) in b {
            match have.get_mut(s) {
                Some(n) if *n > 0 => *n -= 1,
                _ => {
                    let (y0, y1) = ((r.1 - dy).max(0), (r.3 - dy).min(vh));
                    if y1 > y0 {
                        out.push((y0, y1));
                    }
                }
            }
        }
    };
    if !in_place(old, new, scroll_y, &mut out) {
        diff(old, new, scroll_y, &mut out);
        diff(new, old, scroll_y, &mut out);
    }
    if !in_place(old_fixed, new_fixed, 0, &mut out) {
        diff(old_fixed, new_fixed, 0, &mut out);
        diff(new_fixed, old_fixed, 0, &mut out);
    }
    out
}

/// Sorts and joins overlapping / touching row ranges.
pub fn merge_rows(mut v: Vec<(i32, i32)>) -> Vec<(i32, i32)> {
    v.sort();
    let mut out: Vec<(i32, i32)> = Vec::new();
    for b in v {
        match out.last_mut() {
            Some(l) if b.0 <= l.1 => l.1 = l.1.max(b.1),
            _ => out.push(b),
        }
    }
    out
}

/// Boxes (r0, r1, x0, x1) of the viewport that can look different between two fixed-layer
/// paints with signatures `old` / `new`: changed item boxes widened by `xpad` columns,
/// clamped to `w` x `vh`, joined into row bands (each band spans the x-union of its boxes).
pub fn changed_bands(old: &[(u64, (i32, i32, i32, i32))], new: &[(u64, (i32, i32, i32, i32))], w: i32, vh: i32, xpad: i32) -> Vec<(i32, i32, i32, i32)> {
    use alloc::collections::BTreeMap;
    let mut boxes: Vec<(i32, i32, i32, i32)> = Vec::new();
    let diff = |a: &[(u64, (i32, i32, i32, i32))], b: &[(u64, (i32, i32, i32, i32))], out: &mut Vec<(i32, i32, i32, i32)>| {
        let mut have: BTreeMap<u64, u32> = BTreeMap::new();
        for (s, _) in a {
            *have.entry(*s).or_insert(0) += 1;
        }
        for (s, r) in b {
            match have.get_mut(s) {
                Some(n) if *n > 0 => *n -= 1,
                _ => {
                    let (y0, y1) = (r.1.max(0), r.3.min(vh));
                    let (x0, x1) = ((r.0 - xpad).max(0), (r.2 + xpad).min(w));
                    if y1 > y0 && x1 > x0 {
                        out.push((y0, y1, x0, x1));
                    }
                }
            }
        }
    };
    diff(old, new, &mut boxes);
    diff(new, old, &mut boxes);
    boxes.sort();
    let mut out: Vec<(i32, i32, i32, i32)> = Vec::new();
    for b in boxes {
        match out.last_mut() {
            Some(l) if b.0 <= l.1 => {
                l.1 = l.1.max(b.1);
                l.2 = l.2.min(b.2);
                l.3 = l.3.max(b.3);
            }
            _ => out.push(b),
        }
    }
    out
}

/// Paints viewport rows b0..b1 of the page scrolled to `scroll_y` (viewport `w` x `vh`)
/// into `scratch`, with room around them: a text line is drawn whole when its middle is
/// inside the clip, so painting just the rows would cut or double lines at the edges.
/// Returns the byte offset of row b0 in `scratch` (rows are `w * bpp` bytes).
#[allow(clippy::too_many_arguments)]
pub fn paint_rows(lr: &crate::layout::LayoutResult, doc: &Document, images: &mut dyn Images, ui: &UiState, scroll_y: i32, w: usize, bpp: usize, vh: i32, b0: i32, b1: i32, scratch: &mut Vec<u8>) -> Option<usize> {
    paint_rows_parts(lr, doc, images, ui, scroll_y, w, bpp, vh, b0, b1, scratch, true)
}

/// A buffer of `n` bytes set to `v`, or None when the heap has no block that big (a
/// fragmented kernel heap can refuse a few MB with far more free: the caller paints another
/// way instead of the failed allocation stopping the machine).
pub fn try_filled(n: usize, v: u8) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    b.try_reserve_exact(n).ok()?;
    b.resize(n, v);
    Some(b)
}

/// `paint_rows` with or without the fixed layer (`with_fixed` = false when the fixed
/// layer is composited from a `FixedLayer` cache afterwards).
#[allow(clippy::too_many_arguments)]
pub fn paint_rows_parts(lr: &crate::layout::LayoutResult, doc: &Document, images: &mut dyn Images, ui: &UiState, scroll_y: i32, w: usize, bpp: usize, vh: i32, b0: i32, b1: i32, scratch: &mut Vec<u8>, with_fixed: bool) -> Option<usize> {
    const MARGIN: i32 = 80;
    let e0 = (b0 - MARGIN).max(0);
    let e1 = (b1 + MARGIN).min(vh);
    let t0 = e0 - MARGIN;
    let th = (e1 + MARGIN - t0) as usize;
    let need = w * th * bpp;
    if scratch.len() < need {
        // no block that big: None = paint the whole page instead (the caller does)
        scratch.try_reserve_exact(need - scratch.len()).ok()?;
        scratch.resize(need, 0);
    }
    let mut t = Target { buf: &mut scratch[..need], stride: w, bpp, clip: (0, e0 - t0, w as i32, e1 - t0), ox: 0, oy: -t0 };
    render_page_parts(lr, doc, &mut t, images, ui, 0, scroll_y, None, with_fixed);
    Some((b0 - t0) as usize * w * bpp)
}

/// The page's `position: fixed` layer, pre-rendered for one viewport size so a scroll or a
/// small content change does not repaint it (a full-viewport decoration layer of
/// translucent gradients cost 45-200 ms per scroll step).
///
/// Every item is painted with source-over blending, which is affine in the destination:
/// out = dst * M + A. Painting the layer over black gives A, over white gives 255 * M + A,
/// so `m` = white - black. Compositing is one multiply-add per channel, whatever the
/// layer contains (gradients, text, pictures, rounded rects).
pub struct FixedLayer {
    pub w: usize,
    pub h: usize,
    pub bpp: usize,
    /// Layer painted over black (premultiplied colour), row-major `w * bpp`.
    a: Vec<u8>,
    /// Remaining destination weight per PIXEL (255 = transparent, 0 = opaque): alpha is
    /// the same for every channel, the smallest channel value keeps every sum <= 255.
    m: Vec<u8>,
    /// Rows the layer does not touch at all (plain copy).
    identity: Vec<bool>,
    /// Per row: columns x0..x1 holding every pixel the layer touches (the rest is a plain
    /// copy; a 2 px fixed bar made 300 full-width rows blend: ~10 ms per scroll frame).
    span: Vec<(u16, u16)>,
    /// LAYERDIAG (temporary): where the last full `build` spent its time.
    pub prof: LayerProf,
}

/// LAYERDIAG (temporary): full fixed-layer build timing (us): the pass over black (with
/// per-kind item times), the pass over white, and the alpha extraction.
#[derive(Default, Clone, Debug)]
pub struct LayerProf {
    pub black_us: u64,
    pub white_us: u64,
    pub extract_us: u64,
    pub paint: PaintProf,
}

impl FixedLayer {
    /// Paints `lr.list.fixed` twice (over black and over white) for a `w` x `h` viewport.
    pub fn build(lr: &crate::layout::LayoutResult, doc: &Document, images: &mut dyn Images, ui: &UiState, w: usize, h: usize, bpp: usize) -> FixedLayer {
        Self::try_build(lr, doc, images, ui, w, h, bpp).expect("fixed layer: no memory")
    }

    /// `build`, or None when the heap has no room for its buffers (2.5 x the viewport).
    pub fn try_build(lr: &crate::layout::LayoutResult, doc: &Document, images: &mut dyn Images, ui: &UiState, w: usize, h: usize, bpp: usize) -> Option<FixedLayer> {
        let n = w * h * bpp;
        let mut a = try_filled(n, 0)?;
        let mut white = try_filled(n, 255)?;
        let mut m = try_filled(w * h, 255)?;
        let mut prof = LayerProf::default();
        let t0 = crate::layout::prof_now();
        // (a cached layer over a page that scrolls under it: no backdrop filters - `DisplayList::fixed_backdrop`)
        layers::without_backdrops(true);
        {
            let mut t = Target { buf: &mut a[..], stride: w, bpp, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
            render_items(&lr.list.fixed, doc, &mut t, images, ui, Some(&mut prof.paint));
        }
        let t1 = crate::layout::prof_now();
        {
            let mut t = Target { buf: &mut white[..], stride: w, bpp, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
            render_items(&lr.list.fixed, doc, &mut t, images, ui, None);
        }
        layers::without_backdrops(false);
        let t2 = crate::layout::prof_now();
        prof.black_us = t1.saturating_sub(t0);
        prof.white_us = t2.saturating_sub(t1);
        let nc = bpp.min(3);
        let mut identity = alloc::vec![true; h];
        // Only rows some fixed item paints need the per-pixel extraction (it cost 55-60 ms
        // for a 1532x712 layer even when the layer was one thin bar: LAYERDIAG 09-30).
        // Item boxes + a margin for text overhang / antialiasing.
        const MARGIN: i32 = 8;
        let mut touched = alloc::vec![false; h];
        for it in lr.list.fixed.iter() {
            if let Some((_, iy, _, ih)) = item_bounds(it) {
                let (r0, r1) = ((iy - MARGIN).max(0), (iy + ih + MARGIN).min(h as i32));
                for r in r0..r1 {
                    touched[r as usize] = true;
                }
            }
        }
        for r in 0..h {
            if !touched[r] {
                continue;
            }
            for x in 0..w {
                if bpp == 4 {
                    // untouched pixel (black stayed black, white stayed white): m = 255, a = 0
                    let o = (r * w + x) * 4;
                    if a[o] == 0 && a[o + 1] == 0 && a[o + 2] == 0 && white[o] == 255 && white[o + 1] == 255 && white[o + 2] == 255 {
                        continue;
                    }
                }
                let p = r * w + x;
                let o = p * bpp;
                let mut mm = 255u8;
                let mut any = false;
                for c in 0..nc {
                    let mc = white[o + c].saturating_sub(a[o + c]);
                    mm = mm.min(mc);
                    any |= mc != 255 || a[o + c] != 0;
                }
                m[p] = mm;
                if any {
                    identity[r] = false;
                }
            }
        }
        prof.extract_us = crate::layout::prof_now().saturating_sub(t2);
        let mut l = FixedLayer { w, h, bpp, a, m, identity, span: alloc::vec![(0, 0); h], prof };
        for r in 0..h {
            if !l.identity[r] {
                l.span[r] = l.row_span(r);
            }
        }
        Some(l)
    }

    /// Columns x0..x1 of row `r` with m != 255 (m = 255 means a = 0: untouched pixel).
    fn row_span(&self, r: usize) -> (u16, u16) {
        let row = &self.m[r * self.w..(r + 1) * self.w];
        match row.iter().position(|&v| v != 255) {
            Some(x0) => {
                let x1 = row.iter().rposition(|&v| v != 255).unwrap_or(x0) + 1;
                (x0 as u16, x1 as u16)
            }
            None => (0, 0),
        }
    }

    /// Repaints only viewport rows `r0..r1` of the layer (a typed key / caret blink in a
    /// fixed search box: ~30 rows instead of the whole viewport, which cost 90-120 ms
    /// with Bing's full-screen translucent covers). Same pixels as a full `build`.
    #[allow(clippy::too_many_arguments)]
    pub fn rebuild_rows(&mut self, lr: &crate::layout::LayoutResult, doc: &Document, images: &mut dyn Images, ui: &UiState, r0: i32, r1: i32) -> bool {
        let w = self.w as i32;
        self.rebuild_rect(lr, doc, images, ui, r0, r1, 0, w)
    }

    /// `rebuild_rows` limited to columns `x0..x1` (a 2 px wide fixed scroll-progress bar
    /// changing every wheel step repainted ~300 full-width rows = 56-62 ms: LAYERDIAG
    /// 10-01, a WordPress test site). Same pixels as a full `build`.
    #[allow(clippy::too_many_arguments)]
    /// false = no memory for its buffers (the layer is unchanged: drop it, paint directly).
    pub fn rebuild_rect(&mut self, lr: &crate::layout::LayoutResult, doc: &Document, images: &mut dyn Images, ui: &UiState, r0: i32, r1: i32, x0: i32, x1: i32) -> bool {
        // every primitive clips exactly (text through a scratch copy), so only the box
        // itself is painted; spare pixels around it catch any overdraw
        const PAD: i32 = 8;
        let (w, h, bpp) = (self.w, self.h as i32, self.bpp);
        let (r0, r1) = (r0.max(0), r1.min(h));
        let (x0, x1) = (x0.max(0), x1.min(w as i32));
        if r1 <= r0 || x1 <= x0 {
            return true;
        }
        let (t0, tx0) = (r0 - PAD, x0 - PAD);
        let th = (r1 + PAD - t0) as usize;
        let tw = (x1 + PAD - tx0) as usize;
        let n = tw * th * bpp;
        let (Some(mut a), Some(mut white)) = (try_filled(n, 0), try_filled(n, 255)) else { return false };
        for buf in [&mut a, &mut white] {
            let mut t = Target { buf: &mut buf[..], stride: tw, bpp, clip: (x0 - tx0, r0 - t0, x1 - tx0, r1 - t0), ox: -tx0, oy: -t0 };
            render_items(&lr.list.fixed, doc, &mut t, images, ui, None);
        }
        let nc = bpp.min(3);
        let full = x0 == 0 && x1 == w as i32;
        for r in r0..r1 {
            let sr = (r - t0) as usize;
            let mut any = false;
            for x in x0..x1 {
                let so = (sr * tw + (x - tx0) as usize) * bpp;
                let p = r as usize * w + x as usize;
                let o = p * bpp;
                let mut mm = 255u8;
                for c in 0..nc {
                    let mc = white[so + c].saturating_sub(a[so + c]);
                    mm = mm.min(mc);
                    any |= mc != 255 || a[so + c] != 0;
                }
                self.a[o..o + bpp].copy_from_slice(&a[so..so + bpp]);
                self.m[p] = mm;
            }
            if !any && !full {
                // columns outside the box keep their pixels: m = 255 means a = 0 there
                let row = &self.m[r as usize * w..(r as usize + 1) * w];
                any = row[..x0 as usize].iter().chain(row[x1 as usize..].iter()).any(|&v| v != 255);
            }
            self.identity[r as usize] = !any;
            self.span[r as usize] = if any { self.row_span(r as usize) } else { (0, 0) };
        }
        true
    }

    pub fn fits(&self, w: usize, h: usize, bpp: usize) -> bool {
        self.w == w && self.h == h && self.bpp == bpp
    }

    /// Composites layer rows `r0..r1` over `content` (same geometry as the layer) into
    /// `dst` at (`x`, `y`) with `stride` pixels per row: dst = content * m / 256 + a.
    pub fn composite(&self, content: &[u8], dst: &mut [u8], stride: usize, x: usize, y: usize, r0: usize, r1: usize) {
        let row = self.w * self.bpp;
        let r1 = r1.min(self.h);
        for r in r0..r1 {
            let s = r * row;
            let d = ((y + r) * stride + x) * self.bpp;
            if s + row > content.len() || d + row > dst.len() {
                return;
            }
            let (src, out) = (&content[s..s + row], &mut dst[d..d + row]);
            out.copy_from_slice(src);
            if self.identity[r] {
                continue;
            }
            // only the columns the layer touches blend (span), the rest stays a copy
            let (x0, x1) = (self.span[r].0 as usize, self.span[r].1 as usize);
            if x1 <= x0 {
                continue;
            }
            let (b0, b1) = (x0 * self.bpp, x1 * self.bpp);
            let (src, out) = (&src[b0..b1], &mut out[b0..b1]);
            let (a, m) = (&self.a[s + b0..s + b1], &self.m[r * self.w + x0..r * self.w + x1]);
            if self.bpp == 4 {
                // packed R/B lanes + G lane: three multiplies per pixel, no branches
                for (((sp, ap), op), &mm) in src.chunks_exact(4).zip(a.chunks_exact(4)).zip(out.chunks_exact_mut(4)).zip(m.iter()) {
                    let dd = u32::from_le_bytes([sp[0], sp[1], sp[2], sp[3]]);
                    let aa = u32::from_le_bytes([ap[0], ap[1], ap[2], 0]);
                    let mm = mm as u32;
                    let rb = (((dd & 0x00ff_00ff) * mm) >> 8) & 0x00ff_00ff;
                    let g = ((((dd >> 8) & 0xff) * mm) >> 8) & 0xff;
                    let o = ((rb | (g << 8)) + aa) | (dd & 0xff00_0000);
                    op.copy_from_slice(&o.to_le_bytes());
                }
            } else {
                let bpp = self.bpp;
                for (i, &mm) in m.iter().enumerate() {
                    let o = i * bpp;
                    for c in 0..bpp.min(3) {
                        out[o + c] = (((src[o + c] as u32 * mm as u32) >> 8) as u8).saturating_add(a[o + c]);
                    }
                    if bpp > 3 {
                        out[o + 3] = src[o + 3];
                    }
                }
            }
        }
    }
}

fn render_items(items: &[Item], doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState, prof: Option<&mut PaintProf>) {
    render_items_pinned(items, doc, t, images, ui, prof, (0, 0))
}

/// `pin`: the page scroll, added back for pinned fixed content (`Item::PinStart`).
#[allow(clippy::too_many_arguments)]
fn render_items_pinned(items: &[Item], doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState, prof: Option<&mut PaintProf>, pin: (i32, i32)) {
    render_items_under(items, doc, t, images, ui, prof, pin, None)
}

/// An effect open while its items are painted: a mask (V4) or a layer put down by mixing (V5), with what was under
/// them and the offsets they were opened with.
enum Open<'a> {
    Mask(Vec<(Clip, Vec<u8>)>, &'a crate::layout::paint::MaskPaint, i32, i32),
    Lerp(Vec<(Clip, Vec<u8>)>, &'a crate::layout::paint::LayerPaint, i32, i32),
    Plain,
}

/// `under`: the page painted under these items (they are the fixed layer) - backdrop filters see it.
#[allow(clippy::too_many_arguments)]
fn render_items_under(items: &[Item], doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState, mut prof: Option<&mut PaintProf>, pin: (i32, i32), under: Option<layers::Under>) {
    let mut stack: Vec<Clip> = Vec::new();
    let mut clip = t.clip;
    let (mut ox, mut oy) = (t.ox, t.oy);
    // the previous item, when it was an opaque rect: an identical rect right after it
    // (same box, colour, radius, clip) paints the same pixels again and is skipped
    let mut last_rect: Option<(i32, i32, i32, i32, Color, i32, Clip)> = None;
    // open masks (V4) and mixed layers (V5): the areas they work on and what was under them before their items.
    // A rounded rectangle (V6) works on its four corners only: everything else it keeps whole.
    let mut open: Vec<Open> = Vec::new();
    let mut i = 0;
    while i < items.len() {
        let it = &items[i];
        i += 1;
        if !matches!(it, Item::Rect { .. }) {
            last_rect = None;
        }
        match it {
            Item::MaskStart { mask, .. } => {
                // after its PushClip: the current clip is the box, cut by the band being painted
                let areas: Vec<Clip> = match mask.corner_rects() {
                    Some(cs) => cs.iter().map(|c| inter(clip, (c.0 + ox, c.1 + oy, c.0 + ox + c.2, c.1 + oy + c.3))).filter(|c| !empty(*c)).collect(),
                    None => alloc::vec![clip],
                };
                let saved = areas.into_iter().filter_map(|r| save_area(t, r).map(|b| (r, b))).collect();
                open.push(Open::Mask(saved, mask, ox, oy));
                continue;
            }
            Item::MaskEnd => {
                if let Some(Open::Mask(saved, mask, mx, my)) = open.pop() {
                    let t_item = if prof.is_some() { crate::layout::prof_now() } else { 0 };
                    for (r, back) in &saved {
                        apply_mask(t, *r, back, mask, images, mx, my);
                    }
                    if let Some(p) = prof.as_deref_mut() {
                        p.us[5] += crate::layout::prof_now().saturating_sub(t_item);
                    }
                }
                continue;
            }
            Item::LayerStart { x, y, w, h, layer } => {
                let t_item = if prof.is_some() { crate::layout::prof_now() } else { 0 };
                if !layer.backdrop.is_empty() {
                    layers::backdrop(t, clip, &items[..i - 1], layer, doc, images, ui, ox, oy, pin, under);
                }
                let dest = inter(clip, (x + ox, y + oy, x + ox + w, y + oy + h));
                if layer.isolated() {
                    let end = layers::layer_end(items, i);
                    if end < items.len() {
                        if !empty(dest) {
                            layers::paint_isolated(t, clip, &items[i..end], layer, (*x, *y, *w, *h), doc, images, ui, ox, oy, pin, under);
                        }
                        i = end + 1;
                    } else {
                        // no end in this list (the items before a backdrop): the items plainly
                        open.push(Open::Plain);
                    }
                } else if (layer.opacity < 256 || layer.clip.is_some()) && !empty(dest) {
                    let saved = save_area(t, dest).map(|b| alloc::vec![(dest, b)]).unwrap_or_default();
                    open.push(Open::Lerp(saved, layer, ox, oy));
                } else {
                    open.push(Open::Plain);
                }
                if let Some(p) = prof.as_deref_mut() {
                    p.us[5] += crate::layout::prof_now().saturating_sub(t_item);
                }
                continue;
            }
            Item::LayerEnd => {
                if let Some(Open::Lerp(saved, layer, lx, ly)) = open.pop() {
                    let t_item = if prof.is_some() { crate::layout::prof_now() } else { 0 };
                    for (r, back) in &saved {
                        layers::lerp_end(t, *r, back, layer, lx, ly);
                    }
                    if let Some(p) = prof.as_deref_mut() {
                        p.us[5] += crate::layout::prof_now().saturating_sub(t_item);
                    }
                }
                continue;
            }
            Item::PinStart => {
                ox = t.ox + pin.0;
                oy = t.oy + pin.1;
                continue;
            }
            Item::PinEnd => {
                ox = t.ox;
                oy = t.oy;
                continue;
            }
            _ => {}
        }
        let t_item = if prof.is_some() { crate::layout::prof_now() } else { 0 };
        paint_item(it, doc, t, images, ui, &mut stack, &mut clip, &mut last_rect, ox, oy);
        if let Some(p) = prof.as_deref_mut() {
            let info = item_info(it);
            if info.0 != 255 {
                let d = crate::layout::prof_now().saturating_sub(t_item);
                p.us[info.0 as usize] += d;
                p.n[info.0 as usize] += 1;
                if d > p.worst.6 {
                    p.worst = (info.0, info.1, info.2, info.3, info.4, info.5, d);
                }
            }
        }
    }
}

/// The pixels of area `r` (masks: what was under the masked items). None = nothing to keep or no memory (the
/// masked items are then shown as they are).
fn save_area(t: &Target, r: Clip) -> Option<Vec<u8>> {
    if empty(r) || r.0 < 0 || r.1 < 0 {
        return None;
    }
    let (bpp, stride) = (t.bpp, t.stride);
    let (rw, rh) = ((r.2 - r.0) as usize, (r.3 - r.1) as usize);
    if (r.2 as usize) > stride || (r.3 as usize) * stride * bpp > t.buf.len() {
        return None;
    }
    let mut v: Vec<u8> = Vec::new();
    v.try_reserve_exact(rw * rh * bpp).ok()?;
    for y in r.1..r.3 {
        let a = (y as usize * stride + r.0 as usize) * bpp;
        v.extend_from_slice(&t.buf[a..a + rw * bpp]);
    }
    Some(v)
}

/// Rows of a mask worked out at a time (two scratch pictures of this many rows per layer).
const MASK_ROWS: i32 = 64;

/// The coverage (0..=255) of mask layer `l` over the rows `r` (buffer coordinates; `ox`, `oy` = where page 0, 0 is):
/// the layer drawn over black and over white - what changes is where it is see-through - so every picture and
/// gradient the painters draw is a mask, sized, placed and tiled as a background.
fn layer_alpha(l: &crate::layout::paint::MaskLayerPaint, r: Clip, images: &mut dyn Images, ox: i32, oy: i32) -> Option<Vec<u8>> {
    let (rw, rh) = ((r.2 - r.0) as usize, (r.3 - r.1) as usize);
    let n = rw * rh;
    let mut out: Vec<u8> = Vec::new();
    out.try_reserve_exact(n).ok()?;
    out.resize(n, 0);
    // the layer's clip box in the scratch pictures' coordinates (0, 0 = r's corner)
    let lc = match l.clip {
        Some(c) => inter((c.0 + ox, c.1 + oy, c.0 + ox + c.2, c.1 + oy + c.3), r),
        None => r,
    };
    let sc = (lc.0 - r.0, lc.1 - r.1, lc.2 - r.0, lc.3 - r.1);
    if let Some(rad) = &l.shape {
        // a rounded rectangle (V6): worked out row by row, no scratch pictures
        let a = (l.area.0 + ox, l.area.1 + oy, l.area.2, l.area.3);
        let rad = fit_radii(*rad, a.2, a.3);
        for (k, py) in (r.1..r.3).enumerate() {
            rrect_row(py, r.0, r.2, a, &rad, &mut out[k * rw..(k + 1) * rw]);
        }
        return Some(out);
    }
    if empty(sc) || (l.url.is_none() && l.spec.is_none()) {
        return Some(out);
    }
    let mut k: Vec<u8> = Vec::new();
    let mut w: Vec<u8> = Vec::new();
    k.try_reserve_exact(n * 4).ok()?;
    w.try_reserve_exact(n * 4).ok()?;
    k.resize(n * 4, 0);
    w.resize(n * 4, 255);
    let (ax, ay) = (l.area.0 + ox - r.0, l.area.1 + oy - r.1);
    for buf in [&mut k, &mut w] {
        let mut st = Target { buf: buf.as_mut_slice(), stride: rw, bpp: 4, clip: sc, ox: 0, oy: 0 };
        if let Some(u) = &l.url {
            if !images.draw_bg(&mut st, u, ax, ay, l.area.2, l.area.3, sc, l.mode, (l.px, l.py, l.pos_pct.0, l.pos_pct.1), l.repeat) {
                // not here yet: the box shows nothing (as in browsers while a mask picture loads)
                return Some(out);
            }
        } else if let Some(spec) = &l.spec {
            grad_paint(&mut st, sc, ax, ay, l.area.2, l.area.3, spec, 0);
        }
    }
    for (p, o) in out.iter_mut().enumerate() {
        let (kb, kg, kr) = (k[p * 4] as u32, k[p * 4 + 1] as u32, k[p * 4 + 2] as u32);
        *o = if l.luminance {
            // the colour's light (over black = colour x alpha)
            ((54 * kr + 183 * kg + 19 * kb) >> 8) as u8
        } else {
            255 - w[p * 4 + 1].saturating_sub(kg as u8)
        };
    }
    Some(out)
}

/// Cuts what the items between a MaskStart and its MaskEnd painted over area `r` by the mask: every pixel goes back
/// towards what was under them (`back`) by the mask's coverage - the same as painting them into a layer of their
/// own and putting it down through the mask (source-over items). Worked out in strips of `MASK_ROWS` rows.
fn apply_mask(t: &mut Target, r: Clip, back: &[u8], mask: &crate::layout::paint::MaskPaint, images: &mut dyn Images, ox: i32, oy: i32) {
    let (bpp, stride) = (t.bpp, t.stride);
    let rw = (r.2 - r.0) as usize;
    let mut y0 = r.1;
    while y0 < r.3 {
        let y1 = (y0 + MASK_ROWS).min(r.3);
        let strip = (r.0, y0, r.2, y1);
        // the layers from the bottom up, each with the ones under it
        let mut acc: Option<Vec<u8>> = None;
        for l in mask.layers.iter().rev() {
            let Some(a) = layer_alpha(l, strip, images, ox, oy) else { return };
            acc = Some(match acc {
                None => a,
                Some(mut below) => {
                    for (b, &a) in below.iter_mut().zip(a.iter()) {
                        let (x, y) = (a as u32, *b as u32);
                        *b = match l.op {
                            1 => x * (255 - y) / 255,
                            2 => x * y / 255,
                            3 => (x * (255 - y) + y * (255 - x)) / 255,
                            _ => x + y - x * y / 255,
                        } as u8;
                    }
                    below
                }
            });
        }
        let Some(m) = acc else { return };
        for y in y0..y1 {
            let row = (y as usize * stride + r.0 as usize) * bpp;
            let brow = (y - r.1) as usize * rw * bpp;
            let mrow = (y - y0) as usize * rw;
            for x in 0..rw {
                let mv = m[mrow + x] as i32;
                if mv == 255 {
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
        y0 = y1;
    }
}

#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn paint_item(it: &Item, doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState, stack: &mut Vec<Clip>, clip_ref: &mut Clip, last_rect: &mut Option<(i32, i32, i32, i32, Color, i32, Clip)>, ox: i32, oy: i32) {
    let clip = *clip_ref;
    {
        match it {
            Item::PushClip { x, y, w, h } => {
                stack.push(clip);
                *clip_ref = inter(clip, (x + ox, y + oy, x + ox + w, y + oy + h));
            }
            Item::PinStart | Item::PinEnd => {}
            Item::PopClip => {
                *clip_ref = stack.pop().unwrap_or(t.clip);
            }
            // (masks: render_items_pinned)
            Item::MaskStart { .. } | Item::MaskEnd | Item::LayerStart { .. } | Item::LayerEnd => {}
            _ if empty(clip) => {}
            Item::Rect { x, y, w, h, color, radius } => {
                let key = (*x, *y, *w, *h, *color, *radius, clip);
                if color.a == 255 && *last_rect == Some(key) {
                    return;
                }
                *last_rect = if color.a == 255 { Some(key) } else { None };
                rounded(t, clip, x + ox, y + oy, *w, *h, *radius, *color);
            }
            Item::Gradient { x, y, w, h, from, to, horizontal, .. } => gradient(t, clip, x + ox, y + oy, *w, *h, *from, *to, *horizontal),
            Item::Grad { x, y, w, h, spec, radius } => grad_paint(t, clip, x + ox, y + oy, *w, *h, spec, *radius),
            Item::Shadow { x, y, w, h, radius, blur, color, inset, hx, hy, hw, hh, hr } => shadow_paint(t, clip, (x + ox, y + oy, *w, *h, *radius), *blur, *color, *inset, (hx + ox, hy + oy, *hw, *hh, *hr)),
            Item::TextShadow { x, y, w, text: s, px, bold, color, blur, italic, spacing, sub, face, size4 } => {
                let (xx, yy) = (x + ox, y + oy);
                let hh = (*px as i32 * 5) / 4;
                let lean = if *italic { *px as i32 / 3 + 2 } else { 0 };
                if yy + hh + blur < clip.1 || yy - blur > clip.3 || xx - blur - lean > clip.2 || xx + w + blur + lean < clip.0 {
                    return;
                }
                let norm = normalize_text(s);
                let s = norm.as_deref().unwrap_or(s);
                if *blur <= 0 && (!*italic || real_italic(*face)) && *spacing == 0 {
                    text_face(t, clip, xx, *sub, yy, s, *px, *bold, *face, *size4, *color);
                } else {
                    text_fx(t, clip, xx, *sub, yy, s, *px, *bold, *face, *size4, *color, *italic, *spacing, *blur);
                }
            }
            Item::Border { x, y, w, h, widths, colors, radius, radii, styles } => border(t, clip, x + ox, y + oy, *w, *h, *widths, *colors, *radius, radii.as_deref(), *styles),
            Item::Text { x, y, w, text: s, px, bold, italic, color, underline, strike, link, fx, .. } => {
                let (xx, yy) = (x + ox, y + oy);
                let hh = (*px as i32 * 5) / 4;
                // (an italic run leans a little past its box)
                let lean = if *italic { *px as i32 / 3 + 2 } else { 0 };
                if yy + hh + 6 < clip.1 || yy - 6 > clip.3 || xx - lean > clip.2 || xx + w + lean < clip.0 {
                    return;
                }
                let norm = normalize_text(s);
                let s = norm.as_deref().unwrap_or(s);
                if (*italic && !real_italic(fx.face)) || fx.spacing != 0 {
                    text_fx(t, clip, xx, fx.sub, yy, s, *px, *bold, fx.face, fx.size4, *color, *italic, fx.spacing, 0);
                } else {
                    text_face(t, clip, xx, fx.sub, yy, s, *px, *bold, fx.face, fx.size4, *color);
                }
                let hover = *link != NONE && *link == ui.hover_link;
                let line_c = if fx.deco_color.a > 0 { fx.deco_color } else { *color };
                // Chrome (V7): `auto` thickness = a tenth of the font size, drawn in whole pixels (at least 1); the
                // underline's top under the baseline by half of it (at least 1) for `text-underline-offset: auto`,
                // else by the offset; line-through centred a third of the ascent over the baseline, overline at
                // the ascent
                let s4 = if fx.size4 > 0 { fx.size4 as i32 } else { *px as i32 * 4 };
                let auto_thick = (s4 / 40).max(1);
                let thick = if fx.deco_thick > 0 { fx.deco_thick as i32 } else { auto_thick };
                // (thickness in 1/40 px for the half-thickness steps)
                let th40 = if fx.deco_thick > 0 { fx.deco_thick as i32 * 40 } else { s4 };
                let base = yy + (*px as i32 * 4) / 5;
                let asc = if fx.asc > 0 { fx.asc as i32 } else { (*px as i32 * 4) / 5 };
                let under = if fx.uoff == crate::layout::paint::UOFF_AUTO { base + ((th40 + 79) / 80).max(1) } else { base + fx.uoff as i32 };
                if *underline {
                    deco_line(t, clip, xx, under, *w, thick, line_c, fx.deco_style);
                } else if hover {
                    rect(t, clip, xx, under, *w, auto_thick, *color);
                }
                if *strike {
                    // top = baseline - ascent / 3 - thickness / 2, rounded (in 1/120 px)
                    let top120 = asc * 40 + th40 * 3 / 2;
                    let th = if fx.deco_thick > 0 { fx.deco_thick as i32 } else { auto_thick };
                    deco_line(t, clip, xx, base - (top120 + 60) / 120, *w, th, line_c, fx.deco_style);
                }
                if fx.overline {
                    deco_line(t, clip, xx, base - asc, *w, thick, line_c, fx.deco_style);
                }
            }
            Item::Image { x, y, w, h, url, cover, radius } => {
                let (xx, yy) = (x + ox, y + oy);
                if *w <= 0 || *h <= 0 || empty(inter(clip, (xx, yy, xx + w, yy + h))) {
                    return;
                }
                let r = (*radius).min(*w / 2).min(*h / 2);
                let saved = if r > 1 { save_corners(t, clip, xx, yy, *w, *h, r) } else { Vec::new() };
                // an inline <svg> (layout::paint::svg_url) that is not ready shows nothing:
                // a grey box would flash behind every icon
                if !images.draw(t, url, xx, yy, *w, *h, clip, if *cover { ImgFit::Cover } else { ImgFit::Fill }) && !url.starts_with("data:image/svg+xml;utf8,<svg") {
                    rect(t, clip, xx, yy, *w, *h, Color { r: 0xdd, g: 0xe1, b: 0xe8, a: 255 });
                }
                if r > 1 {
                    restore_corners(t, clip, xx, yy, *w, *h, r, &saved);
                }
            }
            Item::BgImage { x, y, w, h, url, mode, px, py, pos_pct, repeat } => {
                let (xx, yy) = (x + ox, y + oy);
                if empty(inter(clip, (xx, yy, xx + w, yy + h))) {
                    return;
                }
                images.draw_bg(t, url, xx, yy, *w, *h, clip, *mode, (*px, *py, pos_pct.0, pos_pct.1), *repeat);
            }
            Item::Bullet { x, y, size, kind, color } => {
                let (xx, yy) = (x + ox, y + oy);
                let s8 = size * 8;
                match kind {
                    // (anti-aliased by samples, so a repaint band through a bullet draws the same pixels)
                    0 => aa_disc(t, clip, xx * 8 + s8 / 2, yy * 8 + s8 / 2, s8 / 2, *color),
                    1 => {
                        // a ring a tenth of its size thick (at least 1 px)
                        let (cx8, cy8, r8) = (xx * 8 + s8 / 2, yy * 8 + s8 / 2, s8 / 2);
                        let inner = (r8 - (s8 / 10).max(8)).max(0);
                        let (oo, ii) = (r8 as i64 * r8 as i64, inner as i64 * inner as i64);
                        aa_shape(t, clip, (xx - 1, yy - 1, xx + size + 1, yy + size + 1), *color, |px, py| {
                            let (dx, dy) = ((px - cx8) as i64, (py - cy8) as i64);
                            let d = dx * dx + dy * dy;
                            d <= oo && d > ii
                        });
                    }
                    // disclosure triangles (V8, Chrome's shapes): 3 = closed (pointing right), 4 = open (down)
                    3 | 4 => {
                        let (x8, y8) = (xx * 8, yy * 8);
                        let h = s8 * 866 / 1000;
                        let pts = if *kind == 3 {
                            [(x8, y8), (x8, y8 + s8), (x8 + h, y8 + s8 / 2)]
                        } else {
                            let d = (s8 - h) / 2;
                            [(x8, y8 + d), (x8 + s8, y8 + d), (x8 + s8 / 2, y8 + d + h)]
                        };
                        aa_shape(t, clip, (xx - 1, yy - 1, xx + size + 1, yy + size + 1), *color, |px, py| {
                            let side = |a: (i32, i32), b: (i32, i32)| (b.0 - a.0) as i64 * (py - a.1) as i64 - (b.1 - a.1) as i64 * (px - a.0) as i64;
                            let (s0, s1, s2) = (side(pts[0], pts[1]), side(pts[1], pts[2]), side(pts[2], pts[0]));
                            (s0 >= 0 && s1 >= 0 && s2 >= 0) || (s0 <= 0 && s1 <= 0 && s2 <= 0)
                        });
                    }
                    _ => rect(t, clip, xx, yy, *size, *size, *color),
                }
            }
            Item::Widget { x, y, w, h, node, kind, px, color, bare, look } => {
                // appearance: none - the page draws the control itself: only the text of a field, a select or a
                // button (a file input's button is its content, not its look)
                if !*bare || matches!(kind, ReplacedKind::TextInput | ReplacedKind::Password | ReplacedKind::TextArea | ReplacedKind::Select | ReplacedKind::SubmitButton | ReplacedKind::File) {
                    widget(t, clip, doc, ui, x + ox, y + oy, *w, *h, *node, *kind, *px, *color, *bare, look);
                }
            }
        }
    }
}

/// Paints the canvas, the page and the fixed layer for a viewport scrolled to `scroll_y`.
pub fn render_page(lr: &crate::layout::LayoutResult, doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState, scroll_x: i32, scroll_y: i32) {
    render_page_prof(lr, doc, t, images, ui, scroll_x, scroll_y, None)
}

/// render_page, optionally timing every item (PAINTPROF).
#[allow(clippy::too_many_arguments)]
pub fn render_page_prof(lr: &crate::layout::LayoutResult, doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState, scroll_x: i32, scroll_y: i32, prof: Option<&mut PaintProf>) {
    render_page_parts(lr, doc, t, images, ui, scroll_x, scroll_y, prof, true)
}

/// render_page_prof, with or without the fixed layer on top.
#[allow(clippy::too_many_arguments)]
pub fn render_page_parts(lr: &crate::layout::LayoutResult, doc: &Document, t: &mut Target, images: &mut dyn Images, ui: &UiState, scroll_x: i32, scroll_y: i32, mut prof: Option<&mut PaintProf>, with_fixed: bool) {
    let c = t.clip;
    // the canvas colour is skipped when the first page item is an opaque square rect that
    // already covers the whole viewport (the usual html/body background)
    let covered = match lr.list.items.first() {
        Some(Item::Rect { x, y, w, h, color, radius }) if color.a == 255 && *radius == 0 => {
            let (bx, by) = (t.ox - scroll_x + x, t.oy - scroll_y + y);
            bx <= c.0 && by <= c.1 && bx + w >= c.2 && by + h >= c.3
        }
        _ => false,
    };
    if !covered {
        rect(t, c, c.0, c.1, c.2 - c.0, c.3 - c.1, lr.canvas_bg);
    }
    layers::CANVAS.store((lr.canvas_bg.r as u32) << 16 | (lr.canvas_bg.g as u32) << 8 | lr.canvas_bg.b as u32, core::sync::atomic::Ordering::Relaxed);
    let base = (t.ox, t.oy);
    t.ox = base.0 - scroll_x;
    t.oy = base.1 - scroll_y;
    render_items_pinned(&lr.list.items, doc, t, images, ui, prof.as_deref_mut(), (scroll_x, scroll_y));
    t.ox = base.0;
    t.oy = base.1;
    if with_fixed {
        // a backdrop filter of a fixed box sees the page under it
        let under = layers::Under { items: &lr.list.items, ox: base.0 - scroll_x, oy: base.1 - scroll_y };
        render_items_under(&lr.list.fixed, doc, t, images, ui, prof, (scroll_x, scroll_y), Some(under));
    }
}

/// S5 (web-render): `render_page_parts` in `bands` bands of rows of the target's clip on all cores (the host's job
/// system, `set_cores`): the same pixels as one paint - every painter paints the same pixels whole or cut by a clip
/// (`effect_tests`), and a band writes only its own rows. `with_images(i, paint)` gives band `i` its pictures (each
/// band its own; the kernel's are a read-only copy of its picture cache that notes what it did not have). Returns
/// the bands used (1 = painted in one piece, here, as before).
#[allow(clippy::too_many_arguments)]
pub fn render_page_bands(lr: &crate::layout::LayoutResult, doc: &Document, t: &mut Target, with_images: &(dyn Fn(usize, &mut dyn FnMut(&mut dyn Images)) + Sync), ui: &UiState, scroll_x: i32, scroll_y: i32, with_fixed: bool, bands: usize) -> usize {
    let c = t.clip;
    let bands = bands.min(((c.3 - c.1).max(0) / 16) as usize).max(1);
    if bands <= 1 || cores() <= 1 {
        with_images(0, &mut |im| render_page_parts(lr, doc, t, im, ui, scroll_x, scroll_y, None, with_fixed));
        return 1;
    }
    let (stride, bpp, ox, oy) = (t.stride, t.bpp, t.ox, t.oy);
    let buf = Shared::new(t.buf);
    run_jobs(bands, &|i| {
        let (y0, y1) = split_range(c.1, c.3, bands, i);
        if y1 <= y0 {
            return;
        }
        // (every band sees the whole buffer for its coordinates; it writes only rows y0..y1, and what it reads
        // outside them only feeds pixels it throws away - a glyph strip's edges)
        let mut bt = Target { buf: unsafe { buf.whole() }, stride, bpp, clip: (c.0, y0, c.2, y1), ox, oy };
        with_images(i, &mut |im| render_page_parts(lr, doc, &mut bt, im, ui, scroll_x, scroll_y, None, with_fixed));
    });
    bands
}

#[cfg(test)]
mod effect_tests {
    use super::*;
    use crate::css::style::{GradDir, GradKind, GradStop, Gradient, RadialSize};
    use crate::css::values::Len;
    use crate::layout::paint::grad_spec;
    use alloc::sync::Arc;

    /// Tests that paint layers while another one changes the painter's switches (`set_cores`, `set_kept_max`:
    /// one process, test threads side by side) take turns: `layers_clipped_pieces_match_whole` failed now and
    /// then, "row strips differ", because `bands_on_cores_match_whole` switched the kept layer pictures off and
    /// the cores on in the middle of its paints.
    pub(super) static GLOBALS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn stop(r: u8, g: u8, b: u8, a: u8, pos: Option<f32>) -> GradStop {
        GradStop { color: Color { r, g, b, a }, pos: pos.map(|p| Len::Val(0.0, p)) }
    }

    fn items() -> Vec<Item> {
        let half = (Len::Val(0.0, 0.5), Len::Val(0.0, 0.5));
        let lin = Gradient { kind: GradKind::Linear(GradDir::Angle(135.0)), stops: alloc::vec![stop(255, 0, 0, 255, None), stop(0, 255, 0, 128, Some(0.4)), stop(0, 0, 255, 255, Some(0.4)), stop(20, 20, 20, 255, None)], repeating: false };
        let rad = Gradient { kind: GradKind::Radial { circle: false, size: RadialSize::FarthestCorner, pos: (Len::Val(0.0, 0.2), Len::Val(0.0, 0.3)) }, stops: alloc::vec![stop(255, 255, 255, 255, None), stop(10, 90, 200, 255, None)], repeating: false };
        let con = Gradient { kind: GradKind::Conic { from: 30.0, pos: half }, stops: alloc::vec![stop(255, 0, 0, 255, None), stop(0, 0, 255, 255, None)], repeating: false };
        let rep = Gradient { kind: GradKind::Linear(GradDir::To(1, 1)), stops: alloc::vec![stop(0, 0, 0, 255, Some(0.0)), stop(255, 255, 255, 255, Some(0.1))], repeating: true };
        let g = |g: &Gradient, x: i32, y: i32, radius: i32| Item::Grad { x, y, w: 90, h: 50, spec: Arc::new(grad_spec(g, 90.0, 50.0, 1.0).unwrap()), radius };
        alloc::vec![
            Item::Shadow { x: 12, y: 16, w: 60, h: 30, radius: 8, blur: 9, color: Color { r: 0, g: 0, b: 0, a: 150 }, inset: false, hx: 10, hy: 10, hw: 60, hh: 30, hr: 8 },
            Item::Shadow { x: 96, y: 6, w: 68, h: 38, radius: 0, blur: 0, color: Color { r: 20, g: 40, b: 200, a: 255 }, inset: false, hx: 100, hy: 10, hw: 60, hh: 30, hr: 0 },
            Item::Shadow { x: 184, y: 14, w: 52, h: 22, radius: 6, blur: 6, color: Color { r: 0, g: 0, b: 0, a: 200 }, inset: true, hx: 180, hy: 10, hw: 60, hh: 30, hr: 10 },
            g(&lin, 5, 60, 12),
            g(&rad, 100, 60, 0),
            g(&con, 195, 60, 25),
            g(&rep, 5, 120, 4),
            Item::TextShadow { x: 110, y: 130, w: 120, text: alloc::sync::Arc::from("Soft Shadow"), px: 20, bold: true, color: Color { r: 0, g: 0, b: 0, a: 180 }, blur: 5, italic: false, spacing: 0, sub: 0, face: 0, size4: 0 },
            Item::Text { x: 110, y: 126, w: 120, text: alloc::sync::Arc::from("Soft Shadow"), px: 20, bold: true, italic: false, mono: false, color: Color { r: 200, g: 30, b: 30, a: 140 }, underline: false, strike: false, node: NONE, link: NONE, fx: crate::layout::paint::TextFx::default() },
            // italic + letter spacing + a wavy coloured underline + an overline, accents and symbols
            Item::Text { x: 8, y: 150, w: 250, text: alloc::sync::Arc::from("Italic \u{010D}\u{0161}\u{017E} \u{2605} \u{2192} \u{20AC}"), px: 18, bold: false, italic: true, mono: false, color: Color { r: 20, g: 20, b: 90, a: 255 }, underline: true, strike: true, node: NONE, link: NONE, fx: crate::layout::paint::TextFx { spacing: 40, deco_style: 4, deco_thick: 2, deco_color: Color { r: 230, g: 60, b: 70, a: 255 }, overline: true, sub: 0, face: 0, size4: 0, uoff: 0, asc: 0 } },
            Item::TextShadow { x: 150, y: 100, w: 100, text: alloc::sync::Arc::from("spaced"), px: 16, bold: false, color: Color { r: 0, g: 0, b: 0, a: 255 }, blur: 0, italic: true, spacing: -8, sub: 0, face: 0, size4: 0 },
        ]
    }

    fn paint(clip: Clip, buf: &mut [u8], w: usize) {
        let doc = crate::html::parse("<html></html>");
        let mut t = Target { buf, stride: w, bpp: 4, clip, ox: 0, oy: 0 };
        render(&items(), &doc, &mut t, &mut NoImages, &UiState::default());
    }

    /// Shadows, gradients, text shadows and translucent text painted whole equal the same
    /// items painted in clipped pieces (the kernel repaints rows and boxes, not pages).
    #[test]
    fn clipped_pieces_match_whole() {
        webly_software::install_system().unwrap();
        let (w, h) = (300usize, 180usize);
        let mut whole = alloc::vec![0xe0u8; w * h * 4];
        paint((0, 0, w as i32, h as i32), &mut whole, w);
        assert!(whole.iter().any(|&v| v != 0xe0), "something was painted");
        // rows
        let mut strips = alloc::vec![0xe0u8; w * h * 4];
        let mut y = 0;
        for step in [7, 1, 13, 29, 3, 64, 200] {
            let y1 = (y + step).min(h as i32);
            paint((0, y, w as i32, y1), &mut strips, w);
            y = y1;
        }
        assert!(whole == strips, "row strips");
        // columns
        let mut cols = alloc::vec![0xe0u8; w * h * 4];
        let mut x = 0;
        for step in [11, 2, 37, 5, 90, 1, 400] {
            let x1 = (x + step).min(w as i32);
            paint((x, 0, x1, h as i32), &mut cols, w);
            x = x1;
        }
        if let Some(k) = whole.iter().zip(cols.iter()).position(|(a, b)| a != b) {
            panic!("column strips differ first at x {} y {}", (k / 4) % w, (k / 4) / w);
        }
    }

    fn corner_items() -> Vec<Item> {
        use crate::layout::paint::MaskPaint;
        let c = |r: u8, g: u8, b: u8, a: u8| Color { r, g, b, a };
        let lin = Gradient { kind: GradKind::Linear(GradDir::Angle(135.0)), stops: alloc::vec![stop(250, 180, 0, 255, None), stop(120, 60, 220, 255, None)], repeating: false };
        let area = (12, 110, 120, 60);
        alloc::vec![
            Item::Border { x: 6, y: 6, w: 90, h: 50, widths: [4; 4], colors: [c(40, 120, 220, 255); 4], radius: 12, radii: None, styles: [BS_DASHED; 4] },
            Item::Border { x: 104, y: 4, w: 96, h: 60, widths: [3, 6, 9, 2], colors: [c(220, 70, 40, 255), c(40, 120, 220, 255), c(70, 150, 60, 200), c(240, 180, 0, 255)], radius: 0, radii: Some(Arc::new([(20, 10), (5, 30), (0, 0), (40, 20)])), styles: [BS_DOUBLE, BS_GROOVE, BS_DOTTED, BS_SOLID] },
            Item::Border { x: 210, y: 6, w: 60, h: 40, widths: [0, 30, 40, 30], colors: [Color::TRANSPARENT, Color::TRANSPARENT, c(220, 70, 40, 255), Color::TRANSPARENT], radius: 0, radii: None, styles: [BS_SOLID; 4] },
            Item::Border { x: 210, y: 60, w: 80, h: 40, widths: [6; 4], colors: [c(150, 150, 150, 255); 4], radius: 0, radii: None, styles: [BS_INSET, BS_RIDGE, BS_OUTSET, BS_DOTTED] },
            Item::Border { x: 150, y: 110, w: 130, h: 60, widths: [7; 4], colors: [c(30, 90, 200, 255); 4], radius: 0, radii: Some(Arc::new([(40, 20); 4])), styles: [BS_DOUBLE; 4] },
            Item::PushClip { x: area.0, y: area.1, w: area.2, h: area.3 },
            Item::MaskStart { x: area.0, y: area.1, w: area.2, h: area.3, mask: Arc::new(MaskPaint::shape(area, [(30, 20), (0, 0), (60, 30), (8, 8)], None)) },
            Item::Rect { x: 0, y: 100, w: 300, h: 80, color: c(20, 160, 90, 255), radius: 0 },
            Item::Grad { x: 20, y: 105, w: 90, h: 50, spec: Arc::new(grad_spec(&lin, 90.0, 50.0, 1.0).unwrap()), radius: 0 },
            Item::MaskEnd,
            Item::PopClip,
        ]
    }

    /// Borders of every kind and rounded clips (V6) painted whole equal the same items painted in clipped pieces.
    #[test]
    fn corners_clipped_pieces_match_whole() {
        webly_software::install_system().unwrap();
        let (w, h) = (300usize, 180usize);
        let doc = crate::html::parse("<html></html>");
        let paint = |clip: Clip, buf: &mut [u8]| {
            let mut t = Target { buf, stride: w, bpp: 4, clip, ox: 0, oy: 0 };
            render(&corner_items(), &doc, &mut t, &mut NoImages, &UiState::default());
        };
        let mut whole = alloc::vec![0xe0u8; w * h * 4];
        paint((0, 0, w as i32, h as i32), &mut whole);
        let mut strips = alloc::vec![0xe0u8; w * h * 4];
        let mut y = 0;
        for step in [7, 1, 13, 29, 3, 64, 200] {
            let y1 = (y + step).min(h as i32);
            paint((0, y, w as i32, y1), &mut strips);
            y = y1;
        }
        // (the 4th byte is not a colour: fill_rect and the blends treat it differently)
        let differ = |a: &[u8], b: &[u8]| a.iter().zip(b.iter()).enumerate().position(|(i, (x, y))| i % 4 != 3 && x != y);
        if let Some(k) = differ(&whole, &strips) {
            panic!("row strips differ first at x {} y {}", (k / 4) % w, (k / 4) / w);
        }
        let mut cols = alloc::vec![0xe0u8; w * h * 4];
        let mut x = 0;
        for step in [11, 2, 37, 5, 90, 1, 400] {
            let x1 = (x + step).min(w as i32);
            paint((x, 0, x1, h as i32), &mut cols);
            x = x1;
        }
        if let Some(k) = differ(&whole, &cols) {
            panic!("column strips differ first at x {} y {}", (k / 4) % w, (k / 4) / w);
        }
        // the triangle: a point at its middle is painted, its top corners are not
        let px = |x: usize, y: usize| whole[(y * w + x) * 4 + 2];
        assert_eq!(px(240, 40), 220, "triangle middle");
        assert_eq!(px(212, 8), 0xe0, "triangle top-left stays clear");
    }

    /// Layers (V5) painted whole equal the same page painted in clipped pieces: blurs (big ones on a smaller
    /// picture), a backdrop filter, a turned box, clip paths, blending, an opacity group, a drop shadow.
    #[test]
    fn layers_clipped_pieces_match_whole() {
        webly_software::install_system().unwrap();
        let _one = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
        use crate::css::style::Cascade;
        use crate::css::{parse_stylesheet, MediaEnv, Origin, RuleIndex};
        let html = "<div class=g1></div><div class=g2></div><div class=stage><div class=glass>x</div></div><div class=r1>turn</div>\
                    <div class=c1></div><div class=c2></div><div class=b><i class=m1></i><i class=m2></i></div><div class=o><i></i></div><div class=ds></div>";
        let css = "body{margin:0;background:#203040} div{position:absolute} .g1{left:10px;top:10px;width:120px;height:70px;background:#7a4adb;border-radius:50%;filter:blur(20px)}\
                   .g2{left:150px;top:5px;width:60px;height:40px;background:#e14b2a;filter:blur(5px) saturate(2)}\
                   .stage{left:220px;top:10px;width:130px;height:90px;background:repeating-linear-gradient(45deg,#2a7de1 0 7px,#f2b705 7px 14px)}\
                   .glass{left:15px;top:15px;width:100px;height:60px;border-radius:12px;background:rgba(255,255,255,.3);backdrop-filter:blur(6px)}\
                   .r1{left:20px;top:110px;width:90px;height:40px;background:#4a9a3c;transform:rotate(-20deg) scale(1.1);color:#fff}\
                   .c1{left:130px;top:110px;width:70px;height:60px;background:#f2b705;clip-path:circle(28px at 50% 50%)}\
                   .c2{left:210px;top:110px;width:70px;height:60px;background:#2a7de1;clip-path:polygon(50% 0,100% 50%,50% 100%,0 50%)}\
                   .b{left:20px;top:190px;width:200px;height:50px;background:linear-gradient(90deg,#2a7de1,#f2b705)} .b i{position:absolute;top:5px;width:40px;height:40px;background:#e14b2a}\
                   .m1{left:10px;mix-blend-mode:multiply} .m2{left:60px;mix-blend-mode:luminosity}\
                   .o{left:240px;top:190px;width:60px;height:50px;background:#fff;opacity:.5} .o i{position:absolute;left:20px;top:10px;width:40px;height:30px;background:#000}\
                   .ds{left:310px;top:190px;width:40px;height:40px;background:#4a9a3c;border-radius:8px;filter:drop-shadow(4px 5px 3px rgba(0,0,0,.6))}";
        let doc = crate::html::parse(html);
        let env = MediaEnv { width: 360.0, height: 260.0, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        let styles = Cascade { index: &idx, env, state: crate::css::selectors::State::none(), base: "" }.compute(&doc);
        let lr = crate::layout::layout(&doc, &styles, &crate::layout::MonoMeasure, &crate::layout::NoImages, crate::layout::Viewport { width: 360.0, height: 260.0 });
        let layers = lr.list.items.iter().filter(|i| matches!(i, Item::LayerStart { .. })).count();
        assert!(layers >= 9, "layers made: {}", layers);
        let (w, h) = (360usize, 260usize);
        let paint = |clip: Clip, buf: &mut [u8]| {
            let mut t = Target { buf, stride: w, bpp: 4, clip, ox: 0, oy: 0 };
            render_page_parts(&lr, &doc, &mut t, &mut NoImages, &UiState::default(), 0, 0, None, true);
        };
        let differ = |a: &[u8], b: &[u8]| a.iter().zip(b.iter()).enumerate().position(|(i, (x, y))| i % 4 != 3 && x != y);
        let mut whole = alloc::vec![0u8; w * h * 4];
        paint((0, 0, w as i32, h as i32), &mut whole);
        let mut strips = alloc::vec![0u8; w * h * 4];
        let mut y = 0;
        for step in [7, 1, 13, 29, 3, 64, 50, 200] {
            let y1 = (y + step).min(h as i32);
            paint((0, y, w as i32, y1), &mut strips);
            y = y1;
        }
        if let Some(k) = differ(&whole, &strips) {
            panic!("row strips differ first at x {} y {}", (k / 4) % w, (k / 4) / w);
        }
        let mut cols = alloc::vec![0u8; w * h * 4];
        let mut x = 0;
        for step in [11, 2, 37, 5, 90, 1, 120, 400] {
            let x1 = (x + step).min(w as i32);
            paint((x, 0, x1, h as i32), &mut cols);
            x = x1;
        }
        if let Some(k) = differ(&whole, &cols) {
            panic!("column strips differ first at x {} y {}", (k / 4) % w, (k / 4) / w);
        }
    }

    /// S5: a page painted in bands on several threads (the kernel's cores) equals one paint, big blurs in jobs too;
    /// every band gets its own pictures.
    #[test]
    fn bands_on_cores_match_whole() {
        webly_software::install_system().unwrap();
        let _one = GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
        use crate::css::style::Cascade;
        use crate::css::{parse_stylesheet, MediaEnv, Origin, RuleIndex};
        std::thread_local! { static ID: usize = NEXT.fetch_add(1, core::sync::atomic::Ordering::Relaxed); }
        static NEXT: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(1);
        fn on_threads(n: usize, f: &(dyn Fn(usize) + Sync)) {
            std::thread::scope(|s| {
                for i in 0..n {
                    s.spawn(move || f(i));
                }
            });
        }
        fn core() -> usize {
            ID.with(|c| *c)
        }
        let html = "<div class=glow></div><div class=g2></div><div class=stage><div class=glass>glass text</div></div><div class=r1>turned</div>\
                    <p class=t>Some text over the bands, Some text over the bands, Some text over the bands</p><div class=c1></div><div class=ds></div>";
        let css = "body{margin:0;background:#203040;color:#fff;font-size:15px} div{position:absolute}\
                   .glow{left:20px;top:20px;width:420px;height:260px;background:#7a4adb;border-radius:40%;filter:blur(30px)}\
                   .g2{left:300px;top:40px;width:260px;height:260px;background:#e14b2a;filter:blur(6px) saturate(2)}\
                   .stage{left:40px;top:300px;width:400px;height:200px;background:repeating-linear-gradient(45deg,#2a7de1 0 7px,#f2b705 7px 14px)}\
                   .glass{left:20px;top:20px;width:340px;height:150px;border-radius:12px;background:rgba(255,255,255,.3);backdrop-filter:blur(8px)}\
                   .r1{left:480px;top:330px;width:120px;height:60px;background:#4a9a3c;transform:rotate(-20deg) scale(1.1)}\
                   .t{position:absolute;left:10px;top:120px;width:560px;margin:0}\
                   .c1{left:470px;top:420px;width:90px;height:80px;background:#f2b705;clip-path:circle(38px at 50% 50%)}\
                   .ds{left:20px;top:520px;width:60px;height:40px;background:#4a9a3c;border-radius:8px;filter:drop-shadow(4px 5px 3px rgba(0,0,0,.6))}";
        let doc = crate::html::parse(html);
        let (w, h) = (640usize, 600usize);
        let env = MediaEnv { width: w as f32, height: h as f32, dark: false };
        let mut idx = RuleIndex::default();
        idx.add_sheet(&parse_stylesheet(crate::css::ua::UA_CSS), Origin::Ua, &env);
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        let styles = Cascade { index: &idx, env, state: crate::css::selectors::State::none(), base: "" }.compute(&doc);
        let lr = crate::layout::layout(&doc, &styles, &crate::layout::MonoMeasure, &crate::layout::NoImages, crate::layout::Viewport { width: w as f32, height: h as f32 });
        let ui = UiState::default();
        let differ = |a: &[u8], b: &[u8]| a.iter().zip(b.iter()).enumerate().position(|(i, (x, y))| i % 4 != 3 && x != y);
        // one paint, one core (no kept layer pictures: each paint makes its own)
        set_kept_max(0);
        let mut whole = alloc::vec![0u8; w * h * 4];
        {
            let mut t = Target { buf: &mut whole, stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
            render_page_parts(&lr, &doc, &mut t, &mut NoImages, &ui, 0, 0, None, true);
        }
        // the same bands one after another (a clip problem shows here, a race only on threads)
        for bands in [2usize, 3, 8, 13] {
            let mut out = alloc::vec![0u8; w * h * 4];
            for i in 0..bands {
                let (y0, y1) = split_range(0, h as i32, bands, i);
                let mut t = Target { buf: &mut out, stride: w, bpp: 4, clip: (0, y0, w as i32, y1), ox: 0, oy: 0 };
                render_page_parts(&lr, &doc, &mut t, &mut NoImages, &ui, 0, 0, None, true);
            }
            if let Some(k) = differ(&whole, &out) {
                panic!("{} bands in a row differ first at x {} y {}", bands, (k / 4) % w, (k / 4) / w);
            }
        }
        set_cores(Some(on_threads), Some(core), 4);
        for bands in [2usize, 3, 8, 13] {
            let mut out = alloc::vec![0u8; w * h * 4];
            let used = {
                let mut t = Target { buf: &mut out, stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
                render_page_bands(&lr, &doc, &mut t, &|_, paint| paint(&mut NoImages), &ui, 0, 0, true, bands)
            };
            assert_eq!(used, bands);
            if let Some(k) = differ(&whole, &out) {
                panic!("{} bands differ first at x {} y {}", bands, (k / 4) % w, (k / 4) / w);
            }
        }
        // with kept layer pictures: one band makes a picture, another core meanwhile paints its own part of it
        set_kept_max(24 << 20);
        for round in 0..3 {
            release_kept(usize::MAX);
            let mut out = alloc::vec![0u8; w * h * 4];
            {
                let mut t = Target { buf: &mut out, stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
                render_page_bands(&lr, &doc, &mut t, &|_, paint| paint(&mut NoImages), &ui, 0, 0, true, 6 + round);
            }
            if let Some(k) = differ(&whole, &out) {
                panic!("kept pictures, round {}: differ first at x {} y {}", round, (k / 4) % w, (k / 4) / w);
            }
        }
        set_kept_max(0);
        // a clip inside the window (a scrolled page's band): only it is painted, the same pixels
        let mut out = alloc::vec![0u8; w * h * 4];
        {
            let mut t = Target { buf: &mut out, stride: w, bpp: 4, clip: (13, 101, 600, 457), ox: 0, oy: 0 };
            render_page_bands(&lr, &doc, &mut t, &|_, paint| paint(&mut NoImages), &ui, 0, 0, true, 5);
        }
        set_cores(None, None, 1);
        set_kept_max(24 << 20);
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                let inside = x >= 13 && x < 600 && y >= 101 && y < 457;
                let same = (0..3).all(|c| out[o + c] == if inside { whole[o + c] } else { 0 });
                assert!(same, "clipped bands at x {} y {} (inside {})", x, y, inside);
            }
        }
    }

    #[test]
    fn integer_helpers() {
        webly_software::install_system().unwrap();
        for n in [0u32, 1, 2, 3, 4, 15, 16, 17, 99, 10_000, 123_456_789, u32::MAX] {
            let r = isqrt(n) as u64;
            assert!(r * r <= n as u64 && (r + 1) * (r + 1) > n as u64, "isqrt({})", n);
        }
        // up, right, down, left and the diagonals, within a quarter degree
        for (right, down, turn) in [(0, -100, 0.0), (100, -100, 0.125), (100, 0, 0.25), (100, 100, 0.375), (0, 100, 0.5), (-100, 100, 0.625), (-100, 0, 0.75), (-100, -100, 0.875), (37, -100, 0.0564)] {
            let got = turn16(right, down) as f32 / 65536.0;
            assert!((got - turn).abs() < 0.001, "turn16({}, {}) = {} want {}", right, down, got, turn);
        }
        // a blurred edge: 256 inside, half on the edge, 0 outside, never increasing outwards
        let s = (10, 10, 40, 40, 6);
        assert_eq!(soft_cov(30, 30, s, 5), 256);
        assert_eq!(soft_cov(60, 30, s, 5), 0);
        let mut last = 256;
        for px in 40..60 {
            let c = soft_cov(px, 30, s, 5);
            assert!(c <= last);
            last = c;
        }
        let edge = soft_cov(49, 30, s, 5) + soft_cov(50, 30, s, 5);
        assert!((200..=312).contains(&edge), "half coverage at the edge, got {}", edge);
    }

    #[test]
    fn radial_transparent_tail_matches_full_lookup() {
        webly_software::install_system().unwrap();
        use crate::layout::paint::{GradGeom, GradSpec};
        // Keep the table scale fixed and extend the transparent tail to
        // an opaque entry beyond every sample to disable the fast path.
        let mut spec = GradSpec {
            geom: GradGeom::Radial { cx: 20.25, cy: 16.75, irx: 0.05, iry: 0.0625 },
            lut: alloc::vec![0xff00ff00, 0x88333333, 0x010000ff, 0],
            t0: 0.125, inv: 2.0, repeat: false, opaque: false, sig: 0,
        };
        let paint = |g: &GradSpec| {
            let mut buf = alloc::vec![0x78; 48 * 36 * 4];
            let clip = (3, 2, 46, 35);
            let mut t = Target { buf: &mut buf, stride: 48, bpp: 4, clip, ox: 0, oy: 0 };
            grad_paint(&mut t, clip, 0, 0, 48, 36, g, 0);
            buf
        };
        let fast = paint(&spec);
        spec.lut.resize(32, 0);
        spec.lut[31] = 0xffffffff;
        spec.inv = 0.25;
        assert_eq!(fast, paint(&spec));
    }

    #[test]
    fn gradient_tables() {
        webly_software::install_system().unwrap();
        // red -> blue, to the right: red at the left edge, blue at the right, purple between
        let g = Gradient { kind: GradKind::Linear(GradDir::To(1, 0)), stops: alloc::vec![stop(255, 0, 0, 255, None), stop(0, 0, 255, 255, None)], repeating: false };
        assert_eq!(g.simple(), Some((Color { r: 255, g: 0, b: 0, a: 255 }, Color { r: 0, g: 0, b: 255, a: 255 }, true)));
        let s = grad_spec(&g, 100.0, 20.0, 1.0).unwrap();
        assert_eq!(s.lut.len(), 256);
        assert!(s.opaque);
        assert_eq!(s.lut[0] >> 16 & 0xff, 255);
        assert_eq!(s.lut[255] & 0xff, 255);
        // a hard stop asks for the finer table, a transparent stop is not opaque
        let hard = Gradient { kind: GradKind::Linear(GradDir::Angle(45.0)), stops: alloc::vec![stop(0, 0, 0, 255, Some(0.0)), stop(0, 0, 0, 255, Some(0.5)), stop(255, 200, 0, 0, Some(0.5)), stop(255, 200, 0, 255, Some(1.0))], repeating: false };
        assert_eq!(hard.simple(), None);
        let s = grad_spec(&hard, 100.0, 100.0, 1.0).unwrap();
        assert_eq!(s.lut.len(), 1024);
        assert!(!s.opaque);
        assert_eq!(s.lut[500] >> 24, 255);
        assert!(s.lut[530] >> 24 < 40);
        // stops without positions are spread evenly; half opacity halves the alpha
        let three = Gradient { kind: GradKind::Linear(GradDir::To(0, 1)), stops: alloc::vec![stop(255, 0, 0, 255, None), stop(0, 255, 0, 255, None), stop(0, 0, 255, 255, None)], repeating: false };
        let s = grad_spec(&three, 10.0, 10.0, 0.5).unwrap();
        assert_eq!(s.lut[128] >> 8 & 0xff, 254);
        assert_eq!(s.lut[128] >> 24, 127);
    }
}

#[cfg(test)]
mod rrect_tests {
    use super::*;

    /// A rounded fill / ring painted whole equals the same shape painted in clipped strips
    /// (the kernel's repaint bands), and equals appkit's unclipped primitives.
    #[test]
    fn rounded_clipped_matches_whole() {
        webly_software::install_system().unwrap();
        let (w, h) = (200usize, 90usize);
        let shapes: [(i32, i32, i32, i32, i32, i32, Color); 5] = [
            (20, 10, 142, 44, 980, 0, Color::rgb(0, 0x71, 0xe3)),
            (20, 10, 142, 44, 980, 1, Color::rgb(0, 0x71, 0xe3)),
            (5, 3, 60, 80, 12, 3, Color::rgb(200, 10, 10)),
            (30, 20, 120, 50, 25, 2, Color { r: 10, g: 200, b: 10, a: 128 }),
            (7, 7, 33, 33, 8, 0, Color::rgb(9, 9, 9)),
        ];
        for (i, &(x, y, sw, sh, r, ring, c)) in shapes.iter().enumerate() {
            let paint = |buf: &mut Vec<u8>, clip: Clip| {
                let mut t = Target { buf: &mut buf[..], stride: w, bpp: 4, clip, ox: 0, oy: 0 };
                if ring == 0 {
                    rounded(&mut t, clip, x, y, sw, sh, r, c);
                } else {
                    border(&mut t, clip, x, y, sw, sh, [ring; 4], [c; 4], r, None, [BS_SOLID; 4]);
                }
            };
            let mut whole = alloc::vec![0x40u8; w * h * 4];
            paint(&mut whole, (0, 0, w as i32, h as i32));
            if c.a == 255 {
                let mut apk = alloc::vec![0x40u8; w * h * 4];
                let r2 = rrect_aa as fn(&mut Target, Clip, i32, i32, i32, i32, i32, i32, Color);
                let mut t = Target { buf: &mut apk[..], stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
                r2(&mut t, (0, 0, w as i32, h as i32), x, y, sw, sh, r, ring, c);
                assert!(apk == whole, "shape {} rrect_aa != appkit", i);
            }
            for step in [1i32, 7, 13, 30] {
                let mut parts = alloc::vec![0x40u8; w * h * 4];
                let mut y0 = 0;
                while y0 < h as i32 {
                    paint(&mut parts, (0, y0, w as i32, (y0 + step).min(h as i32)));
                    y0 += step;
                }
                assert!(parts == whole, "shape {} strips of {} differ", i, step);
            }
        }
    }
}

#[cfg(test)]
mod layer_tests {
    use super::*;

    /// FixedLayer::rebuild_rows gives the same layer as a full build after a change.
    #[test]
    fn rebuild_rows_matches_build() {
        // The fixed-layer pass temporarily disables backdrop filters on
        // core zero, shared with the whole-page paint tests in this process.
        let _one = super::effect_tests::GLOBALS.lock().unwrap_or_else(|e| e.into_inner());
        webly_software::install_system().unwrap();
        let html = "<html><body><div style='position:fixed;left:0;top:0;width:300px;height:200px;background:rgba(0,0,0,0.5)'></div><div style='position:fixed;left:20px;top:40px;width:200px;height:30px;background:#fff;border-radius:15px;border:1px solid #333'>fixed text line</div><p style='position:fixed;top:120px'>another line</p></body></html>";
        let doc = crate::html::parse(html);
        let env = crate::css::MediaEnv { width: 320.0, height: 200.0, dark: false };
        let mut idx = crate::css::RuleIndex::default();
        idx.add_sheet(&crate::css::parse_stylesheet(crate::css::ua::UA_CSS), crate::css::Origin::Ua, &env);
        let styles = crate::css::style::Cascade { index: &idx, env, state: crate::css::selectors::State::none(), base: "" }.compute(&doc);
        struct M;
        impl crate::layout::TextMeasure for M {
            fn width(&self, s: &str, px: f32, _b: bool) -> f32 {
                s.len() as f32 * px * 0.5
            }
        }
        struct NoImg;
        impl crate::layout::ImageInfo for NoImg {
            fn natural_size(&self, _u: &str) -> Option<(u32, u32)> {
                None
            }
        }
        impl Images for NoImg {
            fn draw(&mut self, _t: &mut Target, _u: &str, _x: i32, _y: i32, _w: i32, _h: i32, _c: Clip, _f: ImgFit) -> bool {
                false
            }
            fn draw_bg(&mut self, _t: &mut Target, _u: &str, _x: i32, _y: i32, _w: i32, _h: i32, _c: Clip, _m: BgMode, _p: (i32, i32, f32, f32), _r: (bool, bool)) -> bool {
                false
            }
        }
        let lr = crate::layout::layout(&doc, &styles, &M, &NoImg, crate::layout::Viewport { width: 320.0, height: 200.0 });
        assert!(!lr.list.fixed.is_empty());
        let ui = UiState::default();
        let full = FixedLayer::build(&lr, &doc, &mut NoImg, &ui, 320, 200, 4);
        let mut part = FixedLayer::build(&lr, &doc, &mut NoImg, &ui, 320, 200, 4);
        // scramble rows 30..90, then repair them
        for v in part.a[320 * 4 * 30..320 * 4 * 90].iter_mut() {
            *v = 7;
        }
        for v in part.m[320 * 30..320 * 90].iter_mut() {
            *v = 9;
        }
        part.rebuild_rows(&lr, &doc, &mut NoImg, &ui, 30, 90);
        assert!(part.a == full.a && part.m == full.m && part.identity == full.identity && part.span == full.span);
        // bands cutting through text lines and the rounded box edges
        for (a, b) in [(45, 52), (0, 3), (118, 127), (60, 61), (190, 200)] {
            for v in part.a[320 * 4 * a..320 * 4 * b].iter_mut() {
                *v = 3;
            }
            part.rebuild_rows(&lr, &doc, &mut NoImg, &ui, a as i32, b as i32);
            assert!(part.a == full.a && part.m == full.m && part.identity == full.identity && part.span == full.span, "band {}..{}", a, b);
        }
        // boxes cutting through text, rounded corners, the translucent cover's edge
        for (a, b, x0, x1) in [(45, 52, 10, 40), (40, 72, 200, 230), (118, 140, 0, 37), (0, 200, 295, 305), (60, 61, 0, 320), (190, 200, 150, 151)] {
            for r in a..b {
                for x in x0..x1 {
                    part.a[(r * 320 + x) * 4] = 5;
                    part.m[r * 320 + x] = 11;
                }
            }
            part.rebuild_rect(&lr, &doc, &mut NoImg, &ui, a as i32, b as i32, x0 as i32, x1 as i32);
            assert!(part.a == full.a && part.m == full.m && part.identity == full.identity && part.span == full.span, "box {}..{} x {}..{}", a, b, x0, x1);
        }
        let bands = changed_bands(&[(1, (10, 10, 12, 50)), (2, (0, 0, 5, 5))], &[(3, (10, 20, 12, 60)), (2, (0, 0, 5, 5))], 320, 200, 4);
        assert_eq!(bands, alloc::vec![(10, 60, 6, 16)]);
    }
}

#[cfg(test)]
mod gradient_tests {
    use super::*;

    #[test]
    fn opaque_horizontal_matches_blend() {
        webly_software::install_system().unwrap();
        let (w, h) = (37usize, 5usize);
        let from = Color { r: 10, g: 200, b: 30, a: 255 };
        let to = Color { r: 250, g: 20, b: 140, a: 255 };
        let mut a = alloc::vec![0x55u8; w * h * 4];
        let mut b = a.clone();
        {
            let mut t = Target { buf: &mut a[..], stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
            gradient(&mut t, (2, 1, 35, 4), 0, 0, w as i32, h as i32, from, to, true);
        }
        // reference: one opaque 1 px column rect per x with the lerped colour
        let mut t = Target { buf: &mut b[..], stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
        for xx in 2..35 {
            let k = xx;
            let c = Color { r: lerp(from.r, to.r, k, w as i32), g: lerp(from.g, to.g, k, w as i32), b: lerp(from.b, to.b, k, w as i32), a: 255 };
            rect(&mut t, (2, 1, 35, 4), xx, 0, 1, h as i32, c);
        }
        // (the 4th byte of a pixel is unused: the fast path writes 0xff there, rect() keeps it)
        let rgb = |v: &[u8]| v.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect::<Vec<u8>>();
        assert!(rgb(&a) == rgb(&b));
    }
}
