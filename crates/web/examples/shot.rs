//! Renders an HTML file (+ extra CSS files) to a PNG with the real engine + font.
//! cargo run -p smiley-web --features render --example shot -- page.html out.png [width] [css...]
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
    let out = &a[2];
    let width: f32 = a.get(3).and_then(|w| w.parse().ok()).unwrap_or(1280.0);
    let text = smiley_web::encoding::decode(&html, "");
    let t0 = Instant::now();
    let mut doc = smiley_web::html::parse(&text);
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
    // SCROLL=<px>: every scrolling box is scrolled down by that much (inner scrolling check)
    let lr = match std::env::var("SCROLL").ok().and_then(|v| v.parse::<f32>().ok()) {
        Some(px) => {
            for sc in lr.list.scrollers.clone() {
                eprintln!("scroller <{}> {}x{} at {},{} max {:?} user {:?}", doc.tag(sc.node), sc.w, sc.h, sc.x, sc.y, sc.max, sc.user);
                doc.set_scroll(sc.node, 0.0, px.min(sc.max.1));
            }
            let info = Info(std::cell::RefCell::new(&mut imgs));
            layout::relist(lr, &doc, &styles, &M, &info, Viewport { width, height: 800.0 })
        }
        None => lr,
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
    let h = (lr.height.max(100.0) as usize).min(12000);
    let w = width as usize;
    let mut buf = vec![255u8; w * h * 4];
    let t3 = Instant::now();
    {
        let mut t = Target { buf: &mut buf, stride: w, bpp: 4, clip: (0, 0, w as i32, h as i32), ox: 0, oy: 0 };
        render::render_page(&lr, &doc, &mut t, &mut imgs, &UiState::default(), 0, 0);
    }
    let t_render = t3.elapsed();
    eprintln!("parse {:?} style {:?} layout {:?} render {:?} boxes {} items {} height {}", t_parse, t_style, t_layout, t_render, lr.boxes.len(), lr.list.items.len(), lr.height);
    let file = std::fs::File::create(out).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    let mut wr = enc.write_header().unwrap();
    let mut rgb = Vec::with_capacity(w * h * 3);
    for p in buf.chunks(4) {
        rgb.push(p[2]);
        rgb.push(p[1]);
        rgb.push(p[0]);
    }
    wr.write_image_data(&rgb).unwrap();
}
