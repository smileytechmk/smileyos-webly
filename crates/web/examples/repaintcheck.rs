//! Checks repainting only the rows whose display items changed (kernel WebTab::draw_scrolled)
//! against a full paint, after DOM changes: repaintcheck page.html [width]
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

fn build(doc: &smiley_web::dom::Document, page_url: &str, width: f32, imgs: &mut Imgs) -> layout::LayoutResult {
    let env = MediaEnv { width, height: 712.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&css::parse_stylesheet(css::ua::UA_CSS), Origin::Ua, &env);
    for l in doc.descendants(doc.root).collect::<Vec<_>>() {
        if doc.is_tag(l, "link") && doc.attr(l, "rel").map(|r| r.to_ascii_lowercase().contains("stylesheet")).unwrap_or(false) {
            if let Some(h) = doc.attr(l, "href") {
                let u = smiley_web::url::resolve(page_url, h);
                if let Some(p) = u.strip_prefix("file://") {
                    if let Ok(src) = std::fs::read_to_string(p.split('?').next().unwrap()) {
                        idx.add_sheet(&css::parse_stylesheet_at(&src, &u), Origin::Author, &env);
                    }
                }
            }
        }
        if doc.is_tag(l, "style") {
            idx.add_sheet(&css::parse_stylesheet_at(&doc.text_content(l), page_url), Origin::Author, &env);
        }
    }
    let styles = Cascade { index: &idx, env, state: State::none(), base: page_url }.compute(doc);
    let info = Info(std::cell::RefCell::new(imgs));
    layout::layout(doc, &styles, &M, &info, Viewport { width, height: 712.0 })
}

fn main() {
    webly_software::install_system().unwrap();
    let _ = Instant::now();
    let a: Vec<String> = std::env::args().collect();
    let html = std::fs::read(&a[1]).unwrap();
    let width: f32 = a.get(2).and_then(|w| w.parse().ok()).unwrap_or(1280.0);
    let text = smiley_web::encoding::decode(&html, "");
    let page_url = format!("file://{}", std::fs::canonicalize(&a[1]).unwrap().display());
    let mut imgs = Imgs { base: page_url.clone(), cache: Default::default() };
    let (w, vh) = (width as usize, 712i32);
    let ui = UiState::default();
    let els: Vec<_> = {
        let d = smiley_web::html::parse(&text);
        d.descendants(d.root).filter(|&n| d.element(n).is_some()).collect()
    };
    let mut worst = 0;
    for case in 0..8usize {
        let mut doc = smiley_web::html::parse(&text);
        let l0 = build(&doc, &page_url, width, &mut imgs);
        let y0 = ((l0.height as i32 - vh).max(0) * (case as i32 % 3)) / 4;
        let mut scr = vec![0u8; w * vh as usize * 4];
        {
            let mut t = Target { buf: &mut scr, stride: w, bpp: 4, clip: (0, 0, w as i32, vh), ox: 0, oy: 0 };
            render::render_page(&l0, &doc, &mut t, &mut imgs, &ui, 0, y0);
        }
        // change something
        let n = els[(els.len() * (case + 1)) / 10];
        let what = match case % 4 {
            0 => { doc.set_attr(n, "style", "background: #e11d48; padding: 13px"); "style" }
            1 => { let t = doc.create_text("changed text that is a little longer than before"); doc.append_child(n, t); "text" }
            2 => { if doc.node(n).parent != smiley_web::dom::NONE { doc.detach(n); } "remove" }
            _ => { doc.set_attr(n, "class", "zz-none"); "class" }
        };
        let l1 = build(&doc, &page_url, width, &mut imgs);
        let y1 = if case >= 4 { (y0 + 90).min((l1.height as i32 - vh).max(0)) } else { y0.min((l1.height as i32 - vh).max(0)) };
        // --- kernel steps: move pixels by the scroll, then repaint scrolled-in + changed rows ---
        let row = w * 4;
        let d = (y1 - y0) as isize;
        let h = vh as isize;
        if d > 0 {
            for r in 0..(h - d) { let (s, t) = ((r + d) as usize * row, r as usize * row); scr.copy_within(s..s + row, t); }
        } else if d < 0 {
            for r in (0..(h + d)).rev() { let (s, t) = (r as usize * row, (r - d) as usize * row); scr.copy_within(s..s + row, t); }
        }
        let mut rows: Vec<(i32, i32)> = Vec::new();
        if d != 0 {
            rows.push(if d > 0 { ((h - d) as i32, vh) } else { (0, (-d) as i32) });
        }
        let (mut s0, mut s1, mut f0, mut f1) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        render::item_sigs(&l0.list.items, &ui, 0, 1, &mut s0);
        render::item_sigs(&l1.list.items, &ui, 0, 2, &mut s1);
        render::item_sigs(&l0.list.fixed, &ui, 0, 1, &mut f0);
        render::item_sigs(&l1.list.fixed, &ui, 0, 2, &mut f1);
        // fixed items moved with the pixels: their old and new rows
        for (_, r) in f0.iter().chain(f1.iter()) {
            rows.push(((r.1 - d.abs() as i32).max(0), (r.3 + d.abs() as i32).min(vh)));
        }
        rows.extend(render::changed_rows(&s0, &s1, &f0, &f1, y1, vh));
        if l0.canvas_bg != l1.canvas_bg { rows.push((0, vh)); }
        let rows = render::merge_rows(rows.into_iter().filter(|r| r.1 > r.0).collect());
        let mut scratch = Vec::new();
        let painted: i32 = rows.iter().map(|r| r.1 - r.0).sum();
        for &(b0, b1) in &rows {
            let off = render::paint_rows(&l1, &doc, &mut imgs, &ui, y1, w, 4, vh, b0, b1, &mut scratch).expect("paint rows: no memory");
            let n = (b1 - b0) as usize * row;
            scr[b0 as usize * row..b0 as usize * row + n].copy_from_slice(&scratch[off..off + n]);
        }
        let mut full = vec![0u8; w * vh as usize * 4];
        {
            let mut t = Target { buf: &mut full, stride: w, bpp: 4, clip: (0, 0, w as i32, vh), ox: 0, oy: 0 };
            render::render_page(&l1, &doc, &mut t, &mut imgs, &ui, 0, y1);
        }
        let bad = scr.chunks(4).zip(full.chunks(4)).filter(|(a, b)| a[..3] != b[..3]).count();
        let first = scr.chunks(4).zip(full.chunks(4)).position(|(a, b)| a[..3] != b[..3]).map(|i| (i % w, i / w));
        println!("case {} {} <{}> scroll {}->{}: repainted {} of {} rows in {} bands, {} pixels differ {:?}", case, what, doc.tag(n), y0, y1, painted, vh, rows.len(), bad, first);
        worst = worst.max(bad);
    }
    println!("worst {}", worst);
}
