//! Checks the kernel's scroll repaint (move pixels + paint the scrolled-in band off-screen)
//! against a full paint: scrollcheck page.html - [width] [css...]
use smiley_web::css::{self, selectors::State, style::Cascade, MediaEnv, Origin, RuleIndex};
use smiley_web::layout::{self, TextMeasure, Viewport};
use smiley_web::render::{self, Target, UiState};
use std::time::Instant;

struct M;
impl TextMeasure for M {
    fn width(&self, s: &str, px: f32, bold: bool) -> f32 {
        let px = (px + 0.5) as usize;
        let wt = if bold { smiley_web::paint::Weight::Bold } else { smiley_web::paint::Weight::Regular };
        // like the kernel: measured as it is drawn (characters the font lacks are replaced)
        let norm = smiley_web::render::normalize_text(s);
        let s = norm.as_deref().unwrap_or(s);
        (smiley_web::paint::host().measure_text_prop_w)(s.as_bytes(), px.max(1), wt) as f32
    }
}

struct Imgs {
    base: String,
    cache: std::collections::HashMap<String, Option<image::RgbaImage>>,
}

impl Imgs {
    fn load(&mut self, url: &str) -> Option<&image::RgbaImage> {
        if !self.cache.contains_key(url) {
            let abs = smiley_web::url::resolve(&self.base, url);
            let path = abs.strip_prefix("file://").unwrap_or("");
            let clean = smiley_web::url::percent_decode(path.split(['?', '#']).next().unwrap_or(""));
            let img = if path.is_empty() { None } else { image::open(&clean).ok().map(|i| i.to_rgba8()) };
            self.cache.insert(url.to_string(), img);
        }
        self.cache.get(url).unwrap().as_ref()
    }
}

struct Info<'a>(std::cell::RefCell<&'a mut Imgs>);
impl<'a> layout::ImageInfo for Info<'a> {
    fn natural_size(&self, url: &str) -> Option<(u32, u32)> {
        self.0.borrow_mut().load(url).map(|i| (i.width(), i.height()))
    }
}

fn blit(t: &mut Target, img: &image::RgbaImage, x: i32, y: i32, w: i32, h: i32, clip: render::Clip, sx0: f32, sy0: f32, sw: f32, sh: f32) {
    for yy in y.max(clip.1)..(y + h).min(clip.3) {
        for xx in x.max(clip.0)..(x + w).min(clip.2) {
            let u = sx0 + (xx - x) as f32 * sw / w as f32;
            let v = sy0 + (yy - y) as f32 * sh / h as f32;
            let p = img.get_pixel((u as u32).min(img.width() - 1), (v as u32).min(img.height() - 1));
            let a = p[3] as u32;
            let off = (yy as usize * t.stride + xx as usize) * 4;
            if off + 3 < t.buf.len() && a > 0 {
                for (k, c) in [p[2], p[1], p[0]].iter().enumerate() {
                    t.buf[off + k] = ((*c as u32 * a + t.buf[off + k] as u32 * (255 - a)) / 255) as u8;
                }
            }
        }
    }
}

impl render::Images for Imgs {
    fn draw(&mut self, t: &mut Target, url: &str, x: i32, y: i32, w: i32, h: i32, clip: render::Clip, fit: render::ImgFit) -> bool {
        let Some(img) = self.load(url).cloned() else { return false };
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        let (sx, sy, sw, sh) = if fit == render::ImgFit::Cover {
            let k = (w as f32 / iw).max(h as f32 / ih);
            let cw = w as f32 / k;
            let ch = h as f32 / k;
            ((iw - cw) / 2.0, (ih - ch) / 2.0, cw, ch)
        } else {
            (0.0, 0.0, iw, ih)
        };
        blit(t, &img, x, y, w, h, clip, sx, sy, sw, sh);
        true
    }
    fn draw_bg(&mut self, t: &mut Target, url: &str, bx: i32, by: i32, bw: i32, bh: i32, clip: render::Clip, mode: smiley_web::layout::paint::BgMode, _pos: (i32, i32, f32, f32), _repeat: (bool, bool)) -> bool {
        let Some(img) = self.load(url).cloned() else { return false };
        let clip = (clip.0.max(bx), clip.1.max(by), clip.2.min(bx + bw), clip.3.min(by + bh));
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        match mode {
            smiley_web::layout::paint::BgMode::Cover | smiley_web::layout::paint::BgMode::Contain => {
                let k = (bw as f32 / iw).max(bh as f32 / ih);
                let (dw, dh) = ((iw * k) as i32, (ih * k) as i32);
                blit(t, &img, bx + (bw - dw) / 2, by + (bh - dh) / 2, dw, dh, clip, 0.0, 0.0, iw, ih);
            }
            _ => blit(t, &img, bx, by, iw as i32, ih as i32, clip, 0.0, 0.0, iw, ih),
        }
        true
    }
}

fn main() {
    webly_software::install_system().unwrap();
    let a: Vec<String> = std::env::args().collect();
    let html = std::fs::read(&a[1]).unwrap();
    let width: f32 = a.get(3).and_then(|w| w.parse().ok()).unwrap_or(1280.0);
    let text = smiley_web::encoding::decode(&html, "");
    let t0 = Instant::now();
    let doc = smiley_web::html::parse(&text);
    let t_parse = t0.elapsed();
    let env = MediaEnv { width, height: 800.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&css::parse_stylesheet(css::ua::UA_CSS), Origin::Ua, &env);
    let page_url = format!("file://{}", std::fs::canonicalize(&a[1]).unwrap().display());
    // linked stylesheets that exist next to the page
    for l in doc.descendants(doc.root).collect::<Vec<_>>() {
        if doc.is_tag(l, "link") && doc.attr(l, "rel").map(|r| r.to_ascii_lowercase().contains("stylesheet")).unwrap_or(false) {
            if let Some(h) = doc.attr(l, "href") {
                let u = smiley_web::url::resolve(&page_url, h);
                if let Some(p) = u.strip_prefix("file://") {
                    if let Ok(src) = std::fs::read_to_string(p.split('?').next().unwrap()) {
                        idx.add_sheet(&css::parse_stylesheet_at(&src, &u), Origin::Author, &env);
                    }
                }
            }
        }
        if doc.is_tag(l, "style") {
            idx.add_sheet(&css::parse_stylesheet_at(&doc.text_content(l), &page_url), Origin::Author, &env);
        }
    }
    for f in a.iter().skip(4) {
        let src = std::fs::read_to_string(f).unwrap();
        idx.add_sheet(&css::parse_stylesheet(&src), Origin::Author, &env);
    }
    let t1 = Instant::now();
    let styles = Cascade { index: &idx, env, state: State::none(), base: &page_url }.compute(&doc);
    let t_style = t1.elapsed();
    let t2 = Instant::now();
    let mut imgs = Imgs { base: page_url.clone(), cache: Default::default() };
    let lr = {
        let info = Info(std::cell::RefCell::new(&mut imgs));
        layout::layout(&doc, &styles, &M, &info, Viewport { width, height: 800.0 })
    };
    let t_layout = t2.elapsed();
    if let Ok(cls) = std::env::var("DUMP") {
        for n in doc.descendants(doc.root) {
            if let Some(e) = doc.element(n) {
                if e.classes.iter().any(|c| *c == cls) || e.id == cls || e.name == cls {
                    let st = styles.get(n).unwrap();
                    eprintln!("<{} class={:?}> rect={:?} display={:?} width={:?} maxw={:?} margin={:?} pad={:?} flex=({},{},{:?})", e.name, e.classes, lr.rect_of(n), st.display, st.width, st.max_width, st.margin, st.padding, st.flex_grow, st.flex_shrink, st.flex_basis);
                }
            }
        }
    }
    let (w, vh) = (width as usize, 712usize);
    let paint = |imgs: &mut Imgs, buf: &mut [u8], clip: (i32, i32, i32, i32), oy: i32, sy: i32| {
        let mut t = Target { buf, stride: w, bpp: 4, clip, ox: 0, oy };
        render::render_page(&lr, &doc, &mut t, imgs, &UiState::default(), 0, sy);
    };
    let max_y = (lr.height as i32 - vh as i32).max(0);
    let mut worst = 0usize;
    let mut y0 = 0i32;
    for dy in [40i32, 120, -40, 300, -200, 17, 480, -123, 60, 60, 60, -300] {
        let y1 = (y0 + dy).clamp(0, max_y);
        let mut scr = vec![0u8; w * vh * 4];
        paint(&mut imgs, &mut scr, (0, 0, w as i32, vh as i32), 0, y0);
        // --- same steps as WebTab::draw_scrolled ---
        let h = vh as isize;
        let d = (y1 - y0) as isize;
        let row = w * 4;
        if d > 0 {
            for r in 0..(h - d) { let (s, t) = ((r + d) as usize * row, r as usize * row); scr.copy_within(s..s + row, t); }
        } else if d < 0 {
            for r in (0..(h + d)).rev() { let (s, t) = (r as usize * row, (r - d) as usize * row); scr.copy_within(s..s + row, t); }
        }
        let mut bands = vec![if d > 0 { (h - d, h) } else { (0, -d) }];
        for it in lr.list.fixed.iter() {
            if let Some((_, iy, _, ih)) = render::item_bounds(it) {
                let b = ((iy as isize - d.abs()).max(0), (iy as isize + ih as isize + d.abs()).min(h));
                if b.1 > b.0 { bands.push(b); }
            }
        }
        bands.sort();
        let mut merged: Vec<(isize, isize)> = Vec::new();
        for b in bands { match merged.last_mut() { Some(l) if b.0 <= l.1 => l.1 = l.1.max(b.1), _ => merged.push(b) } }
        let bands = merged;
        println!("  bands {:?}", bands);
        const MARGIN: isize = 80;
        for (b0, b1) in bands {
            if b1 <= b0 { continue; }
            let e0 = (b0 - MARGIN).max(0);
            let e1 = (b1 + MARGIN).min(h);
            let t0 = e0 - MARGIN;
            let th = (e1 + MARGIN - t0) as usize;
            let mut tmp = vec![0u8; w * th * 4];
            paint(&mut imgs, &mut tmp, (0, (e0 - t0) as i32, w as i32, (e1 - t0) as i32), (-t0) as i32, y1);
            for r in b0..b1 { let s = (r - t0) as usize * row; scr[r as usize * row..r as usize * row + row].copy_from_slice(&tmp[s..s + row]); }
        }
        // --- reference ---
        let mut full = vec![0u8; w * vh * 4];
        paint(&mut imgs, &mut full, (0, 0, w as i32, vh as i32), 0, y1);
        let bad = scr.chunks(4).zip(full.chunks(4)).filter(|(a, b)| a[..3] != b[..3]).count();
        let first = scr.chunks(4).zip(full.chunks(4)).position(|(a, b)| a[..3] != b[..3]).map(|i| (i % w, i / w));
        println!("scroll {} -> {} (dy {}): {} pixels differ {:?}", y0, y1, y1 - y0, bad, first);
        if bad > 0 {
            if let Ok(out) = std::env::var("DIFFPNG") {
                let rows: Vec<usize> = (0..vh).filter(|r| scr[r * row..(r + 1) * row].chunks(4).zip(full[r * row..(r + 1) * row].chunks(4)).any(|(a, b)| a[..3] != b[..3])).collect();
                println!("  diff rows {:?}..{:?} ({} rows)", rows.first(), rows.last(), rows.len());
                let mut im = image::RgbaImage::new(w as u32, (vh * 2) as u32);
                for y in 0..vh { for x in 0..w { let i = (y * w + x) * 4; im.put_pixel(x as u32, y as u32, image::Rgba([scr[i], scr[i + 1], scr[i + 2], 255])); im.put_pixel(x as u32, (y + vh) as u32, image::Rgba([full[i], full[i + 1], full[i + 2], 255])); } }
                im.save(format!("{}-{}.png", out, y1)).unwrap();
            }
        }
        worst = worst.max(bad);
        y0 = y1;
    }
    println!("fixed items {}, worst {}", lr.list.fixed.len(), worst);
    // --- FixedLayer cache: content-only paint + composite == full paint ---
    if !lr.list.fixed.is_empty() {
        let ui = UiState::default();
        let layer = render::FixedLayer::build(&lr, &doc, &mut imgs, &ui, w, vh, 4);
        let mut worst_d = 0u8;
        let mut bad = 0usize;
        for sy in [0i32, 60, 333, max_y] {
            let mut content = vec![0u8; w * vh * 4];
            {
                let mut t = Target { buf: &mut content, stride: w, bpp: 4, clip: (0, 0, w as i32, vh as i32), ox: 0, oy: 0 };
                render::render_page_parts(&lr, &doc, &mut t, &mut imgs, &ui, 0, sy, None, false);
            }
            let mut out = vec![0u8; w * vh * 4];
            layer.composite(&content, &mut out, w, 0, 0, 0, vh);
            let mut full = vec![0u8; w * vh * 4];
            paint(&mut imgs, &mut full, (0, 0, w as i32, vh as i32), 0, sy);
            for (a, b) in out.chunks(4).zip(full.chunks(4)) {
                let d = (0..3).map(|i| (a[i] as i32 - b[i] as i32).unsigned_abs() as u8).max().unwrap();
                worst_d = worst_d.max(d);
                if d > 2 { bad += 1; }
            }
        }
        println!("fixed layer cache: worst channel diff {}, {} pixels off by > 2", worst_d, bad);
    }
    let _ = (t_parse, t_style, t_layout);
}
