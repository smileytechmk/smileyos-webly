//! CSS: stylesheet parsing, media queries and the rule index used by the cascade.

pub mod fonts;
pub mod selectors;
pub mod style;
pub mod tokenizer;
pub mod ua;
pub mod values;

use alloc::collections::BTreeMap;
use alloc::sync::Arc as Rc;
use alloc::string::String;
use alloc::vec::Vec;
use selectors::Selector;
use tokenizer::Tok;

#[derive(Clone, Debug)]
pub struct Decl {
    pub name: String,
    pub value: Vec<Tok>,
    pub important: bool,
}

#[derive(Clone, Debug)]
pub struct StyleRule {
    pub selectors: Vec<Selector>,
    pub decls: Rc<Vec<Decl>>,
}

#[derive(Clone, Debug)]
pub enum Rule {
    Style(StyleRule),
    Media(Vec<Tok>, Vec<Rule>),
    Supports(bool, Vec<Rule>),
    Import(String, Vec<Tok>),
    /// `@font-face` (web-render V3), sources resolved against the sheet
    FontFace(Rc<fonts::Face>),
    /// `@keyframes` (web-render V9)
    Keyframes(Rc<crate::anim::Keyframes>),
    /// `@container [name] <query> { rules }` (web-render V10)
    Container(Rc<ContainerCond>, Vec<Rule>),
}

/// A container query (V10): the query container's name it asks for, and the condition with `inline-size` /
/// `block-size` spelled as `width` / `height` (the media-query evaluator takes it over the container's content box).
#[derive(Clone, Debug, PartialEq)]
pub struct ContainerCond {
    pub name: Option<String>,
    pub query: Vec<Tok>,
    /// it asks about the height too: only a `container-type: size` container answers it
    pub block: bool,
}

impl ContainerCond {
    /// From an `@container` prelude: `[name] <condition>`.
    pub fn parse(prelude: &[Tok]) -> Option<ContainerCond> {
        let p = trim_ws(prelude);
        let (name, rest) = match p.first() {
            Some(Tok::Ident(n)) if !n.eq_ignore_ascii_case("not") && !n.eq_ignore_ascii_case("style") => (Some(n.clone()), trim_ws(&p[1..])),
            _ => (None, p),
        };
        if rest.is_empty() {
            return None;
        }
        let mut block = false;
        let query: Vec<Tok> = rest
            .iter()
            .map(|t| match t {
                Tok::Ident(n) => {
                    let l = n.to_ascii_lowercase();
                    let m = match l.as_str() {
                        "inline-size" => "width",
                        "min-inline-size" => "min-width",
                        "max-inline-size" => "max-width",
                        "block-size" => "height",
                        "min-block-size" => "min-height",
                        "max-block-size" => "max-height",
                        x => x,
                    };
                    if matches!(m, "height" | "min-height" | "max-height" | "orientation" | "aspect-ratio" | "min-aspect-ratio" | "max-aspect-ratio") {
                        block = true;
                    }
                    Tok::Ident(String::from(m))
                }
                other => other.clone(),
            })
            .collect();
        Some(ContainerCond { name, query, block })
    }

    /// The condition against a container of content box `w` x `h` (style() queries and the like do not match).
    pub fn matches(&self, w: f32, h: f32) -> bool {
        if self.query.iter().any(|t| matches!(t, Tok::Function(f) if f != "calc")) {
            return false;
        }
        media_matches(&self.query, &MediaEnv { width: w, height: h, dark: false })
    }
}

/// The element's query container for `cond`: the nearest ancestor (not the element) the host listed as a container
/// (`Document::containers`, from the last layout) whose name and type fit. None = no container answers it.
pub fn query_container<'d>(doc: &'d crate::dom::Document, el: crate::dom::NodeId, cond: &ContainerCond) -> Option<&'d crate::dom::ContainerBox> {
    if doc.containers.is_empty() {
        return None;
    }
    let mut a = doc.node(el).parent;
    while a != crate::dom::NONE {
        if let Some(cb) = doc.containers.get(&a) {
            let named = match &cond.name {
                Some(n) => cb.names.iter().any(|x| x == n),
                None => true,
            };
            if named && (!cond.block || cb.kind == 2) {
                return Some(cb);
            }
        }
        a = doc.node(a).parent;
    }
    None
}

/// Every container condition a rule sits in holds for the element.
pub fn container_ok(doc: &crate::dom::Document, el: crate::dom::NodeId, conds: &[Rc<ContainerCond>]) -> bool {
    conds.iter().all(|c| query_container(doc, el, c).map(|cb| c.matches(cb.w, cb.h)).unwrap_or(false))
}

/// The container sizes `cq*` units of an element use (V10): the nearest ancestor container's content width (any
/// container type) and height (`size` containers), else the viewport's.
pub fn cq_sizes(doc: &crate::dom::Document, el: crate::dom::NodeId, env: &MediaEnv) -> (f32, f32) {
    let (mut w, mut h) = (None, None);
    if !doc.containers.is_empty() {
        let mut a = doc.node(el).parent;
        while a != crate::dom::NONE && (w.is_none() || h.is_none()) {
            if let Some(cb) = doc.containers.get(&a) {
                if w.is_none() {
                    w = Some(cb.w);
                }
                if h.is_none() && cb.kind == 2 {
                    h = Some(cb.h);
                }
            }
            a = doc.node(a).parent;
        }
    }
    (w.unwrap_or(env.width), h.unwrap_or(env.height))
}

#[derive(Clone, Debug, Default)]
pub struct Stylesheet {
    pub rules: Vec<Rule>,
}

// ------------------------------------------------------------ parser

struct P<'a> {
    t: &'a [Tok],
    i: usize,
}

impl<'a> P<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.t.get(self.i)
    }

    /// Consumes a {} block starting at the '{'; returns its inner tokens.
    fn block(&mut self) -> &'a [Tok] {
        debug_assert!(matches!(self.peek(), Some(Tok::LBrace)));
        self.i += 1;
        let start = self.i;
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            match t {
                Tok::LBrace => depth += 1,
                Tok::RBrace => {
                    if depth == 0 {
                        let inner = &self.t[start..self.i];
                        self.i += 1;
                        return inner;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            self.i += 1;
        }
        &self.t[start..]
    }

    /// Tokens up to a '{' or ';' at depth 0 (prelude).
    fn prelude(&mut self) -> &'a [Tok] {
        let start = self.i;
        let mut depth = 0i32;
        while let Some(t) = self.peek() {
            match t {
                Tok::LParen | Tok::Function(_) | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket => depth -= 1,
                Tok::LBrace | Tok::Semicolon if depth <= 0 => break,
                _ => {}
            }
            self.i += 1;
        }
        &self.t[start..self.i]
    }
}

fn trim_ws(t: &[Tok]) -> &[Tok] {
    let mut a = 0;
    let mut b = t.len();
    while a < b && t[a].is_ws() {
        a += 1;
    }
    while b > a && t[b - 1].is_ws() {
        b -= 1;
    }
    &t[a..b]
}

/// `parse_decls` of tokens that are not needed afterwards (a sheet's own): the values' tokens are moved out of
/// `t` (left as white space), not copied (web-render S6: the copies were a tenth of a sheet's parse).
fn parse_decls_taking(t: &mut [Tok]) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        let start = i;
        let mut depth = 0i32;
        let mut has_block = false;
        while i < t.len() {
            match &t[i] {
                Tok::LParen | Tok::Function(_) | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket => depth -= 1,
                Tok::LBrace => {
                    depth += 1;
                    has_block = true;
                }
                Tok::RBrace => {
                    depth -= 1;
                    if depth <= 0 && has_block {
                        i += 1;
                        break;
                    }
                }
                Tok::Semicolon if depth <= 0 => break,
                _ => {}
            }
            i += 1;
        }
        let end = i.min(t.len());
        i += 1;
        // trimmed: [a, b)
        let (mut a, mut b) = (start, end);
        while a < b && t[a].is_ws() {
            a += 1;
        }
        while b > a && t[b - 1].is_ws() {
            b -= 1;
        }
        if has_block || a == b {
            continue;
        }
        if !matches!(&t[a], Tok::Ident(_)) {
            continue;
        }
        let mut k = a + 1;
        while k < b && t[k].is_ws() {
            k += 1;
        }
        if !matches!(t.get(k), Some(Tok::Colon)) || k >= b {
            continue;
        }
        let (mut va, mut vb) = (k + 1, b);
        while va < vb && t[va].is_ws() {
            va += 1;
        }
        while vb > va && t[vb - 1].is_ws() {
            vb -= 1;
        }
        let mut important = false;
        if vb - va >= 2 && t[vb - 1].is_ident("important") {
            let mut j = vb - 1;
            while j > va && t[j - 1].is_ws() {
                j -= 1;
            }
            if j > va && t[j - 1].is_delim('!') {
                important = true;
                vb = j - 1;
                while vb > va && t[vb - 1].is_ws() {
                    vb -= 1;
                }
            }
        }
        let name = match core::mem::replace(&mut t[a], Tok::Ws) {
            Tok::Ident(mut n) => {
                if !n.starts_with("--") {
                    n.make_ascii_lowercase();
                }
                n
            }
            _ => continue,
        };
        let value: Vec<Tok> = t[va..vb].iter_mut().map(|x| core::mem::replace(x, Tok::Ws)).collect();
        out.push(Decl { name, value, important });
    }
    out
}

/// Parses a declaration list (`a: b; c: d !important`).
pub fn parse_decls(t: &[Tok]) -> Vec<Decl> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < t.len() {
        // find end of this declaration (';' at depth 0), skipping nested {} blocks
        let start = i;
        let mut depth = 0i32;
        let mut has_block = false;
        while i < t.len() {
            match &t[i] {
                Tok::LParen | Tok::Function(_) | Tok::LBracket => depth += 1,
                Tok::RParen | Tok::RBracket => depth -= 1,
                Tok::LBrace => {
                    depth += 1;
                    has_block = true;
                }
                Tok::RBrace => {
                    depth -= 1;
                    if depth <= 0 && has_block {
                        i += 1;
                        break;
                    }
                }
                Tok::Semicolon if depth <= 0 => break,
                _ => {}
            }
            i += 1;
        }
        let d = trim_ws(&t[start..i.min(t.len())]);
        i += 1;
        if has_block || d.is_empty() {
            continue; // nested rules (CSS nesting) are not supported
        }
        let Some(Tok::Ident(name)) = d.first() else { continue };
        let mut k = 1;
        while k < d.len() && d[k].is_ws() {
            k += 1;
        }
        if !matches!(d.get(k), Some(Tok::Colon)) {
            continue;
        }
        let mut val = trim_ws(&d[k + 1..]);
        let mut important = false;
        if val.len() >= 2 {
            let n = val.len();
            if val[n - 1].is_ident("important") {
                let mut j = n - 1;
                while j > 0 && val[j - 1].is_ws() {
                    j -= 1;
                }
                if j > 0 && val[j - 1].is_delim('!') {
                    important = true;
                    val = trim_ws(&val[..j - 1]);
                }
            }
        }
        let name = if name.starts_with("--") { name.clone() } else { name.to_ascii_lowercase() };
        out.push(Decl { name, value: val.to_vec(), important });
    }
    out
}

pub fn parse_inline_style(s: &str) -> Vec<Decl> {
    parse_decls(&tokenize_cached(s))
}

fn tokenize_cached(s: &str) -> Vec<Tok> {
    tokenizer::tokenize(s)
}

fn supports_ok(t: &[Tok]) -> bool {
    // `(display: grid)` and friends: claim support for what we implement, and
    // reject "not ..." forms and selector() tests conservatively.
    let text = tokenizer::serialize(t).to_ascii_lowercase();
    if text.contains("not ") || text.trim_start().starts_with("not") {
        return !(text.contains("display") && (text.contains("grid") || text.contains("flex")));
    }
    let unsupported = ["backdrop-filter", "anchor", "view-transition", "text-wrap", "-webkit-", "position-area"];
    // masks are drawn (web-render V4): Wikipedia's `@supports (-webkit-mask-image:none) or (mask-image:none)`
    let text = text.replace("-webkit-mask", "mask");
    !unsupported.iter().any(|u| text.contains(u))
}

/// The trimmed `[a, b)` of `t` (no white space at either end).
fn trim_range(t: &[Tok], mut a: usize, mut b: usize) -> (usize, usize) {
    while a < b && t[a].is_ws() {
        a += 1;
    }
    while b > a && t[b - 1].is_ws() {
        b -= 1;
    }
    (a, b)
}

/// A {} block at `i` (the '{'): (its inner tokens' range, the index after its '}').
fn block_at(t: &[Tok], i: usize) -> ((usize, usize), usize) {
    let mut p = P { t, i };
    let n = p.block().len();
    ((i + 1, i + 1 + n), p.i)
}

/// The prelude at `i` (up to a '{' or ';' at depth 0): (its range, the index after it).
fn prelude_at(t: &[Tok], i: usize) -> ((usize, usize), usize) {
    let mut p = P { t, i };
    let pr = p.prelude();
    (trim_range(t, i, i + pr.len()), p.i)
}

fn parse_rules(t: &mut [Tok], out: &mut Vec<Rule>, depth: u32) {
    let mut i = 0usize;
    loop {
        while matches!(t.get(i), Some(Tok::Ws) | Some(Tok::Cdo) | Some(Tok::Cdc)) {
            i += 1;
        }
        let Some(tok) = t.get(i) else { break };
        match tok {
            Tok::AtKeyword(kw) => {
                let kw = kw.clone();
                i += 1;
                let ((pa, pb), ni) = prelude_at(t, i);
                i = ni;
                let has_block = matches!(t.get(i), Some(Tok::LBrace));
                let body = if has_block {
                    let (r, ni) = block_at(t, i);
                    i = ni;
                    Some(r)
                } else {
                    i += 1;
                    None
                };
                match (kw.as_str(), body) {
                    ("media", Some((a, b))) if depth < 8 => {
                        let prelude = t[pa..pb].to_vec();
                        let mut inner = Vec::new();
                        parse_rules(&mut t[a..b], &mut inner, depth + 1);
                        out.push(Rule::Media(prelude, inner));
                    }
                    ("supports", Some((a, b))) if depth < 8 => {
                        let ok = supports_ok(&t[pa..pb]);
                        let mut inner = Vec::new();
                        parse_rules(&mut t[a..b], &mut inner, depth + 1);
                        out.push(Rule::Supports(ok, inner));
                    }
                    ("container", Some((a, b))) if depth < 8 => {
                        let cond = ContainerCond::parse(&t[pa..pb]);
                        let mut inner = Vec::new();
                        parse_rules(&mut t[a..b], &mut inner, depth + 1);
                        match cond {
                            Some(c) => out.push(Rule::Container(Rc::new(c), inner)),
                            None => out.push(Rule::Supports(true, inner)),
                        }
                    }
                    ("layer" | "document" | "-moz-document" | "scope" | "starting-style", Some((a, b))) if depth < 8 => {
                        if kw == "starting-style" {
                            continue;
                        }
                        let mut inner = Vec::new();
                        parse_rules(&mut t[a..b], &mut inner, depth + 1);
                        out.push(Rule::Supports(true, inner));
                    }
                    // @property --x { initial-value: v }: no registry, so the initial value
                    // becomes an inherited declaration on the root (Tailwind v4's --tw-* vars
                    // are only ever defined this way in modern browsers)
                    ("property", Some((a, b))) => {
                        if let [Tok::Ident(name)] = &t[pa..pb] {
                            if name.starts_with("--") {
                                let name = name.clone();
                                if let Some(d) = parse_decls_taking(&mut t[a..b]).into_iter().find(|d| d.name == "initial-value") {
                                    if let Some(sels) = selectors::parse_list(&tokenize_cached("html"), false) {
                                        out.push(Rule::Style(StyleRule { selectors: sels, decls: Rc::new(alloc::vec![Decl { name, value: d.value, important: false }]) }));
                                    }
                                }
                            }
                        }
                    }
                    ("font-face", Some((a, b))) => {
                        if let Some(f) = fonts::parse_face(&parse_decls_taking(&mut t[a..b])) {
                            out.push(Rule::FontFace(Rc::new(f)));
                        }
                    }
                    ("keyframes" | "-webkit-keyframes" | "-moz-keyframes", Some((a, b))) => {
                        let name = match &t[pa..pb] {
                            [Tok::Ident(n)] => Some(n.clone()),
                            [Tok::Str(n)] => Some(n.clone()),
                            _ => None,
                        };
                        if let Some(name) = name {
                            // blocks: keyframe selectors, then their declarations
                            let kb = &mut t[a..b];
                            let mut q = 0usize;
                            let mut blocks = Vec::new();
                            loop {
                                while matches!(kb.get(q), Some(Tok::Ws) | Some(Tok::Cdo) | Some(Tok::Cdc)) {
                                    q += 1;
                                }
                                if q >= kb.len() {
                                    break;
                                }
                                let ((sa, sb), nq) = prelude_at(kb, q);
                                q = nq;
                                if !matches!(kb.get(q), Some(Tok::LBrace)) {
                                    q += 1;
                                    continue;
                                }
                                let ((ba, bb), nq) = block_at(kb, q);
                                q = nq;
                                let offs = crate::anim::keyframe_offsets(&kb[sa..sb]);
                                if !offs.is_empty() {
                                    blocks.push((offs, parse_decls_taking(&mut kb[ba..bb])));
                                }
                            }
                            out.push(Rule::Keyframes(Rc::new(crate::anim::Keyframes::new(name, blocks))));
                        }
                    }
                    ("import", None) => {
                        let prelude = &t[pa..pb];
                        let mut url = None;
                        let mut rest = 0;
                        for (k, tt) in prelude.iter().enumerate() {
                            match tt {
                                Tok::Url(u) | Tok::Str(u) => {
                                    url = Some(u.clone());
                                    rest = k + 1;
                                    break;
                                }
                                Tok::Function(f) if f == "url" => {
                                    if let Some(Tok::Str(u)) = prelude.get(k + 1) {
                                        url = Some(u.clone());
                                        rest = k + 3;
                                    }
                                    break;
                                }
                                _ => {}
                            }
                        }
                        if let Some(u) = url {
                            let media: Vec<Tok> = trim_ws(&prelude[rest.min(prelude.len())..])
                                .iter()
                                .filter(|t| !matches!(t, Tok::Function(f) if f == "layer" || f == "supports"))
                                .cloned()
                                .collect();
                            out.push(Rule::Import(u, media));
                        }
                    }
                    _ => {}
                }
            }
            Tok::RBrace | Tok::Semicolon => {
                i += 1;
            }
            _ => {
                let ((pa, pb), ni) = prelude_at(t, i);
                i = ni;
                if !matches!(t.get(i), Some(Tok::LBrace)) {
                    i += 1;
                    continue;
                }
                let ((a, b), ni) = block_at(t, i);
                i = ni;
                if let Some(sels) = selectors::parse_list(&t[pa..pb], false) {
                    let decls = parse_decls_taking(&mut t[a..b]);
                    if !decls.is_empty() {
                        out.push(Rule::Style(StyleRule { selectors: sels, decls: Rc::new(decls) }));
                    }
                }
            }
        }
    }
}

fn absolutize(toks: &mut [Tok], base: &str) {
    let mut i = 0;
    while i < toks.len() {
        match &toks[i] {
            Tok::Url(u) if !u.starts_with("data:") => {
                let r = crate::url::resolve(base, u);
                toks[i] = Tok::Url(r);
            }
            Tok::Function(f) if f == "url" || f == "image-set" || f == "-webkit-image-set" => {
                if let Some(Tok::Str(u)) = toks.get(i + 1) {
                    if !u.starts_with("data:") {
                        let r = crate::url::resolve(base, u);
                        toks[i + 1] = Tok::Str(r);
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
}

fn absolutize_rules(rules: &mut [Rule], base: &str) {
    for r in rules.iter_mut() {
        match r {
            Rule::Style(sr) => {
                if sr.decls.iter().any(|d| d.value.iter().any(|t| matches!(t, Tok::Url(_) | Tok::Function(_)))) {
                    let mut decls = (*sr.decls).clone();
                    for d in decls.iter_mut() {
                        absolutize(&mut d.value, base);
                    }
                    sr.decls = Rc::new(decls);
                }
            }
            Rule::Media(_, inner) | Rule::Supports(_, inner) | Rule::Container(_, inner) => absolutize_rules(inner, base),
            Rule::Import(u, _) => *u = crate::url::resolve(base, u),
            Rule::Keyframes(k) => {
                if k.frames.iter().any(|f| f.decls.iter().any(|d| d.value.iter().any(|t| matches!(t, Tok::Url(_) | Tok::Function(_))))) {
                    let mut g = (**k).clone();
                    for f in g.frames.iter_mut() {
                        let mut decls = (*f.decls).clone();
                        for d in decls.iter_mut() {
                            absolutize(&mut d.value, base);
                        }
                        f.decls = Rc::new(decls);
                    }
                    *k = Rc::new(g);
                }
            }
            Rule::FontFace(f) => {
                if f.srcs.iter().any(|s| !s.url.starts_with("data:")) {
                    let mut g = (**f).clone();
                    for s in g.srcs.iter_mut() {
                        if !s.url.starts_with("data:") {
                            s.url = crate::url::resolve(base, &s.url);
                        }
                    }
                    *f = Rc::new(g);
                }
            }
        }
    }
}

/// Parses a stylesheet whose relative url()s resolve against `base`.
pub fn parse_stylesheet_at(src: &str, base: &str) -> Stylesheet {
    let mut s = parse_stylesheet(src);
    absolutize_rules(&mut s.rules, base);
    s
}

/// Inline style="" declarations with url()s resolved against the document URL.
pub fn parse_inline_style_at(s: &str, base: &str) -> Vec<Decl> {
    let mut d = parse_inline_style(s);
    for x in d.iter_mut() {
        absolutize(&mut x.value, base);
    }
    d
}

pub fn parse_stylesheet(src: &str) -> Stylesheet {
    let mut toks = tokenizer::tokenize(src);
    let mut rules = Vec::new();
    parse_rules(&mut toks, &mut rules, 0);
    Stylesheet { rules }
}

// ------------------------------------------------------------ media queries

#[derive(Clone, Copy, Debug)]
pub struct MediaEnv {
    pub width: f32,
    pub height: f32,
    pub dark: bool,
}

fn media_len(t: &Tok, env: &MediaEnv) -> Option<f32> {
    // media feature values are never negative: `(min-width:-1)` (Elementor's disabled
    // breakpoints) is an invalid query and matches nothing
    let v = media_len_raw(t, env)?;
    if v < 0.0 {
        None
    } else {
        Some(v)
    }
}

fn media_len_raw(t: &Tok, env: &MediaEnv) -> Option<f32> {
    match t {
        Tok::Dimension(v, u) => Some(match u.as_str() {
            "px" => *v,
            "em" | "rem" => *v * 16.0,
            "vw" => *v * env.width / 100.0,
            "vh" => *v * env.height / 100.0,
            "pt" => *v * 4.0 / 3.0,
            "cm" => *v * 37.8,
            "mm" => *v * 3.78,
            "in" => *v * 96.0,
            "dppx" | "x" => *v,
            "dpi" => *v / 96.0,
            _ => return None,
        }),
        Tok::Number(v, _) => Some(*v),
        _ => None,
    }
}

fn feature_value(name: &str, env: &MediaEnv) -> Option<f32> {
    Some(match name {
        "width" | "device-width" => env.width,
        "height" | "device-height" => env.height,
        "aspect-ratio" | "device-aspect-ratio" => env.width / env.height,
        "resolution" | "-webkit-device-pixel-ratio" => 1.0,
        "color" => 8.0,
        "monochrome" => 0.0,
        _ => return None,
    })
}

fn eval_feature(t: &[Tok], env: &MediaEnv) -> bool {
    let t = trim_ws(t);
    let words: Vec<&Tok> = t.iter().filter(|x| !x.is_ws()).collect();
    // range syntax: (width >= 600px), (400px <= width <= 700px)
    if words.iter().any(|w| matches!(w, Tok::Delim('<') | Tok::Delim('>') | Tok::Delim('='))) && !words.iter().any(|w| matches!(w, Tok::Colon)) {
        let mut vals: Vec<Option<f32>> = Vec::new();
        let mut ops: Vec<String> = Vec::new();
        let mut i = 0;
        while i < words.len() {
            match words[i] {
                Tok::Delim(c) if *c == '<' || *c == '>' || *c == '=' => {
                    let mut op = String::new();
                    op.push(*c);
                    if let Some(Tok::Delim('=')) = words.get(i + 1) {
                        if *c != '=' {
                            op.push('=');
                            i += 1;
                        }
                    }
                    ops.push(op);
                }
                Tok::Ident(n) => vals.push(feature_value(&n.to_ascii_lowercase(), env)),
                other => vals.push(media_len(other, env)),
            }
            i += 1;
        }
        if vals.len() != ops.len() + 1 {
            return false;
        }
        for k in 0..ops.len() {
            let (Some(a), Some(b)) = (vals[k], vals[k + 1]) else { return false };
            let ok = match ops[k].as_str() {
                "<" => a < b,
                "<=" => a <= b,
                ">" => a > b,
                ">=" => a >= b,
                "=" => (a - b) < 0.5 && (b - a) < 0.5,
                _ => false,
            };
            if !ok {
                return false;
            }
        }
        return true;
    }
    let Some(Tok::Ident(name)) = words.first() else { return false };
    let name = name.to_ascii_lowercase();
    let value = if words.len() >= 3 && matches!(words[1], Tok::Colon) { Some(&words[2..]) } else { None };
    let (prefix, base) = if let Some(b) = name.strip_prefix("min-") {
        (1, b)
    } else if let Some(b) = name.strip_prefix("max-") {
        (2, b)
    } else {
        (0, name.as_str())
    };
    match base {
        "width" | "height" | "device-width" | "device-height" | "resolution" | "-webkit-device-pixel-ratio" | "color" | "monochrome" => {
            let cur = feature_value(base, env).unwrap_or(0.0);
            let Some(v) = value else { return cur > 0.0 };
            let want = match (v.first(), v.len()) {
                (Some(t), 1) => media_len(t, env),
                _ => None,
            };
            let Some(want) = want else { return false };
            match prefix {
                1 => cur >= want,
                2 => cur <= want,
                _ => (cur - want) < 0.5 && (want - cur) < 0.5,
            }
        }
        "aspect-ratio" | "device-aspect-ratio" => {
            let cur = env.width / env.height;
            let Some(v) = value else { return true };
            let nums: Vec<f32> = v.iter().filter_map(|t| match t {
                Tok::Number(n, _) => Some(*n),
                _ => None,
            }).collect();
            if nums.len() != 2 || nums[1] == 0.0 {
                return false;
            }
            let want = nums[0] / nums[1];
            match prefix {
                1 => cur >= want,
                2 => cur <= want,
                _ => (cur - want) < 0.01 && (want - cur) < 0.01,
            }
        }
        "orientation" => {
            let land = env.width >= env.height;
            value.and_then(|v| v.first()).map(|t| if land { t.is_ident("landscape") } else { t.is_ident("portrait") }).unwrap_or(true)
        }
        "prefers-color-scheme" => value.and_then(|v| v.first()).map(|t| if env.dark { t.is_ident("dark") } else { t.is_ident("light") }).unwrap_or(false),
        "prefers-reduced-motion" if reduced_motion() => value.and_then(|v| v.first()).map(|t| t.is_ident("reduce")).unwrap_or(true),
        "prefers-reduced-motion" | "prefers-contrast" | "forced-colors" | "inverted-colors" | "prefers-reduced-transparency" | "prefers-reduced-data" => {
            value.and_then(|v| v.first()).map(|t| t.is_ident("no-preference") || t.is_ident("none")).unwrap_or(false)
        }
        "hover" | "any-hover" => value.and_then(|v| v.first()).map(|t| t.is_ident("hover")).unwrap_or(true),
        "pointer" | "any-pointer" => value.and_then(|v| v.first()).map(|t| t.is_ident("fine")).unwrap_or(true),
        "display-mode" => value.and_then(|v| v.first()).map(|t| t.is_ident("browser")).unwrap_or(false),
        "scripting" => value.and_then(|v| v.first()).map(|t| t.is_ident("enabled")).unwrap_or(true),
        "update" => value.and_then(|v| v.first()).map(|t| t.is_ident("fast")).unwrap_or(true),
        "grid" => value.and_then(|v| v.first()).map(|t| matches!(t, Tok::Number(n, _) if *n == 0.0)).unwrap_or(false),
        _ => false,
    }
}

/// V9: `prefers-reduced-motion: reduce` matches (the host sets it from its own "no animations" setting).
static REDUCED_MOTION: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

pub fn set_reduced_motion(on: bool) {
    REDUCED_MOTION.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub fn reduced_motion() -> bool {
    REDUCED_MOTION.load(core::sync::atomic::Ordering::Relaxed)
}

fn eval_query(t: &[Tok], env: &MediaEnv) -> bool {
    // one media query: [not|only] type [and (feature)]* | (feature) [and|or (feature)]*
    let t = trim_ws(t);
    if t.is_empty() {
        return true;
    }
    let mut i = 0;
    let mut negate = false;
    let mut result: Option<bool> = None;
    let mut op_or = false;
    while i < t.len() {
        match &t[i] {
            Tok::Ws => {}
            Tok::Ident(w) => {
                let w = w.to_ascii_lowercase();
                match w.as_str() {
                    "not" => negate = !negate,
                    "only" => {}
                    "and" => op_or = false,
                    "or" => op_or = true,
                    "all" | "screen" => result = Some(combine(result, true, op_or)),
                    _ => result = Some(combine(result, false, op_or)), // print, speech, unknown types
                }
            }
            Tok::LParen => {
                let start = i + 1;
                let mut depth = 0;
                let mut j = start;
                while j < t.len() {
                    match &t[j] {
                        Tok::LParen | Tok::Function(_) => depth += 1,
                        Tok::RParen => {
                            if depth == 0 {
                                break;
                            }
                            depth -= 1;
                        }
                        _ => {}
                    }
                    j += 1;
                }
                let inner = &t[start..j.min(t.len())];
                let v = if trim_ws(inner).first().map(|x| matches!(x, Tok::LParen) || x.is_ident("not")).unwrap_or(false) {
                    eval_query(inner, env)
                } else {
                    eval_feature(inner, env)
                };
                result = Some(combine(result, v, op_or));
                i = j;
            }
            _ => return false,
        }
        i += 1;
    }
    let r = result.unwrap_or(true);
    if negate {
        !r
    } else {
        r
    }
}

fn combine(prev: Option<bool>, v: bool, or: bool) -> bool {
    match prev {
        None => v,
        Some(p) => {
            if or {
                p || v
            } else {
                p && v
            }
        }
    }
}

pub fn media_matches(t: &[Tok], env: &MediaEnv) -> bool {
    let t = trim_ws(t);
    if t.is_empty() {
        return true;
    }
    // comma-separated list: any matches
    let mut start = 0;
    let mut depth = 0;
    for (i, tok) in t.iter().enumerate() {
        match tok {
            Tok::LParen | Tok::Function(_) => depth += 1,
            Tok::RParen => depth -= 1,
            Tok::Comma if depth == 0 => {
                if eval_query(&t[start..i], env) {
                    return true;
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    eval_query(&t[start..], env)
}

pub fn media_attr_matches(attr: &str, env: &MediaEnv) -> bool {
    media_matches(&tokenizer::tokenize(attr), env)
}

// ------------------------------------------------------------ rule index

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Origin {
    Ua,
    Author,
}

/// FNV-1a hasher for the rule buckets (class names are short strings; no_std, no seed).
#[derive(Default, Clone, Copy)]
pub struct Fnv(u64);

impl core::hash::Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf2_9ce4_8422_2325 } else { self.0 };
        for &b in bytes {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        self.0 = h;
    }
}

pub type FastMap<K, V> = hashbrown::HashMap<K, V, core::hash::BuildHasherDefault<Fnv>>;

#[derive(Clone, Debug)]
pub struct IndexedRule {
    pub sel: Selector,
    pub decls: Rc<Vec<Decl>>,
    pub spec: u32,
    pub order: u32,
    pub origin: Origin,
    /// Bloom hashes some ancestor must carry (selectors::ancestor_hashes).
    pub anc: [u32; 4],
    pub anc_n: u8,
    /// The result can differ between two siblings with identical attributes (position,
    /// :hover, :has, :empty, `+`/`~` next to the subject): re-checked before sibling sharing.
    pub reval: bool,
    /// selectors::inval_scope: which elements an attribute change can re-match on.
    pub scope: u8,
    /// the `@container` conditions it sits in (V10): checked for each element against its query container
    pub cont: Option<Rc<Vec<Rc<ContainerCond>>>>,
}

#[derive(Default)]
pub struct RuleIndex {
    pub rules: Vec<IndexedRule>,
    /// `@font-face` rules registered (V3, `fonts::register`)
    pub font_faces: u32,
    pub by_id: FastMap<String, Vec<u32>>,
    pub by_class: FastMap<String, Vec<u32>>,
    pub by_tag: FastMap<String, Vec<u32>>,
    /// rule i sits in more than one bucket (an :is() with several keyed alternatives)
    pub multi: Vec<bool>,
    pub universal: Vec<u32>,
    /// Rules whose subject carries ::before / ::after etc.
    pub has_pseudo_el: bool,
    pub uses_hover: bool,
    pub uses_focus: bool,
    /// Classes / ids / attribute names any selector tests (selectors::collect_mentions).
    pub mentions: alloc::collections::BTreeSet<String>,
    /// Attribute selectors by lowercase attribute name (all compounds, incl. nested).
    pub attr_sels: BTreeMap<String, Vec<selectors::AttrSel>>,
    /// `.class` / `#id` / `[attr` -> rules whose selector tests it anywhere (targeted restyles).
    pub rule_keys: BTreeMap<String, Vec<u32>>,
    /// Some pseudo-element rule uses `attr()`: attribute changes may change generated content.
    pub content_attr: bool,
    /// Some selector depends on siblings (`+`, `~`, :nth-child...) / on their subtrees /
    /// uses `:has()`: what a DOM insertion or removal can restyle besides the node itself.
    pub struct_sibling: bool,
    pub struct_deep: bool,
    pub struct_has: bool,
    /// Every `:has()` argument (struct_dirty: can a DOM change flip one?).
    pub has_args: Vec<selectors::HasArg>,
    /// `@keyframes` by name (V9; a later one wins)
    pub keyframes: BTreeMap<String, Rc<crate::anim::Keyframes>>,
    /// some rule sits in an `@container` (V10): the host lists the containers after a layout and restyles when
    /// their sizes changed
    pub has_container: bool,
    /// some declaration uses `cq*` units (V10)
    pub has_cq: bool,
}

impl RuleIndex {
    pub fn add_sheet(&mut self, sheet: &Stylesheet, origin: Origin, env: &MediaEnv) {
        self.add_rules(&sheet.rules, origin, env);
    }

    fn add_rules(&mut self, rules: &[Rule], origin: Origin, env: &MediaEnv) {
        self.add_rules_in(rules, origin, env, None);
    }

    fn add_rules_in(&mut self, rules: &[Rule], origin: Origin, env: &MediaEnv, cont: Option<&Rc<Vec<Rc<ContainerCond>>>>) {
        for r in rules {
            match r {
                Rule::Style(sr) => {
                    for sel in &sr.selectors {
                        let idx = self.rules.len() as u32;
                        // Bucket by subject id/class/tag. A subject with no key of its own but an
                        // :is()/:where() whose every alternative has one (Tailwind `:is(.dark .x)`)
                        // goes into each alternative's bucket instead of the universal list.
                        let mut keys: Vec<RuleKey> = Vec::new();
                        let keyed = subject_keys(sel.subject(), &mut keys, 0) && !keys.is_empty();
                        if keyed {
                            keys.sort();
                            keys.dedup();
                        }
                        self.multi.push(keyed && keys.len() > 1);
                        if keyed {
                            for k in keys {
                                match k {
                                    RuleKey::Id(v) => self.by_id.entry(v).or_default().push(idx),
                                    RuleKey::Class(v) => self.by_class.entry(v).or_default().push(idx),
                                    RuleKey::Tag(v) => self.by_tag.entry(v).or_default().push(idx),
                                }
                            }
                        } else {
                            self.universal.push(idx);
                        }
                        if sel.pseudo_el.is_some() {
                            self.has_pseudo_el = true;
                        }
                        for part in &sel.parts {
                            for ps in &part.pseudos {
                                match ps {
                                    selectors::Pseudo::Hover | selectors::Pseudo::Active => self.uses_hover = true,
                                    selectors::Pseudo::Focus | selectors::Pseudo::FocusWithin => self.uses_focus = true,
                                    _ => {}
                                }
                            }
                        }
                        {
                            let mut ms = alloc::collections::BTreeSet::new();
                            let mut am: BTreeMap<String, Vec<selectors::AttrSel>> = BTreeMap::new();
                            selectors::collect_mentions(sel, &mut ms, &mut am, 0);
                            for (k, list) in am {
                                self.rule_keys.entry(alloc::format!("[{}", k)).or_default().push(idx);
                                let all = self.attr_sels.entry(k).or_default();
                                for a in list {
                                    if !all.iter().any(|b| b.op == a.op && b.value == a.value && b.ci == a.ci) {
                                        all.push(a);
                                    }
                                }
                            }
                            for k in ms {
                                self.rule_keys.entry(k.clone()).or_default().push(idx);
                                self.mentions.insert(k);
                            }
                        }
                        if sel.pseudo_el.is_some() && !self.content_attr {
                            self.content_attr = sr.decls.iter().any(|d| d.value.iter().any(|t| matches!(t, Tok::Function(f) if f.eq_ignore_ascii_case("attr"))));
                        }
                        let (anc, anc_n) = selectors::ancestor_hashes(sel);
                        let reval = selectors::needs_revalidation(sel);
                        {
                            let (a, b, c) = selectors::structural(sel);
                            self.struct_sibling |= a;
                            self.struct_deep |= b;
                            self.struct_has |= c;
                            if c {
                                selectors::collect_has(sel, &mut self.has_args);
                            }
                        }
                        if !self.has_cq && sr.decls.iter().any(|d| d.value.iter().any(|t| matches!(t, Tok::Dimension(_, u) if u.starts_with("cq")))) {
                            self.has_cq = true;
                        }
                        self.rules.push(IndexedRule { sel: sel.clone(), decls: sr.decls.clone(), spec: sel.spec, order: idx, origin, anc, anc_n, reval, scope: selectors::inval_scope(sel), cont: cont.cloned() });
                    }
                }
                Rule::Media(q, inner) => {
                    if media_matches(q, env) {
                        self.add_rules_in(inner, origin, env, cont);
                    }
                }
                Rule::Supports(ok, inner) => {
                    if *ok {
                        self.add_rules_in(inner, origin, env, cont);
                    }
                }
                Rule::Container(c, inner) => {
                    self.has_container = true;
                    let mut all: Vec<Rc<ContainerCond>> = cont.map(|v| (**v).clone()).unwrap_or_default();
                    all.push(c.clone());
                    let all = Rc::new(all);
                    self.add_rules_in(inner, origin, env, Some(&all));
                }
                Rule::Import(..) => {}
                Rule::Keyframes(k) => {
                    self.keyframes.insert(k.name.clone(), k.clone());
                }
                Rule::FontFace(f) => {
                    if fonts::register(f).is_some() {
                        self.font_faces += 1;
                    }
                }
            }
        }
    }

    /// Candidate rules for an element (still need a full selector match).
    pub fn candidates(&self, el: &crate::dom::Element, out: &mut Vec<u32>) {
        out.clear();
        if !el.id.is_empty() {
            if let Some(v) = self.by_id.get(&el.id) {
                out.extend_from_slice(v);
            }
        }
        for c in &el.classes {
            if let Some(v) = self.by_class.get(c) {
                out.extend_from_slice(v);
            }
        }
        if let Some(v) = self.by_tag.get(&el.name) {
            out.extend_from_slice(v);
        }
        // a rule is in one bucket unless an :is() gave it several keys: only then can it
        // come twice (order does not matter: declarations are sorted by cascade key later)
        if out.iter().filter(|&&r| self.multi.get(r as usize).copied().unwrap_or(false)).nth(1).is_some() {
            out.sort_unstable();
            out.dedup();
        }
        out.extend_from_slice(&self.universal);
    }
}

/// INDEXDIAG (temporary): how rules are bucketed - which buckets make candidate lists long.
impl RuleIndex {
    pub fn diag(&self) -> String {
        use core::fmt::Write;
        fn top(m: &FastMap<String, Vec<u32>>, n: usize) -> String {
            let mut v: Vec<(&String, usize)> = m.iter().map(|(k, l)| (k, l.len())).collect();
            v.sort_by(|a, b| b.1.cmp(&a.1));
            let mut s = String::new();
            for (k, l) in v.iter().take(n) {
                let _ = write!(s, " {}={}", k, l);
            }
            s
        }
        let multi = self.multi.iter().filter(|&&m| m).count();
        let mut s = alloc::format!(
            "{} rules: universal {}, multi-key {}, ids {} buckets, classes {} buckets, tags {} buckets | top classes:{} | top tags:{} | universal samples:",
            self.rules.len(),
            self.universal.len(),
            multi,
            self.by_id.len(),
            self.by_class.len(),
            self.by_tag.len(),
            top(&self.by_class, 8),
            top(&self.by_tag, 5)
        );
        // skip the UA sheet: sample author rules from the end
        let mut shown = 0;
        for &i in self.universal.iter().rev() {
            if let Some(r) = self.rules.get(i as usize) {
                if r.origin == Origin::Ua {
                    continue;
                }
                let _ = write!(s, " [{}]", sel_text(&r.sel));
                shown += 1;
                if shown >= 15 {
                    break;
                }
            }
        }
        s
    }
}

/// Selector as (approximate) CSS text, for diagnostics.
pub fn sel_text(sel: &selectors::Selector) -> String {
    use core::fmt::Write;
    let mut s = String::new();
    for (i, c) in sel.parts.iter().enumerate() {
        if i > 0 {
            s.push_str(match sel.combs.get(i - 1) {
                Some(selectors::Comb::Child) => " > ",
                Some(selectors::Comb::Next) => " + ",
                Some(selectors::Comb::Subsequent) => " ~ ",
                _ => " ",
            });
        }
        if let Some(t) = &c.tag {
            s.push_str(t);
        } else if c.id.is_none() && c.classes.is_empty() && c.attrs.is_empty() && c.pseudos.is_empty() {
            s.push('*');
        }
        if let Some(id) = &c.id {
            let _ = write!(s, "#{}", id);
        }
        for cl in &c.classes {
            let _ = write!(s, ".{}", cl);
        }
        for a in &c.attrs {
            let _ = write!(s, "[{}{:?}{}]", a.name, a.op, a.value);
        }
        for p in &c.pseudos {
            let d = alloc::format!("{:?}", p);
            let d: String = d.chars().take(60).collect();
            let _ = write!(s, ":{}", d);
        }
    }
    if let Some(pe) = sel.pseudo_el {
        let _ = write!(s, "::{:?}", pe);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sheet_parse() {
        let s = parse_stylesheet("a{color:red} @media (max-width: 600px){ p { margin: 0 } } .x, #y > b { color: blue !important; --v: 1px 2px } @import url(a.css) screen;");
        assert_eq!(s.rules.len(), 4);
        match &s.rules[2] {
            Rule::Style(r) => {
                assert_eq!(r.selectors.len(), 2);
                assert!(r.decls[0].important);
                assert_eq!(r.decls[1].name, "--v");
            }
            _ => panic!(),
        }
    }

    #[test]
    fn media() {
        let env = MediaEnv { width: 1200.0, height: 800.0, dark: false };
        let q = |s: &str| media_matches(&tokenizer::tokenize(s), &env);
        assert!(q("screen and (min-width: 768px)"));
        assert!(!q("(max-width: 767px)"));
        assert!(!q("print"));
        assert!(q("not print"));
        assert!(q("(width >= 1000px)"));
        assert!(q("(400px <= width <= 1300px)"));
        assert!(!q("(prefers-color-scheme: dark)"));
        assert!(q("print, (min-width: 100px)"));
        assert!(q("only screen and (min-width:40em)"));
    }

    #[test]
    fn nested_rules_ignored() {
        let s = parse_stylesheet(".a { color: red; &:hover { color: blue } margin: 0 }");
        match &s.rules[0] {
            Rule::Style(r) => {
                assert_eq!(r.decls.len(), 2);
            }
            _ => panic!(),
        }
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum RuleKey {
    Id(String),
    Class(String),
    Tag(String),
}

/// Index keys for a subject compound. Returns false when the compound can match
/// elements that no single id/class/tag key covers (→ universal bucket).
fn subject_keys(c: &selectors::Compound, out: &mut Vec<RuleKey>, depth: u8) -> bool {
    if let Some(id) = &c.id {
        out.push(RuleKey::Id(id.clone()));
        return true;
    }
    if let Some(cl) = c.classes.first() {
        out.push(RuleKey::Class(cl.clone()));
        return true;
    }
    if let Some(t) = &c.tag {
        if t != "*" {
            out.push(RuleKey::Tag(t.clone()));
            return true;
        }
    }
    if depth > 4 {
        return false;
    }
    for ps in &c.pseudos {
        if let selectors::Pseudo::Is(l) | selectors::Pseudo::Where(l) = ps {
            if l.is_empty() {
                continue;
            }
            let n0 = out.len();
            if l.iter().all(|alt| !alt.parts.is_empty() && subject_keys(alt.subject(), out, depth + 1)) {
                return true;
            }
            out.truncate(n0);
        }
    }
    false
}

/// Attributes that neither layout nor presentational hints read: a change to one only
/// matters when some selector tests it.
pub fn attr_style_neutral(name: &str) -> bool {
    name.starts_with("data-")
        || name.starts_with("aria-")
        || name.starts_with("on")
        || matches!(
            name,
            "class" | "id" | "title" | "role" | "tabindex" | "rel" | "target" | "href" | "name" | "for" | "itemprop" | "itemscope" | "itemtype" | "translate" | "spellcheck" | "autocomplete" | "draggable" | "download" | "referrerpolicy" | "crossorigin"
        )
}

impl RuleIndex {
    /// Why a logged attribute change can change styles, or None when no selector tests it
    /// (then the previous styles and layout stay valid).
    pub fn attr_change_matters(&self, name: &str, old: Option<&str>, new: Option<&str>) -> Option<String> {
        if self.mentions.contains("*") {
            return Some(String::from("a selector with :target / deep nesting"));
        }
        let name_lc = name.to_ascii_lowercase();
        if self.mentions.contains(&alloc::format!("[{}", name_lc)) {
            return Some(alloc::format!("selectors test [{}]", name_lc));
        }
        if let Some(list) = self.attr_sels.get(&name_lc) {
            for a in list {
                if selectors::attr_value_ok(a, old) != selectors::attr_value_ok(a, new) {
                    return Some(alloc::format!("selector [{} {:?} '{}'] flips", name_lc, a.op, a.value));
                }
            }
        }
        match name_lc.as_str() {
            "class" => {
                let o: Vec<&str> = old.unwrap_or("").split_ascii_whitespace().collect();
                let n: Vec<&str> = new.unwrap_or("").split_ascii_whitespace().collect();
                for c in o.iter().filter(|c| !n.contains(c)).chain(n.iter().filter(|c| !o.contains(c))) {
                    if self.mentions.contains(&alloc::format!(".{}", c)) {
                        return Some(alloc::format!("selectors test .{}", c));
                    }
                }
                None
            }
            "id" => {
                for v in [old, new].iter().flatten() {
                    if !v.is_empty() && self.mentions.contains(&alloc::format!("#{}", v)) {
                        return Some(alloc::format!("selectors test #{}", v));
                    }
                }
                None
            }
            n if attr_style_neutral(n) => {
                if self.content_attr && !n.starts_with("on") {
                    Some(alloc::format!("[{}] may feed content: attr()", n))
                } else {
                    None
                }
            }
            n => Some(alloc::format!("[{}] affects layout / hints", n)),
        }
    }
}

#[cfg(test)]
mod diag_tests {
    use super::*;

    #[test]
    fn index_diag_lists_universal() {
        let env = MediaEnv { width: 1200.0, height: 800.0, dark: false };
        let mut idx = RuleIndex::default();
        let css = ".a.svelte-x { color: red } :where(.svelte-x) { margin: 0 } [data-testid=b] { color: blue } :root { --a: 1 } p:not(.x) { color: red } :is(h1, h2).svelte-y { color: red } *, :after { box-sizing: border-box }";
        idx.add_sheet(&parse_stylesheet(css), Origin::Author, &env);
        let d = idx.diag();
        std::println!("{}", d);
        assert!(d.contains("universal 4"), "{}", d);
    }
}

#[cfg(test)]
mod media_neg_tests {
    use super::*;

    #[test]
    fn negative_media_lengths_never_match() {
        let env = MediaEnv { width: 1280.0, height: 800.0, dark: false };
        assert!(!media_attr_matches("(min-width:-1)", &env));
        assert!(!media_attr_matches("(max-width:-1)", &env));
        assert!(media_attr_matches("(min-width:1025px)", &env));
    }
}

/// The parser before web-render S6 (character tokenizer, value tokens copied): `parse_stylesheet` must give the same
/// rules.
#[cfg(test)]
mod parse_reference {
    use super::*;

    struct Q<'a> {
        t: &'a [Tok],
        i: usize,
    }

    impl<'a> Q<'a> {
        fn peek(&self) -> Option<&'a Tok> {
            self.t.get(self.i)
        }
        fn skip_ws(&mut self) {
            while matches!(self.peek(), Some(Tok::Ws) | Some(Tok::Cdo) | Some(Tok::Cdc)) {
                self.i += 1;
            }
        }
        fn block(&mut self) -> &'a [Tok] {
            let mut p = P { t: self.t, i: self.i };
            let r = p.block();
            self.i = p.i;
            r
        }
        fn prelude(&mut self) -> &'a [Tok] {
            let mut p = P { t: self.t, i: self.i };
            let r = p.prelude();
            self.i = p.i;
            r
        }
    }

    fn rules(t: &[Tok], out: &mut Vec<Rule>, depth: u32) {
        let mut p = Q { t, i: 0 };
        loop {
            p.skip_ws();
            let Some(tok) = p.peek() else { break };
            match tok {
                Tok::AtKeyword(kw) => {
                    let kw = kw.clone();
                    p.i += 1;
                    let prelude = trim_ws(p.prelude());
                    let has_block = matches!(p.peek(), Some(Tok::LBrace));
                    let body = if has_block {
                        Some(p.block())
                    } else {
                        p.i += 1;
                        None
                    };
                    match (kw.as_str(), body) {
                        ("media", Some(b)) if depth < 8 => {
                            let mut inner = Vec::new();
                            rules(b, &mut inner, depth + 1);
                            out.push(Rule::Media(prelude.to_vec(), inner));
                        }
                        ("supports", Some(b)) if depth < 8 => {
                            let mut inner = Vec::new();
                            rules(b, &mut inner, depth + 1);
                            out.push(Rule::Supports(supports_ok(prelude), inner));
                        }
                        ("container", Some(b)) if depth < 8 => {
                            let mut inner = Vec::new();
                            rules(b, &mut inner, depth + 1);
                            match ContainerCond::parse(prelude) {
                                Some(c) => out.push(Rule::Container(Rc::new(c), inner)),
                                None => out.push(Rule::Supports(true, inner)),
                            }
                        }
                        ("layer" | "document" | "-moz-document" | "scope" | "starting-style", Some(b)) if depth < 8 => {
                            if kw == "starting-style" {
                                continue;
                            }
                            let mut inner = Vec::new();
                            rules(b, &mut inner, depth + 1);
                            out.push(Rule::Supports(true, inner));
                        }
                        ("property", Some(b)) => {
                            if let [Tok::Ident(name)] = prelude {
                                if name.starts_with("--") {
                                    if let Some(d) = parse_decls(b).into_iter().find(|d| d.name == "initial-value") {
                                        if let Some(sels) = selectors::parse_list(&tokenize_cached("html"), false) {
                                            out.push(Rule::Style(StyleRule { selectors: sels, decls: Rc::new(alloc::vec![Decl { name: name.clone(), value: d.value, important: false }]) }));
                                        }
                                    }
                                }
                            }
                        }
                        ("font-face", Some(b)) => {
                            if let Some(f) = fonts::parse_face(&parse_decls(b)) {
                                out.push(Rule::FontFace(Rc::new(f)));
                            }
                        }
                        ("keyframes" | "-webkit-keyframes" | "-moz-keyframes", Some(b)) => {
                            let name = match prelude {
                                [Tok::Ident(n)] => Some(n.clone()),
                                [Tok::Str(n)] => Some(n.clone()),
                                _ => None,
                            };
                            if let Some(name) = name {
                                let mut q = Q { t: b, i: 0 };
                                let mut blocks = Vec::new();
                                loop {
                                    q.skip_ws();
                                    if q.peek().is_none() {
                                        break;
                                    }
                                    let sel = trim_ws(q.prelude());
                                    if !matches!(q.peek(), Some(Tok::LBrace)) {
                                        q.i += 1;
                                        continue;
                                    }
                                    let body = q.block();
                                    let offs = crate::anim::keyframe_offsets(sel);
                                    if !offs.is_empty() {
                                        blocks.push((offs, parse_decls(body)));
                                    }
                                }
                                out.push(Rule::Keyframes(Rc::new(crate::anim::Keyframes::new(name, blocks))));
                            }
                        }
                        ("import", None) => {
                            let mut url = None;
                            let mut rest = 0;
                            for (k, tt) in prelude.iter().enumerate() {
                                match tt {
                                    Tok::Url(u) | Tok::Str(u) => {
                                        url = Some(u.clone());
                                        rest = k + 1;
                                        break;
                                    }
                                    Tok::Function(f) if f == "url" => {
                                        if let Some(Tok::Str(u)) = prelude.get(k + 1) {
                                            url = Some(u.clone());
                                            rest = k + 3;
                                        }
                                        break;
                                    }
                                    _ => {}
                                }
                            }
                            if let Some(u) = url {
                                let media: Vec<Tok> = trim_ws(&prelude[rest.min(prelude.len())..]).iter().filter(|t| !matches!(t, Tok::Function(f) if f == "layer" || f == "supports")).cloned().collect();
                                out.push(Rule::Import(u, media));
                            }
                        }
                        _ => {}
                    }
                }
                Tok::RBrace | Tok::Semicolon => {
                    p.i += 1;
                }
                _ => {
                    let prelude = trim_ws(p.prelude());
                    if !matches!(p.peek(), Some(Tok::LBrace)) {
                        p.i += 1;
                        continue;
                    }
                    let body = p.block();
                    if let Some(sels) = selectors::parse_list(prelude, false) {
                        let decls = parse_decls(body);
                        if !decls.is_empty() {
                            out.push(Rule::Style(StyleRule { selectors: sels, decls: Rc::new(decls) }));
                        }
                    }
                }
            }
        }
    }

    pub fn parse_stylesheet_ref(src: &str) -> Stylesheet {
        let toks = tokenizer::reference::tokenize_chars(src);
        let mut out = Vec::new();
        rules(&toks, &mut out, 0);
        Stylesheet { rules: out }
    }

    fn same(src: &str) {
        let (a, b) = (parse_stylesheet(src), parse_stylesheet_ref(src));
        let (x, y) = (alloc::format!("{:?}", a.rules), alloc::format!("{:?}", b.rules));
        if x != y {
            let k = x.bytes().zip(y.bytes()).position(|(p, q)| p != q).unwrap_or(0);
            panic!("parse differs for {:?} near {:?} vs {:?}", &src[..src.len().min(80)], &x[k.saturating_sub(40)..(k + 60).min(x.len())], &y[k.saturating_sub(40)..(k + 60).min(y.len())]);
        }
    }

    #[test]
    fn taking_parse_gives_the_old_rules() {
        for src in [
            "a{color:red}b{}c{margin:0 auto !important;--X:{a};x:1}@media (max-width:600px){a{color:blue}@media print{b{c:d}}}",
            "@supports (display:grid) and (not (display:inline-grid)){.g{display:grid}}@font-face{font-family:X;src:url(a.woff2) format('woff2')}",
            "@keyframes spin{from{transform:rotate(0)}50%{opacity:.5 !important}to{transform:rotate(360deg)}}@-webkit-keyframes 'q'{0%,100%{x:y}}",
            "@import url(a.css) screen;@import 'b.css' layer(x) supports(display:grid) print;@property --w{syntax:'*';initial-value:3px;inherits:false}",
            "a { b : c ! important ; d:e!important;f:g !imp; :x; y; z:; }; ;; }} {{ a{b:c}", "@layer a{x{y:z}}@container (min-width:1px){q{r:s}}@starting-style{a{b:c}}",
            "*{} :root{--a: 1px 2px; --b:{c:d}} a:hover>b~c+d[e=f i]::before{content:'\\201C'}",
        ] {
            same(src);
        }
    }

    /// `CSS_FILES=a.css:b.css cargo test --release --features render parse_on_files -- --ignored`: the same rules
    /// as the old parser on real sheets.
    #[test]
    #[ignore]
    fn parse_on_files() {
        let list = std::env::var("CSS_FILES").unwrap_or_default();
        let mut n = 0;
        for f in list.split(':').filter(|f| !f.is_empty()) {
            let Ok(raw) = std::fs::read(f) else { continue };
            same(&String::from_utf8_lossy(&raw));
            n += 1;
        }
        std::println!("{} sheets: the same rules", n);
    }

    #[test]
    fn taking_parse_fuzz() {
        let pieces = ["a", "b", "{", "}", ";", ":", " ", "!important", "!", "@media ", "@keyframes k", "@supports ", "@font-face", "@import ", "url(x)", "'s'", "(", ")", "[", "]", ",", "--v", "0%", "50%", "to", "from", "1px", "#x", ".c", ">", "\\n", "/*c*/", "@property --p", "initial-value"];
        let mut seed = 0xBEEF_1234u32;
        for _ in 0..10_000 {
            let mut s = String::new();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = 1 + (seed >> 24) as usize % 40;
            for _ in 0..n {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push_str(pieces[(seed >> 16) as usize % pieces.len()]);
            }
            same(&s);
        }
    }
}
