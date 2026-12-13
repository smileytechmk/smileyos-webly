use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use smiley_web::paint::{host,Weight};
use spin::Once;
static SUBMIT:Once<fn()->&'static str> = Once::new();
pub fn set_submit_label(f:fn()->&'static str){SUBMIT.call_once(||f);}
fn submit_label()->&'static str {SUBMIT.get().map_or("Submit",|f|f())}
use crate::address::{self as url, Url};

pub const BODY_PX: usize = 15;
const HEADING_PX: [usize; 6] = [28, 23, 19, 17, 15, 14];
const LIST_INDENT: usize = 26;
const QUOTE_INDENT: usize = 20;
const CELL_GAP: usize = 22;
const MAX_LINES: usize = 30_000;
const MAX_FRAMES: usize = 512;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Ink {
    Text,
    Dim,
    Link,
    Heading,
    Code,
}

#[derive(Clone, Debug)]
pub struct Run {
    pub x: usize,
    pub w: usize,
    pub text: String,
    pub px: usize,
    pub bold: bool,
    pub ink: Ink,
    pub link: u32,
    pub field: u32,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FieldKind {
    Text,
    Password,
    Hidden,
    Submit,
    Check,
    Radio,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub form: u32,
    pub kind: FieldKind,
    pub name: String,
    pub value: String,
    pub label: String,
    pub checked: bool,
}

#[derive(Clone, Debug)]
pub struct Form {
    pub action: String,
    pub post: bool,
}

pub struct Submission {
    pub url: String,
    pub post_body: Option<String>,
}

pub fn form_encode(s: &str, out: &mut String) {
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'*' => out.push(b as char),
            b' ' => out.push('+'),
            _ => {
                const HEX: &[u8; 16] = b"0123456789ABCDEF";
                out.push('%');
                out.push(HEX[(b >> 4) as usize] as char);
                out.push(HEX[(b & 15) as usize] as char);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Deco {
    None,
    Hr,
    Bullet(usize),
    Image(u32),
}

#[derive(Clone, Debug)]
pub struct PageImage {
    pub url: String,
    pub w: usize,
    pub h: usize,
    pub alt: String,
}

const READER_HIDE_CLASSES: &[&str] = &[
    "navbox", "vertical-navbox", "reflist", "references", "mw-references-wrap", "metadata", "ambox", "hatnote",
    "noprint", "sistersitebox", "mw-editsection", "reference", "mw-cite-backlink", "portalbox", "toc", "navbar",
    "shortdescription", "mw-empty-elt", "stub", "authority-control", "catlinks", "mbox-small", "side-box",
];
const READER_MAX_IMAGES: usize = 40;
const READER_MAX_IMG_H: usize = 420;

#[derive(Clone, Debug)]
pub struct Line {
    pub y: usize,
    pub h: usize,
    pub runs: Vec<Run>,
    pub deco: Deco,
    pub quote_x: Option<usize>,
}

pub struct Page {
    pub lines: Vec<Line>,
    pub height: usize,
    pub links: Vec<String>,
    pub title: String,
    pub refresh: Option<(u32, String)>,
    pub width: usize,
    pub stats_runs: usize,
    pub forms: Vec<Form>,
    pub fields: Vec<Field>,
    pub images: Vec<PageImage>,
}

impl Page {
    pub fn link(&self, id: u32) -> Option<&str> {
        if id == 0 {
            return None;
        }
        self.links.get(id as usize - 1).map(|s| s.as_str())
    }

    pub fn submission(&self, idx: usize) -> Option<Submission> {
        let f = self.fields.get(idx)?;
        if f.form == 0 {
            return None;
        }
        let form = self.forms.get(f.form as usize - 1)?;
        let chosen = if f.kind == FieldKind::Submit {
            Some(idx)
        } else {
            self.fields.iter().position(|x| x.form == f.form && x.kind == FieldKind::Submit)
        };
        let mut q = String::new();
        for (i, x) in self.fields.iter().enumerate() {
            if x.form != f.form || x.name.is_empty() {
                continue;
            }
            let include = match x.kind {
                FieldKind::Text | FieldKind::Password | FieldKind::Hidden => true,
                FieldKind::Check | FieldKind::Radio => x.checked,
                FieldKind::Submit => chosen == Some(i),
            };
            if !include {
                continue;
            }
            if !q.is_empty() {
                q.push('&');
            }
            form_encode(&x.name, &mut q);
            q.push('=');
            form_encode(&x.value, &mut q);
        }
        if form.post {
            return Some(Submission { url: form.action.clone(), post_body: Some(q) });
        }
        let mut url = String::from(form.action.split('#').next().unwrap_or(""));
        if let Some(p) = url.find('?') {
            url.truncate(p);
        }
        url.push('?');
        url.push_str(&q);
        Some(Submission { url, post_body: None })
    }
}

fn norm_char(c: char, out: &mut String) {
    match c {
        '\u{00A0}' | '\u{2002}' | '\u{2003}' | '\u{2009}' | '\u{202F}' => out.push(' '),
        '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{2032}' | '\u{00B4}' => out.push('\''),
        '\u{201C}' | '\u{201D}' | '\u{201E}' | '\u{00AB}' | '\u{00BB}' | '\u{2033}' => out.push('"'),
        '\u{2010}' | '\u{2011}' | '\u{2012}' | '\u{2013}' | '\u{2014}' | '\u{2015}' | '\u{2212}' => out.push('-'),
        '\u{2026}' => out.push_str("..."),
        '\u{2022}' | '\u{00B7}' | '\u{2027}' | '\u{25CF}' => out.push('*'),
        '\u{2190}' => out.push_str("<-"),
        '\u{2192}' => out.push_str("->"),
        '\u{00A9}' => out.push_str("(c)"),
        '\u{00AE}' => out.push_str("(R)"),
        '\u{2122}' => out.push_str("TM"),
        '\u{00D7}' => out.push('x'),
        '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{200E}' | '\u{200F}' | '\u{FEFF}' | '\u{00AD}' => {}
        c => out.push(c),
    }
}

fn named_entity(name: &str) -> Option<&'static str> {
    Some(match name {
        "amp" => "&",
        "lt" => "<",
        "gt" => ">",
        "quot" => "\"",
        "apos" => "'",
        "nbsp" | "ensp" | "emsp" | "thinsp" => " ",
        "copy" => "(c)",
        "reg" => "(R)",
        "trade" => "TM",
        "mdash" | "ndash" | "minus" => "-",
        "hellip" => "...",
        "lsquo" | "rsquo" | "sbquo" | "prime" => "'",
        "ldquo" | "rdquo" | "bdquo" | "laquo" | "raquo" => "\"",
        "middot" | "bull" => "*",
        "times" => "x",
        "divide" => "/",
        "larr" => "<-",
        "rarr" => "->",
        "uarr" => "^",
        "darr" => "v",
        "euro" => "EUR",
        "pound" => "GBP",
        "cent" => "c",
        "deg" => " deg",
        "shy" | "zwj" | "zwnj" | "lrm" | "rlm" => "",
        _ => return None,
    })
}

pub fn decode_entities(s: &str, out: &mut String) {
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        for c in rest[..amp].chars() {
            norm_char(c, out);
        }
        let after = &rest[amp + 1..];
        let end = after.find(|c: char| c == ';' || c.is_whitespace() || c == '&' || c == '<').unwrap_or(after.len());
        let body = &after[..end];
        let has_semi = after[end..].starts_with(';');
        let mut consumed = 0usize;
        if let Some(num) = body.strip_prefix('#') {
            let v = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
                u32::from_str_radix(hex, 16).ok()
            } else {
                num.parse::<u32>().ok()
            };
            if let Some(ch) = v.and_then(char::from_u32) {
                norm_char(ch, out);
                consumed = end + if has_semi { 1 } else { 0 };
            }
        } else if body.len() <= 10 {
            if let Some(rep) = named_entity(body) {
                if has_semi || matches!(body, "amp" | "lt" | "gt" | "quot" | "nbsp") {
                    out.push_str(rep);
                    consumed = end + if has_semi { 1 } else { 0 };
                }
            }
        }
        if consumed == 0 {
            out.push('&');
            rest = after;
        } else {
            rest = &after[consumed..];
        }
    }
    for c in rest.chars() {
        norm_char(c, out);
    }
}

fn cp1252(b: u8) -> char {
    match b {
        0x80 => '\u{20AC}',
        0x85 => '\u{2026}',
        0x91 | 0x92 => '\'',
        0x93 | 0x94 => '"',
        0x95 => '*',
        0x96 | 0x97 => '-',
        0x99 => '\u{2122}',
        b if b < 0x80 || b >= 0xA0 => b as char,
        _ => '?',
    }
}

pub fn decode_body(bytes: &[u8], content_type: &str) -> String {
    let head_len = bytes.len().min(2048);
    let mut probe = String::from(content_type);
    probe.push_str(&String::from_utf8_lossy(&bytes[..head_len]));
    let probe = probe.to_ascii_lowercase();
    let latin = probe.contains("charset=iso-8859") || probe.contains("charset=windows-125") || probe.contains("charset=\"iso-8859")
        || probe.contains("charset=latin");
    if !latin {
        if let Ok(s) = core::str::from_utf8(bytes) {
            return String::from(s);
        }
        if probe.contains("utf-8") {
            return String::from(String::from_utf8_lossy(bytes));
        }
    }
    bytes.iter().map(|&b| cp1252(b)).collect()
}

trait Sink {
    fn text(&mut self, raw: &str);
    fn start(&mut self, name: &str, attrs: &[(String, String)], self_close: bool);
    fn end(&mut self, name: &str);
}

fn read_name(b: &[u8], mut i: usize) -> (String, usize) {
    let start = i;
    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'-' || b[i] == b':' || b[i] == b'_') {
        i += 1;
    }
    let mut s = String::with_capacity(i - start);
    for &c in &b[start..i] {
        s.push(c.to_ascii_lowercase() as char);
    }
    (s, i)
}

fn find_byte(b: &[u8], from: usize, c: u8) -> Option<usize> {
    b[from.min(b.len())..].iter().position(|&x| x == c).map(|p| p + from)
}

fn find_str(src: &str, from: usize, pat: &str) -> Option<usize> {
    src.get(from..).and_then(|s| s.find(pat)).map(|p| p + from)
}

fn find_close_ci(b: &[u8], from: usize, name: &str) -> Option<usize> {
    let nb = name.as_bytes();
    let mut i = from;
    while i + 2 + nb.len() <= b.len() {
        if b[i] == b'<' && b[i + 1] == b'/' {
            let cand = &b[i + 2..i + 2 + nb.len()];
            if cand.iter().zip(nb.iter()).all(|(a, c)| a.to_ascii_lowercase() == *c) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn read_tag(src: &str, start: usize) -> (String, Vec<(String, String)>, bool, usize) {
    let b = src.as_bytes();
    let (name, mut i) = read_name(b, start);
    let mut attrs: Vec<(String, String)> = Vec::new();
    let mut self_close = false;
    let n = b.len();
    loop {
        while i < n && b[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= n {
            return (name, attrs, self_close, n);
        }
        if b[i] == b'>' {
            return (name, attrs, self_close, i + 1);
        }
        if b[i] == b'/' {
            if i + 1 < n && b[i + 1] == b'>' {
                self_close = true;
                return (name, attrs, self_close, i + 2);
            }
            i += 1;
            continue;
        }
        let an_start = i;
        while i < n && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'>' && b[i] != b'/' {
            i += 1;
        }
        if i == an_start {
            i += 1;
            continue;
        }
        let aname = src[an_start..i].to_ascii_lowercase();
        while i < n && b[i].is_ascii_whitespace() {
            i += 1;
        }
        let mut value = String::new();
        if i < n && b[i] == b'=' {
            i += 1;
            while i < n && b[i].is_ascii_whitespace() {
                i += 1;
            }
            if i < n && (b[i] == b'"' || b[i] == b'\'') {
                let q = b[i];
                let vs = i + 1;
                let ve = find_byte(b, vs, q).unwrap_or(n);
                decode_entities(&src[vs..ve], &mut value);
                i = (ve + 1).min(n);
            } else {
                let vs = i;
                while i < n && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                    i += 1;
                }
                decode_entities(&src[vs..i], &mut value);
            }
        }
        if attrs.len() < 32 {
            attrs.push((aname, value));
        }
    }
}

fn tokenize<S: Sink>(src: &str, sink: &mut S) {
    let b = src.as_bytes();
    let n = b.len();
    let mut i = 0usize;
    let mut text_start = 0usize;
    while i < n {
        if b[i] == b'<' && i + 1 < n {
            let c = b[i + 1];
            if c == b'!' || c == b'?' || c == b'/' || c.is_ascii_alphabetic() {
                if text_start < i {
                    sink.text(&src[text_start..i]);
                }
                if src[i..].starts_with("<!--") {
                    i = find_str(src, i + 4, "-->").map(|p| p + 3).unwrap_or(n);
                } else if c == b'!' || c == b'?' {
                    i = find_byte(b, i, b'>').map(|p| p + 1).unwrap_or(n);
                } else if c == b'/' {
                    let (name, j) = read_name(b, i + 2);
                    i = find_byte(b, j, b'>').map(|p| p + 1).unwrap_or(n);
                    if !name.is_empty() {
                        sink.end(&name);
                    }
                } else {
                    let (name, attrs, self_close, j) = read_tag(src, i + 1);
                    i = j;
                    sink.start(&name, &attrs, self_close);
                    if !self_close && matches!(name.as_str(), "script" | "style" | "title" | "textarea" | "noembed" | "xmp") {
                        let end = find_close_ci(b, i, &name).unwrap_or(n);
                        if matches!(name.as_str(), "title" | "textarea") && end > i {
                            sink.text(&src[i..end]);
                        }
                        i = end;
                    }
                }
                text_start = i;
                continue;
            }
        }
        i += 1;
    }
    if text_start < n {
        sink.text(&src[text_start..]);
    }
}

const FX_HID: u16 = 1;
const FX_BOLD: u16 = 2;
const FX_CODE: u16 = 4;
const FX_SMALL: u16 = 8;
const FX_PRE: u16 = 16;
const FX_LINK: u16 = 32;
const FX_QUOTE: u16 = 64;
const FX_LIST: u16 = 128;
const FX_HEAD: u16 = 256;
const FX_TITLE: u16 = 512;
const FX_FORM: u16 = 1024;
const FX_WIDGET: u16 = 2048;
const FX_SELECT: u16 = 4096;
const TEXT_BOX_W: usize = 260;

struct SelectState {
    form: u32,
    name: String,
    chosen: Option<String>,
    first: Option<String>,
    in_option: bool,
    opt_value: Option<String>,
    opt_selected: bool,
    opt_text: String,
}

struct Frame {
    name: String,
    fx: u16,
}

fn is_void(name: &str) -> bool {
    matches!(
        name,
        "br" | "hr" | "img" | "input" | "meta" | "link" | "base" | "wbr" | "area" | "col" | "embed" | "source" | "track" | "param" | "keygen"
    )
}

fn is_hidden_tag(name: &str) -> bool {
    matches!(
        name,
        "head" | "script" | "style" | "template" | "svg" | "math" | "select" | "iframe" | "canvas" | "object" | "audio" | "video" | "map"
            | "datalist" | "noembed"
    )
}

fn is_plain_block(name: &str) -> bool {
    matches!(
        name,
        "div" | "section" | "article" | "header" | "footer" | "nav" | "main" | "aside" | "form" | "figure" | "figcaption" | "address"
            | "details" | "summary" | "fieldset" | "center" | "dl" | "dt" | "dd" | "caption" | "legend" | "hgroup" | "body" | "html"
            | "tbody" | "thead" | "tfoot" | "noscript" | "search" | "label"
    )
}

fn attr<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
}

struct Engine {
    base: Url,
    width: usize,
    lines: Vec<Line>,
    y: usize,
    cur: Vec<Run>,
    cur_x: usize,
    line_px: usize,
    pending_space: bool,
    margin: usize,
    deco_next: Deco,
    marker: Option<String>,
    stack: Vec<Frame>,
    hidden: usize,
    bold: usize,
    code: usize,
    small: usize,
    pre: usize,
    quote: usize,
    headings: Vec<u8>,
    lists: Vec<(bool, u32)>,
    link_stack: Vec<u32>,
    links: Vec<String>,
    title: String,
    in_title: bool,
    refresh: Option<(u32, String)>,
    cells: usize,
    runs_total: usize,
    forms: Vec<Form>,
    fields: Vec<Field>,
    cur_form: u32,
    collect: Option<(usize, String)>,
    select: Option<SelectState>,
    reader: bool,
    images: Vec<PageImage>,
}

impl Engine {
    fn new(base: Url, width: usize) -> Engine {
        Engine {
            base,
            width: width.max(120),
            lines: Vec::new(),
            y: 0,
            cur: Vec::new(),
            cur_x: 0,
            line_px: 0,
            pending_space: false,
            margin: 0,
            deco_next: Deco::None,
            marker: None,
            stack: Vec::new(),
            hidden: 0,
            bold: 0,
            code: 0,
            small: 0,
            pre: 0,
            quote: 0,
            headings: Vec::new(),
            lists: Vec::new(),
            link_stack: Vec::new(),
            links: Vec::new(),
            title: String::new(),
            in_title: false,
            refresh: None,
            cells: 0,
            runs_total: 0,
            forms: Vec::new(),
            fields: Vec::new(),
            cur_form: 0,
            collect: None,
            select: None,
            reader: false,
            images: Vec::new(),
        }
    }

    fn reader_image(&mut self, attrs: &[(String, String)]) -> bool {
        let Some(src) = attr(attrs, "src") else { return false };
        let num = |k: &str| attr(attrs, k).and_then(|v| v.trim().trim_end_matches("px").parse::<usize>().ok()).unwrap_or(0);
        let (w, h) = (num("width"), num("height"));
        if w < 80 || h < 60 || self.images.len() >= READER_MAX_IMAGES {
            return w > 0 && h > 0;
        }
        let Ok(u) = url::resolve(&self.base, src.trim()) else { return false };
        let mut dw = w.min(self.width);
        let mut dh = h * dw / w;
        if dh > READER_MAX_IMG_H {
            dh = READER_MAX_IMG_H;
            dw = (w * dh / h).max(1);
        }
        self.flush_line(false);
        self.margin = self.margin.max(8);
        let alt = String::from(attr(attrs, "alt").unwrap_or("").trim());
        self.images.push(PageImage { url: u.to_string(), w: dw, h: dh, alt });
        let idx = self.images.len() as u32;
        if !self.lines.is_empty() {
            self.y += self.margin;
        }
        self.margin = 6;
        self.lines.push(Line { y: self.y, h: dh, runs: Vec::new(), deco: Deco::Image(idx), quote_x: None });
        self.y += dh;
        self.cur_x = self.indent();
        self.pending_space = false;
        true
    }

    fn indent(&self) -> usize {
        (self.lists.len() * LIST_INDENT + self.quote * QUOTE_INDENT).min(self.width / 2)
    }

    fn px(&self) -> usize {
        let base = match self.headings.last() {
            Some(&l) => HEADING_PX[(l as usize).saturating_sub(1).min(5)],
            None => BODY_PX,
        };
        if self.small > 0 { base.saturating_sub(2).max(11) } else { base }
    }

    fn weight(&self) -> Weight {
        if self.bold > 0 || !self.headings.is_empty() { Weight::Bold } else { Weight::Regular }
    }

    fn ink(&self) -> Ink {
        if self.link_stack.last().copied().unwrap_or(0) != 0 {
            Ink::Link
        } else if !self.headings.is_empty() {
            Ink::Heading
        } else if self.code > 0 || self.pre > 0 {
            Ink::Code
        } else {
            Ink::Text
        }
    }

    fn flush_line(&mut self, force: bool) {
        if self.cur.is_empty() && !force && self.deco_next == Deco::None {
            return;
        }
        if self.lines.len() >= MAX_LINES {
            self.cur.clear();
            return;
        }
        let px = if self.line_px == 0 { self.px() } else { self.line_px };
        if !self.lines.is_empty() {
            self.y += self.margin;
        }
        self.margin = 0;
        let h = match self.deco_next {
            Deco::Hr => 14,
            _ => px * 3 / 2 + 2,
        };
        let quote_x = if self.quote > 0 { Some(self.indent().saturating_sub(QUOTE_INDENT / 2 + 2)) } else { None };
        let runs = core::mem::take(&mut self.cur);
        self.runs_total += runs.len();
        self.lines.push(Line { y: self.y, h, runs, deco: self.deco_next, quote_x });
        self.deco_next = Deco::None;
        self.y += h;
        self.cur_x = self.indent();
        self.line_px = 0;
        self.pending_space = false;
    }

    fn block(&mut self, m: usize) {
        self.flush_line(false);
        self.margin = self.margin.max(m);
        self.pending_space = false;
        self.cur_x = self.indent();
    }

    fn emit_marker(&mut self, px: usize) {
        if let Some(m) = self.marker.take() {
            let ind = self.indent();
            if m == "*" {
                self.deco_next = Deco::Bullet(ind.saturating_sub(14));
            } else {
                let w = (host().measure_text_prop_w)(m.as_bytes(), px, Weight::Regular);
                self.cur.push(Run { x: ind.saturating_sub(w + 8), w, text: m, px, bold: false, ink: Ink::Dim, link: 0, field: 0 });
            }
        }
    }

    fn push_word(&mut self, word: &str, ink_override: Option<Ink>) {
        if word.is_empty() || self.hidden > 0 {
            return;
        }
        let px = self.px();
        let wt = self.weight();
        let bold = wt == Weight::Bold;
        let ink = ink_override.unwrap_or(self.ink());
        let link = self.link_stack.last().copied().unwrap_or(0);
        if self.cur.is_empty() {
            self.cur_x = self.cur_x.max(self.indent());
        }
        let ww = (host().measure_text_prop_w)(word.as_bytes(), px, wt);
        let mut space = if self.pending_space && !self.cur.is_empty() { (host().measure_text_prop_w)(b" ", px, wt) } else { 0 };
        if !self.cur.is_empty() && self.cur_x + space + ww > self.width {
            self.flush_line(false);
            space = 0;
        }
        if self.cur.is_empty() {
            self.emit_marker(px);
        }
        let avail = self.width.saturating_sub(self.cur_x);
        if ww > avail && self.cur.iter().all(|r| r.ink == Ink::Dim) {
            let mut rest = word;
            while !rest.is_empty() {
                let avail = self.width.saturating_sub(self.cur_x).max(40);
                let mut cut = (host().fit_prefix_px_w)(rest.as_bytes(), px, avail, wt);
                if cut == 0 {
                    cut = rest.chars().next().map(|c| c.len_utf8()).unwrap_or(rest.len());
                }
                let piece = &rest[..cut];
                let pw = (host().measure_text_prop_w)(piece.as_bytes(), px, wt);
                self.cur.push(Run { x: self.cur_x, w: pw, text: String::from(piece), px, bold, ink, link, field: 0 });
                self.cur_x += pw;
                self.line_px = self.line_px.max(px);
                rest = &rest[cut..];
                if !rest.is_empty() {
                    self.flush_line(false);
                }
            }
            return;
        }
        if let Some(last) = self.cur.last_mut() {
            if last.field == 0 && last.px == px && last.bold == bold && last.ink == ink && last.link == link && last.x + last.w == self.cur_x {
                if space > 0 {
                    last.text.push(' ');
                }
                last.text.push_str(word);
                last.w += space + ww;
                self.cur_x += space + ww;
                self.line_px = self.line_px.max(px);
                return;
            }
        }
        self.cur.push(Run { x: self.cur_x + space, w: ww, text: String::from(word), px, bold, ink, link, field: 0 });
        self.cur_x += space + ww;
        self.line_px = self.line_px.max(px);
    }

    fn add_field(&mut self, kind: FieldKind, name: &str, value: &str, label: &str, checked: bool) -> usize {
        self.fields.push(Field {
            form: self.cur_form,
            kind,
            name: String::from(name),
            value: String::from(value),
            label: String::from(label),
            checked,
        });
        self.fields.len() - 1
    }

    fn push_box(&mut self, w: usize, idx: usize) {
        if self.hidden > 0 || self.lines.len() >= MAX_LINES {
            return;
        }
        let px = self.px().min(BODY_PX);
        if self.cur.is_empty() {
            self.cur_x = self.cur_x.max(self.indent());
        }
        let w = w.min(self.width.saturating_sub(self.indent()).max(40));
        let mut space = if self.pending_space && !self.cur.is_empty() { 8 } else { 0 };
        if !self.cur.is_empty() && self.cur_x + space + w > self.width {
            self.flush_line(false);
            space = 0;
        }
        if self.cur.is_empty() {
            self.emit_marker(px);
        }
        self.cur.push(Run { x: self.cur_x + space, w, text: String::new(), px, bold: false, ink: Ink::Text, link: 0, field: idx as u32 + 1 });
        self.cur_x += space + w;
        self.line_px = self.line_px.max(px + 5);
        self.pending_space = true;
    }

    fn submit_box_w(&self, label: &str) -> usize {
        (host().measure_text_prop_w)(label.as_bytes(), BODY_PX, Weight::Bold) + 28
    }

    fn finish_option(&mut self) {
        if let Some(sel) = self.select.as_mut() {
            if sel.in_option {
                sel.in_option = false;
                let mut text = String::new();
                for w in sel.opt_text.split_whitespace() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(w);
                }
                let v = sel.opt_value.take().unwrap_or(text);
                if sel.first.is_none() {
                    sel.first = Some(v.clone());
                }
                if sel.opt_selected {
                    sel.chosen = Some(v);
                }
                sel.opt_text.clear();
            }
        }
    }

    fn finish_widget(&mut self) {
        let Some((idx, text)) = self.collect.take() else { return };
        let mut clean = String::new();
        let kind = self.fields.get(idx).map(|f| f.kind);
        match kind {
            Some(FieldKind::Submit) => {
                for w in text.split_whitespace() {
                    if !clean.is_empty() {
                        clean.push(' ');
                    }
                    clean.push_str(w);
                }
                if clean.is_empty() {
                    clean = if self.fields[idx].value.is_empty() { String::from(submit_label()) } else { self.fields[idx].value.clone() };
                }
                let w = self.submit_box_w(&clean);
                self.fields[idx].label = clean;
                self.push_box(w, idx);
            }
            Some(FieldKind::Text) => {
                self.fields[idx].value = String::from(text.strip_prefix('\n').unwrap_or(&text).trim_end());
                self.push_box(TEXT_BOX_W + 120, idx);
            }
            _ => {}
        }
    }

    fn pre_text(&mut self, t: &str) {
        for (k, seg) in t.split('\n').enumerate() {
            if k > 0 {
                self.flush_line(true);
            }
            let seg = seg.trim_end_matches('\r');
            if seg.is_empty() {
                continue;
            }
            let mut s = String::with_capacity(seg.len());
            for c in seg.chars() {
                if c == '\t' {
                    s.push_str("    ");
                } else {
                    s.push(c);
                }
            }
            let save = self.pending_space;
            self.pending_space = false;
            self.push_word(&s, None);
            self.pending_space = save;
        }
    }

    fn undo(&mut self, f: Frame) {
        let n = f.name.as_str();
        if f.fx & FX_HID != 0 {
            self.hidden = self.hidden.saturating_sub(1);
        }
        if f.fx & FX_TITLE != 0 {
            self.in_title = false;
        }
        if f.fx & FX_WIDGET != 0 {
            self.finish_widget();
        }
        if n == "option" {
            self.finish_option();
        }
        if f.fx & FX_SELECT != 0 {
            self.finish_option();
            if let Some(sel) = self.select.take() {
                let v = sel.chosen.or(sel.first).unwrap_or_default();
                let save = self.cur_form;
                self.cur_form = sel.form;
                self.add_field(FieldKind::Hidden, &sel.name, &v, "", false);
                self.cur_form = save;
            }
        }
        if f.fx & FX_FORM != 0 {
            self.cur_form = 0;
        }
        if f.fx & FX_BOLD != 0 {
            self.bold = self.bold.saturating_sub(1);
        }
        if f.fx & FX_CODE != 0 {
            self.code = self.code.saturating_sub(1);
        }
        if f.fx & FX_SMALL != 0 {
            self.small = self.small.saturating_sub(1);
        }
        if f.fx & FX_LINK != 0 {
            self.link_stack.pop();
        }
        if f.fx & FX_HEAD != 0 {
            self.block(10);
            self.headings.pop();
        }
        if f.fx & FX_PRE != 0 {
            self.flush_line(false);
            self.pre = self.pre.saturating_sub(1);
            self.block(10);
        }
        if f.fx & FX_QUOTE != 0 {
            self.block(10);
            self.quote = self.quote.saturating_sub(1);
            self.cur_x = self.indent();
        }
        if f.fx & FX_LIST != 0 {
            self.block(0);
            self.lists.pop();
            self.marker = None;
            self.cur_x = self.indent();
            if self.lists.is_empty() {
                self.margin = self.margin.max(10);
            }
        }
        match n {
            "p" => self.block(12),
            "li" | "tr" => self.block(0),
            "table" => self.block(8),
            _ if is_plain_block(n) => self.block(0),
            _ => {}
        }
    }

    fn close_to(&mut self, name: &str, stop_at: &[&str]) {
        let mut pos = None;
        for (i, f) in self.stack.iter().enumerate().rev() {
            if f.name == name {
                pos = Some(i);
                break;
            }
            if stop_at.contains(&f.name.as_str()) {
                return;
            }
        }
        if let Some(p) = pos {
            while self.stack.len() > p {
                let f = self.stack.pop().unwrap();
                self.undo(f);
            }
        }
    }

    fn handle_void(&mut self, name: &str, attrs: &[(String, String)]) {
        match name {
            "br" => {
                if self.hidden == 0 {
                    self.flush_line(true);
                }
            }
            "hr" => {
                if self.hidden == 0 {
                    self.block(6);
                    self.deco_next = Deco::Hr;
                    self.flush_line(true);
                    self.margin = 6;
                }
            }
            "base" => {
                if let Some(h) = attr(attrs, "href") {
                    if let Ok(u) = url::resolve(&self.base, h) {
                        self.base = u;
                    }
                }
            }
            "meta" => {
                let eq = attr(attrs, "http-equiv").unwrap_or("");
                if eq.eq_ignore_ascii_case("refresh") {
                    if let Some(c) = attr(attrs, "content") {
                        let mut parts = c.splitn(2, |ch| ch == ';' || ch == ',');
                        let secs: u32 = parts.next().unwrap_or("0").trim().parse().unwrap_or(0);
                        if let Some(rest) = parts.next() {
                            let r = rest.trim();
                            let target = if r.get(..4).map(|p| p.eq_ignore_ascii_case("url=")).unwrap_or(false) { &r[4..] } else { r };
                            let target = target.trim_matches(|c| c == '\'' || c == '"' || c == ' ');
                            if let Ok(u) = url::resolve(&self.base, target) {
                                self.refresh = Some((secs, u.to_string()));
                            }
                        }
                    }
                }
            }
            "img" => {
                if self.reader {
                    if self.hidden == 0 {
                        self.reader_image(attrs);
                    }
                    return;
                }
                if let Some(alt) = attr(attrs, "alt") {
                    let alt = alt.trim();
                    if !alt.is_empty() && alt.len() < 120 {
                        let s = format!("[{}]", alt);
                        let save = self.pending_space;
                        self.push_word(&s, Some(Ink::Dim));
                        self.pending_space = save;
                    }
                }
            }
            "input" => {
                let ty = attr(attrs, "type").unwrap_or("text").trim().to_ascii_lowercase();
                let name = attr(attrs, "name").unwrap_or("");
                let value = attr(attrs, "value").unwrap_or("");
                let disabled = attr(attrs, "disabled").is_some();
                if disabled {
                    return;
                }
                match ty.as_str() {
                    "hidden" => {
                        self.add_field(FieldKind::Hidden, name, value, "", false);
                    }
                    "submit" | "image" => {
                        if self.hidden > 0 {
                            return;
                        }
                        let label = if value.trim().is_empty() {
                            String::from(attr(attrs, "alt").filter(|a| !a.trim().is_empty()).unwrap_or(submit_label()))
                        } else {
                            String::from(value.trim())
                        };
                        let w = self.submit_box_w(&label);
                        let idx = self.add_field(FieldKind::Submit, name, value, &label, false);
                        self.push_box(w, idx);
                    }
                    "checkbox" | "radio" => {
                        let kind = if ty == "radio" { FieldKind::Radio } else { FieldKind::Check };
                        let v = if value.is_empty() { "on" } else { value };
                        let checked = attr(attrs, "checked").is_some();
                        if self.hidden > 0 {
                            if checked {
                                self.add_field(kind, name, v, "", true);
                            }
                            return;
                        }
                        let idx = self.add_field(kind, name, v, "", checked);
                        self.push_box(20, idx);
                    }
                    "button" | "reset" | "file" | "color" | "range" => {
                        if !value.is_empty() {
                            let label = format!("[ {} ]", value);
                            self.push_word(&label, Some(Ink::Dim));
                            self.pending_space = true;
                        }
                    }
                    _ => {
                        let kind = if ty == "password" { FieldKind::Password } else { FieldKind::Text };
                        let ph = attr(attrs, "placeholder").or_else(|| attr(attrs, "aria-label")).unwrap_or("");
                        if self.hidden > 0 {
                            return;
                        }
                        let size = attr(attrs, "size").and_then(|s| s.trim().parse::<usize>().ok()).unwrap_or(0);
                        let w = if size > 0 { (size * 9 + 20).clamp(80, TEXT_BOX_W + 120) } else { TEXT_BOX_W };
                        let idx = self.add_field(kind, name, value, ph, false);
                        self.push_box(w, idx);
                    }
                }
            }
            _ => {}
        }
    }

    fn resolve_href(&mut self, href: &str) -> u32 {
        let h = href.trim();
        if h.is_empty() || h.starts_with('#') || h.len() > 2048 {
            return 0;
        }
        let lower = h.get(..11).unwrap_or(h).to_ascii_lowercase();
        if lower.starts_with("javascript:") || lower.starts_with("mailto:") || lower.starts_with("tel:") || lower.starts_with("data:") {
            return 0;
        }
        if lower.starts_with("webly:") {
            self.links.push(String::from(h));
            return self.links.len() as u32;
        }
        match url::resolve(&self.base, h) {
            Ok(u) => {
                self.links.push(u.to_string());
                self.links.len() as u32
            }
            Err(_) => 0,
        }
    }

    fn finish(mut self) -> Page {
        while let Some(f) = self.stack.pop() {
            self.undo(f);
        }
        self.flush_line(false);
        let mut title = String::new();
        for w in self.title.split_whitespace() {
            if !title.is_empty() {
                title.push(' ');
            }
            title.push_str(w);
        }
        Page {
            height: self.y + 32,
            lines: self.lines,
            links: self.links,
            title,
            refresh: self.refresh,
            width: self.width,
            stats_runs: self.runs_total,
            forms: self.forms,
            fields: self.fields,
            images: self.images,
        }
    }
}

impl Sink for Engine {
    fn text(&mut self, raw: &str) {
        if self.in_title {
            decode_entities(raw, &mut self.title);
            return;
        }
        if let Some((_, buf)) = self.collect.as_mut() {
            if buf.len() < 4096 {
                decode_entities(raw, buf);
            }
            return;
        }
        if let Some(sel) = self.select.as_mut() {
            if sel.in_option && sel.opt_text.len() < 256 {
                decode_entities(raw, &mut sel.opt_text);
            }
            return;
        }
        if self.hidden > 0 {
            return;
        }
        let mut t = String::with_capacity(raw.len());
        decode_entities(raw, &mut t);
        if self.pre > 0 {
            self.pre_text(&t);
            return;
        }
        if t.starts_with(char::is_whitespace) {
            self.pending_space = true;
        }
        let mut any = false;
        for word in t.split_whitespace() {
            self.push_word(word, None);
            self.pending_space = true;
            any = true;
        }
        if any {
            self.pending_space = t.ends_with(char::is_whitespace);
        }
    }

    fn start(&mut self, name: &str, attrs: &[(String, String)], self_close: bool) {
        if name == "body" {
            while let Some(top) = self.stack.last() {
                if top.name == "html" {
                    break;
                }
                let f = self.stack.pop().unwrap();
                self.undo(f);
            }
        }
        if is_void(name) {
            self.handle_void(name, attrs);
            return;
        }
        if self_close {
            return;
        }
        match name {
            "p" => {
                if self.stack.last().map(|f| f.name == "p").unwrap_or(false) {
                    let f = self.stack.pop().unwrap();
                    self.undo(f);
                }
            }
            "li" => self.close_to("li", &["ul", "ol", "menu"]),
            "dt" | "dd" => {
                self.close_to("dt", &["dl"]);
                self.close_to("dd", &["dl"]);
            }
            "tr" => self.close_to("tr", &["table"]),
            "td" | "th" => {
                self.close_to("td", &["tr", "table"]);
                self.close_to("th", &["tr", "table"]);
            }
            "option" => {
                self.close_to("option", &["select"]);
                if let Some(sel) = self.select.as_mut() {
                    sel.in_option = true;
                    sel.opt_value = attr(attrs, "value").map(String::from);
                    sel.opt_selected = attr(attrs, "selected").is_some();
                    sel.opt_text.clear();
                }
            }
            _ => {}
        }
        let mut fx: u16 = 0;
        let style_hidden = attr(attrs, "style")
            .map(|s| {
                let s: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
                s.contains("display:none") || s.contains("visibility:hidden")
            })
            .unwrap_or(false);
        let attr_hidden = attrs.iter().any(|(k, v)| k == "hidden" || (k == "aria-hidden" && v == "true"))
            || (self.reader && attr(attrs, "class").map(|c| c.split_whitespace().any(|x| READER_HIDE_CLASSES.contains(&x))).unwrap_or(false));
        let was_visible = self.hidden == 0;
        if is_hidden_tag(name) || style_hidden || attr_hidden {
            fx |= FX_HID;
            self.hidden += 1;
        }
        match name {
            "title" => {
                fx |= FX_TITLE;
                self.in_title = true;
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                let lvl = name.as_bytes()[1] - b'0';
                self.block(match lvl {
                    1 => 18,
                    2 => 16,
                    3 => 12,
                    _ => 10,
                });
                self.headings.push(lvl);
                fx |= FX_HEAD;
            }
            "p" => self.block(12),
            "ul" | "ol" | "menu" => {
                self.block(if self.lists.is_empty() { 10 } else { 0 });
                let start = attr(attrs, "start").and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(1);
                self.lists.push((name == "ol", start));
                fx |= FX_LIST;
                self.cur_x = self.indent();
            }
            "li" => {
                self.block(3);
                if self.hidden == 0 {
                    let m = match self.lists.last_mut() {
                        Some((true, n)) => {
                            let s = format!("{}.", n);
                            *n += 1;
                            s
                        }
                        _ => String::from("*"),
                    };
                    self.marker = Some(m);
                }
            }
            "blockquote" => {
                self.block(10);
                self.quote += 1;
                fx |= FX_QUOTE;
                self.cur_x = self.indent();
            }
            "pre" | "listing" | "plaintext" => {
                self.block(10);
                self.pre += 1;
                fx |= FX_PRE;
            }
            "b" | "strong" => {
                self.bold += 1;
                fx |= FX_BOLD;
            }
            "code" | "kbd" | "samp" | "tt" | "var" => {
                self.code += 1;
                fx |= FX_CODE;
            }
            "small" | "sub" | "sup" => {
                self.small += 1;
                fx |= FX_SMALL;
            }
            "a" => {
                let id = attr(attrs, "href").map(|h| String::from(h)).map(|h| self.resolve_href(&h)).unwrap_or(0);
                self.link_stack.push(id);
                fx |= FX_LINK;
            }
            "form" => {
                self.block(0);
                let act = attr(attrs, "action").map(|a| a.trim()).unwrap_or("");
                let action = if act.is_empty() {
                    Some(self.base.to_string())
                } else if act.get(..11).map(|p| p.eq_ignore_ascii_case("javascript:")).unwrap_or(false) {
                    None
                } else if act.starts_with("webly:") {
                    Some(String::from(act))
                } else {
                    url::resolve(&self.base, act).ok().map(|u| u.to_string())
                };
                if let Some(action) = action {
                    let post = attr(attrs, "method").map(|m| m.trim().eq_ignore_ascii_case("post")).unwrap_or(false);
                    self.forms.push(Form { action, post });
                    self.cur_form = self.forms.len() as u32;
                } else {
                    self.cur_form = 0;
                }
                fx |= FX_FORM;
            }
            "button" => {
                let ty = attr(attrs, "type").unwrap_or("submit").trim().to_ascii_lowercase();
                if fx & FX_HID == 0 {
                    fx |= FX_HID;
                    self.hidden += 1;
                }
                if was_visible && ty == "submit" && self.collect.is_none() && attr(attrs, "disabled").is_none() {
                    let idx = self.add_field(FieldKind::Submit, attr(attrs, "name").unwrap_or(""), attr(attrs, "value").unwrap_or(""), "", false);
                    self.collect = Some((idx, String::new()));
                    fx |= FX_WIDGET;
                }
            }
            "textarea" => {
                if fx & FX_HID == 0 {
                    fx |= FX_HID;
                    self.hidden += 1;
                }
                if was_visible && self.collect.is_none() {
                    let ph = attr(attrs, "placeholder").unwrap_or("");
                    let idx = self.add_field(FieldKind::Text, attr(attrs, "name").unwrap_or(""), "", ph, false);
                    self.collect = Some((idx, String::new()));
                    fx |= FX_WIDGET;
                }
            }
            "select" => {
                if self.select.is_none() {
                    self.select = Some(SelectState {
                        form: self.cur_form,
                        name: String::from(attr(attrs, "name").unwrap_or("")),
                        chosen: None,
                        first: None,
                        in_option: false,
                        opt_value: None,
                        opt_selected: false,
                        opt_text: String::new(),
                    });
                    fx |= FX_SELECT;
                }
            }
            "table" => self.block(8),
            "tr" => {
                self.block(0);
                self.cells = 0;
            }
            "td" | "th" => {
                if self.cells > 0 && !self.cur.is_empty() {
                    self.cur_x += CELL_GAP;
                    self.pending_space = false;
                }
                self.cells += 1;
                if name == "th" {
                    self.bold += 1;
                    fx |= FX_BOLD;
                }
            }
            n if is_plain_block(n) => self.block(0),
            _ => {}
        }
        if self.stack.len() < MAX_FRAMES {
            self.stack.push(Frame { name: String::from(name), fx });
        } else {
            let f = Frame { name: String::from(name), fx };
            self.undo(f);
        }
    }

    fn end(&mut self, name: &str) {
        if is_void(name) {
            if name == "br" && self.hidden == 0 {
                self.flush_line(true);
            }
            return;
        }
        self.close_to(name, &[]);
    }
}

pub fn layout_html(html: &str, base: &Url, width: usize) -> Page {
    let mut e = Engine::new(base.clone(), width);
    tokenize(html, &mut e);
    e.finish()
}

pub fn layout_reader(html: &str, base: &Url, width: usize) -> Page {
    let mut e = Engine::new(base.clone(), width);
    e.reader = true;
    tokenize(html, &mut e);
    e.finish()
}

/// Reader layout done a slice at a time: a big article (400 KB of html) took
/// ~130 ms in one go and froze the screen. Each `step` lays out about `bytes`
/// more, cut right after the next closing tag (`</...>`) so no tag or text run
/// is split. (Cutting only at `</p>` left the reference lists at the end of an
/// article in one 64 ms slice.)
pub struct ReaderLayout {
    e: Engine,
    pos: usize,
}

impl ReaderLayout {
    pub fn new(base: &Url, width: usize) -> ReaderLayout {
        let mut e = Engine::new(base.clone(), width);
        e.reader = true;
        ReaderLayout { e, pos: 0 }
    }

    /// Lays out about `bytes` more of `html`; true once all of it is done.
    pub fn step(&mut self, html: &str, bytes: usize) -> bool {
        if self.pos >= html.len() {
            return true;
        }
        let mut want = self.pos + bytes;
        while want < html.len() && !html.is_char_boundary(want) {
            want += 1;
        }
        let end = if want >= html.len() {
            html.len()
        } else {
            find_str(html, want, "</")
                .and_then(|i| find_byte(html.as_bytes(), i, b'>'))
                .map(|i| i + 1)
                .unwrap_or(html.len())
        };
        tokenize(&html[self.pos..end], &mut self.e);
        self.pos = end;
        self.pos >= html.len()
    }

    pub fn finish(self) -> Page {
        self.e.finish()
    }
}

pub fn layout_plain(text: &str, base: &Url, width: usize) -> Page {
    let mut e = Engine::new(base.clone(), width);
    e.pre = 1;
    e.pre_text(text);
    e.finish()
}

pub fn self_test() -> bool {
    let base = url::parse("http://t.test/a/").unwrap();
    let p = layout_html(
        "<html><head><title>Hi &amp; bye</title><style>x{}</style></head><body><h1>Big</h1><p>One <a href=\"b.html\">two</a> three</p><ul><li>x<li>y</ul><script>no()</script></body></html>",
        &base,
        600,
    );
    p.title == "Hi & bye"
        && p.links.len() == 1
        && p.links[0] == "http://t.test/a/b.html"
        && p.lines.len() >= 4
        && !p.lines.iter().any(|l| l.runs.iter().any(|r| r.text.contains("no()") || r.text.contains("x{}")))
        && form_self_test()
}

fn form_self_test() -> bool {
    let base = url::parse("https://s.test/find?old=1").unwrap();
    let p = layout_html(
        "<form action=\"/html/\"><input type=hidden name=kl value=mk><input name=q value=\"a b&c\"><select name=r><option value=x>X<option selected>Y Z</select><button name=go value=1>Go</button></form>",
        &base,
        600,
    );
    let q = p.fields.iter().position(|f| f.kind == FieldKind::Text);
    match q.and_then(|i| p.submission(i)) {
        Some(sub) => sub.url == "https://s.test/html/?kl=mk&q=a+b%26c&r=Y+Z&go=1" && sub.post_body.is_none(),
        None => false,
    }
}
