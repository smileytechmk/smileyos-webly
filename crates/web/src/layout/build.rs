//! Box tree construction: DOM + styles -> boxes, with anonymous block / table
//! fix-ups and generated content.

use super::*;
use crate::css::style::{ContentPart, Display, Styles};
use crate::dom::NodeData;

const MAX_DEPTH: usize = 400;

fn push_box(cx: &mut LayoutCtx, b: LBox) -> BoxId {
    cx.boxes.push(b);
    cx.boxes.len() - 1
}

fn add_child(cx: &mut LayoutCtx, parent: BoxId, child: BoxId) {
    cx.boxes[child].parent = parent;
    cx.boxes[parent].children.push(child);
}

fn anon_style(parent: &ComputedStyle, display: Display) -> Rc<ComputedStyle> {
    let mut s = ComputedStyle::inherit_from(parent);
    s.display = display;
    Rc::new(s)
}

pub fn input_kind(doc: &Document, el: NodeId) -> ReplacedKind {
    let ty = doc.attr(el, "type").unwrap_or("text").trim().to_ascii_lowercase();
    match ty.as_str() {
        "checkbox" => ReplacedKind::Checkbox,
        "radio" => ReplacedKind::Radio,
        "submit" | "button" | "reset" => ReplacedKind::SubmitButton,
        "image" => ReplacedKind::Image,
        "range" => ReplacedKind::Range,
        "password" => ReplacedKind::Password,
        "color" => ReplacedKind::Color,
        "file" => ReplacedKind::File,
        _ => ReplacedKind::TextInput,
    }
}

/// Best image URL of an <img> (HTML's "select an image source", device pixel ratio 1): the first `<picture>`
/// `<source>` whose `media` and `type` fit, else the `<img>`'s own `srcset` (with `src` as its 1x), else `src`;
/// a lazy-loading attribute stands in when the src is a placeholder.
pub fn image_src(doc: &Document, el: NodeId, env: &crate::css::MediaEnv) -> Option<String> {
    let e = doc.element(el)?;
    let lazy = ["data-src", "data-lazy-src", "data-original", "data-lazy", "data-url", "data-hi-res-src", "data-srcset"];
    let src = e.attr("src").map(str::trim).unwrap_or("");
    let placeholder = src.is_empty() || src.starts_with("data:") || src.contains("blank.gif") || src.contains("spacer") || src.contains("placeholder");
    // <picture><source media type srcset sizes> before the <img>
    let p = doc.parent_element(el);
    if p != NONE && doc.is_tag(p, "picture") {
        for c in doc.element_children(p) {
            if c == el {
                break;
            }
            if !doc.is_tag(c, "source") {
                continue;
            }
            if let Some(m) = doc.attr(c, "media") {
                if !m.trim().is_empty() && !crate::css::media_attr_matches(m, env) {
                    continue;
                }
            }
            if let Some(t) = doc.attr(c, "type") {
                if !image_type_ok(t) {
                    continue;
                }
            }
            // a lazy loader's stand-in (a tiny `data:` picture until its script swaps the real one in) is passed
            // over: its `data-srcset`, else the next source or the `<img>`
            for a in ["srcset", "data-srcset"] {
                if let Some(ss) = doc.attr(c, a) {
                    if let Some(u) = choose_candidate(&parse_srcset(ss), None, doc.attr(c, "sizes"), env) {
                        if !placeholder_url(&u) {
                            return Some(u);
                        }
                    }
                }
            }
        }
    }
    if placeholder {
        for a in lazy {
            if let Some(v) = e.attr(a) {
                let v = v.trim().split(',').next().unwrap_or("").split_whitespace().next().unwrap_or("");
                if !v.is_empty() {
                    return Some(String::from(v));
                }
            }
        }
        if let Some(ss) = e.attr("srcset") {
            if let Some(u) = choose_candidate(&parse_srcset(ss), None, e.attr("sizes"), env) {
                if !placeholder_url(&u) {
                    return Some(u);
                }
            }
        }
        if src.starts_with("data:") && src.len() > 200 {
            return Some(String::from(src));
        }
        return None;
    }
    if let Some(ss) = e.attr("srcset") {
        if let Some(u) = choose_candidate(&parse_srcset(ss), Some(src), e.attr("sizes"), env) {
            return Some(u);
        }
    }
    Some(String::from(src))
}

fn placeholder_url(u: &str) -> bool {
    u.starts_with("data:") && u.len() <= 200 || u.contains("blank.gif") || u.contains("spacer")
}

/// The picture types a `<source type>` may name that the OS decodes (AVIF and JPEG XL are not).
pub fn image_type_ok(t: &str) -> bool {
    let t = t.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    t.is_empty()
        || matches!(
            t.as_str(),
            "image/jpeg" | "image/jpg" | "image/pjpeg" | "image/png" | "image/apng" | "image/gif" | "image/webp"
                | "image/svg+xml" | "image/bmp" | "image/x-icon" | "image/vnd.microsoft.icon"
        )
}

/// One `srcset` candidate: its address and its width (`w`) or density (`x`) descriptor.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate<'a> {
    pub url: &'a str,
    pub w: Option<f32>,
    pub x: Option<f32>,
}

/// `srcset` as HTML parses it: an address ends at white space (commas at its end are not part of it, commas inside
/// it are: `w_300,h_200`), its descriptors at a comma outside brackets; a candidate with a broken descriptor is
/// dropped.
pub fn parse_srcset(s: &str) -> Vec<Candidate<'_>> {
    let b = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    loop {
        while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut url = &s[start..i];
        let mut descs = "";
        if url.ends_with(',') {
            url = url.trim_end_matches(',');
        } else {
            let ds = i;
            let mut depth = 0u32;
            while i < b.len() {
                match b[i] {
                    b'(' => depth += 1,
                    b')' => depth = depth.saturating_sub(1),
                    b',' if depth == 0 => break,
                    _ => {}
                }
                i += 1;
            }
            descs = &s[ds..i];
        }
        let (mut w, mut x, mut bad) = (None, None, false);
        for d in descs.split_whitespace() {
            let num = |n: &str| n.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
            if let Some(n) = d.strip_suffix('w') {
                match num(n) {
                    Some(v) if w.is_none() && x.is_none() => w = Some(v),
                    _ => bad = true,
                }
            } else if let Some(n) = d.strip_suffix('x') {
                match num(n) {
                    Some(v) if w.is_none() && x.is_none() => x = Some(v),
                    _ => bad = true,
                }
            } else if d.ends_with('h') {
                // a height descriptor (future use): ignored
            } else {
                bad = true;
            }
        }
        if !bad && !url.is_empty() {
            out.push(Candidate { url, w, x });
        }
    }
    out
}

/// The width `sizes` gives the picture (its first entry whose media condition matches; 100vw without one).
pub fn source_size(sizes: &str, env: &crate::css::MediaEnv) -> Option<f32> {
    use crate::css::tokenizer::{tokenize, Tok};
    let toks = tokenize(sizes);
    let c = crate::css::values::Ctx { em: 16.0, rem: 16.0, vw: env.width, vh: env.height, lh: 16.0 * 1.2, cqw: env.width, cqh: env.height };
    let mut start = 0;
    let mut depth = 0i32;
    let mut entries = Vec::new();
    for (i, t) in toks.iter().enumerate() {
        match t {
            Tok::LParen | Tok::Function(_) => depth += 1,
            Tok::RParen => depth -= 1,
            Tok::Comma if depth == 0 => {
                entries.push(&toks[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    entries.push(&toks[start..]);
    for e in entries {
        let mut a = 0;
        let mut z = e.len();
        while a < z && e[a].is_ws() {
            a += 1;
        }
        while z > a && e[z - 1].is_ws() {
            z -= 1;
        }
        let e = &e[a..z];
        if e.is_empty() {
            continue;
        }
        // the length = the last component: a function with its brackets, or one token
        let mut k = e.len() - 1;
        if matches!(e[k], Tok::RParen) {
            let mut d = 0i32;
            loop {
                match e[k] {
                    Tok::RParen => d += 1,
                    Tok::LParen | Tok::Function(_) => d -= 1,
                    _ => {}
                }
                if d == 0 || k == 0 {
                    break;
                }
                k -= 1;
            }
            if !matches!(e[k], Tok::Function(_)) {
                continue;
            }
        }
        let cond = &e[..k];
        if !cond.iter().all(|t| t.is_ws()) && !crate::css::media_matches(cond, env) {
            continue;
        }
        match crate::css::values::parse_len(&e[k..], &c, false) {
            Some(crate::css::values::Len::Val(px, pct)) if pct == 0.0 => return Some(px),
            Some(crate::css::values::Len::Auto) => return None,
            _ => continue,
        }
    }
    None
}

/// HTML's pick for a device pixel ratio of 1: the smallest density of 1 or more, else the biggest
/// (Blink's `SelectionLogic`); `w` candidates take their density from `sizes` (100vw without it); `src` counts as
/// the 1x of an `<img>`'s own srcset when it has no 1x and no `w` candidates.
pub fn choose_candidate(c: &[Candidate], src: Option<&str>, sizes: Option<&str>, env: &crate::css::MediaEnv) -> Option<String> {
    if c.is_empty() {
        return None;
    }
    let any_w = c.iter().any(|k| k.w.is_some());
    let slot = if any_w { sizes.and_then(|s| source_size(s, env)).unwrap_or(env.width).max(1.0) } else { 1.0 };
    let mut list: Vec<(f32, &str)> = c
        .iter()
        .map(|k| match (k.w, k.x) {
            (Some(w), _) => (w / slot, k.url),
            (_, Some(x)) => (x, k.url),
            _ => (1.0, k.url),
        })
        .collect();
    if let Some(s) = src.filter(|s| !s.is_empty()) {
        if !any_w && !list.iter().any(|d| d.0 == 1.0) {
            list.push((1.0, s));
        }
    }
    // stable: the first of equal densities wins
    list.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(core::cmp::Ordering::Equal));
    let pick = list.iter().find(|d| d.0 >= 1.0).or(list.last())?;
    Some(String::from(pick.1))
}

/// Biggest inline `<svg>` markup that is drawn (bytes).
const MAX_SVG_MARKUP: usize = 48 * 1024;

fn svg_paint_css(out: &mut String, name: &str, p: &crate::css::style::SvgPaint) {
    use crate::css::style::SvgPaint;
    use core::fmt::Write;
    let _ = match p {
        SvgPaint::None => write!(out, "{}:none;", name),
        SvgPaint::Current => write!(out, "{}:currentColor;", name),
        SvgPaint::Raw(s) => write!(out, "{}:{};", name, s),
        SvgPaint::Color(c) if c.a == 255 => write!(out, "{}:#{:02x}{:02x}{:02x};", name, c.r, c.g, c.b),
        SvgPaint::Color(c) => write!(out, "{}:#{:02x}{:02x}{:02x};{}-opacity:{:.3};", name, c.r, c.g, c.b, name, c.a as f32 / 255.0),
    };
}

/// What the page's CSS says about an SVG element, as `style` declarations: only what
/// differs from its parent (`parent` None = everything that is set), because the SVG
/// renderer inherits by itself and a plain attribute on a child must still win over an
/// inherited value.
pub fn svg_css(st: &ComputedStyle, parent: Option<&ComputedStyle>, out: &mut String) {
    use core::fmt::Write;
    let ps = parent.and_then(|p| p.svg.as_deref());
    if let Some(v) = st.svg.as_deref() {
        if let Some(f) = &v.fill {
            if ps.map(|p| p.fill.as_ref() != Some(f)).unwrap_or(true) {
                svg_paint_css(out, "fill", f);
            }
        }
        if let Some(f) = &v.stroke {
            if ps.map(|p| p.stroke.as_ref() != Some(f)).unwrap_or(true) {
                svg_paint_css(out, "stroke", f);
            }
        }
        if let Some(c) = v.stop_color {
            if ps.map(|p| p.stop_color != Some(c)).unwrap_or(true) {
                let _ = write!(out, "stop-color:#{:02x}{:02x}{:02x};", c.r, c.g, c.b);
            }
        }
        if let Some(w) = v.stroke_width {
            if ps.map(|p| p.stroke_width != Some(w)).unwrap_or(true) {
                let _ = write!(out, "stroke-width:{};", w);
            }
        }
    }
    if parent.map(|p| p.color != st.color).unwrap_or(true) {
        let _ = write!(out, "color:#{:02x}{:02x}{:02x};", st.color.r, st.color.g, st.color.b);
    }
    if let Some(p) = parent {
        if st.display == Display::None {
            out.push_str("display:none;");
        }
        if !st.visible && p.visible {
            out.push_str("visibility:hidden;");
        }
        if st.opacity < 0.999 {
            let _ = write!(out, "opacity:{:.3};", st.opacity);
        }
    }
}

fn svg_text_escape(t: &str, attr: bool, out: &mut String) {
    for c in t.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' if attr => out.push_str("&quot;"),
            c => out.push(c),
        }
    }
}

/// One node of an inline `<svg>` as SVG text. `uses` collects the ids `<use>` refers to.
fn svg_node(doc: &Document, styles: &Styles, id: NodeId, parent: Option<&ComputedStyle>, out: &mut String, uses: &mut Vec<String>, depth: usize) {
    if out.len() > MAX_SVG_MARKUP || depth > 64 {
        return;
    }
    match &doc.node(id).data {
        NodeData::Text(t) => svg_text_escape(t, false, out),
        NodeData::Element(e) => {
            let name = e.name.as_str();
            // page style sheets are already in the computed styles; scripts never run here
            if matches!(name, "script" | "style" | "title" | "desc" | "metadata" | "foreignobject") {
                return;
            }
            let st = styles.get(id);
            let mut css = String::new();
            if let Some(st) = st {
                svg_css(st, parent, &mut css);
            }
            out.push('<');
            out.push_str(name);
            for (k, v) in &e.attrs {
                if k.as_str() == "style" {
                    css.push_str(v);
                    continue;
                }
                if name == "use" && (k.as_str() == "href" || k.as_str() == "xlink:href") {
                    if let Some(frag) = v.trim().strip_prefix('#') {
                        if !frag.is_empty() && uses.len() < 32 && !uses.iter().any(|u| u == frag) {
                            uses.push(String::from(frag));
                        }
                    }
                }
                out.push(' ');
                out.push_str(k);
                out.push_str("=\"");
                svg_text_escape(v, true, out);
                out.push('"');
            }
            if !css.is_empty() {
                out.push_str(" style=\"");
                svg_text_escape(&css, true, out);
                out.push('"');
            }
            out.push('>');
            let inherit = st.map(|s| &**s).or(parent);
            for c in doc.children(id) {
                svg_node(doc, styles, c, inherit, out, uses, depth + 1);
            }
            out.push_str("</");
            out.push_str(name);
            out.push('>');
        }
        _ => {}
    }
}

/// The inside of an inline `<svg>` element as SVG text (None = nothing to draw / too big).
/// Each element carries what the page's CSS says about it, and elements that `<use>`
/// refers to elsewhere in the page (icon sprites) are added in a `<defs>`.
/// The `<svg>` tag itself is written when the box is painted (paint.rs), where its
/// size, colour and opacity are known.
pub fn svg_inner(doc: &Document, styles: &Styles, el: NodeId) -> Option<String> {
    let mut out = String::new();
    let mut uses: Vec<String> = Vec::new();
    let st = styles.get(el).map(|s| &**s);
    for c in doc.children(el) {
        svg_node(doc, styles, c, st, &mut out, &mut uses, 0);
    }
    // sprite sheets: <use href="#icon"> of a <symbol> in another <svg> of the page
    let mut k = 0;
    while k < uses.len() && k < 32 {
        let target = doc.get_element_by_id(&uses[k]);
        k += 1;
        if target == NONE || doc.is_ancestor(el, target) {
            continue;
        }
        let parent = doc.parent_element(target);
        let pst = if parent != NONE { styles.get(parent).map(|s| &**s) } else { None };
        out.push_str("<defs>");
        svg_node(doc, styles, target, pst, &mut out, &mut uses, 0);
        out.push_str("</defs>");
    }
    if out.trim().is_empty() || out.len() > MAX_SVG_MARKUP {
        return None;
    }
    Some(out)
}

/// A photo that fills an inline `<svg>`: (address, cut round). Facebook draws every round
/// avatar as `<svg><mask><circle/></mask><g mask=..><image href=photo width=100%
/// height=100%/></g></svg>`; the SVG painter cannot fetch pictures, so such a box shows the
/// photo itself (cut round when a `<circle>` in a `<mask>` / `<clipPath>` cuts it).
pub fn svg_photo(doc: &Document, el: NodeId) -> Option<(String, bool)> {
    let num = |v: &str| v.trim().trim_end_matches("px").trim().parse::<f32>().ok();
    let (sw, sh) = match (doc.attr(el, "width").and_then(num), doc.attr(el, "height").and_then(num)) {
        (Some(w), Some(h)) => (w, h),
        _ => {
            let vb: Vec<f32> = doc.attr(el, "viewbox").or_else(|| doc.attr(el, "viewBox")).unwrap_or("").split(|c: char| c == ',' || c.is_whitespace()).filter_map(|p| p.parse::<f32>().ok()).collect();
            if vb.len() == 4 {
                (vb[2], vb[3])
            } else {
                (0.0, 0.0)
            }
        }
    };
    // fills the drawing: 100%, or (nearly) the drawing's own size, from its corner
    let fills = |v: Option<&str>, full: f32| match v.map(str::trim) {
        Some(v) if v.ends_with('%') => v.trim_end_matches('%').trim().parse::<f32>().map(|p| p >= 90.0).unwrap_or(false),
        Some(v) => num(v).map(|f| full > 0.0 && f >= full * 0.9).unwrap_or(false),
        None => false,
    };
    let at_corner = |v: Option<&str>| v.map(|v| num(v).map(|f| f.abs() < 1.0).unwrap_or(v.trim() == "0%")).unwrap_or(true);
    let mut photo: Option<String> = None;
    let mut round = false;
    for (seen, d) in doc.descendants(el).into_iter().enumerate() {
        if seen > 64 {
            break;
        }
        let Some(e) = doc.element(d) else { continue };
        match e.name.to_ascii_lowercase().as_str() {
            "image" if photo.is_none() => {
                let href = e.attr("href").or_else(|| e.attr("xlink:href")).map(str::trim).unwrap_or("");
                if !href.is_empty() && !href.starts_with('#') && !href.starts_with("data:image/svg") && fills(e.attr("width"), sw) && fills(e.attr("height"), sh) && at_corner(e.attr("x")) && at_corner(e.attr("y")) {
                    photo = Some(String::from(href));
                }
            }
            "circle" | "ellipse" if !round => {
                let mut a = doc.node(d).parent;
                while a != NONE && a != el {
                    if doc.element(a).map(|p| p.name.eq_ignore_ascii_case("mask") || p.name.eq_ignore_ascii_case("clippath")).unwrap_or(false) {
                        round = true;
                        break;
                    }
                    a = doc.node(a).parent;
                }
            }
            _ => {}
        }
    }
    photo.map(|p| (p, round))
}

fn replaced_kind(doc: &Document, el: NodeId, tag: &str) -> Option<ReplacedKind> {
    Some(match tag {
        "img" => ReplacedKind::Image,
        "input" => input_kind(doc, el),
        "textarea" => ReplacedKind::TextArea,
        "select" => ReplacedKind::Select,
        "svg" => ReplacedKind::Svg,
        "iframe" | "video" | "canvas" | "embed" | "object" | "audio" => ReplacedKind::Frame,
        "progress" => ReplacedKind::Progress,
        "meter" => ReplacedKind::Meter,
        _ => return None,
    })
}

/// The quote marks of nesting level `depth` (`quotes`, else the English ones).
fn quote(st: &ComputedStyle, open: bool, depth: u32) -> String {
    if let Some(q) = st.quotes.as_deref() {
        let Some(pair) = q.get(depth as usize).or(q.last()) else { return String::new() };
        return if open { pair.0.clone() } else { pair.1.clone() };
    }
    String::from(match (open, depth % 2) {
        (true, 0) => "\u{201C}",
        (false, 0) => "\u{201D}",
        (true, _) => "\u{2018}",
        _ => "\u{2019}",
    })
}

/// Counters and quote nesting while the boxes are built in document order (V7). `frames[d]` holds the counters
/// elements at depth `d` made: their following siblings and everything in them see them.
#[derive(Default)]
pub struct GenState {
    pub frames: Vec<Vec<(String, i32)>>,
    pub quote_depth: u32,
}

impl GenState {
    /// An element at `depth` starts: the counters of the subtrees before it end.
    fn enter(&mut self, depth: usize) {
        self.frames.truncate(depth + 1);
        while self.frames.len() < depth + 1 {
            self.frames.push(Vec::new());
        }
    }

    fn find(&mut self, name: &str) -> Option<&mut i32> {
        self.frames.iter_mut().rev().flat_map(|f| f.iter_mut().rev()).find(|(n, _)| n == name).map(|(_, v)| v)
    }

    /// counter-reset, counter-set, counter-increment of the element at `depth`.
    fn apply(&mut self, depth: usize, ops: &crate::css::style::CounterOps) {
        for (n, v) in &ops.reset {
            let f = &mut self.frames[depth];
            match f.iter_mut().find(|(k, _)| k == n) {
                Some(e) => e.1 = *v,
                None => f.push((n.clone(), *v)),
            }
        }
        for (n, v) in &ops.set {
            match self.find(n) {
                Some(x) => *x = *v,
                None => self.frames[depth].push((n.clone(), *v)),
            }
        }
        for (n, v) in &ops.increment {
            match self.find(n) {
                Some(x) => *x = x.saturating_add(*v),
                None => self.frames[depth].push((n.clone(), *v)),
            }
        }
    }

    fn value(&self, name: &str) -> i32 {
        self.frames.iter().rev().flat_map(|f| f.iter().rev()).find(|(n, _)| n == name).map(|(_, v)| *v).unwrap_or(0)
    }

    fn values(&self, name: &str) -> Vec<i32> {
        let mut v: Vec<i32> = self.frames.iter().flat_map(|f| f.iter()).filter(|(n, _)| n == name).map(|(_, v)| *v).collect();
        if v.is_empty() {
            v.push(0);
        }
        v
    }
}

fn generated_text(doc: &Document, el: NodeId, parts: &[ContentPart], st: &ComputedStyle, g: &mut GenState) -> (String, Option<String>) {
    let mut s = String::new();
    let mut img = None;
    for p in parts {
        match p {
            ContentPart::Str(t) => s.push_str(t),
            ContentPart::Attr(a) => s.push_str(doc.attr(el, a).unwrap_or("")),
            ContentPart::OpenQuote => {
                s.push_str(&quote(st, true, g.quote_depth));
                g.quote_depth = g.quote_depth.saturating_add(1);
            }
            ContentPart::CloseQuote => {
                if g.quote_depth > 0 {
                    g.quote_depth -= 1;
                    s.push_str(&quote(st, false, g.quote_depth));
                }
            }
            ContentPart::NoOpenQuote => g.quote_depth = g.quote_depth.saturating_add(1),
            ContentPart::NoCloseQuote => g.quote_depth = g.quote_depth.saturating_sub(1),
            ContentPart::Counter(n, style) => s.push_str(&super::list_text(g.value(n), *style)),
            ContentPart::Counters(n, sep, style) => {
                let parts: Vec<String> = g.values(n).iter().map(|v| super::list_text(*v, *style)).collect();
                s.push_str(&parts.join(sep));
            }
            ContentPart::Image(u) => img = Some(u.clone()),
        }
    }
    (s, img)
}

fn text_is_blank(t: &str) -> bool {
    t.bytes().all(|b| b == b' ' || b == b'\n' || b == b'\t' || b == b'\r' || b == 0x0c)
}

pub fn build_tree(cx: &mut LayoutCtx, styles: &Styles) -> Option<BoxId> {
    let doc = cx.doc;
    let root_el = doc.document_element();
    if root_el == NONE {
        return None;
    }
    let st = styles.get(root_el)?.clone();
    if st.display == Display::None {
        return None;
    }
    let root = push_box(cx, LBox::new(root_el, st, Kind::Block));
    build_children(cx, styles, root_el, root, 0);
    fixup(cx, root);
    Some(root)
}

fn make_element_box(cx: &mut LayoutCtx, styles: &Styles, el: NodeId, st: Rc<ComputedStyle>, depth: usize) -> Option<BoxId> {
    let doc = cx.doc;
    let tag = doc.tag(el);
    if tag == "br" {
        let b = push_box(cx, LBox::new(el, st, Kind::Break));
        return Some(b);
    }
    let disp = st.display;
    if matches!(disp, Display::TableColumn | Display::TableColumnGroup) {
        return None;
    }
    // an <iframe> with a loaded, styled child document shows that document inside a clipping
    // block (not the "embedded page not supported" card)
    if tag == "iframe" {
        let child_el = doc.frames.get(&el).map(|f| doc.doc_element_of(f.root)).unwrap_or(NONE);
        if child_el != NONE && styles.get(child_el).is_some() {
            return Some(make_frame_box(cx, styles, el, st, disp, child_el, depth));
        }
    }
    let replaced = replaced_kind(doc, el, tag);
    // counters (V7): this element's resets / sets / increments, seen by its pseudo-elements and what follows
    cx.gen.enter(depth);
    if let Some(ops) = st.counters.as_deref() {
        cx.gen.apply(depth, ops);
    }
    // `::marker` colour / size / text (V7)
    let st = match styles.marker.get(&el) {
        Some(ms) if disp == Display::ListItem => {
            let mut m = (*st).clone();
            m.marker_color = Some(ms.color);
            m.marker_size = ms.font_size;
            Rc::new(m)
        }
        _ => st,
    };
    let kind = if let Some(rk) = replaced {
        Kind::Replaced(rk)
    } else {
        match disp {
            Display::Inline => Kind::Inline,
            Display::Block | Display::ListItem | Display::FlowRoot | Display::InlineBlock => Kind::Block,
            // `display: -webkit-box; -webkit-box-orient: vertical; -webkit-line-clamp: n` = a block that clamps its lines
            Display::Flex | Display::InlineFlex if st.line_clamp > 0 && st.box_vertical => Kind::Block,
            Display::Flex | Display::InlineFlex => Kind::Flex,
            Display::Grid | Display::InlineGrid => Kind::Grid,
            Display::Table | Display::InlineTable => Kind::Table,
            Display::TableRowGroup | Display::TableHeaderGroup | Display::TableFooterGroup => Kind::RowGroup,
            Display::TableRow => Kind::Row,
            Display::TableCell => Kind::Cell,
            Display::TableCaption => Kind::Caption,
            _ => Kind::Block,
        }
    };
    let mut b = LBox::new(el, st.clone(), kind);
    b.atomic = disp.is_inline_level() && (disp != Display::Inline || replaced.is_some());
    if let Some(rk) = replaced {
        match rk {
            ReplacedKind::Image => {
                b.src = if tag == "input" {
                    doc.attr(el, "src").map(String::from)
                } else {
                    image_src(doc, el, &crate::css::MediaEnv { width: cx.vw, height: cx.vh, dark: false })
                };
            }
            // inline drawing: its markup, with the page's CSS written in (painted as a picture)
            ReplacedKind::Svg => b.src = svg_inner(doc, styles, el),
            _ => {}
        }
    }
    if matches!(b.kind, Kind::Cell) {
        b.colspan = doc.attr(el, "colspan").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, 64);
        b.rowspan = doc.attr(el, "rowspan").and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(1).clamp(1, 64);
    }
    let id = push_box(cx, b);
    if replaced.is_none() {
        if let Some(bs) = styles.before.get(&el) {
            add_generated(cx, id, el, bs.clone());
        }
        build_children(cx, styles, el, id, depth + 1);
        if let Some(a) = styles.after.get(&el) {
            add_generated(cx, id, el, a.clone());
        }
    }
    Some(id)
}

/// Builds an `<iframe>` whose child document is loaded + styled: a block that clips its
/// content, sized by CSS or the width/height attributes (replaced-element defaults
/// 300x150), with the child document element (its `<html>`) laid out inside. The child is a
/// subtree of this box, so paint, hit-testing, scroll and partial repaint are unchanged.
fn make_frame_box(cx: &mut LayoutCtx, styles: &Styles, el: NodeId, st: Rc<ComputedStyle>, disp: Display, child_el: NodeId, depth: usize) -> BoxId {
    use crate::css::style::Overflow;
    let (aw, ah) = crate::frames::frame_size_attr(cx.doc, el);
    let mut fs = (*st).clone();
    if fs.width.is_auto() {
        fs.width = Len::px(aw.unwrap_or(300.0));
    }
    if fs.height.is_auto() {
        fs.height = Len::px(ah.unwrap_or(150.0));
    }
    // a frame clips its content and establishes its own formatting context (scrolling is a
    // later phase; for now the content is clipped to the frame box)
    if matches!(fs.overflow_x, Overflow::Visible) {
        fs.overflow_x = Overflow::Hidden;
    }
    if matches!(fs.overflow_y, Overflow::Visible) {
        fs.overflow_y = Overflow::Hidden;
    }
    // the frame's canvas: its root's background, else its body's, fills the whole frame
    // (as a page's fills the window), over the iframe element's own background
    let canvas = styles.get(child_el).map(|s| s.bg_color).filter(|c| !c.is_transparent()).or_else(|| {
        let body = cx.doc.find_child_tag(child_el, "body");
        styles.get(body).map(|s| s.bg_color).filter(|c| !c.is_transparent())
    });
    if let Some(c) = canvas {
        fs.bg_color = c;
    }
    let st = Rc::new(fs);
    let mut b = LBox::new(el, st, Kind::Block);
    b.atomic = disp.is_inline_level();
    let id = push_box(cx, b);
    if let Some(cs) = styles.get(child_el) {
        let cs = cs.clone();
        if let Some(cb) = make_element_box(cx, styles, child_el, cs, depth + 1) {
            add_child(cx, id, cb);
        }
    }
    id
}

fn add_generated(cx: &mut LayoutCtx, parent: BoxId, el: NodeId, st: Rc<ComputedStyle>) {
    if st.display == Display::None {
        return;
    }
    let parts = st.content.clone().unwrap_or_default();
    // (a pseudo-element's own counters come first)
    if let Some(ops) = st.counters.as_deref() {
        let d = cx.gen.frames.len().saturating_sub(1);
        cx.gen.apply(d, ops);
    }
    let (text, img) = generated_text(cx.doc, el, &parts, &st, &mut cx.gen);
    let kind = match st.display {
        Display::Inline => Kind::Inline,
        Display::Flex | Display::InlineFlex => Kind::Flex,
        Display::Grid | Display::InlineGrid => Kind::Grid,
        _ => Kind::Block,
    };
    let mut b = LBox::new(NONE, st.clone(), kind);
    b.generated = true;
    b.atomic = st.display.is_inline_level() && st.display != Display::Inline;
    let id = push_box(cx, b);
    add_child(cx, parent, id);
    if let Some(u) = img {
        let mut ib = LBox::new(NONE, st.clone(), Kind::Replaced(ReplacedKind::Image));
        ib.atomic = true;
        ib.src = Some(u);
        let iid = push_box(cx, ib);
        add_child(cx, id, iid);
    }
    if !text.is_empty() {
        let tb = push_box(cx, LBox::new(NONE, st, Kind::Text(text)));
        add_child(cx, id, tb);
    }
}

fn build_children(cx: &mut LayoutCtx, styles: &Styles, node: NodeId, parent: BoxId, depth: usize) {
    if depth > MAX_DEPTH {
        return;
    }
    let doc = cx.doc;
    // a closed <details> shows only its first <summary> (its text too is in the slot that is not shown; V8)
    let closed_details = doc.is_tag(node, "details") && doc.attr(node, "open").is_none();
    let mut summary_seen = false;
    let mut c = doc.node(node).first_child;
    while c != NONE {
        if closed_details {
            let is_summary = !summary_seen && doc.is_tag(c, "summary");
            summary_seen |= is_summary;
            if !is_summary {
                c = doc.node(c).next;
                continue;
            }
        }
        match &doc.node(c).data {
            NodeData::Text(t) => {
                if !t.is_empty() {
                    let st = cx.boxes[parent].style.clone();
                    let tb = push_box(cx, LBox::new(c, st, Kind::Text(t.clone())));
                    add_child(cx, parent, tb);
                }
            }
            NodeData::Element(_) => {
                if let Some(st) = styles.get(c) {
                    if st.display == Display::Contents {
                        build_children(cx, styles, c, parent, depth + 1);
                    } else if st.display != Display::None {
                        if let Some(b) = make_element_box(cx, styles, c, st.clone(), depth) {
                            add_child(cx, parent, b);
                        }
                    }
                }
            }
            _ => {}
        }
        c = doc.node(c).next;
    }
}

fn is_inline_level(cx: &LayoutCtx, b: BoxId) -> bool {
    let bx = &cx.boxes[b];
    if bx.is_abs() || bx.is_float() {
        // out-of-flow boxes go wherever they are; they never force wrapping
        return true;
    }
    matches!(bx.kind, Kind::Inline | Kind::Text(_) | Kind::Break) || bx.atomic
}

fn is_blank_text(cx: &LayoutCtx, b: BoxId) -> bool {
    matches!(&cx.boxes[b].kind, Kind::Text(t) if text_is_blank(t)) && !cx.boxes[b].style.white_space.preserves_spaces()
}

/// Post-order fix-ups: anonymous blocks, table structure, list numbering.
fn fixup(cx: &mut LayoutCtx, id: BoxId) {
    let kids = cx.boxes[id].children.clone();
    for &k in &kids {
        fixup(cx, k);
    }
    // an inline box containing block-level content becomes a block
    if matches!(cx.boxes[id].kind, Kind::Inline) {
        let has_block = cx.boxes[id].children.iter().any(|&k| !is_inline_level(cx, k));
        if has_block {
            cx.boxes[id].kind = Kind::Block;
            let mut s = (*cx.boxes[id].style).clone();
            s.display = Display::Block;
            cx.boxes[id].style = Rc::new(s);
        }
    }
    match cx.boxes[id].kind.clone() {
        Kind::Block | Kind::Cell | Kind::Caption => wrap_mixed(cx, id),
        Kind::Flex | Kind::Grid => wrap_items(cx, id),
        Kind::Table => fix_table(cx, id),
        Kind::RowGroup => fix_rows(cx, id),
        Kind::Row => fix_cells(cx, id),
        _ => {}
    }
    number_list_items(cx, id);
}

fn wrap_mixed(cx: &mut LayoutCtx, id: BoxId) {
    let kids = cx.boxes[id].children.clone();
    if kids.is_empty() {
        cx.boxes[id].inline_ctx = true;
        return;
    }
    let any_block = kids.iter().any(|&k| !is_inline_level(cx, k));
    if !any_block {
        cx.boxes[id].inline_ctx = true;
        return;
    }
    // mixed: wrap inline runs into anonymous blocks
    let parent_style = cx.boxes[id].style.clone();
    let mut out: Vec<BoxId> = Vec::new();
    let mut run: Vec<BoxId> = Vec::new();
    let flush = |cx: &mut LayoutCtx, run: &mut Vec<BoxId>, out: &mut Vec<BoxId>| {
        if run.is_empty() {
            return;
        }
        let only_blank_or_oof = run.iter().all(|&k| is_blank_text(cx, k) || cx.boxes[k].is_abs() || cx.boxes[k].is_float());
        if only_blank_or_oof {
            for &k in run.iter() {
                if !is_blank_text(cx, k) {
                    out.push(k);
                }
            }
            run.clear();
            return;
        }
        let mut ab = LBox::new(NONE, anon_style(&parent_style, Display::Block), Kind::Block);
        ab.inline_ctx = true;
        let aid = push_box(cx, ab);
        for &k in run.iter() {
            cx.boxes[k].parent = aid;
        }
        cx.boxes[aid].children = core::mem::take(run);
        out.push(aid);
    };
    for &k in &kids {
        if is_inline_level(cx, k) {
            run.push(k);
        } else {
            flush(cx, &mut run, &mut out);
            out.push(k);
        }
    }
    flush(cx, &mut run, &mut out);
    for &k in &out {
        cx.boxes[k].parent = id;
    }
    cx.boxes[id].children = out;
    cx.boxes[id].inline_ctx = false;
}

fn wrap_items(cx: &mut LayoutCtx, id: BoxId) {
    // every child of a flex/grid container is a block-level item; text runs
    // (and stray inline boxes) get an anonymous block each run
    let kids = cx.boxes[id].children.clone();
    let parent_style = cx.boxes[id].style.clone();
    let mut out = Vec::new();
    let mut run: Vec<BoxId> = Vec::new();
    let flush = |cx: &mut LayoutCtx, run: &mut Vec<BoxId>, out: &mut Vec<BoxId>| {
        if run.is_empty() {
            return;
        }
        if run.iter().all(|&k| is_blank_text(cx, k)) {
            run.clear();
            return;
        }
        let mut ab = LBox::new(NONE, anon_style(&parent_style, Display::Block), Kind::Block);
        ab.inline_ctx = true;
        let aid = push_box(cx, ab);
        for &k in run.iter() {
            cx.boxes[k].parent = aid;
        }
        cx.boxes[aid].children = core::mem::take(run);
        out.push(aid);
    };
    for &k in &kids {
        let b = &cx.boxes[k];
        let text_like = matches!(b.kind, Kind::Text(_) | Kind::Break) || (matches!(b.kind, Kind::Inline) && !b.is_abs());
        if text_like {
            run.push(k);
        } else {
            flush(cx, &mut run, &mut out);
            // items are blockified: they are laid out as blocks, never atomic inlines
            cx.boxes[k].atomic = false;
            out.push(k);
        }
    }
    flush(cx, &mut run, &mut out);
    for &k in &out {
        cx.boxes[k].parent = id;
    }
    cx.boxes[id].children = out;
}

fn wrap_in(cx: &mut LayoutCtx, parent: BoxId, kids: &[BoxId], kind: Kind, display: Display) -> BoxId {
    let st = cx.boxes[parent].style.clone();
    let b = LBox::new(NONE, anon_style(&st, display), kind);
    let aid = push_box(cx, b);
    for &k in kids {
        cx.boxes[k].parent = aid;
    }
    cx.boxes[aid].children = kids.to_vec();
    cx.boxes[aid].parent = parent;
    aid
}

fn fix_table(cx: &mut LayoutCtx, id: BoxId) {
    let kids = cx.boxes[id].children.clone();
    let mut out = Vec::new();
    let mut loose: Vec<BoxId> = Vec::new();
    let flush = |cx: &mut LayoutCtx, loose: &mut Vec<BoxId>, out: &mut Vec<BoxId>| {
        if loose.is_empty() {
            return;
        }
        let g = wrap_in(cx, id, loose, Kind::RowGroup, Display::TableRowGroup);
        loose.clear();
        fix_rows(cx, g);
        out.push(g);
    };
    for &k in &kids {
        if is_blank_text(cx, k) {
            continue;
        }
        match cx.boxes[k].kind {
            Kind::RowGroup | Kind::Caption => {
                flush(cx, &mut loose, &mut out);
                out.push(k);
            }
            _ if cx.boxes[k].is_abs() => out.push(k),
            _ => loose.push(k),
        }
    }
    flush(cx, &mut loose, &mut out);
    cx.boxes[id].children = out;
}

fn fix_rows(cx: &mut LayoutCtx, id: BoxId) {
    let kids = cx.boxes[id].children.clone();
    let mut out = Vec::new();
    let mut loose: Vec<BoxId> = Vec::new();
    for &k in &kids {
        if is_blank_text(cx, k) {
            continue;
        }
        if matches!(cx.boxes[k].kind, Kind::Row) {
            if !loose.is_empty() {
                let r = wrap_in(cx, id, &loose, Kind::Row, Display::TableRow);
                loose.clear();
                fix_cells(cx, r);
                out.push(r);
            }
            out.push(k);
        } else {
            loose.push(k);
        }
    }
    if !loose.is_empty() {
        let r = wrap_in(cx, id, &loose, Kind::Row, Display::TableRow);
        fix_cells(cx, r);
        out.push(r);
    }
    cx.boxes[id].children = out;
}

fn fix_cells(cx: &mut LayoutCtx, id: BoxId) {
    let kids = cx.boxes[id].children.clone();
    let mut out = Vec::new();
    let mut loose: Vec<BoxId> = Vec::new();
    for &k in &kids {
        if matches!(cx.boxes[k].kind, Kind::Cell) {
            if !loose.is_empty() {
                if !loose.iter().all(|&x| is_blank_text(cx, x)) {
                    let c = wrap_in(cx, id, &loose, Kind::Cell, Display::TableCell);
                    wrap_mixed(cx, c);
                    out.push(c);
                }
                loose.clear();
            }
            out.push(k);
        } else {
            loose.push(k);
        }
    }
    if !loose.is_empty() && !loose.iter().all(|&x| is_blank_text(cx, x)) {
        let c = wrap_in(cx, id, &loose, Kind::Cell, Display::TableCell);
        wrap_mixed(cx, c);
        out.push(c);
    }
    cx.boxes[id].children = out;
}

fn number_list_items(cx: &mut LayoutCtx, id: BoxId) {
    let node = cx.boxes[id].node;
    let doc = cx.doc;
    let kids = cx.boxes[id].children.clone();
    let items: Vec<BoxId> = kids.iter().copied().filter(|&k| cx.boxes[k].style.display == Display::ListItem).collect();
    if items.is_empty() {
        return;
    }
    let reversed = node != NONE && doc.attr(node, "reversed").is_some();
    let start = if node != NONE { doc.attr(node, "start").and_then(|v| v.trim().parse::<i32>().ok()) } else { None };
    let mut n = start.unwrap_or(if reversed { items.len() as i32 } else { 1 });
    for k in items {
        let kn = cx.boxes[k].node;
        if kn != NONE {
            if let Some(v) = doc.attr(kn, "value").and_then(|v| v.trim().parse::<i32>().ok()) {
                n = v;
            }
        }
        cx.boxes[k].list_index = Some(n);
        n += if reversed { -1 } else { 1 };
    }
}
