//! Times CSS parse + rule index, HTML parse, cascade, layout and paint of one page on the host.
//! NAME=label REPS=3 NOIMG=1 cargo run -Zbindeps --release --features render --example perfbench -- page.html /dev/null [width]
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
            let img = if path.is_empty() { None } else { image::ImageReader::open(&clean).ok().and_then(|r| r.with_guessed_format().ok()).and_then(|r| r.decode().ok()).map(|i| i.to_rgba8()) };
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

fn read_url(u: &str) -> Option<String> {
    let p = u.strip_prefix("file://")?;
    let p = smiley_web::url::percent_decode(p.split('#').next().unwrap_or(""));
    let raw = std::fs::read(&p).or_else(|_| std::fs::read(p.split('?').next().unwrap_or(""))).ok()?;
    Some(smiley_web::encoding::decode(&raw, "text/css").to_string())
}

/// P4: like the kernel's collect_sheets (link + style + @import, media attr), file:// only.
fn main() {
    webly_software::install_system().unwrap();
    let a: Vec<String> = std::env::args().collect();
    let html = std::fs::read(&a[1]).unwrap();
    let out = &a[2];
    let width: f32 = a.get(3).and_then(|w| w.parse().ok()).unwrap_or(1280.0);
    let max_h: usize = a.get(4).and_then(|w| w.parse().ok()).unwrap_or(3000);
    let text = smiley_web::encoding::decode(&html, "");
    let t0 = Instant::now();
    let doc = smiley_web::html::parse(&text);
    let t_parse = t0.elapsed();
    let env = MediaEnv { width, height: 800.0, dark: false };
    let mut idx = RuleIndex::default();
    idx.add_sheet(&css::parse_stylesheet(css::ua::UA_CSS), Origin::Ua, &env);
    let page_url = format!("file://{}", std::fs::canonicalize(&a[1]).unwrap().display());
    let (mut ok, mut missing, mut rules) = (0, 0, 0);
    let css_parse = std::cell::Cell::new(std::time::Duration::ZERO);
    let css_index = std::cell::Cell::new(std::time::Duration::ZERO);
    let css_bytes = std::cell::Cell::new(0usize);
    let mut add = |src: &str, u: &str, idx: &mut RuleIndex, ok: &mut i32, missing: &mut i32, rules: &mut usize| {
        let tp = Instant::now();
        let sheet = css::parse_stylesheet_at(src, u);
        css_parse.set(css_parse.get() + tp.elapsed());
        css_bytes.set(css_bytes.get() + src.len());
        for r in &sheet.rules {
            if let css::Rule::Import(iu, _) = r {
                match read_url(iu) {
                    Some(s2) => {
                        let sh2 = css::parse_stylesheet_at(&s2, iu);
                        *rules += sh2.rules.len();
                        idx.add_sheet(&sh2, Origin::Author, &env);
                        *ok += 1;
                    }
                    None => *missing += 1,
                }
            }
        }
        *rules += sheet.rules.len();
        let ti = Instant::now();
        idx.add_sheet(&sheet, Origin::Author, &env);
        css_index.set(css_index.get() + ti.elapsed());
    };
    for l in doc.descendants(doc.root).collect::<Vec<_>>() {
        let Some(e) = doc.element(l) else { continue };
        let media_ok = e.attr("media").map(|m| css::media_attr_matches(m, &env)).unwrap_or(true);
        if e.name == "link" {
            let rel = e.attr("rel").unwrap_or("").to_ascii_lowercase();
            if rel.split_ascii_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate") && !e.has_attr("disabled") && media_ok {
                if let Some(h) = e.attr("href") {
                    let u = smiley_web::url::resolve(&page_url, h);
                    match read_url(&u) {
                        Some(src) => {
                            ok += 1;
                            add(&src, &u, &mut idx, &mut ok, &mut missing, &mut rules);
                        }
                        None => {
                            missing += 1;
                            eprintln!("missing css {}", u);
                        }
                    }
                }
            }
        }
        if e.name == "style" && media_ok {
            add(&doc.text_content(l), &page_url, &mut idx, &mut ok, &mut missing, &mut rules);
        }
    }

    let mut imgs = Imgs { base: page_url.clone(), cache: Default::default() };
    let reps: usize = std::env::var("REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let mut best_style = std::time::Duration::MAX;
    let mut styles = None;
    for _ in 0..reps {
        let t1 = Instant::now();
        let s = Cascade { index: &idx, env, state: State::none(), base: &page_url }.compute(&doc);
        best_style = best_style.min(t1.elapsed());
        styles = Some(s);
    }
    let styles = styles.unwrap();
    let mut best_layout = std::time::Duration::MAX;
    let mut lr = None;
    for i in 0..reps + 1 {
        let t2 = Instant::now();
        let l = {
            let info = Info(std::cell::RefCell::new(&mut imgs));
            layout::layout(&doc, &styles, &M, &info, Viewport { width, height: 768.0 })
        };
        if i > 0 { best_layout = best_layout.min(t2.elapsed()); }
        lr = Some(l);
    }
    let lr = lr.unwrap();
    let h = 768usize;
    let w = width as usize;
    let mut buf = vec![255u8; w * h * 4];
    let no_img = std::env::var("NOIMG").is_ok();
    let mut best_r = [std::time::Duration::MAX; 2];
    for (k, oy) in [0i32, ((lr.height as i32 - 768) / 2).max(0)].iter().enumerate() {
        for _ in 0..reps {
            let t3 = Instant::now();
            {
                let mut t = Target { buf: &mut buf, stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: -*oy };
                if no_img {
                    let mut none = NoImgs;
                    render::render_page(&lr, &doc, &mut t, &mut none, &UiState::default(), 0, 0);
                } else {
                    render::render_page(&lr, &doc, &mut t, &mut imgs, &UiState::default(), 0, 0);
                }
            }
            best_r[k] = best_r[k].min(t3.elapsed());
        }
    }
    let nodes = doc.descendants(doc.root).count();
    println!("{:<12} nodes {:>6} rules {:>6} | css {:>5} KB parse {:>8.2?} index {:>8.2?} | html {:>8.2?} style {:>9.2?} layout {:>9.2?} paint-top {:>9.2?} paint-mid {:>9.2?} | boxes {} items {} height {:.0}",
        std::env::var("NAME").unwrap_or_default(), nodes, rules, css_bytes.get() / 1024, css_parse.get(), css_index.get(), t_parse, best_style, best_layout, best_r[0], best_r[1], lr.boxes.len(), lr.list.items.len(), lr.height);
    let _ = (ok, missing, out);
}

struct NoImgs;
impl render::Images for NoImgs {
    fn draw(&mut self, _t: &mut Target, _url: &str, _x: i32, _y: i32, _w: i32, _h: i32, _clip: render::Clip, _fit: render::ImgFit) -> bool { false }
    fn draw_bg(&mut self, _t: &mut Target, _url: &str, _bx: i32, _by: i32, _bw: i32, _bh: i32, _clip: render::Clip, _mode: smiley_web::layout::paint::BgMode, _pos: (i32, i32, f32, f32), _repeat: (bool, bool)) -> bool { false }
}
