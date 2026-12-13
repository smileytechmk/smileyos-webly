//! Runs a page's scripts WITH real styles + layout (like Webly) and renders the result to a PNG.
//! cargo run --release --features js,render --example jsshot -- page.html out.png [ms=3000] [--w=1460] [--h=720] [--url=https://site/] [--eval=code]
//! TESTSITE=dir maps https://host/path to dir/host/path (tools/save_testpages.sh layout).
use smiley_web::css::{self, selectors::State, style::Cascade, MediaEnv, Origin, RuleIndex};
use smiley_web::dom::{Document, NONE};
use smiley_web::layout::{self, TextMeasure, Viewport};
use smiley_web::render::{self, Target, UiState};
use smiley_web::script::{loader::Loader, PageCtx, Script};
use std::collections::HashMap;
use std::time::Instant;

static mut T0: Option<Instant> = None;
fn now() -> f64 {
    unsafe { T0.map(|t| t.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0) }
}

static SITE: std::sync::OnceLock<(String, std::path::PathBuf)> = std::sync::OnceLock::new();

fn read_url(u: &str) -> Option<Vec<u8>> {
    if let Some((origin, dir)) = SITE.get() {
        if let Some(rest) = u.strip_prefix(origin.as_str()) {
            let p = smiley_web::url::percent_decode(rest.split(['?', '#']).next().unwrap_or(""));
            let p = p.trim_start_matches('/');
            let f = if p.is_empty() { dir.join("index.html") } else { dir.join(p) };
            if let Ok(b) = std::fs::read(f) {
                return Some(b);
            }
        }
    }
    if let (Ok(dir), Some(rest)) = (std::env::var("TESTSITE"), u.strip_prefix("https://").or_else(|| u.strip_prefix("http://"))) {
        let clean = smiley_web::url::percent_decode(rest.split('#').next().unwrap_or(""));
        for cand in [clean.clone(), clean.split('?').next().unwrap_or("").to_string()] {
            if let Ok(b) = std::fs::read(std::path::Path::new(&dir).join(&cand)) {
                return Some(b);
            }
        }
    }
    let p = u.strip_prefix("file://")?;
    let p = smiley_web::url::percent_decode(p.split('#').next().unwrap_or(""));
    std::fs::read(&p).or_else(|_| std::fs::read(p.split('?').next().unwrap_or(""))).ok()
}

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
    cache: HashMap<String, Option<image::RgbaImage>>,
}

impl Imgs {
    fn load(&mut self, url: &str) -> Option<&image::RgbaImage> {
        if !self.cache.contains_key(url) {
            let abs = smiley_web::url::resolve(&self.base, url);
            let img = read_url(&abs).and_then(|b| image::load_from_memory(&b).ok()).map(|i| i.to_rgba8());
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
            let (cw, ch) = (w as f32 / k, h as f32 / k);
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

/// Styles + layout of the current DOM (sheets re-collected each time, parsed sheets cached).
struct Page {
    url: String,
    env: MediaEnv,
    sheets: HashMap<String, css::Stylesheet>,
    gen: u32,
    out: Option<(std::sync::Arc<RuleIndex>, css::style::Styles, layout::LayoutResult)>,
}

impl Page {
    fn sheet(&mut self, key: String, src: impl FnOnce() -> Option<String>, at: &str) -> Option<&css::Stylesheet> {
        if !self.sheets.contains_key(&key) {
            let s = src()?;
            self.sheets.insert(key.clone(), css::parse_stylesheet_at(&s, at));
        }
        self.sheets.get(&key)
    }

    fn refresh(&mut self, doc: &Document, imgs: &mut Imgs, s: &mut Script) {
        // (scroll positions of boxes are part of the display list: Webly only rebuilds the
        // list for them, this test tool lays out again)
        let key = doc.generation.wrapping_add(doc.scroll_gen.wrapping_mul(0x9E37));
        if self.out.is_some() && key == self.gen {
            return;
        }
        self.gen = key;
        let env = self.env;
        let mut idx = RuleIndex::default();
        idx.add_sheet(&css::parse_stylesheet(css::ua::UA_CSS), Origin::Ua, &env);
        let url = self.url.clone();
        for l in doc.descendants(doc.root).collect::<Vec<_>>() {
            let Some(e) = doc.element(l) else { continue };
            let media_ok = e.attr("media").map(|m| css::media_attr_matches(m, &env)).unwrap_or(true);
            if !media_ok {
                continue;
            }
            if e.name == "link" {
                let rel = e.attr("rel").unwrap_or("").to_ascii_lowercase();
                if rel.split_ascii_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate") && !e.has_attr("disabled") {
                    if let Some(h) = e.attr("href") {
                        let u = smiley_web::url::resolve(&url, h);
                        let u2 = u.clone();
                        if let Some(sh) = self.sheet(u.clone(), move || read_url(&u2).map(|b| smiley_web::encoding::decode(&b, "text/css").to_string()), &u) {
                            idx.add_sheet(sh, Origin::Author, &env);
                        }
                    }
                }
            } else if e.name == "style" {
                let t = doc.text_content(l);
                let t2 = t.clone();
                if let Some(sh) = self.sheet(t, move || Some(t2), &url) {
                    idx.add_sheet(sh, Origin::Author, &env);
                }
            }
        }
        let styles = Cascade { index: &idx, env, state: State::none(), base: &self.url }.compute(doc);
        let lr = {
            let info = Info(std::cell::RefCell::new(imgs));
            layout::layout(doc, &styles, &M, &info, Viewport { width: env.width, height: env.height })
        };
        let idx = std::sync::Arc::new(idx);
        s.set_rules(idx.clone(), env);
        self.out = Some((idx, styles, lr));
    }
}

fn flush(s: &mut Script, doc: &mut Document, ctx: &PageCtx) -> bool {
    let ob = s.take_outbox();
    for (lvl, m) in &ob.console {
        let tag = ["log", "info", "warn", "error"].get(*lvl as usize).unwrap_or(&"log");
        println!("[console.{}] {}", tag, m);
    }
    // like Webly: a box a script scrolled gets its `scroll` event
    for n in &ob.scrolled {
        s.dispatch(doc, ctx, *n, "scroll", &[]);
    }
    let busy = !ob.requests.is_empty();
    for r in ob.requests {
        let body = read_url(&r.url);
        println!("[net] {} {} -> {}", r.method, r.url, if body.is_some() { "200" } else { "404" });
        let resp = smiley_web::script::NetResponse {
            status: if body.is_some() { 200 } else { 404 },
            status_text: String::from(if body.is_some() { "OK" } else { "Not Found" }),
            url: r.url.clone(),
            headers: vec![(String::from("content-type"), String::from(if r.url.ends_with(".json") { "application/json" } else { "text/plain" }))],
            body: body.unwrap_or_default(),
            error: None,
        };
        s.complete(doc, ctx, &r, resp);
    }
    busy
}

fn main() {
    webly_software::install_system().unwrap();
    unsafe { T0 = Some(Instant::now()) };
    let a: Vec<String> = std::env::args().collect();
    let path = std::fs::canonicalize(&a[1]).unwrap();
    let out = a[2].clone();
    let opt = |k: &str| a.iter().find_map(|x| x.strip_prefix(k)).and_then(|v| v.parse::<f32>().ok());
    let (w, h) = (opt("--w=").unwrap_or(1460.0), opt("--h=").unwrap_or(720.0));
    let ms: f64 = a.get(3).and_then(|x| x.parse().ok()).unwrap_or(3000.0);
    let mut url = format!("file://{}", path.display());
    if let Some(o) = a.iter().find_map(|x| x.strip_prefix("--url=")) {
        let host_end = o.find("://").map(|i| i + 3).and_then(|i| o[i..].find('/').map(|j| i + j)).unwrap_or(o.len());
        url = if host_end == o.len() { format!("{}/", o) } else { o.to_string() };
        let _ = SITE.set((o[..host_end].to_string(), path.parent().unwrap().to_path_buf()));
    }
    let html = smiley_web::encoding::decode(&std::fs::read(&path).unwrap(), "");
    let mut doc = smiley_web::html::parse(&html);
    let mut s = Script::new(&url, &url, (w, h), now);
    let mut page = Page { url: url.clone(), env: MediaEnv { width: w, height: h, dark: false }, sheets: HashMap::new(), gen: u32::MAX, out: None };
    let mut imgs = Imgs { base: url.clone(), cache: HashMap::new() };
    let mut ld = Loader::collect(&doc, &url);
    eprintln!("{} scripts", ld.items.len());
    macro_rules! ctx {
        () => {{
            page.refresh(&doc, &mut imgs, &mut s);
            let o = page.out.as_ref().unwrap();
            PageCtx { layout: Some(unsafe { &*(&o.2 as *const layout::LayoutResult) }), styles: Some(unsafe { &*(&o.1 as *const css::style::Styles) }), viewport: (w, h), scroll: (0.0, 0.0), now: now(), reflow: None, style_key: 0 }
        }};
    }
    let t_run = Instant::now();
    while !ld.done() {
        for (k, u) in ld.wanted(4) {
            let b = read_url(&u).map(|b| smiley_web::encoding::decode(&b, "").to_string());
            if b.is_none() {
                println!("[net] script {} -> 404", u);
            }
            ld.arrived(k, b);
        }
        let c = ctx!();
        ld.run_ready(&mut s, &mut doc, &c, &mut |name, bytes, ok| {
            eprintln!("script {} ({} KB) {}", name, bytes / 1024, if ok { "ok" } else { "FAILED" });
        });
        let c = ctx!();
        flush(&mut s, &mut doc, &c);
    }
    // (the loader fires DOMContentLoaded + load itself once every script ran)
    eprintln!("scripts + load {:?}", t_run.elapsed());
    let end = now() + ms;
    while now() < end {
        let c = ctx!();
        s.tick(&mut doc, &c);
        let c = ctx!();
        if !flush(&mut s, &mut doc, &c) {
            std::thread::sleep(std::time::Duration::from_millis(4));
        }
    }
    for arg in a.iter().skip(3) {
        if let Some(code) = arg.strip_prefix("--eval=") {
            let c = ctx!();
            s.run_script(&mut doc, &c, &format!("console.log(String({}))", code), "eval", NONE);
            let c = ctx!();
            flush(&mut s, &mut doc, &c);
        }
    }
    page.refresh(&doc, &mut imgs, &mut s);
    let (_, _, lr) = page.out.as_ref().unwrap();
    let max_h = opt("--maxh=").unwrap_or(3000.0) as usize;
    let ph = (lr.height.max(100.0) as usize).min(max_h);
    let pw = w as usize;
    let mut buf = vec![255u8; pw * ph * 4];
    {
        let mut t = Target { buf: &mut buf, stride: pw, bpp: 4, clip: (0, 0, pw as i32, ph as i32), ox: 0, oy: 0 };
        render::render_page(lr, &doc, &mut t, &mut imgs, &UiState::default(), 0, 0);
    }
    eprintln!("boxes {} items {} height {}", lr.boxes.len(), lr.list.items.len(), lr.height);
    let file = std::fs::File::create(&out).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pw as u32, ph as u32);
    enc.set_color(png::ColorType::Rgb);
    let mut wr = enc.write_header().unwrap();
    let rgb: Vec<u8> = buf.chunks(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    wr.write_image_data(&rgb).unwrap();
}
