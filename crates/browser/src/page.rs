//! A single document driven by its host. No networking, file access or OS event loop.
use crate::{find, interaction};
use alloc::{boxed::Box, collections::BTreeMap, string::String, sync::Arc, vec, vec::Vec};
use smiley_web::{
    css::{
        self,
        selectors::State,
        style::{Cascade, Styles},
        MediaEnv, Origin, RuleIndex,
    },
    dom::{Document, NONE},
    layout::{self, LayoutResult, Viewport},
    render::{self, Target, UiState},
    script::{loader::Loader, PageCtx, Script},
    url,
};

struct Frame {
    styles: Styles,
    layout: LayoutResult,
    /// The display list at the screen's density, made when it is first painted.
    dense: Option<LayoutResult>,
}
/// What host resources that arrived since the last layout can affect.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stale {
    No,
    Layout,
    Styles,
}
pub struct Page {
    pub doc: Document,
    base: String,
    env: MediaEnv,
    frame: Frame,
    script: Option<Box<Script>>,
    sheets: BTreeMap<String, String>,
    images: Images,
    stale: Stale,
    scale: i32,
    pub scroll: i32,
}
fn context(frame: &Frame, env: MediaEnv, scroll: i32) -> PageCtx<'_> {
    PageCtx {
        layout: Some(&frame.layout),
        styles: Some(&frame.styles),
        viewport: (env.width, env.height),
        scroll: (0., scroll as f32),
        now: 0.,
        reflow: None,
        style_key: 0,
    }
}
impl Page {
    pub fn new(base: &str, html: &str, w: usize, h: usize) -> Self {
        Self::from_document(base, smiley_web::html::parse(html), w, h)
    }
    pub fn static_page(base: &str, html: &str, w: usize, h: usize) -> Self {
        use layout::paint::Item;
        let mut doc = smiley_web::html::parse(html);
        crate::preview::prepare(&mut doc);
        let page = Self::from_document(base, doc, w, h);
        let list = &page.frame.layout.list;
        let content = list
            .items
            .iter()
            .chain(list.fixed.iter())
            .any(|item| match item {
                Item::Text { text, color, .. } => {
                    color.a > 0 && !matches!(text.trim(), "" | "Loading…" | "Loading...")
                }
                Item::Image { w, h, .. } => *w >= 40 && *h >= 24,
                Item::Widget { .. } => true,
                _ => false,
            });
        if !content
            && page
                .doc
                .descendants(page.doc.root)
                .any(|id| page.doc.is_tag(id, "script"))
        {
            return crate::preview::unsupported(base, "script", w, h);
        }
        page
    }
    fn from_document(base: &str, doc: Document, w: usize, h: usize) -> Self {
        let env = environment(w, h);
        let images = Images {
            base: base.into(),
            data: BTreeMap::new(),
        };
        let sheets = BTreeMap::new();
        let frame = compute(&doc, base, env, &images, &sheets, None, None);
        Self {
            doc,
            base: base.into(),
            env,
            frame,
            images,
            sheets,
            script: None,
            stale: Stale::No,
            scale: 1,
            scroll: 0,
        }
    }
    /// Run inline scripts only for trusted, bundled examples. External scripts are unavailable.
    pub fn run_trusted(&mut self, clock: fn() -> f64) {
        let mut script = Box::new(Script::new(
            &self.base,
            &self.base,
            (self.env.width, self.env.height),
            clock,
        ));
        self.frame = compute(
            &self.doc,
            &self.base,
            self.env,
            &self.images,
            &self.sheets,
            Some(&mut script),
            None,
        );
        let mut ld = Loader::collect(&self.doc, &self.base);
        for _ in 0..=ld.items.len() + 1 {
            if ld.done() {
                break;
            }
            for (id, _) in ld.wanted(8) {
                ld.arrived(id, None)
            }
            ld.run_ready(
                &mut script,
                &mut self.doc,
                &context(&self.frame, self.env, self.scroll),
                &mut |_, _, _| {},
            );
        }
        self.script = Some(script);
        self.refresh()
    }
    pub fn rect(&self, id: &str) -> Option<(f32, f32, f32, f32)> {
        self.frame.layout.rect_of(self.doc.get_element_by_id(id))
    }
    pub fn resources(&self) -> Vec<(String, bool)> {
        let mut list = Vec::new();
        let (mut sheets, mut pictures) = (0, 0);
        let site = url::host(&self.base);
        for n in self.doc.descendants(self.doc.root) {
            let Some(e) = self.doc.element(n) else {
                continue;
            };
            let img = e.name == "img";
            // Fetch exactly the candidate that layout will paint, including picture,
            // srcset and lazy image fallbacks. A different URL misses the image cache.
            let path = if img {
                layout::build::image_src(&self.doc, n, &self.env)
            } else if stylesheet(e) {
                e.attr("href").map(String::from)
            } else {
                None
            };
            if let Some(path) = path.filter(|p| !p.is_empty() && p.len() <= 8192) {
                let u = url::resolve(&self.base, &path);
                // A picture nobody can see, from another site, is only there to count visits.
                let beacon = img
                    && !url::host(&u).eq_ignore_ascii_case(site)
                    && ["width", "height"].iter().any(|side| {
                        let size = e.attr(side).unwrap_or("").trim();
                        matches!(size.strip_suffix("px").unwrap_or(size), "0" | "1" | "2")
                    });
                let (count, most) = if img {
                    (&mut pictures, 64)
                } else {
                    (&mut sheets, 16)
                };
                if u.len() <= 8192
                    && *count < most
                    && !beacon
                    && interaction::may_load(&self.base, &u)
                    && !list.iter().any(|(v, _)| v == &u)
                {
                    *count += 1;
                    list.push((u, img))
                }
            }
        }
        list.sort_by_key(|(_, img)| *img);
        list
    }
    /// Small inline vector images in the initial viewport. These are paint cache
    /// keys, never URLs for the network loader. The host must validate the markup.
    pub fn inline_icons(&self) -> Vec<(&str, i32, i32)> {
        use layout::paint::Item;
        let list = &self.frame.layout.list;
        let mut icons = Vec::new();
        for (items, top) in [(&list.items, self.scroll), (&list.fixed, 0)] {
            for item in items {
                let Item::Image {
                    x, y, w, h, url, ..
                } = item
                else {
                    continue;
                };
                if !(1..=512).contains(w)
                    || !(1..=512).contains(h)
                    || *y >= top.saturating_add(self.env.height as i32)
                    || y.saturating_add(*h) <= top
                    || *x >= self.env.width as i32
                    || x.saturating_add(*w) <= 0
                    || url.len() > 12288
                    || !url.starts_with("data:image/svg+xml;utf8,<svg")
                    || icons.iter().any(|(key, _, _)| *key == url.as_str())
                {
                    continue;
                }
                icons.push((url.as_str(), *w, *h));
                if icons.len() == 12 {
                    return icons;
                }
            }
        }
        icons
    }
    pub fn add_css(&mut self, url: String, css: String) {
        self.sheets.insert(url, css);
        self.stale = Stale::Styles;
    }
    pub fn add_rgba(&mut self, url: String, w: usize, h: usize, bytes: Vec<u8>) {
        if w > 0 && h > 0 && w <= 4096 && h <= 4096 && w * h * 4 == bytes.len() {
            self.images.data.insert(url, (w, h, bytes));
            self.stale = self.stale.max(Stale::Layout);
        }
    }
    /// Lay out again for resources that arrived. Pictures cannot change the cascade,
    /// so they keep the styles and every box whose content stays the same size.
    /// Returns false when the page is already up to date.
    pub fn update(&mut self) -> bool {
        match self.stale {
            Stale::No => return false,
            Stale::Styles => self.refresh(),
            Stale::Layout => {
                self.frame.layout = arrange(
                    &self.doc,
                    &self.frame.styles,
                    self.env,
                    &self.images,
                    Some(&self.frame.layout),
                );
                self.frame.dense = None;
                self.stale = Stale::No;
                self.scroll_by(0);
            }
        }
        true
    }
    pub fn refresh(&mut self) {
        self.stale = Stale::No;
        self.frame = compute(
            &self.doc,
            &self.base,
            self.env,
            &self.images,
            &self.sheets,
            self.script.as_deref_mut(),
            Some(&self.frame.layout),
        );
        self.scroll_by(0);
    }
    pub fn resize(&mut self, w: usize, h: usize) {
        let env = environment(w, h);
        if self.env.width != env.width || self.env.height != env.height {
            self.env = env;
            self.refresh()
        }
    }
    pub fn scroll_by(&mut self, n: i32) {
        self.scroll = self.scroll.saturating_add(n).clamp(
            0,
            (self.frame.layout.height - self.env.height).max(0.) as i32,
        )
    }
    pub fn text_map(&self) -> crate::selection::TextMap {
        crate::selection::TextMap::new(
            &self.frame.layout.list.items,
            self.env.width as i32,
            &self.doc,
            &self.frame.styles,
        )
    }
    pub fn link_for(&self, node: smiley_web::dom::NodeId) -> Option<String> {
        interaction::link(&self.doc, node, &self.base).map(|(_, u)| u)
    }
    fn hit(&self, x: f32, y: f32) -> smiley_web::dom::NodeId {
        interaction::hit(
            &self.doc,
            &self.frame.layout,
            Some(&self.frame.styles),
            x,
            y,
            self.scroll as f32,
        )
    }
    pub fn unsupported_control(&self, x: f32, y: f32) -> bool {
        if self.script.is_some() {
            return false;
        }
        let mut n = self.hit(x, y);
        while n != NONE {
            match self.doc.tag(n) {
                "input" => {
                    return !matches!(
                        self.doc
                            .attr(n, "type")
                            .unwrap_or("")
                            .to_ascii_lowercase()
                            .as_str(),
                        "checkbox" | "radio"
                    )
                }
                "textarea" | "select" | "button" => return true,
                "a" => return false,
                _ => n = self.doc.node(n).parent,
            }
        }
        false
    }
    pub fn click(&mut self, x: f32, y: f32) -> Option<String> {
        let n = self.hit(x, y);
        if n == NONE {
            return None;
        }
        let link = interaction::link(&self.doc, n, &self.base);
        if let Some(s) = &mut self.script {
            let ok = s.dispatch(
                &mut self.doc,
                &context(&self.frame, self.env, self.scroll),
                n,
                "click",
                &[],
            );
            self.refresh();
            if !ok {
                return None;
            }
        }
        if let Some(t) = interaction::toggle_target(&self.doc, n).first() {
            interaction::apply_toggle(&mut self.doc, *t);
            self.refresh();
        }
        if let Some((_, u)) = link {
            if let Some((p, id)) = u.split_once('#') {
                if self.base.split('#').next() == Some(p) {
                    self.jump_to(id);
                    return None;
                }
            }
            return Some(u);
        }
        None
    }
    pub fn jump_to(&mut self, fragment: &str) {
        let id = url::percent_decode(fragment);
        if id.is_empty() {
            self.scroll = 0;
        } else if let Some(rect) = self.rect(&id) {
            self.scroll = rect.1 as i32;
        } else if id.eq_ignore_ascii_case("top") {
            self.scroll = 0;
        }
        self.scroll_by(0);
    }
    pub fn search(&mut self, q: &str, index: usize) -> usize {
        self.frame.dense = None;
        let items = &mut self.frame.layout.list.items;
        find::strip_marks(items);
        let Some(needle) = find::find_needle(q) else {
            return 0;
        };
        let hits = find::collect_hits(items, &needle);
        if !hits.is_empty() {
            let i = index % hits.len();
            find::put_marks(items, &hits, i);
            self.scroll = hits[i].y - 60;
            self.scroll_by(0);
        }
        hits.len()
    }
    /// Device pixels per CSS pixel in `paint`. Everything else stays in CSS pixels.
    pub fn set_scale(&mut self, scale: usize) {
        let scale = scale.clamp(1, 4) as i32;
        if self.scale != scale {
            self.scale = scale;
            self.frame.dense = None;
            render::set_layer_max((4 << 20) * (scale * scale) as usize);
        }
    }
    pub fn paint(&mut self) -> Vec<u8> {
        let k = self.scale;
        if k > 1 && self.frame.dense.is_none() {
            self.frame.dense = Some(layout::scale::for_paint(&self.frame.layout, k));
        }
        let (w, h) = (
            self.env.width as usize * k as usize,
            self.env.height as usize * k as usize,
        );
        let mut pixels = vec![255; w * h * 4];
        let mut t = Target {
            buf: &mut pixels,
            stride: w,
            bpp: 4,
            clip: (0, 0, w as i32, h as i32),
            ox: 0,
            oy: 0,
        };
        render::render_page(
            self.frame.dense.as_ref().unwrap_or(&self.frame.layout),
            &self.doc,
            &mut t,
            &mut self.images,
            &UiState::default(),
            0,
            self.scroll * k,
        );
        pixels
    }
}
fn environment(w: usize, h: usize) -> MediaEnv {
    MediaEnv {
        width: w.clamp(1, 4096) as f32,
        height: h.clamp(1, 4096) as f32,
        dark: false,
    }
}
fn stylesheet(e: &smiley_web::dom::Element) -> bool {
    e.name == "link"
        && !e.has_attr("disabled")
        && e.attr("rel")
            .is_some_and(|r| r.eq_ignore_ascii_case("stylesheet"))
}
fn arrange(
    doc: &Document,
    styles: &Styles,
    env: MediaEnv,
    images: &Images,
    prev: Option<&LayoutResult>,
) -> LayoutResult {
    let viewport = Viewport {
        width: env.width,
        height: env.height,
    };
    layout::layout_reusing(doc, styles, &render::FontMeasure, images, viewport, prev)
}
fn compute(
    doc: &Document,
    base: &str,
    env: MediaEnv,
    images: &Images,
    sheets: &BTreeMap<String, String>,
    script: Option<&mut Script>,
    prev: Option<&LayoutResult>,
) -> Frame {
    let mut idx = RuleIndex::default();
    idx.add_sheet(&css::parse_stylesheet(css::ua::UA_CSS), Origin::Ua, &env);
    for n in doc.descendants(doc.root) {
        let Some(e) = doc.element(n) else { continue };
        if e.attr("media")
            .is_some_and(|s| !css::media_attr_matches(s, &env))
        {
            continue;
        }
        if e.name == "style" {
            idx.add_sheet(
                &css::parse_stylesheet_at(&doc.text_content(n), base),
                Origin::Author,
                &env,
            )
        } else if stylesheet(e) {
            let u = url::resolve(base, e.attr("href").unwrap_or(""));
            if let Some(text) = sheets.get(&u) {
                idx.add_sheet(&css::parse_stylesheet_at(text, &u), Origin::Author, &env)
            }
        }
    }
    let styles = Cascade {
        index: &idx,
        env,
        state: State::none(),
        base,
    }
    .compute(doc);
    let layout = arrange(doc, &styles, env, images, prev);
    if let Some(s) = script {
        s.set_rules(Arc::new(idx), env)
    }
    Frame {
        styles,
        layout,
        dense: None,
    }
}
struct Images {
    base: String,
    data: BTreeMap<String, (usize, usize, Vec<u8>)>,
}
impl layout::ImageInfo for Images {
    fn natural_size(&self, u: &str) -> Option<(u32, u32)> {
        self.data
            .get(&url::resolve(&self.base, u))
            .map(|(w, h, _)| (*w as u32, *h as u32))
    }
}
impl render::Images for Images {
    fn draw(
        &mut self,
        t: &mut Target,
        u: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        clip: render::Clip,
        fit: render::ImgFit,
    ) -> bool {
        let Some((iw, ih, data)) = self.data.get(&url::resolve(&self.base, u)) else {
            // A blocked or missing icon should leave its background visible.
            // Keep the normal placeholder for larger illustrations.
            return (1..=48).contains(&w) && (1..=48).contains(&h);
        };
        if w <= 0 || h <= 0 {
            return false;
        }
        let (sx, sy) = (*iw as f32 / w as f32, *ih as f32 / h as f32);
        let (sx, sy) = if fit == render::ImgFit::Cover {
            (sx.min(sy), sx.min(sy))
        } else {
            (sx, sy)
        };
        let blend = smiley_web::paint::host().blend_over;
        for j in y.max(clip.1)..y.saturating_add(h).min(clip.3) {
            for i in x.max(clip.0)..x.saturating_add(w).min(clip.2) {
                let a = (((i as f32 - x as f32 - w as f32 / 2.) * sx + *iw as f32 / 2.) as usize)
                    .min(*iw - 1);
                let b = (((j as f32 - y as f32 - h as f32 / 2.) * sy + *ih as f32 / 2.) as usize)
                    .min(*ih - 1);
                let p = &data[(b * iw + a) * 4..];
                blend(
                    t.buf,
                    t.stride,
                    t.bpp,
                    i as usize,
                    j as usize,
                    &smiley_web::paint::Color::new(p[0], p[1], p[2]),
                    if p[3] == 0 { 0 } else { p[3] as u32 + 1 },
                );
            }
        }
        true
    }
    fn draw_bg(
        &mut self,
        t: &mut Target,
        u: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        c: render::Clip,
        _: layout::paint::BgMode,
        _: (i32, i32, f32, f32),
        _: (bool, bool),
    ) -> bool {
        self.draw(t, u, x, y, w, h, c, render::ImgFit::Cover)
    }
}

#[test]
#[ignore = "uses the software host and local fonts"]
fn selection_overlay_and_reflow() {
    webly_software::install_system().unwrap();
    let mut page = Page::new(
        "https://example.org/",
        "<p><a href='/read'>Reading here</a> and more words</p>",
        400,
        240,
    );
    let old = page.paint();
    let mut map = page.text_map();
    let (r, _) = map.visible(0, 240).next().unwrap();
    let pos = (r[0] + 3, r[1] + 2);
    map.select(pos, pos, 2);
    assert_eq!(map.copy(4096).unwrap(), "Reading");
    map.paint_highlights(&mut page.frame.layout.list.items);
    let selected = page.paint();
    assert_ne!(old, selected);
    map.paint_highlights(&mut page.frame.layout.list.items);
    assert_eq!(page.paint(), selected);
    crate::selection::strip_highlights(&mut page.frame.layout.list.items);
    assert_eq!(old, page.paint());
    let other = Page::new(
        "https://example.org/",
        "<p><a href='/read'>Reading here</a> and more words</p>",
        150,
        240,
    );
    let mut after = other.text_map();
    after.restore_from(&map);
    assert_eq!(after.copy(4096).unwrap(), "Reading");
}

/// Reusing the last layout must give exactly the pixels and height of a layout from scratch.
#[test]
#[ignore = "uses the software host and local fonts"]
fn incremental_updates_match_full_layout() {
    webly_software::install_system().unwrap();
    let html = "<link rel=stylesheet href=a.css><style>.f{float:right;margin:4px}</style><h1>Title</h1>\
        <p><img class=f src=a.png>Text that wraps around a floating picture of unknown size, long enough for lines.</p>\
        <table><tr><td><img src=b.png><td>cell</table><div style='display:flex'><img src=c.png><p>flex item</p></div>\
        <p>before <img src=a.png width=20> after</p><ul><li>one<li><img src=b.png></ul><p>end</p>";
    let base = "https://example.org/";
    let pixels = |w: usize, h: usize, v: u8| [v, 40, 90, 255].repeat(w * h);
    type Step = fn(&mut Page, &dyn Fn(usize, usize, u8) -> Vec<u8>);
    let steps: [Step; 5] = [
        |p, px| p.add_rgba("https://example.org/a.png".into(), 90, 60, px(90, 60, 200)),
        |p, _| p.add_css("https://example.org/a.css".into(), "p{font-size:19px} li{padding:3px}".into()),
        |p, px| p.add_rgba("https://example.org/b.png".into(), 140, 30, px(140, 30, 10)),
        |p, px| p.add_rgba("https://example.org/c.png".into(), 33, 75, px(33, 75, 120)),
        |p, px| p.add_rgba("https://example.org/a.png".into(), 50, 110, px(50, 110, 70)),
    ];
    let mut page = Page::new(base, html, 420, 700);
    for n in 0..steps.len() {
        steps[n](&mut page, &pixels);
        assert!(page.update());
        assert!(!page.update());
        let mut whole = Page::new(base, html, 420, 700);
        for step in &steps[..=n] {
            step(&mut whole, &pixels);
        }
        whole.frame = compute(&whole.doc, base, whole.env, &whole.images, &whole.sheets, None, None);
        assert_eq!(page.frame.layout.height, whole.frame.layout.height, "step {n}");
        assert!(page.paint() == whole.paint(), "step {n}");
    }
}

/// Every kind of box painted at twice the density and averaged back must look like the page at
/// normal density: nothing may move, change size or lose its colour.
#[test]
#[ignore = "uses the software host and local fonts"]
fn dense_paint_keeps_geometry() {
    webly_software::install_system().unwrap();
    let html = "<style>body{margin:8px;font:15px/1.4 Arial} .b{width:90px;height:40px;display:inline-block;margin:6px}</style>\
        <h1>Dense <u>text</u></h1><p style='letter-spacing:2px'>spaced <s>struck</s> <i>italic</i> <b>bold</b></p>\
        <div class=b style='background:#a24;border-radius:12px'></div>\
        <div class=b style='background:linear-gradient(135deg,red,blue)'></div>\
        <div class=b style='background:radial-gradient(circle at 20% 40%,#fff,#083)'></div>\
        <div class=b style='background:conic-gradient(from 30deg,#f80,#08f)'></div>\
        <div class=b style='background:#fff;box-shadow:3px 4px 9px #0009'></div>\
        <div class=b style='border:3px dashed #28a;border-radius:8px'></div>\
        <div class=b style='border:4px double #28a;border-radius:20px 4px'></div>\
        <div class=b style='background:#2a6;opacity:.5;transform:rotate(12deg)'></div>\
        <div class=b style='background:#62a;filter:blur(3px)'></div>\
        <div class=b style='background:#c60;clip-path:polygon(0 0,100% 50%,0 100%)'></div>\
        <div class=b style='overflow:hidden;border-radius:16px 30px'><img src=a.png width=90 height=40></div>\
        <p><input value=field> <input type=checkbox checked> <input type=radio checked> <select><option>Pick</select>\
        <input type=range> <progress value=.4></progress> <input type=submit value=Send></p><ul><li>one<li>two</ul>\
        <div style='position:fixed;right:10px;top:10px;width:50px;height:30px;background:#135'></div>\
        <div style='height:900px'></div>";
    let mut page = Page::new("https://example.org/", html, 520, 480);
    page.add_rgba("https://example.org/a.png".into(), 2, 2, [200, 60, 20, 255].repeat(4));
    page.update();
    for scroll in [0, 57] {
        page.scroll_by(scroll);
        page.set_scale(1);
        let one = page.paint();
        page.set_scale(2);
        let two = page.paint();
        assert_eq!(two.len(), one.len() * 4);
        // Compare the average colour of 8 x 8 blocks: edges are finer, but everything stays put.
        for (by, bx) in (0..60).flat_map(|y| (0..65).map(move |x| (y, x))) {
            for c in 0..3 {
                let mean = |buf: &[u8], k: usize| -> i32 {
                    let n = 8 * k;
                    let sum: u32 = (0..n * n)
                        .map(|i| buf[((by * n + i / n) * 520 * k + bx * n + i % n) * 4 + c] as u32)
                        .sum();
                    (sum / (n * n) as u32) as i32
                };
                let (a, b) = (mean(&one, 1), mean(&two, 2));
                assert!((a - b).abs() <= 40, "scroll {scroll} block {bx},{by}: {a} and {b}");
            }
        }
    }
    // Hit testing and positions stay in CSS pixels.
    assert_eq!((page.scroll, page.env.width), (57, 520.));
}
