//! A software paint port for hosts with a filesystem. No font is redistributed.
use fontdue::Font;
use std::{cell::RefCell, collections::HashMap, path::Path, rc::Rc, sync::OnceLock};
use webly_paint::{Color, Paint, Weight};
static FONTS: OnceLock<(Font, Option<Font>)> = OnceLock::new();

pub fn install(regular: &Path, bold: Option<&Path>) -> Result<(), String> {
    fn read(p: &Path) -> Result<Font, String> {
        Font::from_bytes(
            std::fs::read(p).map_err(|e| e.to_string())?,
            Default::default(),
        )
        .map_err(String::from)
    }
    if FONTS.get().is_none() {
        let _ = FONTS.set((read(regular)?, bold.map(read).transpose()?));
    }
    webly_paint::install(&SOFTWARE);
    Ok(())
}
pub fn install_system() -> Result<(), String> {
    if let Some(p) = std::env::var_os("WEBLY_FONT") {
        return install(Path::new(&p), None);
    }
    for (dir, f, b) in [
        ("/System/Library/Fonts/Supplemental", "Arial", "Arial Bold"),
        (
            "/usr/share/fonts/truetype/dejavu",
            "DejaVuSans",
            "DejaVuSans-Bold",
        ),
        (
            "/usr/share/fonts/truetype/liberation2",
            "LiberationSans-Regular",
            "LiberationSans-Bold",
        ),
        ("C:/Windows/Fonts", "arial", "arialbd"),
    ] {
        let p = Path::new(dir).join(format!("{f}.ttf"));
        let bold = Path::new(dir).join(format!("{b}.ttf"));
        if p.is_file() {
            return install(&p, bold.is_file().then_some(&bold));
        }
    }
    Err("Set WEBLY_FONT to a local TrueType font".into())
}
fn font(w: Weight) -> &'static Font {
    let (r, b) = FONTS.get().unwrap();
    match w {
        Weight::Regular => r,
        Weight::Bold => b.as_ref().unwrap_or(r),
    }
}
// Keep fallback choice identical for measurement, line fitting and paint.
// Only open the system symbol font when the current face lacks a glyph.
fn glyph(primary: &Font, c: char) -> &Font {
    #[cfg(target_os = "macos")]
    if !c.is_ascii() && !primary.has_glyph(c) {
        static SYMBOLS: OnceLock<Option<Font>> = OnceLock::new();
        let symbols = SYMBOLS.get_or_init(|| {
            let data = std::fs::read("/System/Library/Fonts/Apple Symbols.ttf").ok()?;
            Font::from_bytes(data, Default::default()).ok()
        });
        if let Some(font) = symbols.as_ref().filter(|f| f.has_glyph(c)) {
            return font;
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = c;
    primary
}
fn text(bytes: &[u8]) -> &str {
    std::str::from_utf8(bytes).unwrap_or("")
}
fn size(px4: usize) -> f32 {
    (px4 as f32 * 0.25).clamp(1., 512.)
}
type Key = (usize, char, u32);
struct Glyph {
    metrics: fontdue::Metrics,
    coverage: Vec<u8>,
}
/// Drawn letters and their widths, reused by every frame and layout. Starting over at the limit
/// keeps the memory of a page with very many letters and sizes bounded.
#[derive(Default)]
struct Cache {
    glyphs: HashMap<Key, Rc<Glyph>>,
    bytes: usize,
    widths: HashMap<Key, i64>,
}
const GLYPH_BYTES: usize = 16 << 20;
const WIDTHS: usize = 1 << 16;
thread_local!(static CACHE: RefCell<Cache> = RefCell::default());

// The faces are statics, so an address names one for the life of the process.
fn key(f: &Font, c: char, px: f32) -> Key {
    (f as *const Font as usize, c, px.to_bits())
}
fn advance(f: &Font, c: char, px: f32) -> i64 {
    CACHE.with_borrow_mut(|cache| {
        if cache.widths.len() >= WIDTHS {
            cache.widths.clear();
        }
        *cache
            .widths
            .entry(key(f, c, px))
            .or_insert_with(|| (glyph(f, c).metrics(c, px).advance_width * 256.).round() as i64)
    })
}
fn drawn(f: &Font, c: char, px: f32) -> Rc<Glyph> {
    let key = key(f, c, px);
    if let Some(g) = CACHE.with_borrow(|cache| cache.glyphs.get(&key).cloned()) {
        return g;
    }
    let (metrics, coverage) = glyph(f, c).rasterize(c, px);
    let g = Rc::new(Glyph { metrics, coverage });
    CACHE.with_borrow_mut(|cache| {
        let size = g.coverage.len() + 96;
        if cache.bytes + size > GLYPH_BYTES {
            cache.glyphs.clear();
            cache.bytes = 0;
        }
        cache.bytes += size;
        cache.glyphs.insert(key, g.clone());
    });
    g
}
fn measure(t: &[u8], px4: usize, _face: u32, w: Weight) -> i64 {
    let f = font(w);
    text(t).chars().map(|c| advance(f, c, size(px4))).sum()
}
fn fit(t: &[u8], px: usize, max: usize, w: Weight) -> usize {
    let f = font(w);
    let mut pen = 0;
    for (i, c) in text(t).char_indices() {
        pen += advance(f, c, size(px * 4));
        if pen > max as i64 * 256 {
            return i;
        }
    }
    t.len()
}
fn blend(b: &mut [u8], s: usize, n: usize, x: usize, y: usize, c: &Color, a: u32) {
    if n < 3 || s == 0 || x >= s || y >= b.len() / n / s {
        return;
    }
    let off = (y * s + x) * n;
    let a = a.min(256);
    for (d, v) in b[off..off + 3].iter_mut().zip([c.b, c.g, c.r]) {
        *d = ((v as u32 * a + *d as u32 * (256 - a)) / 256) as u8
    }
}
fn draw(
    b: &mut [u8],
    s: usize,
    n: usize,
    mut pen: i64,
    baseline: usize,
    t: &[u8],
    col: &Color,
    px4: usize,
    _face: u32,
    w: Weight,
    spacing: i64,
) -> i64 {
    let f = font(w);
    for ch in text(t).chars() {
        let g = drawn(f, ch, size(px4));
        let m = &g.metrics;
        let x = ((pen + 128) >> 8) + m.xmin as i64;
        let y = baseline as i64 - m.height as i64 - m.ymin as i64;
        for (i, &v) in g.coverage.iter().enumerate() {
            if v != 0 {
                blend(
                    b,
                    s,
                    n,
                    (x + (i % m.width) as i64) as usize,
                    (y + (i / m.width) as i64) as usize,
                    col,
                    v as u32 + 1,
                )
            }
        }
        pen += (m.advance_width * 256.).round() as i64 + spacing;
    }
    pen
}
static SOFTWARE: Paint = Paint {
    has_glyph: |x| char::from_u32(x).is_some_and(|c| glyph(font(Weight::Regular), c).has_glyph(c)),
    measure_text_prop_w: |t, p, w| ((measure(t, p * 4, 0, w) + 255) >> 8) as usize,
    measure_text_prop_w256: |t, p, w| measure(t, p * 4, 0, w),
    measure_face_w256: measure,
    fit_prefix_px_w: fit,
    draw_face_pen: draw,
    draw_text_prop_pen_w: |b, s, n, x, y, t, c, p, w, k| draw(b, s, n, x, y, t, c, p * 4, 0, w, k),
    face_info: |_| 0,
    face_metrics: |_| None,
    face_kern: |_, _, _, _| 0,
    face_widths: |_| None,
    use_rounded_corners: || true,
    fill_rect: |b, s, n, x, y, w, h, c| {
        if s == 0 || n < 3 || x >= s {
            return;
        }
        for j in y..y.saturating_add(h).min(b.len() / n / s) {
            for p in
                b[(j * s + x) * n..(j * s + x.saturating_add(w).min(s)) * n].chunks_exact_mut(n)
            {
                p[..3].copy_from_slice(&[c.b, c.g, c.r]);
            }
        }
    },
    fill_rounded_rect: None,
    draw_rounded_rect_thick: None,
    blend_over: blend,
};
