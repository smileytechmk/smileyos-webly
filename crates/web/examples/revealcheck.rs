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


fn index(doc: &smiley_web::dom::Document, page_url: &str, width: f32) -> (RuleIndex, MediaEnv) {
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
    (idx, env)
}

fn full_paint(lr: &layout::LayoutResult, doc: &smiley_web::dom::Document, imgs: &mut Imgs, ui: &UiState, w: usize, vh: i32, y: i32) -> Vec<u8> {
    let mut buf = vec![0u8; w * vh as usize * 4];
    let mut t = Target { buf: &mut buf, stride: w, bpp: 4, clip: (0, 0, w as i32, vh), ox: 0, oy: 0 };
    render::render_page(lr, doc, &mut t, imgs, ui, 0, y);
    buf
}

/// pixels off by more than 4 in a channel (compositing rounds), first / last of them
fn diff(a: &[u8], b: &[u8], w: usize) -> (usize, Option<(usize, usize)>, Option<(usize, usize)>) {
    let off = |a: &[u8], b: &[u8]| a[..3].iter().zip(&b[..3]).any(|(x, y)| (*x as i32 - *y as i32).abs() > 4);
    let bad = a.chunks(4).zip(b.chunks(4)).filter(|(a, b)| off(a, b)).count();
    let first = a.chunks(4).zip(b.chunks(4)).position(|(a, b)| off(a, b)).map(|i| (i % w, i / w));
    let last = a.chunks(4).zip(b.chunks(4)).rposition(|(a, b)| off(a, b)).map(|i| (i % w, i / w));
    (bad, first, last)
}

/// Reveal-on-scroll steps the way the kernel does them (partial restyle + repaint_only +
/// changed-rows repaint) against a full cascade + layout + paint:
/// revealcheck page.html [width] [reveal-class] [added-class]
fn main() {
    webly_software::install_system().unwrap();
    let a: Vec<String> = std::env::args().collect();
    let html = std::fs::read(&a[1]).unwrap();
    let width: f32 = a.get(2).and_then(|w| w.parse().ok()).unwrap_or(1532.0);
    let reveal = a.get(3).cloned().unwrap_or_else(|| "webly-reveal".into());
    let added = a.get(4).cloned().unwrap_or_else(|| "is-visible".into());
    let text = smiley_web::encoding::decode(&html, "");
    let page_url = format!("file://{}", std::fs::canonicalize(&a[1]).unwrap().display());
    let mut imgs = Imgs { base: page_url.clone(), cache: Default::default() };
    let (w, vh) = (width as usize, 712i32);
    let ui = UiState::default();
    let mut doc = smiley_web::html::parse(&text);
    let (idx, env) = index(&doc, &page_url, width);
    let cas = Cascade { index: &idx, env, state: State::none(), base: &page_url };
    let t = Instant::now();
    let mut styles = cas.compute(&doc);
    let vp = Viewport { width, height: 712.0 };
    let mut lr = {
        let info = Info(std::cell::RefCell::new(&mut imgs));
        layout::layout(&doc, &styles, &M, &info, vp)
    };
    println!("initial: {} rules, {} boxes, {} items (+{} fixed), height {} in {:?}", idx.rules.len(), lr.boxes.len(), lr.list.items.len(), lr.list.fixed.len(), lr.height, t.elapsed());
    let targets: Vec<_> = doc.descendants(doc.root).filter(|&n| doc.element(n).is_some() && doc.attr(n, "class").map(|c| c.split_whitespace().any(|k| k == reveal)).unwrap_or(false)).collect();
    println!("{} .{} elements", targets.len(), reveal);
    let mut y = 0i32;
    let use_layer = !lr.list.fixed.is_empty();
    let mut content: Vec<u8> = Vec::new();
    let mut layer: Option<render::FixedLayer> = None;
    let mut scr = if use_layer {
        content = vec![0u8; w * vh as usize * 4];
        {
            let mut t = Target { buf: &mut content, stride: w, bpp: 4, clip: (0, 0, w as i32, vh), ox: 0, oy: 0 };
            render::render_page_parts(&lr, &doc, &mut t, &mut imgs, &ui, 0, y, None, false);
        }
        let l = render::FixedLayer::build(&lr, &doc, &mut imgs, &ui, w, vh as usize, 4);
        let mut out = vec![0u8; w * vh as usize * 4];
        l.composite(&content, &mut out, w, 0, 0, 0, vh as usize);
        layer = Some(l);
        out
    } else {
        full_paint(&lr, &doc, &mut imgs, &ui, w, vh, y)
    };
    println!("fixed layer: {}", use_layer);
    let (mut sigs, mut fsigs) = (Vec::new(), Vec::new());
    render::item_sigs(&lr.list.items, &ui, 0, 1, &mut sigs);
    render::item_sigs(&lr.list.fixed, &ui, 0, 1, &mut fsigs);
    let mut nonce = 1u64;
    let mut worst = 0usize;
    let row = w * 4;
    // after the reveals: text changes of visible text nodes (count-up numbers, live
    // leaderboard rows) -> full restyle + layout + changed-rows repaint
    let text_steps: usize = std::env::var("TEXT_STEPS").ok().and_then(|v| v.parse().ok()).unwrap_or(12);
    let mut ops: Vec<(smiley_web::dom::NodeId, bool)> = targets.iter().map(|&n| (n, false)).collect();
    ops.extend((0..text_steps).map(|_| (smiley_web::dom::NONE, true)));
    for (step, &(n0, is_text)) in ops.iter().enumerate() {
        // text step: the step-th text node with a visible parent in the viewport
        let n = if is_text {
            let vis: Vec<_> = lr.rects.iter().filter(|r| r.2 as i32 >= y && (r.2 as i32) < y + vh && r.3 > 0.0).map(|r| r.0).collect();
            let mut found = smiley_web::dom::NONE;
            let mut k = 0usize;
            'outer: for &e in &vis {
                let kids: Vec<_> = doc.children(e).collect();
                for c in kids {
                    if matches!(doc.node(c).data, smiley_web::dom::NodeData::Text(_)) && doc.text_content(c).trim().len() > 1 {
                        if k == (step * 7) % vis.len().max(1) { found = c; break 'outer; }
                        k += 1;
                    }
                }
            }
            if found == smiley_web::dom::NONE { println!("step {:2} text: no text node in view", step); continue; }
            found
        } else { n0 };
        // scroll so the element is in view (kernel: move pixels, paint the new band)
        let ry = if is_text { y } else { lr.rects.iter().find(|r| r.0 == n).map(|r| r.2 as i32).unwrap_or(y) };
        let ny = if is_text { y } else { (ry - 200).max(0).min((lr.height as i32 - vh).max(0)) };
        // wheel steps of SCROLL_STEP px (default 60) up to the target, each one a band repaint
        let step_px: i32 = std::env::var("SCROLL_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
        let mut cur = y;
        let mut worst_step = (0usize, 0i32, None);
        while cur != ny {
            let next = if ny > cur { (cur + step_px).min(ny) } else { (cur - step_px).max(ny) };
            let d = (next - cur) as isize;
            let h = vh as isize;
            let buf: &mut Vec<u8> = if use_layer { &mut content } else { &mut scr };
            if d > 0 {
                for r in 0..(h - d) { let (s, t) = ((r + d) as usize * row, r as usize * row); buf.copy_within(s..s + row, t); }
            } else {
                for r in (0..(h + d)).rev() { let (s, t) = (r as usize * row, (r - d) as usize * row); buf.copy_within(s..s + row, t); }
            }
            let mut rows: Vec<(i32, i32)> = vec![if d > 0 { ((h - d) as i32, vh) } else { (0, (-d) as i32) }];
            if !use_layer {
                for it in lr.list.fixed.iter() {
                    if let Some((_, iy, _, ih)) = render::item_bounds(it) { rows.push(((iy - d.abs() as i32).max(0), (iy + ih + d.abs() as i32).min(vh))); }
                }
            }
            let mut scratch = Vec::new();
            for &(b0, b1) in &render::merge_rows(rows.into_iter().filter(|r| r.1 > r.0).collect()) {
                let off = render::paint_rows_parts(&lr, &doc, &mut imgs, &ui, next, w, 4, vh, b0, b1, &mut scratch, !use_layer).expect("paint rows: no memory");
                let nb = (b1 - b0) as usize * row;
                buf[b0 as usize * row..b0 as usize * row + nb].copy_from_slice(&scratch[off..off + nb]);
            }
            if use_layer {
                layer.as_ref().unwrap().composite(&content, &mut scr, w, 0, 0, 0, vh as usize);
            }
            cur = next;
            if std::env::var("STEPCHECK").is_ok() {
                let full = full_paint(&lr, &doc, &mut imgs, &ui, w, vh, cur);
                let (b, f, _) = diff(&scr, &full, w);
                if b > worst_step.0 { worst_step = (b, cur, f); }
            }
        }
        if worst_step.0 > 0 { println!("   worst wheel step: {} px off at y {} first {:?}", worst_step.0, worst_step.1, worst_step.2); }
        let d = 0isize;
        let h = vh as isize;
        if d.abs() < h {
            let buf: &mut Vec<u8> = if use_layer { &mut content } else { &mut scr };
            if d > 0 {
                for r in 0..(h - d) { let (s, t) = ((r + d) as usize * row, r as usize * row); buf.copy_within(s..s + row, t); }
            } else if d < 0 {
                for r in (0..(h + d)).rev() { let (s, t) = (r as usize * row, (r - d) as usize * row); buf.copy_within(s..s + row, t); }
            }
            let mut rows: Vec<(i32, i32)> = Vec::new();
            if d != 0 { rows.push(if d > 0 { ((h - d) as i32, vh) } else { (0, (-d) as i32) }); }
            if !use_layer {
                for it in lr.list.fixed.iter() {
                    if let Some((_, iy, _, ih)) = render::item_bounds(it) { rows.push(((iy - d.abs() as i32).max(0), (iy + ih + d.abs() as i32).min(vh))); }
                }
            }
            let mut scratch = Vec::new();
            for &(b0, b1) in &render::merge_rows(rows.into_iter().filter(|r| r.1 > r.0).collect()) {
                let off = render::paint_rows_parts(&lr, &doc, &mut imgs, &ui, ny, w, 4, vh, b0, b1, &mut scratch, !use_layer).expect("paint rows: no memory");
                let nb = (b1 - b0) as usize * row;
                buf[b0 as usize * row..b0 as usize * row + nb].copy_from_slice(&scratch[off..off + nb]);
            }
            if use_layer && d != 0 {
                layer.as_ref().unwrap().composite(&content, &mut scr, w, 0, 0, 0, vh as usize);
            }
        } else if use_layer {
            let mut t = Target { buf: &mut content, stride: w, bpp: 4, clip: (0, 0, w as i32, vh), ox: 0, oy: 0 };
            render::render_page_parts(&lr, &doc, &mut t, &mut imgs, &ui, 0, ny, None, false);
            layer.as_ref().unwrap().composite(&content, &mut scr, w, 0, 0, 0, vh as usize);
        } else {
            scr = full_paint(&lr, &doc, &mut imgs, &ui, w, vh, ny);
        }
        y = ny;
        let full_before = full_paint(&lr, &doc, &mut imgs, &ui, w, vh, y);
        let (sbad, sfirst, slast) = diff(&scr, &full_before, w);
        // reveal: add the class (kernel: attr_dirty -> compute_partial -> repaint_only)
        doc.attr_log.clear();
        if is_text {
            let old = doc.text_content(n);
            doc.set_text(n, &format!("{}{}", step * 37 % 1000, &old[old.len() / 2..]));
        } else {
            let cls = doc.attr(n, "class").unwrap_or("").to_string();
            doc.set_attr(n, "class", &format!("{} {}", cls, added));
        }
        let log = core::mem::take(&mut doc.attr_log);
        let t = Instant::now();
        let ad = if is_text { None } else { cas.attr_dirty(&mut doc, &log) };
        let (s1, how) = match ad {
            Some(d) => (cas.compute_partial(&doc, &styles, &d.dirty), format!("partial ({} dirty, {} flips)", d.dirty.iter().filter(|x| **x).count(), d.flips)),
            None => (cas.compute(&doc), "full cascade".to_string()),
        };
        let t_style = t.elapsed();
        // styles: partial vs a fresh full cascade
        let sfull = cas.compute(&doc);
        let mut style_diff = 0usize;
        let mut first_sd = None;
        for (i, (a, b)) in s1.nodes.iter().zip(sfull.nodes.iter()).enumerate() {
            let same = match (a, b) { (Some(a), Some(b)) => **a == **b, (None, None) => true, _ => false };
            if !same { style_diff += 1; if first_sd.is_none() { first_sd = Some(i); } }
        }
        let t = Instant::now();
        let (l1, path) = {
            let info = Info(std::cell::RefCell::new(&mut imgs));
            match if is_text { Err(String::from("text change")) } else { layout::repaint_only(lr, &doc, &s1, &M, &info, vp) } {
                Ok(l) => (l, "paint-only".to_string()),
                Err(e) => (layout::layout(&doc, &s1, &M, &info, vp), format!("refused: {}", e)),
            }
        };
        let t_lay = t.elapsed();
        let lf = {
            let info = Info(std::cell::RefCell::new(&mut imgs));
            layout::layout(&doc, &sfull, &M, &info, vp)
        };
        let items_same = format!("{:?}", l1.list.items) == format!("{:?}", lf.list.items) && format!("{:?}", l1.list.fixed) == format!("{:?}", lf.list.fixed);
        let rects_same = l1.rects == lf.rects;
        // kernel partial repaint: changed rows of the old vs new signatures
        nonce += 1;
        let (mut s2, mut f2) = (Vec::new(), Vec::new());
        render::item_sigs(&l1.list.items, &ui, 0, nonce, &mut s2);
        render::item_sigs(&l1.list.fixed, &ui, 0, nonce, &mut f2);
        let mut rows = if use_layer { render::changed_rows(&sigs, &s2, &[], &[], y, vh) } else { render::changed_rows(&sigs, &s2, &fsigs, &f2, y, vh) };
        if lr_bg(&l1) != lr_bg(&lf) { rows.push((0, vh)); }
        let rows = render::merge_rows(rows.into_iter().filter(|r| r.1 > r.0).collect());
        let painted: i32 = rows.iter().map(|r| r.1 - r.0).sum();
        let mut scratch = Vec::new();
        {
            let buf: &mut Vec<u8> = if use_layer { &mut content } else { &mut scr };
            for &(b0, b1) in &rows {
                let off = render::paint_rows_parts(&l1, &doc, &mut imgs, &ui, y, w, 4, vh, b0, b1, &mut scratch, !use_layer).expect("paint rows: no memory");
                let nb = (b1 - b0) as usize * row;
                buf[b0 as usize * row..b0 as usize * row + nb].copy_from_slice(&scratch[off..off + nb]);
            }
        }
        if use_layer {
            let mut dirty = false;
            if f2 != fsigs {
                layer = Some(render::FixedLayer::build(&l1, &doc, &mut imgs, &ui, w, vh as usize, 4));
                dirty = true;
            }
            let l = layer.as_ref().unwrap();
            if dirty {
                l.composite(&content, &mut scr, w, 0, 0, 0, vh as usize);
            } else {
                for &(b0, b1) in &rows { l.composite(&content, &mut scr, w, 0, 0, b0 as usize, b1 as usize); }
            }
        }
        let full1 = full_paint(&l1, &doc, &mut imgs, &ui, w, vh, y);
        let fullf = full_paint(&lf, &doc, &mut imgs, &ui, w, vh, y);
        let (pbad, pfirst, plast) = diff(&scr, &fullf, w);
        let (lbad, lfirst, _) = diff(&full1, &fullf, w);
        println!(
            "step {:2} {}<{}> y {}: after scroll {} px off {:?}..{:?} | style {} in {:?}, {} nodes differ from full (first {:?}) | {} in {:?}: items {} rects {} ({} vs {} items) | list paint vs full: {} px (first {:?}) | partial repaint {} rows in {} bands vs full: {} px {:?}..{:?}",
            step, if is_text { "text " } else { "" }, doc.tag(if is_text { doc.node(n).parent } else { n }), y, sbad, sfirst, slast, how, t_style, style_diff, first_sd, path, t_lay, if items_same { "same" } else { "DIFFER" }, if rects_same { "same" } else { "DIFFER" }, l1.list.items.len(), lf.list.items.len(), lbad, lfirst, painted, rows.len(), pbad, pfirst, plast
        );
        worst = worst.max(pbad).max(lbad);
        lr = l1;
        styles = s1;
        sigs = s2;
        fsigs = f2;
    }
    println!("worst {}", worst);
}

fn lr_bg(l: &layout::LayoutResult) -> smiley_web::css::values::Color {
    l.canvas_bg
}
