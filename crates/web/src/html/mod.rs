//! HTML5 parser: a tolerant tokenizer plus a tree builder that follows the
//! parts of the WHATWG algorithm real pages depend on (implied html/head/body,
//! auto-closing p / li / dt / dd / option / table parts, tables with implied
//! tbody / tr, foster parenting of stray table content, foreign svg/math,
//! raw-text elements). Misnested formatting tags are closed leniently instead
//! of running the full adoption agency algorithm.

pub mod entities;

use crate::dom::{Document, Element, NodeData, NodeId, NONE};
use alloc::string::String;
use alloc::vec::Vec;

const MAX_DEPTH: usize = 512;

// ---------------------------------------------------------------- entities

const W1252_C1: [u32; 32] = [
    0x20AC, 0x81, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0x8D, 0x017D, 0x8F,
    0x90, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A, 0x0153, 0x9D, 0x017E, 0x0178,
];

/// Decodes character references in `s` (text when `attr` is false).
pub fn decode_entities(s: &str, attr: bool, out: &mut String) {
    let b = s.as_bytes();
    let mut i = 0;
    let mut last = 0;
    while i < b.len() {
        if b[i] != b'&' {
            i += 1;
            continue;
        }
        out.push_str(&s[last..i]);
        let (text, used) = char_ref(&s[i + 1..], attr);
        match text {
            Some(t) => {
                out.push_str(&t);
                i += 1 + used;
            }
            None => {
                out.push('&');
                i += 1;
            }
        }
        last = i;
    }
    out.push_str(&s[last..]);
}

fn char_ref(rest: &str, attr: bool) -> (Option<String>, usize) {
    let b = rest.as_bytes();
    if b.first() == Some(&b'#') {
        let (hex, start) = if b.get(1).map(|c| *c == b'x' || *c == b'X').unwrap_or(false) { (true, 2) } else { (false, 1) };
        let mut j = start;
        while j < b.len() && (if hex { b[j].is_ascii_hexdigit() } else { b[j].is_ascii_digit() }) {
            j += 1;
        }
        if j == start {
            return (None, 0);
        }
        let digits = &rest[start..j.min(start + 8)];
        let mut v = u32::from_str_radix(digits, if hex { 16 } else { 10 }).unwrap_or(0xFFFD);
        if (0x80..0xA0).contains(&v) {
            v = W1252_C1[(v - 0x80) as usize];
        }
        if v == 0 || v > 0x10FFFF || (0xD800..0xE000).contains(&v) {
            v = 0xFFFD;
        }
        let used = if b.get(j) == Some(&b';') { j + 1 } else { j };
        let mut s = String::new();
        s.push(char::from_u32(v).unwrap_or('\u{FFFD}'));
        return (Some(s), used);
    }
    let mut j = 0;
    while j < b.len() && j < 40 && b[j].is_ascii_alphanumeric() {
        j += 1;
    }
    if j == 0 {
        return (None, 0);
    }
    if b.get(j) == Some(&b';') {
        if let Some((t, _)) = entities::lookup(&rest[..j]) {
            return (Some(String::from(t)), j + 1);
        }
    }
    // Legacy references without ';' (longest match), not inside attributes when
    // followed by alnum or '='.
    let mut k = j;
    while k > 1 {
        if let Some((t, legacy)) = entities::lookup(&rest[..k]) {
            if legacy {
                let next = b.get(k).copied();
                if attr && next.map(|c| c.is_ascii_alphanumeric() || c == b'=').unwrap_or(false) {
                    return (None, 0);
                }
                return (Some(String::from(t)), k);
            }
        }
        k -= 1;
    }
    (None, 0)
}

// ---------------------------------------------------------------- tokenizer

pub enum Token<'a> {
    Doctype(&'a str),
    Start { name: String, attrs: Vec<(String, String)>, self_closing: bool },
    End(String),
    Text(&'a str),
    Comment(&'a str),
}

fn is_name_char(c: u8) -> bool {
    !(c.is_ascii_whitespace() || c == b'/' || c == b'>' || c == 0)
}

fn lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn find_from(b: &[u8], from: usize, pat: &[u8]) -> Option<usize> {
    if from >= b.len() || pat.len() > b.len() {
        return None;
    }
    let first = pat[0];
    let mut i = from;
    while i + pat.len() <= b.len() {
        match b[i..].iter().position(|&c| c == first) {
            None => return None,
            Some(p) => {
                i += p;
                if i + pat.len() <= b.len() && &b[i..i + pat.len()] == pat {
                    return Some(i);
                }
                i += 1;
            }
        }
    }
    None
}

/// Position of `</name` (case-insensitive) followed by space, '/' or '>'.
fn find_end_tag(b: &[u8], from: usize, name: &str) -> Option<usize> {
    let nb = name.as_bytes();
    let mut i = from;
    while let Some(p) = find_from(b, i, b"</") {
        let s = p + 2;
        if s + nb.len() <= b.len() && b[s..s + nb.len()].iter().zip(nb).all(|(a, c)| a.to_ascii_lowercase() == *c) {
            let after = b.get(s + nb.len()).copied().unwrap_or(b'>');
            if after.is_ascii_whitespace() || after == b'/' || after == b'>' {
                return Some(p);
            }
        }
        i = p + 2;
    }
    None
}

struct Tokenizer<'a> {
    src: &'a str,
    pos: usize,
    /// Raw-text element whose content comes next (script, style, ...).
    raw: Option<String>,
}

impl<'a> Tokenizer<'a> {
    fn read_tag(&mut self, start: usize) -> (String, Vec<(String, String)>, bool, usize) {
        let src = self.src;
        let b = src.as_bytes();
        let n = b.len();
        let mut i = start;
        while i < n && is_name_char(b[i]) {
            i += 1;
        }
        let name = lower(&src[start..i]);
        let mut attrs: Vec<(String, String)> = Vec::new();
        let mut self_closing = false;
        loop {
            while i < n && (b[i].is_ascii_whitespace() || (b[i] == b'/' && b.get(i + 1) != Some(&b'>'))) {
                i += 1;
            }
            if i >= n {
                return (name, attrs, self_closing, n);
            }
            if b[i] == b'>' {
                return (name, attrs, self_closing, i + 1);
            }
            if b[i] == b'/' {
                self_closing = true;
                return (name, attrs, self_closing, i + 2);
            }
            let an = i;
            i += 1;
            while i < n && !b[i].is_ascii_whitespace() && b[i] != b'=' && b[i] != b'>' && b[i] != b'/' {
                i += 1;
            }
            let aname = lower(&src[an..i]);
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
                    let ve = b[vs..].iter().position(|&c| c == q).map(|p| vs + p).unwrap_or(n);
                    decode_entities(&src[vs..ve], true, &mut value);
                    i = (ve + 1).min(n);
                } else {
                    let vs = i;
                    while i < n && !b[i].is_ascii_whitespace() && b[i] != b'>' {
                        i += 1;
                    }
                    decode_entities(&src[vs..i], true, &mut value);
                }
            }
            if !aname.is_empty() && !attrs.iter().any(|(k, _)| *k == aname) && attrs.len() < 64 {
                attrs.push((aname, value));
            }
        }
    }

    fn next_token(&mut self) -> Option<Token<'a>> {
        let src = self.src;
        let b = src.as_bytes();
        let n = b.len();
        if self.pos >= n {
            return None;
        }
        if let Some(raw) = self.raw.take() {
            let end = if raw == "plaintext" { n } else { find_end_tag(b, self.pos, &raw).unwrap_or(n) };
            let text = &src[self.pos..end];
            self.pos = end;
            if !text.is_empty() {
                return Some(Token::Text(text));
            }
            if self.pos >= n {
                return None;
            }
        }
        let start = self.pos;
        if b[start] == b'<' && start + 1 < n {
            let c = b[start + 1];
            if c.is_ascii_alphabetic() {
                let (name, attrs, self_closing, j) = self.read_tag(start + 1);
                self.pos = j;
                return Some(Token::Start { name, attrs, self_closing });
            }
            if c == b'/' {
                if start + 2 < n && b[start + 2].is_ascii_alphabetic() {
                    let mut j = start + 2;
                    while j < n && is_name_char(b[j]) {
                        j += 1;
                    }
                    let name = lower(&src[start + 2..j]);
                    self.pos = b[j..].iter().position(|&c| c == b'>').map(|p| j + p + 1).unwrap_or(n);
                    return Some(Token::End(name));
                }
                if start + 2 < n && b[start + 2] == b'>' {
                    self.pos = start + 3;
                    return self.next_token();
                }
                // Without a '>' the comment runs to the end of the source.
                let end = b[start..].iter().position(|&c| c == b'>').map(|p| start + p).unwrap_or(n);
                self.pos = (end + 1).min(n);
                return Some(Token::Comment(&src[start + 2..end]));
            }
            if c == b'!' {
                if src[start..].starts_with("<!--") {
                    let body = start + 4;
                    let (text_end, next) = match find_from(b, body, b"-->") {
                        Some(e) => (e, e + 3),
                        None => (n, n),
                    };
                    self.pos = next;
                    return Some(Token::Comment(&src[body.min(text_end)..text_end]));
                }
                // Compare bytes: start + 9 can be inside a multi-byte character.
                if b.get(start + 2..start + 9).is_some_and(|s| s.eq_ignore_ascii_case(b"doctype")) {
                    let end = b[start..].iter().position(|&c| c == b'>').map(|p| start + p).unwrap_or(n);
                    self.pos = (end + 1).min(n);
                    return Some(Token::Doctype(src[start + 9..end].trim()));
                }
                if src[start..].starts_with("<![CDATA[") {
                    let body = start + 9;
                    let (e, next) = match find_from(b, body, b"]]>") {
                        Some(e) => (e, e + 3),
                        None => (n, n),
                    };
                    self.pos = next;
                    return Some(Token::Text(&src[body..e]));
                }
                let end = b[start..].iter().position(|&c| c == b'>').map(|p| start + p + 1).unwrap_or(n);
                self.pos = end;
                return Some(Token::Comment(""));
            }
            if c == b'?' {
                let end = b[start..].iter().position(|&c| c == b'>').map(|p| start + p + 1).unwrap_or(n);
                self.pos = end;
                return Some(Token::Comment(""));
            }
        }
        // Text up to the next '<' that starts markup.
        let mut i = start + 1;
        loop {
            match b[i.min(n)..].iter().position(|&c| c == b'<') {
                None => {
                    i = n;
                    break;
                }
                Some(p) => {
                    i += p;
                    let c = b.get(i + 1).copied().unwrap_or(0);
                    if c.is_ascii_alphabetic() || c == b'/' || c == b'!' || c == b'?' {
                        break;
                    }
                    i += 1;
                }
            }
        }
        self.pos = i;
        Some(Token::Text(&src[start..i]))
    }
}

// ---------------------------------------------------------------- tree builder

fn is_special(name: &str) -> bool {
    matches!(
        name,
        "address" | "applet" | "area" | "article" | "aside" | "base" | "basefont" | "bgsound" | "blockquote" | "body" | "br" | "button"
            | "caption" | "center" | "col" | "colgroup" | "dd" | "details" | "dir" | "div" | "dl" | "dt" | "embed" | "fieldset"
            | "figcaption" | "figure" | "footer" | "form" | "frame" | "frameset" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "head"
            | "header" | "hgroup" | "hr" | "html" | "iframe" | "img" | "input" | "keygen" | "li" | "link" | "listing" | "main"
            | "marquee" | "menu" | "meta" | "nav" | "noembed" | "noframes" | "noscript" | "object" | "ol" | "p" | "param"
            | "plaintext" | "pre" | "script" | "search" | "section" | "select" | "source" | "style" | "summary" | "table" | "tbody"
            | "td" | "template" | "textarea" | "tfoot" | "th" | "thead" | "title" | "tr" | "track" | "ul" | "wbr" | "xmp"
    )
}

fn closes_p(name: &str) -> bool {
    matches!(
        name,
        "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog" | "dir" | "div" | "dl" | "fieldset"
            | "figcaption" | "figure" | "footer" | "header" | "hgroup" | "main" | "menu" | "nav" | "ol" | "p" | "search" | "section"
            | "summary" | "ul" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "pre" | "listing" | "form" | "table" | "hr" | "xmp"
            | "plaintext" | "dd" | "dt" | "li"
    )
}

fn is_formatting(name: &str) -> bool {
    matches!(name, "a" | "b" | "big" | "code" | "em" | "font" | "i" | "nobr" | "s" | "small" | "strike" | "strong" | "tt" | "u")
}

fn is_head_tag(name: &str) -> bool {
    matches!(name, "meta" | "link" | "title" | "style" | "script" | "base" | "basefont" | "bgsound" | "noscript" | "template")
}

fn is_raw_text(name: &str) -> bool {
    matches!(name, "script" | "style" | "textarea" | "title" | "xmp" | "iframe" | "noembed" | "noframes" | "noscript" | "plaintext")
}

fn is_heading(name: &str) -> bool {
    matches!(name, "h1" | "h2" | "h3" | "h4" | "h5" | "h6")
}

fn is_tableish(name: &str) -> bool {
    matches!(name, "table" | "tbody" | "thead" | "tfoot" | "tr")
}

fn table_content_ok(name: &str) -> bool {
    matches!(
        name,
        "caption" | "colgroup" | "col" | "tbody" | "thead" | "tfoot" | "tr" | "td" | "th" | "script" | "style" | "template" | "form" | "table"
    )
}

pub struct Builder<'d> {
    pub doc: &'d mut Document,
    stack: Vec<NodeId>,
    /// The document root to attach `<html>` under: `doc.root` for the main document, or a
    /// frame's own `NodeData::Document` node.
    base: NodeId,
    html: NodeId,
    head: NodeId,
    body: NodeId,
    head_closed: bool,
    skip_newline: bool,
}

impl<'d> Builder<'d> {
    pub fn new(doc: &'d mut Document) -> Builder<'d> {
        let base = doc.root;
        Builder { doc, stack: Vec::new(), base, html: NONE, head: NONE, body: NONE, head_closed: false, skip_newline: false }
    }

    /// A builder that attaches its document under `base` (a `NodeData::Document` node) instead
    /// of `doc.root`: for parsing a frame's child document into the same arena.
    pub fn new_at(doc: &'d mut Document, base: NodeId) -> Builder<'d> {
        Builder { doc, stack: Vec::new(), base, html: NONE, head: NONE, body: NONE, head_closed: false, skip_newline: false }
    }

    fn cur(&self) -> NodeId {
        self.stack.last().copied().unwrap_or(if self.body != NONE { self.body } else { self.base })
    }

    fn cur_tag(&self) -> &str {
        self.doc.tag(self.cur())
    }

    fn ensure_html(&mut self) -> NodeId {
        if self.html == NONE {
            let h = self.doc.create_element("html");
            let root = self.base;
            self.doc.append_child(root, h);
            self.html = h;
            self.stack.clear();
            self.stack.push(h);
        }
        self.html
    }

    fn ensure_head(&mut self) -> NodeId {
        let html = self.ensure_html();
        if self.head == NONE {
            let h = self.doc.create_element("head");
            self.doc.append_child(html, h);
            self.head = h;
        }
        self.head
    }

    fn ensure_body(&mut self) -> NodeId {
        if self.body == NONE {
            self.ensure_head();
            self.head_closed = true;
            let b = self.doc.create_element("body");
            self.doc.append_child(self.html, b);
            self.body = b;
            self.stack.clear();
            self.stack.push(self.html);
            self.stack.push(b);
        }
        self.body
    }

    fn in_foreign(&self) -> bool {
        self.stack.iter().rev().take(64).any(|&n| self.doc.element(n).map(|e| e.foreign && (e.name == "svg" || e.name == "math")).unwrap_or(false))
            && self.doc.element(self.cur()).map(|e| e.foreign).unwrap_or(false)
    }

    fn has_in_scope(&self, name: &str, extra: &[&str]) -> Option<usize> {
        for (i, &n) in self.stack.iter().enumerate().rev() {
            let t = self.doc.tag(n);
            if t == name {
                return Some(i);
            }
            if matches!(t, "html" | "table" | "td" | "th" | "caption" | "marquee" | "object" | "applet" | "template" | "svg" | "math")
                || extra.contains(&t)
            {
                return None;
            }
        }
        None
    }

    fn pop_to(&mut self, idx: usize) {
        let keep = idx.max(1);
        while self.stack.len() > keep {
            let top = *self.stack.last().unwrap();
            if top == self.body || top == self.html {
                break;
            }
            self.stack.pop();
        }
    }

    fn close_p(&mut self) {
        if let Some(i) = self.has_in_scope("p", &["button"]) {
            self.pop_to(i);
        }
    }

    fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut parent = self.cur();
        let mut before = NONE;
        if is_tableish(self.doc.tag(parent)) && !text.bytes().all(|c| c.is_ascii_whitespace()) {
            if let Some((p, b)) = self.foster_target() {
                parent = p;
                before = b;
            }
        }
        let last = if before != NONE { self.doc.node(before).prev } else { self.doc.node(parent).last_child };
        if last != NONE {
            if let NodeData::Text(t) = &mut self.doc.node_mut(last).data {
                t.push_str(text);
                return;
            }
        }
        let t = self.doc.create_text(text);
        self.doc.insert_before(parent, t, before);
    }

    /// Where stray content inside a table goes: just before the table.
    fn foster_target(&self) -> Option<(NodeId, NodeId)> {
        let t = self.stack.iter().rev().find(|&&n| self.doc.is_tag(n, "table")).copied()?;
        let p = self.doc.node(t).parent;
        if p == NONE {
            return None;
        }
        Some((p, t))
    }

    fn insert_element(&mut self, name: &str, attrs: Vec<(String, String)>, foreign: bool, push: bool) -> NodeId {
        let mut e = Element::new(name);
        e.foreign = foreign;
        for (k, v) in attrs {
            e.attrs.push((k, v));
        }
        e.id = String::from(e.attr("id").unwrap_or(""));
        if let Some(c) = e.attr("class") {
            let c = String::from(c);
            e.classes = c.split_ascii_whitespace().map(String::from).collect();
        }
        let id = self.doc.create_element_with(e);
        let cur = self.cur();
        if !foreign && is_tableish(self.doc.tag(cur)) && !table_content_ok(name) && !(name == "input" && self.is_hidden_input(id)) {
            if let Some((p, b)) = self.foster_target() {
                self.doc.insert_before(p, id, b);
                if push && self.stack.len() < MAX_DEPTH {
                    self.stack.push(id);
                }
                return id;
            }
        }
        self.doc.append_child(cur, id);
        if push && self.stack.len() < MAX_DEPTH {
            self.stack.push(id);
        }
        id
    }

    fn is_hidden_input(&self, id: NodeId) -> bool {
        self.doc.attr(id, "type").map(|t| t.eq_ignore_ascii_case("hidden")).unwrap_or(false)
    }

    fn merge_attrs(&mut self, target: NodeId, attrs: Vec<(String, String)>) {
        if let Some(e) = self.doc.element_mut(target) {
            for (k, v) in attrs {
                if !e.has_attr(&k) {
                    e.set_attr(&k, &v);
                }
            }
        }
    }

    fn table_context(&mut self) {
        while let Some(&top) = self.stack.last() {
            let t = self.doc.tag(top);
            if matches!(t, "table" | "html" | "template") || top == self.body {
                break;
            }
            self.stack.pop();
        }
    }

    fn table_body_context(&mut self) {
        while let Some(&top) = self.stack.last() {
            let t = self.doc.tag(top);
            if matches!(t, "tbody" | "thead" | "tfoot" | "table" | "html" | "template") || top == self.body {
                break;
            }
            self.stack.pop();
        }
    }

    fn table_row_context(&mut self) {
        while let Some(&top) = self.stack.last() {
            let t = self.doc.tag(top);
            if matches!(t, "tr" | "table" | "html" | "template") || top == self.body {
                break;
            }
            self.stack.pop();
        }
    }

    fn in_table(&self) -> bool {
        for &n in self.stack.iter().rev() {
            match self.doc.tag(n) {
                "table" => return true,
                "html" | "template" | "svg" | "math" => return false,
                _ => {}
            }
        }
        false
    }

    fn start_tag(&mut self, name: String, attrs: Vec<(String, String)>, self_closing: bool, tok: &mut Tokenizer) -> bool {
        let name = name.as_str();
        if name == "html" {
            let h = self.ensure_html();
            self.merge_attrs(h, attrs);
            return false;
        }
        // Foreign content: everything nests until the svg/math closes.
        if self.in_foreign() {
            let breakout = matches!(
                name,
                "b" | "big" | "blockquote" | "body" | "br" | "center" | "code" | "dd" | "div" | "dl" | "dt" | "em" | "embed" | "h1" | "h2"
                    | "h3" | "h4" | "h5" | "h6" | "head" | "hr" | "i" | "img" | "li" | "listing" | "menu" | "meta" | "nobr" | "ol" | "p"
                    | "pre" | "ruby" | "s" | "small" | "span" | "strong" | "strike" | "sub" | "sup" | "table" | "tt" | "u" | "ul" | "var"
            );
            let in_html_island = self.stack.iter().rev().take_while(|&&n| !self.doc.is_tag(n, "svg")).any(|&n| self.doc.is_tag(n, "foreignobject"));
            if !breakout || in_html_island {
                if !in_html_island {
                    self.insert_element(name, attrs, true, !self_closing);
                    return false;
                }
            } else {
                while self.stack.len() > 2 && self.doc.element(self.cur()).map(|e| e.foreign).unwrap_or(false) {
                    self.stack.pop();
                }
            }
        }
        if self.body == NONE {
            if name == "head" {
                let h = self.ensure_head();
                self.merge_attrs(h, attrs);
                return false;
            }
            if is_head_tag(name) && !self.head_closed {
                let head = self.ensure_head();
                let mut e = Element::new(name);
                e.attrs = attrs;
                let id = self.doc.create_element_with(e);
                self.doc.append_child(head, id);
                if is_raw_text(name) && !self_closing {
                    tok.raw = Some(String::from(name));
                    self.stack.push(id);
                    return true;
                }
                if name == "template" && !self_closing {
                    self.stack.push(id);
                }
                return false;
            }
            if name == "body" || name == "frameset" {
                self.ensure_body();
                let b = self.body;
                self.merge_attrs(b, attrs);
                return false;
            }
            self.ensure_body();
        } else if name == "body" {
            let b = self.body;
            self.merge_attrs(b, attrs);
            return false;
        } else if name == "head" {
            return false;
        }

        if name == "svg" || name == "math" {
            self.insert_element(name, attrs, true, !self_closing);
            return false;
        }

        // Implied end tags / auto-closing.
        match name {
            _ if is_heading(name) => {
                self.close_p();
                if is_heading(self.cur_tag()) {
                    self.stack.pop();
                }
            }
            "li" => {
                for i in (0..self.stack.len()).rev() {
                    let t = self.doc.tag(self.stack[i]);
                    if t == "li" {
                        self.pop_to(i);
                        break;
                    }
                    if is_special(t) && !matches!(t, "address" | "div" | "p") {
                        break;
                    }
                }
                self.close_p();
            }
            "dd" | "dt" => {
                for i in (0..self.stack.len()).rev() {
                    let t = self.doc.tag(self.stack[i]);
                    if t == "dd" || t == "dt" {
                        self.pop_to(i);
                        break;
                    }
                    if is_special(t) && !matches!(t, "address" | "div" | "p") {
                        break;
                    }
                }
                self.close_p();
            }
            "option" => {
                if self.cur_tag() == "option" {
                    self.stack.pop();
                }
            }
            "optgroup" => {
                if self.cur_tag() == "option" {
                    self.stack.pop();
                }
                if self.cur_tag() == "optgroup" {
                    self.stack.pop();
                }
            }
            "select" => {
                if let Some(i) = self.has_in_scope("select", &[]) {
                    self.pop_to(i);
                }
            }
            "a" => {
                if let Some(i) = self.stack.iter().rposition(|&n| self.doc.is_tag(n, "a")) {
                    let blocked = self.stack[i..].iter().any(|&n| matches!(self.doc.tag(n), "table" | "td" | "th"));
                    if !blocked {
                        self.stack.remove(i);
                    }
                }
            }
            "nobr" => {
                if let Some(i) = self.has_in_scope("nobr", &[]) {
                    self.stack.remove(i);
                }
            }
            "button" => {
                if let Some(i) = self.has_in_scope("button", &[]) {
                    self.pop_to(i);
                }
            }
            "table" => {
                if !self.doc.quirks {
                    self.close_p();
                }
            }
            "caption" | "colgroup" => {
                if self.in_table() {
                    self.table_context();
                }
            }
            "col" => {
                if self.in_table() {
                    self.table_context();
                    if !self.doc.is_tag(self.cur(), "colgroup") {
                        self.insert_element("colgroup", Vec::new(), false, true);
                    }
                }
            }
            "tbody" | "thead" | "tfoot" => {
                if self.in_table() {
                    self.table_context();
                }
            }
            "tr" => {
                if self.in_table() {
                    self.table_body_context();
                    if self.doc.is_tag(self.cur(), "table") {
                        self.insert_element("tbody", Vec::new(), false, true);
                    }
                }
            }
            "td" | "th" => {
                if self.in_table() {
                    if let Some(i) = self.has_in_scope("td", &[]).or_else(|| self.has_in_scope("th", &[])) {
                        self.pop_to(i);
                    }
                    self.table_row_context();
                    if matches!(self.cur_tag(), "table" | "tbody" | "thead" | "tfoot") {
                        if self.doc.is_tag(self.cur(), "table") {
                            self.insert_element("tbody", Vec::new(), false, true);
                        }
                        self.insert_element("tr", Vec::new(), false, true);
                    }
                }
            }
            "image" => {
                self.insert_element("img", attrs, false, false);
                return false;
            }
            "form" => {
                self.close_p();
            }
            _ if closes_p(name) => self.close_p(),
            _ => {}
        }
        if name == "p" && self.cur_tag() == "p" {
            self.stack.pop();
        }

        let void = crate::dom::is_void(name);
        let push = !void && !(self_closing && !is_raw_text(name) && name != "a");
        let id = self.insert_element(name, attrs, false, push);
        if name == "pre" || name == "listing" || name == "textarea" {
            self.skip_newline = true;
        }
        if is_raw_text(name) && push {
            tok.raw = Some(String::from(name));
            return true;
        }
        let _ = id;
        false
    }

    fn end_tag(&mut self, name: &str) {
        match name {
            "html" | "body" => return,
            "head" => {
                self.head_closed = true;
                if let Some(i) = self.stack.iter().rposition(|&n| n == self.head) {
                    self.stack.truncate(i);
                }
                return;
            }
            "br" => {
                if self.body != NONE {
                    self.insert_element("br", Vec::new(), false, false);
                }
                return;
            }
            "p" => {
                if let Some(i) = self.has_in_scope("p", &["button"]) {
                    self.pop_to(i);
                } else if self.body != NONE {
                    self.insert_element("p", Vec::new(), false, false);
                }
                return;
            }
            _ => {}
        }
        let Some(i) = self.stack.iter().rposition(|&n| self.doc.tag(n) == name) else { return };
        if i == 0 {
            return;
        }
        if is_formatting(name) {
            // Misnested: </b> with a block opened inside it. Close the
            // formatting element without tearing down the blocks above it.
            if self.stack[i + 1..].iter().any(|&n| is_special(self.doc.tag(n))) {
                self.stack.remove(i);
                return;
            }
        } else if !matches!(name, "table" | "tbody" | "thead" | "tfoot" | "tr" | "td" | "th" | "svg" | "math" | "template" | "select") {
            // A non-formatting end tag does not reach past a table cell / table.
            if self.stack[i + 1..].iter().any(|&n| matches!(self.doc.tag(n), "table" | "td" | "th" | "template")) {
                return;
            }
        }
        self.pop_to(i);
    }

    fn text(&mut self, raw_text: bool, text: &str) {
        let mut t = text;
        if self.skip_newline {
            self.skip_newline = false;
            if let Some(r) = t.strip_prefix("\r\n") {
                t = r;
            } else if let Some(r) = t.strip_prefix('\n') {
                t = r;
            }
        }
        if t.is_empty() {
            return;
        }
        if self.body == NONE {
            let blank = t.bytes().all(|c| c.is_ascii_whitespace());
            let in_head_raw = self.stack.last().map(|&n| self.doc.node(n).parent == self.head && self.head != NONE).unwrap_or(false);
            if raw_text && in_head_raw {
                // content of title / style / script in <head>
            } else if blank {
                return;
            } else {
                self.ensure_body();
            }
        }
        let mut owned = String::new();
        // <title> and <textarea> are RCDATA: no tags inside, but entities still decode
        // (a Google page title showed "&amp;" in the tab)
        let rcdata = raw_text && self.stack.last().map(|&n| self.doc.is_tag(n, "title") || self.doc.is_tag(n, "textarea")).unwrap_or(false);
        let text = if raw_text && !rcdata {
            t
        } else if t.contains('&') {
            decode_entities(t, false, &mut owned);
            owned.as_str()
        } else {
            t
        };
        let cleaned: String;
        let text = if text.contains('\r') || text.contains('\0') {
            cleaned = text.replace("\r\n", "\n").replace('\r', "\n").replace('\0', "");
            cleaned.as_str()
        } else {
            text
        };
        self.insert_text(text);
    }

    pub fn finish(&mut self) {
        self.ensure_body();
    }
}

/// Parses a full document.
pub fn parse(src: &str) -> Document {
    let mut doc = Document::new();
    parse_into(&mut doc, src);
    doc
}

pub fn parse_into(doc: &mut Document, src: &str) {
    let mut b = Builder::new(doc);
    build_from(&mut b, src);
}

/// Parses `src` as a full HTML document into a new detached `Document` node in the same
/// arena (an `<iframe srcdoc>` or a loaded frame `src`). Returns the child document node;
/// its document element is its first element child.
pub fn parse_child_document(doc: &mut Document, src: &str) -> NodeId {
    // The child's quirks mode is not tracked separately yet (F1a): don't let a frame
    // without a doctype flip the main document's flag.
    let saved_quirks = doc.quirks;
    let cd = doc.create_document();
    {
        let mut b = Builder::new_at(doc, cd);
        build_from(&mut b, src);
    }
    doc.quirks = saved_quirks;
    cd
}

/// Parses `src` as a full HTML document into the existing Document node `root` (its old
/// children are removed): a frame's `document.open()` / `write()`, or a frame that loads a new
/// page. The Document node itself (and its JS object) stays.
pub fn parse_document_into(doc: &mut Document, root: NodeId, src: &str) {
    let saved_quirks = doc.quirks;
    doc.remove_children(root);
    {
        let mut b = Builder::new_at(doc, root);
        build_from(&mut b, src);
    }
    doc.quirks = saved_quirks;
}

fn build_from(b: &mut Builder, src: &str) {
    let mut tok = Tokenizer { src, pos: 0, raw: None };
    let mut saw_doctype = false;
    let mut in_raw = false;
    while let Some(t) = tok.next_token() {
        match t {
            Token::Doctype(d) => {
                if !saw_doctype && b.html == NONE {
                    saw_doctype = true;
                    let dl = d.to_ascii_lowercase();
                    if !dl.starts_with("html") || dl.contains("transitional//en\"") && !dl.contains("system") || dl.contains("3.2") {
                        b.doc.quirks = dl != "html" && !dl.starts_with("html ") || dl.contains("3.2");
                    }
                    let id = b.doc.create_doctype(d);
                    let root = b.base;
                    b.doc.append_child(root, id);
                }
            }
            Token::Start { name, attrs, self_closing } => {
                in_raw = b.start_tag(name, attrs, self_closing, &mut tok);
            }
            Token::End(name) => {
                in_raw = false;
                b.end_tag(&name);
            }
            Token::Text(t) => {
                b.text(in_raw, t);
            }
            Token::Comment(c) => {
                let parent = if b.stack.is_empty() { b.base } else { b.cur() };
                let id = b.doc.create_comment(c);
                b.doc.append_child(parent, id);
            }
        }
    }
    if !saw_doctype {
        b.doc.quirks = true;
    }
    b.finish();
}

/// Parses `src` as the children of `context` (innerHTML setter). New nodes are
/// appended to `parent`.
pub fn parse_fragment(doc: &mut Document, parent: NodeId, src: &str) {
    let context = String::from(doc.tag(parent));
    let mut b = Builder::new(doc);
    // Pretend we are inside <body> with `parent` open.
    b.html = NONE;
    b.head_closed = true;
    b.body = parent;
    b.stack.push(parent);
    let mut tok = Tokenizer { src, pos: 0, raw: None };
    if is_raw_text(&context) {
        tok.raw = Some(context.clone());
    }
    let mut in_raw = tok.raw.is_some();
    while let Some(t) = tok.next_token() {
        match t {
            Token::Doctype(_) => {}
            Token::Start { name, attrs, self_closing } => {
                if matches!(name.as_str(), "html" | "head" | "body") {
                    continue;
                }
                in_raw = b.start_tag(name, attrs, self_closing, &mut tok);
            }
            Token::End(name) => {
                in_raw = false;
                if b.stack.len() > 1 {
                    b.end_tag(&name);
                }
            }
            Token::Text(t) => b.text(in_raw, t),
            Token::Comment(c) => {
                let p = b.cur();
                let id = b.doc.create_comment(c);
                b.doc.append_child(p, id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::string::ToString;

    fn tree(doc: &Document, id: NodeId, out: &mut String) {
        match &doc.node(id).data {
            NodeData::Element(e) => {
                out.push('<');
                out.push_str(&e.name);
                out.push('>');
                for c in doc.children(id) {
                    tree(doc, c, out);
                }
                out.push_str("</");
                out.push_str(&e.name);
                out.push('>');
            }
            NodeData::Text(t) => out.push_str(t),
            NodeData::Document => {
                for c in doc.children(id) {
                    tree(doc, c, out);
                }
            }
            _ => {}
        }
    }

    fn render(src: &str) -> String {
        let d = parse(src);
        let mut s = String::new();
        tree(&d, d.root, &mut s);
        s
    }

    #[test]
    fn malformed_markup_with_multibyte_text() {
        for s in ["<!Привет>", "<!日本語>", "<!-x日本語日本語>", "<!ab😀😀"] {
            parse(s);
        }
        for s in ["</日本", "</é", "</😀", "</", "</ x"] {
            parse(s);
        }
        let doc = parse("<!Привет><p>ok</p></日本>");
        assert!(doc.text_content(doc.root).contains("ok"));
        let doc = parse("<!DocType html><p>ok</p>");
        assert_eq!(doc.text_content(doc.root), "ok");
    }

    /// Cut markup at every character: each token kind has to cope with the source ending inside it.
    #[test]
    fn truncated_multibyte_markup() {
        let page = "<!doctype html é><!é日本語><!--日--><?日?></日本><svg><![CDATA[日]]></svg><p id=日 title='é' b=\"😀\">&日&#x65e5;&é</p日><title>日</title><style>é</style>日";
        for (i, _) in page.char_indices() {
            parse(&page[..i]);
            parse(&page[i..]);
        }
        parse(page);
    }

    #[test]
    fn implied_structure() {
        assert_eq!(render("<title>T</title><p>Hi"), "<html><head><title>T</title></head><body><p>Hi</p></body></html>");
        assert_eq!(render("Hello"), "<html><head></head><body>Hello</body></html>");
    }

    #[test]
    fn p_autoclose() {
        assert_eq!(render("<p>a<p>b<div>c</div>"), "<html><head></head><body><p>a</p><p>b</p><div>c</div></body></html>");
    }

    #[test]
    fn lists_and_tables() {
        assert_eq!(render("<ul><li>a<li>b</ul>"), "<html><head></head><body><ul><li>a</li><li>b</li></ul></body></html>");
        assert_eq!(
            render("<table><tr><td>1<td>2<tr><td>3</table>"),
            "<html><head></head><body><table><tbody><tr><td>1</td><td>2</td></tr><tr><td>3</td></tr></tbody></table></body></html>"
        );
    }

    #[test]
    fn foster_parenting() {
        assert_eq!(render("<table>x<tr><td>1</td></tr></table>"), "<html><head></head><body>x<table><tbody><tr><td>1</td></tr></tbody></table></body></html>");
    }

    #[test]
    fn raw_text_and_entities() {
        let d = parse("<script>if (a<b) x='</div>';</script><p>&amp;&lt;&copy &notit; &#x41;&#65;</p>");
        let s = d.first_by_tag(d.root, "script");
        assert_eq!(d.text_content(s), "if (a<b) x='</div>';");
        let p = d.first_by_tag(d.root, "p");
        assert_eq!(d.text_content(p), "&<\u{a9} \u{ac}it; AA");
    }

    #[test]
    fn attributes() {
        let d = parse("<a href='x?a=1&amp;b=2' class=\"one  two\" id=main data-x=y>t</a>");
        let a = d.first_by_tag(d.root, "a");
        let e = d.element(a).unwrap();
        assert_eq!(e.attr("href"), Some("x?a=1&b=2"));
        assert_eq!(e.classes.len(), 2);
        assert_eq!(e.id, "main");
        assert_eq!(e.attr("data-x"), Some("y"));
    }

    #[test]
    fn svg_self_closing() {
        let d = parse("<p><svg><path d='M0'/><circle/></svg>after</p>");
        let p = d.first_by_tag(d.root, "p");
        assert_eq!(d.text_content(p), "after");
        let svg = d.first_by_tag(d.root, "svg");
        assert_eq!(d.children(svg).count(), 2);
    }

    #[test]
    fn misnested_formatting() {
        assert_eq!(render("<b>1<p>2</b>3</p>"), "<html><head></head><body><b>1<p>23</p></b></body></html>");
    }

    #[test]
    fn head_elements_after_head() {
        let d = parse("<html><head><meta charset=utf-8><link rel=stylesheet href=a.css></head><body><h1>x</h1></body></html>");
        assert_eq!(d.element_children(d.head()).count(), 2);
        assert_eq!(d.title(), "");
        assert_eq!(d.text_content(d.body()), "x");
    }

    #[test]
    fn fragment_and_serialize() {
        let mut d = parse("<div id=a></div>");
        let a = d.get_element_by_id("a");
        parse_fragment(&mut d, a, "<b>hi</b> <i>there");
        assert_eq!(d.inner_html(a), "<b>hi</b> <i>there</i>");
        assert_eq!(d.outer_html(a).to_string(), "<div id=\"a\"><b>hi</b> <i>there</i></div>");
    }

    #[test]
    fn select_options() {
        assert_eq!(
            render("<select><option>a<option>b</select>"),
            "<html><head></head><body><select><option>a</option><option>b</option></select></body></html>"
        );
    }
}
