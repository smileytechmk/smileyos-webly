//! Selectors Level 4 (the commonly used parts): parsing, specificity, matching.

use super::tokenizer::Tok;
use crate::dom::{Document, NodeData, NodeId, NONE};
use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Comb {
    Descendant,
    Child,
    Next,
    Subsequent,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AttrOp {
    Exists,
    Eq,
    Includes,
    Dash,
    Prefix,
    Suffix,
    Substr,
}

#[derive(Clone, Debug)]
pub struct AttrSel {
    pub name: String,
    pub op: AttrOp,
    pub value: String,
    pub ci: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PseudoEl {
    Before,
    After,
    Marker,
    Placeholder,
    /// `::file-selector-button` / `::-webkit-file-upload-button` (V8): the button of a file input
    FileButton,
    FirstLine,
    FirstLetter,
    /// One Chrome knows that we draw nothing for (`::selection`, `::backdrop`, `::-webkit-scrollbar`, `::part()`,
    /// ...): the selector is valid, so the rest of its list still applies (Tailwind's reset), but it matches nothing.
    Other,
}

/// Pseudo-elements Chrome accepts (besides ours and any `::-webkit-*`); a list with another one is dropped whole,
/// as in Chrome (`::-moz-selection` kills its rule there too).
fn chrome_pseudo_element(n: &str) -> bool {
    matches!(
        n,
        "backdrop" | "selection" | "file-selector-button" | "grammar-error" | "spelling-error" | "target-text" | "view-transition"
            | "cue" | "cue-region" | "details-content" | "scroll-marker" | "scroll-marker-group" | "column" | "checkmark"
            | "picker-icon" | "search-text" | "first-line-inherited" | "permission-icon"
    ) || (n.starts_with("-webkit-") && n.len() > 8)
}

fn chrome_pseudo_element_fn(n: &str) -> bool {
    matches!(
        n,
        "part" | "slotted" | "cue" | "cue-region" | "highlight" | "view-transition-group" | "view-transition-image-pair"
            | "view-transition-old" | "view-transition-new" | "scroll-button" | "picker" | "scroll-marker-group"
    )
}

#[derive(Clone, Debug)]
pub enum Pseudo {
    FirstChild,
    LastChild,
    OnlyChild,
    NthChild(i32, i32, Option<Box<Vec<Selector>>>),
    NthLastChild(i32, i32),
    FirstOfType,
    LastOfType,
    OnlyOfType,
    NthOfType(i32, i32),
    NthLastOfType(i32, i32),
    Not(Box<Vec<Selector>>),
    Is(Box<Vec<Selector>>),
    Where(Box<Vec<Selector>>),
    Has(Box<Vec<Selector>>),
    Root,
    Scope,
    Empty,
    Link,
    Checked,
    Disabled,
    Enabled,
    Required,
    Optional,
    ReadOnly,
    ReadWrite,
    PlaceholderShown,
    Hover,
    Focus,
    FocusWithin,
    Active,
    Target,
    Defined,
    Never,
    Lang(String),
}

#[derive(Clone, Debug, Default)]
pub struct Compound {
    pub tag: Option<String>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSel>,
    pub pseudos: Vec<Pseudo>,
}

#[derive(Clone, Debug)]
pub struct Selector {
    /// Left to right; `combs[i]` sits between `parts[i]` and `parts[i + 1]`.
    pub parts: Vec<Compound>,
    pub combs: Vec<Comb>,
    pub spec: u32,
    pub pseudo_el: Option<PseudoEl>,
    /// `:has()` argument: starts with a combinator relative to the anchor.
    pub relative: Option<Comb>,
}

impl Selector {
    pub fn subject(&self) -> &Compound {
        self.parts.last().unwrap()
    }
}

// ------------------------------------------------------------ parsing

struct P<'a> {
    t: &'a [Tok],
    i: usize,
}

impl<'a> P<'a> {
    fn peek(&self) -> Option<&'a Tok> {
        self.t.get(self.i)
    }

    fn skip_ws(&mut self) -> bool {
        let mut any = false;
        while matches!(self.peek(), Some(Tok::Ws)) {
            self.i += 1;
            any = true;
        }
        any
    }

    /// Tokens of a function argument, up to the matching ')'.
    fn func_args(&mut self) -> &'a [Tok] {
        let start = self.i;
        let mut depth = 0;
        while let Some(t) = self.peek() {
            match t {
                Tok::LParen | Tok::Function(_) => depth += 1,
                Tok::RParen => {
                    if depth == 0 {
                        let args = &self.t[start..self.i];
                        self.i += 1;
                        return args;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            self.i += 1;
        }
        &self.t[start..]
    }
}

fn parse_nth(toks: &[Tok]) -> Option<(i32, i32, usize)> {
    // returns (a, b, tokens used)
    let mut s = String::new();
    let mut used = 0;
    for t in toks {
        match t {
            Tok::Ident(x) => {
                if x.eq_ignore_ascii_case("of") {
                    break;
                }
                s.push_str(x);
            }
            Tok::Number(v, _) => {
                if *v >= 0.0 && !s.is_empty() && !s.ends_with('+') && !s.ends_with('-') {
                    s.push('+');
                }
                push_int(&mut s, *v as i32);
            }
            Tok::Dimension(v, u) => {
                push_int(&mut s, *v as i32);
                s.push_str(u);
            }
            Tok::Delim(c) => s.push(*c),
            Tok::Ws => {}
            _ => return None,
        }
        used += 1;
    }
    let s = s.to_ascii_lowercase();
    let s = s.as_str();
    if s == "odd" {
        return Some((2, 1, used));
    }
    if s == "even" {
        return Some((2, 0, used));
    }
    if let Some(n) = s.find('n') {
        let a_str = &s[..n];
        let a = match a_str {
            "" | "+" => 1,
            "-" => -1,
            x => x.parse::<i32>().ok()?,
        };
        let rest = &s[n + 1..];
        let b = if rest.is_empty() { 0 } else { rest.trim_start_matches('+').parse::<i32>().ok()? };
        return Some((a, b, used));
    }
    Some((0, s.trim_start_matches('+').parse::<i32>().ok()?, used))
}

fn push_int(s: &mut String, v: i32) {
    use core::fmt::Write;
    let _ = write!(s, "{}", v);
}

fn parse_compound(p: &mut P, c: &mut Compound, pel: &mut Option<PseudoEl>) -> Option<bool> {
    // returns Some(true) if anything was parsed
    let mut any = false;
    match p.peek() {
        Some(Tok::Ident(n)) => {
            c.tag = Some(n.to_ascii_lowercase());
            p.i += 1;
            any = true;
        }
        Some(Tok::Delim('*')) => {
            p.i += 1;
            any = true;
        }
        _ => {}
    }
    if matches!(p.peek(), Some(Tok::Delim('|'))) {
        return None;
    }
    loop {
        match p.peek() {
            Some(Tok::Hash(h, _)) => {
                c.id = Some(h.clone());
                p.i += 1;
            }
            Some(Tok::Delim('.')) => {
                p.i += 1;
                match p.peek() {
                    Some(Tok::Ident(n)) => {
                        c.classes.push(n.clone());
                        p.i += 1;
                    }
                    _ => return None,
                }
            }
            Some(Tok::LBracket) => {
                p.i += 1;
                p.skip_ws();
                let name = match p.peek() {
                    Some(Tok::Ident(n)) => n.to_ascii_lowercase(),
                    _ => return None,
                };
                p.i += 1;
                p.skip_ws();
                let mut sel = AttrSel { name, op: AttrOp::Exists, value: String::new(), ci: false };
                if let Some(Tok::Delim(d)) = p.peek() {
                    let op = match d {
                        '=' => Some(AttrOp::Eq),
                        '~' => Some(AttrOp::Includes),
                        '|' => Some(AttrOp::Dash),
                        '^' => Some(AttrOp::Prefix),
                        '$' => Some(AttrOp::Suffix),
                        '*' => Some(AttrOp::Substr),
                        _ => None,
                    }?;
                    p.i += 1;
                    if op != AttrOp::Eq {
                        if !matches!(p.peek(), Some(Tok::Delim('='))) {
                            return None;
                        }
                        p.i += 1;
                    }
                    sel.op = op;
                    p.skip_ws();
                    sel.value = match p.peek() {
                        Some(Tok::Ident(v)) | Some(Tok::Str(v)) => v.clone(),
                        Some(Tok::Number(v, _)) => {
                            let mut s = String::new();
                            push_int(&mut s, *v as i32);
                            s
                        }
                        _ => return None,
                    };
                    p.i += 1;
                    p.skip_ws();
                    if let Some(Tok::Ident(f)) = p.peek() {
                        if f.eq_ignore_ascii_case("i") {
                            sel.ci = true;
                        }
                        p.i += 1;
                        p.skip_ws();
                    }
                }
                if !matches!(p.peek(), Some(Tok::RBracket)) {
                    return None;
                }
                p.i += 1;
                c.attrs.push(sel);
            }
            Some(Tok::Colon) => {
                p.i += 1;
                let double = matches!(p.peek(), Some(Tok::Colon));
                if double {
                    p.i += 1;
                }
                match p.peek() {
                    Some(Tok::Ident(n)) => {
                        let n = n.to_ascii_lowercase();
                        p.i += 1;
                        let el = match n.as_str() {
                            "before" => Some(PseudoEl::Before),
                            "after" => Some(PseudoEl::After),
                            "marker" if double => Some(PseudoEl::Marker),
                            "placeholder" | "-webkit-input-placeholder" if double => Some(PseudoEl::Placeholder),
                            "file-selector-button" | "-webkit-file-upload-button" if double => Some(PseudoEl::FileButton),
                            "first-line" => Some(PseudoEl::FirstLine),
                            "first-letter" => Some(PseudoEl::FirstLetter),
                            x if double && chrome_pseudo_element(x) => Some(PseudoEl::Other),
                            _ => None,
                        };
                        if let Some(e) = el {
                            *pel = Some(e);
                            any = true;
                            continue;
                        }
                        if double {
                            return None;
                        }
                        let ps = match n.as_str() {
                            "first-child" => Pseudo::FirstChild,
                            "last-child" => Pseudo::LastChild,
                            "only-child" => Pseudo::OnlyChild,
                            "first-of-type" => Pseudo::FirstOfType,
                            "last-of-type" => Pseudo::LastOfType,
                            "only-of-type" => Pseudo::OnlyOfType,
                            "root" => Pseudo::Root,
                            "empty" => Pseudo::Empty,
                            "link" | "any-link" | "-webkit-any-link" => Pseudo::Link,
                            "visited" => Pseudo::Never,
                            "checked" => Pseudo::Checked,
                            "disabled" => Pseudo::Disabled,
                            "enabled" => Pseudo::Enabled,
                            "required" => Pseudo::Required,
                            "optional" => Pseudo::Optional,
                            "read-only" => Pseudo::ReadOnly,
                            "read-write" => Pseudo::ReadWrite,
                            "placeholder-shown" => Pseudo::PlaceholderShown,
                            "hover" => Pseudo::Hover,
                            "focus" | "focus-visible" => Pseudo::Focus,
                            "focus-within" => Pseudo::FocusWithin,
                            "active" => Pseudo::Active,
                            "target" | "target-within" => Pseudo::Target,
                            "defined" => Pseudo::Defined,
                            "indeterminate" | "invalid" | "valid" | "in-range" | "out-of-range" | "default" | "autofill"
                            | "fullscreen" | "modal" | "popover-open" | "user-invalid" | "user-valid" | "open" | "closed"
                            | "playing" | "paused" | "picture-in-picture" | "blank" | "scope" | "host" | "local-link"
                            | "-webkit-autofill" | "autofill-preview" | "autofill-selected" | "-webkit-full-screen"
                            | "-webkit-full-screen-ancestor" | "-webkit-full-screen-document" | "fullscreen-ancestor"
                            | "-webkit-drag" | "window-inactive" | "-internal-list-box" | "future" | "past" | "current"
                            | "muted" | "volume-locked" | "buffering" | "stalled" | "seeking" | "has-slotted" | "xr-overlay"
                            | "user-invalid-visible" | "horizontal" | "vertical" | "decrement" | "increment" | "start" | "end"
                            | "double-button" | "single-button" | "no-button" | "corner-present" | "target-current" => {
                                if n == "scope" { Pseudo::Scope } else { Pseudo::Never }
                            }
                            _ => return None,
                        };
                        c.pseudos.push(ps);
                    }
                    Some(Tok::Function(f)) => {
                        let f = f.to_ascii_lowercase();
                        p.i += 1;
                        let args = p.func_args();
                        if double {
                            // ::part(x), ::slotted(x), ::highlight(x), ::view-transition-old(x) ...: valid, never ours
                            if chrome_pseudo_element_fn(&f) {
                                *pel = Some(PseudoEl::Other);
                                any = true;
                                continue;
                            }
                            return None;
                        }
                        let ps = match f.as_str() {
                            "not" => Pseudo::Not(Box::new(parse_list(args, false)?)),
                            "is" | "matches" | "-webkit-any" | "-moz-any" => Pseudo::Is(Box::new(parse_list(args, true).unwrap_or_default())),
                            "where" => Pseudo::Where(Box::new(parse_list(args, true).unwrap_or_default())),
                            "has" => Pseudo::Has(Box::new(parse_relative_list(args)?)),
                            "nth-child" | "nth-last-child" => {
                                let (a, b, used) = parse_nth(args)?;
                                let rest = &args[used..];
                                let of = if rest.iter().any(|t| t.is_ident("of")) {
                                    let k = rest.iter().position(|t| t.is_ident("of")).unwrap();
                                    Some(Box::new(parse_list(&rest[k + 1..], false)?))
                                } else {
                                    None
                                };
                                if f == "nth-child" {
                                    Pseudo::NthChild(a, b, of)
                                } else {
                                    Pseudo::NthLastChild(a, b)
                                }
                            }
                            "nth-of-type" => {
                                let (a, b, _) = parse_nth(args)?;
                                Pseudo::NthOfType(a, b)
                            }
                            "nth-last-of-type" => {
                                let (a, b, _) = parse_nth(args)?;
                                Pseudo::NthLastOfType(a, b)
                            }
                            "lang" => Pseudo::Lang(args.iter().find_map(|t| match t {
                                Tok::Ident(s) | Tok::Str(s) => Some(s.to_ascii_lowercase()),
                                _ => None,
                            })?),
                            "dir" | "state" | "host" | "host-context" | "part" | "slotted" | "cue" | "highlight" | "view-transition-old"
                            | "view-transition-new" | "view-transition-group" => Pseudo::Never,
                            _ => return None,
                        };
                        if double {
                            return None;
                        }
                        c.pseudos.push(ps);
                    }
                    _ => return None,
                }
            }
            _ => break,
        }
        any = true;
    }
    Some(any)
}

fn specificity(parts: &[Compound]) -> u32 {
    let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
    fn list_max(l: &[Selector]) -> u32 {
        l.iter().map(|s| s.spec).max().unwrap_or(0)
    }
    for p in parts {
        if p.id.is_some() {
            a += 1;
        }
        b += p.classes.len() as u32 + p.attrs.len() as u32;
        if p.tag.is_some() {
            c += 1;
        }
        for ps in &p.pseudos {
            match ps {
                Pseudo::Where(_) => {}
                Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Has(l) => {
                    let s = list_max(l);
                    a += s / 1_000_000;
                    b += (s / 1000) % 1000;
                    c += s % 1000;
                }
                Pseudo::NthChild(_, _, Some(l)) => {
                    b += 1;
                    let s = list_max(l);
                    a += s / 1_000_000;
                    b += (s / 1000) % 1000;
                    c += s % 1000;
                }
                _ => b += 1,
            }
        }
    }
    a.min(999) * 1_000_000 + b.min(999) * 1000 + c.min(999)
}

fn parse_complex(t: &[Tok], relative: bool) -> Option<Selector> {
    let mut p = P { t, i: 0 };
    p.skip_ws();
    let mut parts = Vec::new();
    let mut combs = Vec::new();
    let mut pel = None;
    let mut rel = None;
    if relative {
        match p.peek() {
            Some(Tok::Delim('>')) => {
                rel = Some(Comb::Child);
                p.i += 1;
            }
            Some(Tok::Delim('+')) => {
                rel = Some(Comb::Next);
                p.i += 1;
            }
            Some(Tok::Delim('~')) => {
                rel = Some(Comb::Subsequent);
                p.i += 1;
            }
            _ => rel = Some(Comb::Descendant),
        }
        p.skip_ws();
    }
    loop {
        let mut c = Compound::default();
        if !parse_compound(&mut p, &mut c, &mut pel)? {
            return None;
        }
        parts.push(c);
        let ws = p.skip_ws();
        let comb = match p.peek() {
            None => break,
            Some(Tok::Delim('>')) => {
                p.i += 1;
                Comb::Child
            }
            Some(Tok::Delim('+')) => {
                p.i += 1;
                Comb::Next
            }
            Some(Tok::Delim('~')) => {
                p.i += 1;
                Comb::Subsequent
            }
            Some(_) if ws => Comb::Descendant,
            Some(_) => return None,
        };
        if pel.is_some() {
            return None;
        }
        p.skip_ws();
        combs.push(comb);
    }
    if parts.is_empty() {
        return None;
    }
    let spec = specificity(&parts) + if pel.is_some() { 1 } else { 0 };
    Some(Selector { parts, combs, spec, pseudo_el: pel, relative: rel })
}

fn split_commas(t: &[Tok]) -> Vec<&[Tok]> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut start = 0;
    for (i, tok) in t.iter().enumerate() {
        match tok {
            Tok::LParen | Tok::Function(_) | Tok::LBracket => depth += 1,
            Tok::RParen | Tok::RBracket => depth -= 1,
            Tok::Comma if depth == 0 => {
                out.push(&t[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&t[start..]);
    out
}

/// Parses a selector list. `forgiving` drops invalid entries instead of failing.
pub fn parse_list(t: &[Tok], forgiving: bool) -> Option<Vec<Selector>> {
    let mut out = Vec::new();
    for part in split_commas(t) {
        match parse_complex(part, false) {
            Some(s) => out.push(s),
            None if forgiving => {}
            None => return None,
        }
    }
    Some(out)
}

fn parse_relative_list(t: &[Tok]) -> Option<Vec<Selector>> {
    let mut out = Vec::new();
    for part in split_commas(t) {
        if let Some(s) = parse_complex(part, true) {
            out.push(s);
        }
    }
    if out.is_empty() {
        None
    } else {
        Some(out)
    }
}

// ------------------------------------------------------------ matching

/// Dynamic element state for `:hover` / `:focus` / `:target`.
#[derive(Clone, Copy, Default)]
pub struct State {
    pub hover: u32,
    pub focus: u32,
    pub active: u32,
    pub target: u32,
    /// `:scope` element (querySelector root / matches() subject); NONE = :root.
    pub scope: u32,
}

impl State {
    pub fn none() -> State {
        State { hover: NONE, focus: NONE, active: NONE, target: NONE, scope: NONE }
    }
}

fn nth_ok(a: i32, b: i32, pos: i32) -> bool {
    // pos is 1-based: exists n >= 0 with a*n + b == pos
    if a == 0 {
        return pos == b;
    }
    let d = pos - b;
    d % a == 0 && d / a >= 0
}

fn attr_ok(doc: &Document, el: NodeId, a: &AttrSel) -> bool {
    let Some(e) = doc.element(el) else { return false };
    attr_value_ok(a, e.attr(&a.name))
}

/// Does an attribute value (None = attribute absent) satisfy `[name op value]`?
pub fn attr_value_ok(a: &AttrSel, v: Option<&str>) -> bool {
    let Some(v) = v else { return false };
    let (v, want): (String, String) = if a.ci { (v.to_ascii_lowercase(), a.value.to_ascii_lowercase()) } else { (String::from(v), a.value.clone()) };
    match a.op {
        AttrOp::Exists => true,
        AttrOp::Eq => v == want,
        AttrOp::Includes => v.split_ascii_whitespace().any(|x| x == want),
        AttrOp::Dash => v == want || (v.starts_with(&want) && v.as_bytes().get(want.len()) == Some(&b'-')),
        AttrOp::Prefix => !want.is_empty() && v.starts_with(&want),
        AttrOp::Suffix => !want.is_empty() && v.ends_with(&want),
        AttrOp::Substr => !want.is_empty() && v.contains(&want),
    }
}

fn is_form_disabled(doc: &Document, el: NodeId) -> bool {
    let t = doc.tag(el);
    matches!(t, "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset") && doc.attr(el, "disabled").is_some()
}

fn pseudo_ok(doc: &Document, el: NodeId, ps: &Pseudo, st: &State) -> bool {
    match ps {
        Pseudo::FirstChild => doc.prev_element(el) == NONE,
        Pseudo::LastChild => doc.next_element(el) == NONE,
        Pseudo::OnlyChild => doc.prev_element(el) == NONE && doc.next_element(el) == NONE,
        Pseudo::NthChild(a, b, of) => {
            let mut pos = 1;
            let mut c = doc.prev_element(el);
            match of {
                Some(list) => {
                    if !list.iter().any(|s| matches(doc, el, s, st)) {
                        return false;
                    }
                    while c != NONE {
                        if list.iter().any(|s| matches(doc, c, s, st)) {
                            pos += 1;
                        }
                        c = doc.prev_element(c);
                    }
                }
                None => {
                    while c != NONE {
                        pos += 1;
                        c = doc.prev_element(c);
                    }
                }
            }
            nth_ok(*a, *b, pos)
        }
        Pseudo::NthLastChild(a, b) => {
            let mut pos = 1;
            let mut c = doc.next_element(el);
            while c != NONE {
                pos += 1;
                c = doc.next_element(c);
            }
            nth_ok(*a, *b, pos)
        }
        Pseudo::FirstOfType | Pseudo::LastOfType | Pseudo::OnlyOfType | Pseudo::NthOfType(..) | Pseudo::NthLastOfType(..) => {
            let tag = doc.tag(el);
            let count = |forward: bool| {
                let mut n = 1;
                let mut c = if forward { doc.next_element(el) } else { doc.prev_element(el) };
                while c != NONE {
                    if doc.tag(c) == tag {
                        n += 1;
                    }
                    c = if forward { doc.next_element(c) } else { doc.prev_element(c) };
                }
                n
            };
            match ps {
                Pseudo::FirstOfType => count(false) == 1,
                Pseudo::LastOfType => count(true) == 1,
                Pseudo::OnlyOfType => count(false) == 1 && count(true) == 1,
                Pseudo::NthOfType(a, b) => nth_ok(*a, *b, count(false)),
                Pseudo::NthLastOfType(a, b) => nth_ok(*a, *b, count(true)),
                _ => false,
            }
        }
        Pseudo::Not(l) => !l.iter().any(|s| matches(doc, el, s, st)),
        Pseudo::Is(l) | Pseudo::Where(l) => l.iter().any(|s| matches(doc, el, s, st)),
        Pseudo::Has(l) => l.iter().any(|s| has_match(doc, el, s, st)),
        Pseudo::Root => doc.is_root_element(el),
        Pseudo::Scope => if st.scope == NONE || st.scope == 0 { doc.is_root_element(el) } else { el == st.scope },
        Pseudo::Empty => doc.children(el).all(|c| match &doc.node(c).data {
            NodeData::Element(_) => false,
            NodeData::Text(t) => t.is_empty(),
            _ => true,
        }),
        Pseudo::Link => matches!(doc.tag(el), "a" | "area") && doc.attr(el, "href").is_some(),
        Pseudo::Checked => {
            let e = doc.element(el).unwrap();
            match e.name.as_str() {
                "input" => e.checked.unwrap_or_else(|| e.has_attr("checked")),
                "option" => e.has_attr("selected"),
                _ => false,
            }
        }
        Pseudo::Disabled => is_form_disabled(doc, el),
        Pseudo::Enabled => matches!(doc.tag(el), "button" | "input" | "select" | "textarea" | "option" | "fieldset") && !is_form_disabled(doc, el),
        Pseudo::Required => doc.attr(el, "required").is_some(),
        Pseudo::Optional => matches!(doc.tag(el), "input" | "select" | "textarea") && doc.attr(el, "required").is_none(),
        Pseudo::ReadOnly => !(matches!(doc.tag(el), "input" | "textarea") && doc.attr(el, "readonly").is_none()),
        Pseudo::ReadWrite => matches!(doc.tag(el), "input" | "textarea") && doc.attr(el, "readonly").is_none(),
        Pseudo::PlaceholderShown => {
            matches!(doc.tag(el), "input" | "textarea")
                && doc.attr(el, "placeholder").is_some()
                && doc.element(el).map(|e| e.value.as_deref().unwrap_or(e.attr("value").unwrap_or("")).is_empty()).unwrap_or(false)
        }
        Pseudo::Hover => st.hover != NONE && doc.is_ancestor(el, st.hover),
        Pseudo::Active => st.active != NONE && doc.is_ancestor(el, st.active),
        Pseudo::Focus => st.focus == el,
        Pseudo::FocusWithin => st.focus != NONE && doc.is_ancestor(el, st.focus),
        Pseudo::Target => st.target == el,
        Pseudo::Defined => true,
        Pseudo::Never => false,
        Pseudo::Lang(l) => {
            let mut c = el;
            while c != NONE {
                if let Some(v) = doc.attr(c, "lang") {
                    let v = v.to_ascii_lowercase();
                    return v == *l || v.starts_with(l.as_str()) && v.as_bytes().get(l.len()) == Some(&b'-');
                }
                c = doc.parent_element(c);
            }
            false
        }
    }
}

fn compound_ok(doc: &Document, el: NodeId, c: &Compound, st: &State) -> bool {
    let Some(e) = doc.element(el) else { return false };
    if let Some(t) = &c.tag {
        if e.foreign {
            if !e.name.eq_ignore_ascii_case(t) {
                return false;
            }
        } else if e.name != *t {
            return false;
        }
    }
    if let Some(id) = &c.id {
        if e.id != *id {
            return false;
        }
    }
    for cl in &c.classes {
        if !e.has_class(cl) {
            return false;
        }
    }
    for a in &c.attrs {
        if !attr_ok(doc, el, a) {
            return false;
        }
    }
    for ps in &c.pseudos {
        if !pseudo_ok(doc, el, ps, st) {
            return false;
        }
    }
    true
}

fn match_from(doc: &Document, el: NodeId, sel: &Selector, idx: usize, st: &State) -> bool {
    if !compound_ok(doc, el, &sel.parts[idx], st) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    match sel.combs[idx - 1] {
        Comb::Child => {
            let p = doc.parent_element(el);
            p != NONE && match_from(doc, p, sel, idx - 1, st)
        }
        Comb::Descendant => {
            let mut p = doc.parent_element(el);
            while p != NONE {
                if match_from(doc, p, sel, idx - 1, st) {
                    return true;
                }
                p = doc.parent_element(p);
            }
            false
        }
        Comb::Next => {
            let s = doc.prev_element(el);
            s != NONE && match_from(doc, s, sel, idx - 1, st)
        }
        Comb::Subsequent => {
            // When everything left of parts[idx-1] is reached through the parent chain
            // (`A > B ~ C`, `A B ~ C`, or `B ~ C`), all siblings share that chain: only
            // the nearest earlier sibling matching B needs the full check. Without this,
            // Tailwind's `.space-y-2 > :not([hidden]) ~ :not([hidden])` re-walked every
            // earlier sibling for every element (O(siblings^2), 850 ms on react.dev).
            let shared = idx == 1 || matches!(sel.combs[idx - 2], Comb::Child | Comb::Descendant);
            let mut s = doc.prev_element(el);
            while s != NONE {
                if shared {
                    if compound_ok(doc, s, &sel.parts[idx - 1], st) {
                        return match_from(doc, s, sel, idx - 1, st);
                    }
                } else if match_from(doc, s, sel, idx - 1, st) {
                    return true;
                }
                s = doc.prev_element(s);
            }
            false
        }
    }
}

/// Ancestor bloom filter (256 bits): hashes of the tags / ids / classes of all
/// ancestors of an element. A rule whose ancestor compounds need a class the
/// ancestors don't have cannot match -> skipped without walking the tree.
pub type Bloom = [u32; 8];

/// kind: b't' tag (lower-cased), b'#' id, b'.' class.
pub fn bloom_hash(kind: u8, s: &str) -> u32 {
    let mut h: u32 = 0x811c_9dc5 ^ kind as u32;
    h = h.wrapping_mul(0x0100_0193);
    for &b in s.as_bytes() {
        let b = if kind == b't' { b.to_ascii_lowercase() } else { b };
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    h
}

#[inline]
pub fn bloom_add(b: &mut Bloom, h: u32) {
    let (a, c) = (h & 255, (h >> 8) & 255);
    b[(a >> 5) as usize] |= 1 << (a & 31);
    b[(c >> 5) as usize] |= 1 << (c & 31);
}

#[inline]
pub fn bloom_has(b: &Bloom, h: u32) -> bool {
    let (a, c) = (h & 255, (h >> 8) & 255);
    b[(a >> 5) as usize] & (1 << (a & 31)) != 0 && b[(c >> 5) as usize] & (1 << (c & 31)) != 0
}

/// Up to 4 hashes that some ancestor of any matching element must carry.
/// parts[i] is an ancestor exactly when the combinator to its right is `>` or ` `
/// (whatever it attaches to is the element, an ancestor, or a sibling of one).
pub fn ancestor_hashes(sel: &Selector) -> ([u32; 4], u8) {
    let mut keys: Vec<u32> = Vec::new();
    let mut tags: Vec<u32> = Vec::new();
    anc_parts(sel, &mut keys, &mut tags, 0);
    let mut out = [0u32; 4];
    let mut n = 0usize;
    for h in keys.into_iter().chain(tags) {
        if n < 4 && !out[..n].contains(&h) {
            out[n] = h;
            n += 1;
        }
    }
    (out, n as u8)
}

/// Bloom keys of every compound that must be an ancestor of the element the
/// selector matches: parts left of a `>`/descendant step, plus the ancestors
/// required by a single-alternative :is()/:where() on the subject.
fn anc_parts(sel: &Selector, keys: &mut Vec<u32>, tags: &mut Vec<u32>, depth: u8) {
    if sel.parts.is_empty() {
        return;
    }
    for i in (0..sel.parts.len() - 1).rev() {
        if matches!(sel.combs[i], Comb::Child | Comb::Descendant) {
            anc_keys(&sel.parts[i], keys, tags, depth);
        }
    }
    if depth < 3 {
        for ps in &sel.subject().pseudos {
            if let Pseudo::Is(l) | Pseudo::Where(l) = ps {
                if l.len() == 1 {
                    anc_parts(&l[0], keys, tags, depth + 1);
                }
            }
        }
    }
}

/// Keys of one ancestor compound (it carries them itself), including those of a
/// single-alternative :is()/:where() and that alternative's own ancestors.
fn anc_keys(c: &Compound, keys: &mut Vec<u32>, tags: &mut Vec<u32>, depth: u8) {
    if let Some(id) = &c.id {
        keys.push(bloom_hash(b'#', id));
    }
    for cl in &c.classes {
        keys.push(bloom_hash(b'.', cl));
    }
    if let Some(t) = &c.tag {
        if t != "*" {
            tags.push(bloom_hash(b't', t));
        }
    }
    if depth < 3 {
        for ps in &c.pseudos {
            if let Pseudo::Is(l) | Pseudo::Where(l) = ps {
                if l.len() == 1 && !l[0].parts.is_empty() {
                    anc_keys(l[0].subject(), keys, tags, depth + 1);
                    anc_parts(&l[0], keys, tags, depth + 1);
                }
            }
        }
    }
}

/// Short text form of a selector (pseudo args elided), for logs.
pub fn sel_brief(sel: &Selector) -> String {
    let mut o = String::new();
    for (i, c) in sel.parts.iter().enumerate() {
        if i > 0 {
            o.push_str(match sel.combs[i - 1] {
                Comb::Descendant => " ",
                Comb::Child => " > ",
                Comb::Next => " + ",
                Comb::Subsequent => " ~ ",
            });
        }
        let start = o.len();
        if let Some(t) = &c.tag {
            o.push_str(t);
        }
        if let Some(id) = &c.id {
            o.push('#');
            o.push_str(id);
        }
        for cl in &c.classes {
            o.push('.');
            o.push_str(cl);
        }
        for a in &c.attrs {
            o.push('[');
            o.push_str(&a.name);
            o.push(']');
        }
        for ps in &c.pseudos {
            let d = alloc::format!("{:?}", ps);
            let name = d.split('(').next().unwrap_or("");
            o.push(':');
            o.push_str(name);
            match ps {
                Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Where(l) | Pseudo::Has(l) => {
                    o.push('(');
                    for (k, s) in l.iter().enumerate() {
                        if k > 0 {
                            o.push_str(", ");
                        }
                        o.push_str(&sel_brief(s));
                    }
                    o.push(')');
                }
                _ => {}
            }
        }
        if o.len() == start {
            o.push('*');
        }
    }
    if o.len() > 140 {
        let mut cut = 140;
        while !o.is_char_boundary(cut) {
            cut -= 1;
        }
        o.truncate(cut);
        o.push_str("...");
    }
    o
}

/// Does `el` match `sel` (ignoring any pseudo-element on it)?
pub fn matches(doc: &Document, el: NodeId, sel: &Selector, st: &State) -> bool {
    match_from(doc, el, sel, sel.parts.len() - 1, st)
}

/// Short readable form of a selector for logs (pseudo-classes as their Debug name).
pub fn summary(sel: &Selector) -> String {
    use core::fmt::Write;
    let mut out = String::new();
    for (i, c) in sel.parts.iter().enumerate() {
        if i > 0 {
            out.push_str(match sel.combs[i - 1] {
                Comb::Descendant => " ",
                Comb::Child => ">",
                Comb::Next => "+",
                Comb::Subsequent => "~",
            });
        }
        let mut any = false;
        if let Some(t) = &c.tag {
            out.push_str(t);
            any = true;
        }
        if let Some(id) = &c.id {
            let _ = write!(out, "#{}", id);
            any = true;
        }
        for cl in &c.classes {
            let _ = write!(out, ".{}", cl);
            any = true;
        }
        for a in &c.attrs {
            let _ = write!(out, "[{}]", a.name);
            any = true;
        }
        for p in &c.pseudos {
            let d = alloc::format!("{:?}", p);
            let _ = write!(out, ":{}", d.split('(').next().unwrap_or(""));
            any = true;
        }
        if !any {
            out.push('*');
        }
    }
    if let Some(pe) = &sel.pseudo_el {
        let _ = write!(out, "::{:?}", pe);
    }
    out
}

/// Cheap necessary condition for `matches`: the subject compound's tag / id / classes
/// are on `el` (attribute selectors and pseudo-classes are not checked). Lets a targeted
/// restyle skip most (element, rule) pairs before the full right-to-left match.
pub fn subject_key_ok(doc: &Document, el: NodeId, sel: &Selector) -> bool {
    let Some(e) = doc.element(el) else { return false };
    let c = sel.subject();
    if let Some(t) = &c.tag {
        if e.foreign {
            if !e.name.eq_ignore_ascii_case(t) {
                return false;
            }
        } else if e.name != *t {
            return false;
        }
    }
    if let Some(id) = &c.id {
        if e.id != *id {
            return false;
        }
    }
    c.classes.iter().all(|cl| e.has_class(cl))
}

fn has_match(doc: &Document, anchor: NodeId, rel: &Selector, st: &State) -> bool {
    // The leftmost compound is relative to `anchor` via `rel.relative`.
    let first_ok = |cand: NodeId| -> bool {
        // candidate must match the whole selector with its leftmost part at cand
        if rel.parts.len() == 1 {
            return compound_ok(doc, cand, &rel.parts[0], st);
        }
        // descendants of cand for the rest
        doc.descendants(cand).chain(core::iter::once(cand)).any(|d| doc.node(d).is_element() && {
            let sub = Selector { parts: rel.parts.clone(), combs: rel.combs.clone(), spec: 0, pseudo_el: None, relative: None };
            matches(doc, d, &sub, st) && leftmost_is(doc, d, &sub, cand, st)
        })
    };
    match rel.relative.unwrap_or(Comb::Descendant) {
        Comb::Descendant => doc.descendants(anchor).any(|d| doc.node(d).is_element() && first_ok(d)),
        Comb::Child => doc.element_children(anchor).any(first_ok),
        Comb::Next => {
            let s = doc.next_element(anchor);
            s != NONE && first_ok(s)
        }
        Comb::Subsequent => {
            let mut s = doc.next_element(anchor);
            while s != NONE {
                if first_ok(s) {
                    return true;
                }
                s = doc.next_element(s);
            }
            false
        }
    }
}

fn leftmost_is(doc: &Document, _d: NodeId, _sel: &Selector, cand: NodeId, st: &State) -> bool {
    // Approximation: the leftmost compound must match `cand` itself.
    compound_ok(doc, cand, &_sel.parts[0], st)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::tokenizer::tokenize;
    use crate::html::parse;

    fn sel(s: &str) -> Selector {
        parse_list(&tokenize(s), false).unwrap().remove(0)
    }

    fn count(html: &str, s: &str) -> usize {
        let d = parse(html);
        let se = sel(s);
        d.descendants(d.root).filter(|&n| d.node(n).is_element() && matches(&d, n, &se, &State::none())).count()
    }

    #[test]
    fn basics() {
        let h = "<div id=a class='x y'><p class=x>1</p><p>2</p><span><p>3</p></span></div>";
        assert_eq!(count(h, "p"), 3);
        assert_eq!(count(h, ".x"), 2);
        assert_eq!(count(h, "div.x.y"), 1);
        assert_eq!(count(h, "#a > p"), 2);
        assert_eq!(count(h, "#a p"), 3);
        assert_eq!(count(h, "p + p"), 1);
        assert_eq!(count(h, "p ~ span"), 1);
        assert_eq!(count(h, "p:first-child"), 2);
        assert_eq!(count(h, "p:nth-child(2)"), 1);
        assert_eq!(count(h, "p:not(.x)"), 2);
        assert_eq!(count(h, ":is(span, .x) p"), 3);
        assert_eq!(count(h, ":is(span) p"), 1);
        assert_eq!(count(h, "div:has(> span)"), 1);
        assert_eq!(count(h, "[class~=y]"), 1);
        assert_eq!(count(h, "[class^=x]"), 2);
    }

    #[test]
    fn specificity_order() {
        assert!(sel("#a").spec > sel(".a.b.c").spec);
        assert!(sel(".a").spec > sel("div p span").spec);
        assert_eq!(sel(":where(#a) p").spec, 1);
        assert_eq!(sel(":is(#a, p) p").spec, 1_000_001);
    }

    #[test]
    fn invalid() {
        assert!(parse_list(&tokenize("p:unknown-thing"), false).is_none());
        // Chrome's own pseudo-elements are valid and match nothing we draw (web-render B6); Firefox's are not
        assert!(parse_list(&tokenize("::-webkit-scrollbar"), false).unwrap()[0].pseudo_el == Some(PseudoEl::Other));
        assert!(parse_list(&tokenize("::-moz-selection"), false).is_none());
        assert!(parse_list(&tokenize(":marker"), false).is_none());
        assert!(parse_list(&tokenize("a::before"), false).unwrap()[0].pseudo_el == Some(PseudoEl::Before));
    }

    #[test]
    fn nth() {
        let h = "<ul><li>1<li>2<li>3<li>4<li>5</ul>";
        assert_eq!(count(h, "li:nth-child(odd)"), 3);
        assert_eq!(count(h, "li:nth-child(2n)"), 2);
        assert_eq!(count(h, "li:nth-child(-n+3)"), 3);
        assert_eq!(count(h, "li:nth-last-child(1)"), 1);
        assert_eq!(count(h, "li:nth-child(n+4)"), 2);
    }
}

/// Every class (`.x`), id (`#x`) and attribute name (`[x`, any change matters) a selector tests anywhere,
/// including inside :is/:where/:not/:has/:nth-child(of). A change to a class / id /
/// attribute outside this set cannot change which rules match. `*` = "anything may matter".
/// Attribute selectors go to `attrs` (by lowercase name) so a change can be tested against them.
pub fn collect_mentions(sel: &Selector, out: &mut alloc::collections::BTreeSet<String>, attrs: &mut alloc::collections::BTreeMap<String, Vec<AttrSel>>, depth: u8) {
    for c in &sel.parts {
        if let Some(id) = &c.id {
            out.insert(alloc::format!("#{}", id));
        }
        for cl in &c.classes {
            out.insert(alloc::format!(".{}", cl));
        }
        // attribute selectors are kept whole: a change only matters if it flips one of them
        for a in &c.attrs {
            let list = attrs.entry(a.name.to_ascii_lowercase()).or_default();
            if !list.iter().any(|b| b.op == a.op && b.value == a.value && b.ci == a.ci) {
                list.push(a.clone());
            }
        }
        for ps in &c.pseudos {
            let list = match ps {
                Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Where(l) | Pseudo::Has(l) => Some(l),
                Pseudo::NthChild(_, _, Some(l)) => Some(l),
                _ => None,
            };
            if let Some(l) = list {
                if depth < 8 {
                    for s in l.iter() {
                        collect_mentions(s, out, attrs, depth + 1);
                    }
                } else {
                    out.insert(String::from("*"));
                }
                continue;
            }
            let names: &[&str] = match ps {
                Pseudo::Link => &["href"],
                Pseudo::Checked => &["checked", "selected"],
                Pseudo::Disabled | Pseudo::Enabled => &["disabled"],
                Pseudo::Required | Pseudo::Optional => &["required"],
                Pseudo::ReadOnly | Pseudo::ReadWrite => &["readonly", "disabled", "contenteditable"],
                Pseudo::PlaceholderShown => &["placeholder", "value"],
                Pseudo::Lang(_) => &["lang"],
                // :target matches the element whose id is the URL fragment: only an id change
                // can flip it (was "*": every attribute change restyled Apple's whole page)
                Pseudo::Target => &["id"],
                _ => &[],
            };
            for n in names {
                if *n == "*" {
                    out.insert(String::from("*"));
                } else {
                    out.insert(alloc::format!("[{}", n));
                }
            }
        }
    }
}

/// Can this selector match one of two siblings with identical tag + attributes + form
/// state and not the other? Ancestors are shared, so only the subject's own position,
/// state (:hover...), children (:has, :empty) and a `+` / `~` right before it matter.
pub fn needs_revalidation(sel: &Selector) -> bool {
    if matches!(sel.combs.last(), Some(Comb::Next) | Some(Comb::Subsequent)) {
        return true;
    }
    let Some(subj) = sel.parts.last() else { return true };
    subj.pseudos.iter().any(|p| match p {
        Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Where(l) => l.iter().any(needs_revalidation),
        Pseudo::Link
        | Pseudo::Checked
        | Pseudo::Disabled
        | Pseudo::Enabled
        | Pseudo::Required
        | Pseudo::Optional
        | Pseudo::ReadOnly
        | Pseudo::ReadWrite
        | Pseudo::PlaceholderShown
        | Pseudo::Defined
        | Pseudo::Never
        | Pseudo::Lang(_) => false,
        _ => true,
    })
}

/// A `:has()` argument, pre-digested for DOM-change checks (`Cascade::struct_dirty`):
/// an insertion / removal can only flip `X:has(arg)` when a changed node could match
/// one of the argument's compounds - unless the argument depends on siblings.
#[derive(Clone, Debug)]
pub struct HasArg {
    pub sel: Selector,
    /// Any insertion / removal may flip it: sibling-relative (`:has(+ x)`, `.a ~ .b`),
    /// structural pseudos (`:nth-child`, `:empty` ...), nested `:has`, or a compound
    /// with no tag / id / class to check (`*`, `[x]`, `:hover`).
    pub any: bool,
    /// Depends on siblings (`:has(+ x)`, `.a ~ .b`, `:only-child`, `:empty` ... on a
    /// compound that has a tag / id / class): an insertion / removal under parent P can
    /// only flip it when P or one of P's children could match a compound.
    pub sib: bool,
    /// Per compound: the tag / id / classes a node needs to possibly match it
    /// (`:not()` / `:is()` only narrow a compound further).
    pub compounds: Vec<(Option<String>, Option<String>, Vec<String>)>,
    /// The tag / id / classes of the compound that holds this `:has()` (its anchor): only
    /// an element like that can change its `:has()` result. None = any element (`:has()`
    /// alone or on a keyless compound).
    pub anchor: Option<(Option<String>, Option<String>, Vec<String>)>,
    /// MUTDIAG (temporary): the selector this `:has()` belongs to.
    pub rule: String,
}

/// Collects every `:has()` argument of `sel` (also inside `:is/:not/:where/:nth-child(of)`).
pub fn collect_has(sel: &Selector, out: &mut Vec<HasArg>) {
    for part in &sel.parts {
        for p in &part.pseudos {
            collect_has_pseudo(sel, part, p, out);
        }
    }
}

fn collect_has_pseudo(sel: &Selector, part: &Compound, p: &Pseudo, out: &mut Vec<HasArg>) {
    match p {
        Pseudo::Has(l) => {
            let keyed = part.tag.as_ref().map(|t| t != "*").unwrap_or(false) || part.id.is_some() || !part.classes.is_empty();
            for s in l.iter() {
                let mut d = digest_has(s);
                if keyed {
                    d.anchor = Some((part.tag.clone(), part.id.clone(), part.classes.clone()));
                }
                d.rule = summary(sel);
                out.push(d);
            }
        }
        Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Where(l) | Pseudo::NthChild(_, _, Some(l)) => {
            for s in l.iter() {
                collect_has(s, out);
            }
        }
        _ => {}
    }
}

fn digest_has(s: &Selector) -> HasArg {
    let mut any = false;
    let mut sib = matches!(s.relative, Some(Comb::Next | Comb::Subsequent)) || s.combs.iter().any(|c| matches!(c, Comb::Next | Comb::Subsequent));
    let mut compounds = Vec::new();
    for part in &s.parts {
        for p in &part.pseudos {
            let direct = matches!(
                p,
                Pseudo::FirstChild
                    | Pseudo::LastChild
                    | Pseudo::OnlyChild
                    | Pseudo::NthChild(_, _, None)
                    | Pseudo::NthLastChild(..)
                    | Pseudo::FirstOfType
                    | Pseudo::LastOfType
                    | Pseudo::OnlyOfType
                    | Pseudo::NthOfType(..)
                    | Pseudo::NthLastOfType(..)
                    | Pseudo::Empty
            );
            let (a, b, has) = pseudo_structural(p);
            if direct {
                sib = true;
            } else if a || b || has {
                // sibling tests inside :is()/:not()/nth-child(of) or a nested :has(): the
                // compounds recorded here do not cover them
                any = true;
            }
        }
        if part.tag.is_none() && part.id.is_none() && part.classes.is_empty() {
            any = true;
        }
        compounds.push((part.tag.clone(), part.id.clone(), part.classes.clone()));
    }
    HasArg { sel: s.clone(), any, sib, compounds, anchor: None, rule: String::new() }
}

/// Could element `n` match some compound of `arg` (tag / id / classes only)?
pub fn has_arg_may_match(doc: &Document, n: NodeId, arg: &HasArg) -> bool {
    arg.compounds.iter().any(|k| key_may_match(doc, n, k))
}

/// Could element `n` match a compound with this tag / id / classes?
pub fn key_may_match(doc: &Document, n: NodeId, key: &(Option<String>, Option<String>, Vec<String>)) -> bool {
    let Some(e) = doc.element(n) else { return false };
    let (tag, id, classes) = key;
    tag.as_ref().map(|t| t == "*" || t.eq_ignore_ascii_case(&e.name)).unwrap_or(true)
        && id.as_ref().map(|i| *i == e.id).unwrap_or(true)
        && classes.iter().all(|c| e.classes.iter().any(|x| x == c))
}

/// What DOM insertions / removals can change for this selector:
/// (siblings of the changed node, their subtrees too, `:has()`).
pub fn structural(sel: &Selector) -> (bool, bool, bool) {
    let mut sib = false;
    let mut deep = false;
    let mut has = false;
    let last = sel.parts.len().saturating_sub(1);
    for (i, c) in sel.combs.iter().enumerate() {
        if matches!(c, Comb::Next | Comb::Subsequent) {
            if i + 1 == last {
                sib = true;
            } else {
                deep = true;
            }
        }
    }
    if matches!(sel.relative, Some(Comb::Next) | Some(Comb::Subsequent)) {
        deep = true;
    }
    for (i, part) in sel.parts.iter().enumerate() {
        for p in &part.pseudos {
            let (a, b, c) = pseudo_structural(p);
            if i == last {
                sib |= a;
            } else {
                deep |= a;
            }
            deep |= b;
            has |= c;
        }
    }
    (sib, deep, has)
}

/// Which elements a class / id / attribute change on element E can re-match this selector
/// on: 0 = only E (one compound), 1 = E's subtree (descendant / child combinators),
/// 2 = E's parent's subtree (sibling combinators, `:nth-child(.. of S)`), 3 = anywhere (`:has`).
pub fn inval_scope(sel: &Selector) -> u8 {
    let mut s = 0u8;
    if !sel.combs.is_empty() {
        s = 1;
    }
    if sel.combs.iter().any(|c| matches!(c, Comb::Next | Comb::Subsequent)) || sel.relative.is_some() {
        s = 2;
    }
    for part in &sel.parts {
        for p in &part.pseudos {
            let t = match p {
                Pseudo::Has(_) => 3,
                Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Where(l) => l.iter().map(inval_scope).max().unwrap_or(0),
                Pseudo::NthChild(_, _, Some(_)) => 2,
                _ => 0,
            };
            if t > s {
                s = t;
            }
        }
    }
    s
}

fn pseudo_structural(p: &Pseudo) -> (bool, bool, bool) {
    match p {
        Pseudo::FirstChild
        | Pseudo::LastChild
        | Pseudo::OnlyChild
        | Pseudo::NthChild(..)
        | Pseudo::NthLastChild(..)
        | Pseudo::FirstOfType
        | Pseudo::LastOfType
        | Pseudo::OnlyOfType
        | Pseudo::NthOfType(..)
        | Pseudo::NthLastOfType(..)
        | Pseudo::Empty => (true, false, false),
        Pseudo::Has(_) => (false, false, true),
        Pseudo::Not(l) | Pseudo::Is(l) | Pseudo::Where(l) => {
            let mut r = (false, false, false);
            for s in l.iter() {
                let (a, b, c) = structural(s);
                r.0 |= a;
                r.1 |= b;
                r.2 |= c;
            }
            r
        }
        _ => (false, false, false),
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    #[test]
    fn scope_limits_to_root() {
        let doc = crate::html::parse("<div class=e id=a><div class=x><p class=y></p></div></div>");
        let toks = crate::css::tokenizer::tokenize(":scope .x .y");
        let l = parse_list(&toks, false).unwrap();
        let a = doc.descendants(doc.root).find(|&n| doc.element(n).map(|e| e.id == "a").unwrap_or(false)).unwrap();
        let p = doc.descendants(doc.root).find(|&n| doc.element(n).map(|e| e.name == "p").unwrap_or(false)).unwrap();
        let st = State { scope: a, ..State::none() };
        assert!(matches(&doc, p, &l[0], &st));
        let x = doc.descendants(doc.root).find(|&n| doc.element(n).map(|e| e.has_class("x")).unwrap_or(false)).unwrap();
        let st = State { scope: x, ..State::none() };
        assert!(!matches(&doc, p, &l[0], &st));
    }
}
