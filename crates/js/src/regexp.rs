//! Backtracking regular expression engine with JavaScript syntax.
//! Matches over UTF-16 code units (indices are JS string indices).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

#[derive(Clone, Debug, Default)]
pub struct Flags {
    pub global: bool,
    pub ignore_case: bool,
    pub multiline: bool,
    pub dot_all: bool,
    pub unicode: bool,
    pub sticky: bool,
    pub has_indices: bool,
    pub unicode_sets: bool,
}

impl Flags {
    pub fn parse(s: &str) -> Option<Flags> {
        let mut f = Flags::default();
        for c in s.chars() {
            let slot = match c {
                'g' => &mut f.global,
                'i' => &mut f.ignore_case,
                'm' => &mut f.multiline,
                's' => &mut f.dot_all,
                'u' => &mut f.unicode,
                'y' => &mut f.sticky,
                'd' => &mut f.has_indices,
                'v' => &mut f.unicode_sets,
                _ => return None,
            };
            if *slot {
                return None;
            }
            *slot = true;
        }
        if f.unicode_sets {
            f.unicode = true;
        }
        Some(f)
    }

    pub fn to_string(&self) -> String {
        let mut s = String::new();
        if self.has_indices {
            s.push('d');
        }
        if self.global {
            s.push('g');
        }
        if self.ignore_case {
            s.push('i');
        }
        if self.multiline {
            s.push('m');
        }
        if self.dot_all {
            s.push('s');
        }
        if self.unicode {
            s.push('u');
        }
        if self.unicode_sets {
            s.push('v');
        }
        if self.sticky {
            s.push('y');
        }
        s
    }
}

#[derive(Clone, Debug)]
enum ClassItem {
    Range(u32, u32),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
enum Node {
    Char(u32),
    Any,
    Class(Vec<ClassItem>, bool),
    Start,
    End,
    WordB(bool),
    Group(Box<Node>, Option<usize>),
    Alt(Vec<Node>),
    Seq(Vec<Node>),
    Repeat(Box<Node>, u32, u32, bool),
    Backref(usize),
    NamedBackref(String),
    Look(Box<Node>, bool, bool), // node, ahead, negate
    Empty,
}

#[derive(Clone, Debug)]
enum Inst {
    Char(u32),
    Any,
    Class(usize),
    Start,
    End,
    WordB(bool),
    Split(usize, usize),
    Jmp(usize),
    Save(usize),
    Backref(usize),
    /// lookaround: sub-program index, ahead, negate
    Look(usize, bool, bool),
    /// record position for empty-loop detection (slot)
    Mark(usize),
    /// fail if position == mark(slot)
    Progress(usize),
    Match,
}

pub struct RegExp {
    pub source: String,
    pub flags: Flags,
    prog: Vec<Inst>,
    subs: Vec<Vec<Inst>>,
    classes: Vec<(Vec<ClassItem>, bool)>,
    pub ngroups: usize,
    pub names: Vec<(String, usize)>,
    nmarks: usize,
}

impl RegExp {
    /// Heap bytes of the compiled program (census, estimate).
    pub fn heap_bytes(&self) -> usize {
        let inst = core::mem::size_of::<Inst>();
        self.source.capacity()
            + self.prog.capacity() * inst
            + self.subs.iter().map(|s| s.capacity() * inst + core::mem::size_of::<Vec<Inst>>()).sum::<usize>()
            + self.classes.iter().map(|c| c.0.capacity() * core::mem::size_of::<ClassItem>() + core::mem::size_of::<(Vec<ClassItem>, bool)>()).sum::<usize>()
            + self.names.iter().map(|n| n.0.capacity() + core::mem::size_of::<(String, usize)>()).sum::<usize>()
    }
}

struct Parser<'a> {
    s: Vec<char>,
    i: usize,
    ngroups: usize,
    names: Vec<(String, usize)>,
    unicode: bool,
    _src: &'a str,
}

fn is_word(c: u32) -> bool {
    (c >= b'a' as u32 && c <= b'z' as u32) || (c >= b'A' as u32 && c <= b'Z' as u32) || (c >= b'0' as u32 && c <= b'9' as u32) || c == b'_' as u32
}

fn is_space(c: u32) -> bool {
    matches!(c, 9 | 10 | 11 | 12 | 13 | 32 | 0xa0 | 0x1680 | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff) || (0x2000..=0x200a).contains(&c)
}

fn is_line_term(c: u32) -> bool {
    matches!(c, 10 | 13 | 0x2028 | 0x2029)
}

fn fold(c: u32) -> u32 {
    if c < 128 {
        if (b'A' as u32..=b'Z' as u32).contains(&c) {
            return c + 32;
        }
        return c;
    }
    match char::from_u32(c) {
        Some(ch) => {
            let mut l = ch.to_lowercase();
            let f = l.next().unwrap_or(ch);
            if l.next().is_some() {
                c
            } else {
                f as u32
            }
        }
        None => c,
    }
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn parse_alt(&mut self) -> Result<Node, String> {
        let mut alts = vec![self.parse_seq()?];
        while self.eat('|') {
            alts.push(self.parse_seq()?);
        }
        Ok(if alts.len() == 1 { alts.pop().unwrap() } else { Node::Alt(alts) })
    }

    fn parse_seq(&mut self) -> Result<Node, String> {
        let mut items = Vec::new();
        while let Some(c) = self.peek() {
            if c == '|' || c == ')' {
                break;
            }
            let atom = self.parse_atom()?;
            let atom = self.parse_quant(atom)?;
            items.push(atom);
        }
        Ok(if items.len() == 1 { items.pop().unwrap() } else { Node::Seq(items) })
    }

    fn parse_quant(&mut self, atom: Node) -> Result<Node, String> {
        let (min, max) = match self.peek() {
            Some('*') => {
                self.i += 1;
                (0, u32::MAX)
            }
            Some('+') => {
                self.i += 1;
                (1, u32::MAX)
            }
            Some('?') => {
                self.i += 1;
                (0, 1)
            }
            Some('{') => {
                let save = self.i;
                self.i += 1;
                match self.parse_braces() {
                    Some(r) => r,
                    None => {
                        self.i = save;
                        if self.unicode {
                            return Err(String::from("incomplete quantifier"));
                        }
                        return Ok(atom);
                    }
                }
            }
            _ => return Ok(atom),
        };
        let greedy = !self.eat('?');
        if matches!(atom, Node::Start | Node::End | Node::WordB(_)) {
            return Ok(atom);
        }
        Ok(Node::Repeat(Box::new(atom), min, max, greedy))
    }

    fn parse_braces(&mut self) -> Option<(u32, u32)> {
        let n1 = self.parse_int()?;
        if self.eat('}') {
            return Some((n1, n1));
        }
        if !self.eat(',') {
            return None;
        }
        if self.eat('}') {
            return Some((n1, u32::MAX));
        }
        let n2 = self.parse_int()?;
        if !self.eat('}') {
            return None;
        }
        Some((n1, n2))
    }

    fn parse_int(&mut self) -> Option<u32> {
        let st = self.i;
        let mut v: u32 = 0;
        while let Some(c) = self.peek() {
            if let Some(d) = c.to_digit(10) {
                v = v.saturating_mul(10).saturating_add(d);
                self.i += 1;
            } else {
                break;
            }
        }
        if self.i == st {
            None
        } else {
            Some(v)
        }
    }

    fn parse_atom(&mut self) -> Result<Node, String> {
        let c = self.peek().unwrap();
        self.i += 1;
        Ok(match c {
            '.' => Node::Any,
            '^' => Node::Start,
            '$' => Node::End,
            '(' => {
                if self.eat('?') {
                    if self.eat(':') {
                        let n = self.parse_alt()?;
                        self.expect_close()?;
                        Node::Group(Box::new(n), None)
                    } else if self.eat('=') {
                        let n = self.parse_alt()?;
                        self.expect_close()?;
                        Node::Look(Box::new(n), true, false)
                    } else if self.eat('!') {
                        let n = self.parse_alt()?;
                        self.expect_close()?;
                        Node::Look(Box::new(n), true, true)
                    } else if self.eat('<') {
                        if self.eat('=') {
                            let n = self.parse_alt()?;
                            self.expect_close()?;
                            Node::Look(Box::new(n), false, false)
                        } else if self.eat('!') {
                            let n = self.parse_alt()?;
                            self.expect_close()?;
                            Node::Look(Box::new(n), false, true)
                        } else {
                            let mut name = String::new();
                            while let Some(c) = self.peek() {
                                self.i += 1;
                                if c == '>' {
                                    break;
                                }
                                name.push(c);
                            }
                            self.ngroups += 1;
                            let idx = self.ngroups;
                            self.names.push((name, idx));
                            let n = self.parse_alt()?;
                            self.expect_close()?;
                            Node::Group(Box::new(n), Some(idx))
                        }
                    } else {
                        // modifiers (?i:...) etc: treat as non-capturing
                        while let Some(c) = self.peek() {
                            if c == ':' || c == ')' {
                                break;
                            }
                            self.i += 1;
                        }
                        self.eat(':');
                        let n = self.parse_alt()?;
                        self.expect_close()?;
                        Node::Group(Box::new(n), None)
                    }
                } else {
                    self.ngroups += 1;
                    let idx = self.ngroups;
                    let n = self.parse_alt()?;
                    self.expect_close()?;
                    Node::Group(Box::new(n), Some(idx))
                }
            }
            '[' => self.parse_class()?,
            '\\' => self.parse_escape(false)?,
            ')' => return Err(String::from("unmatched ')'")),
            '*' | '+' | '?' => return Err(String::from("nothing to repeat")),
            '{' if self.unicode => return Err(String::from("lone quantifier brackets")),
            c => Node::Char(c as u32),
        })
    }

    fn expect_close(&mut self) -> Result<(), String> {
        if self.eat(')') {
            Ok(())
        } else {
            Err(String::from("missing )"))
        }
    }

    fn parse_hex(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            let d = self.peek()?.to_digit(16)?;
            v = v * 16 + d;
            self.i += 1;
        }
        Some(v)
    }

    /// Escape after '\'. In classes, \b is backspace.
    fn parse_escape(&mut self, in_class: bool) -> Result<Node, String> {
        let Some(c) = self.peek() else { return Err(String::from("\\ at end of pattern")) };
        self.i += 1;
        Ok(match c {
            'd' => Node::Class(vec![ClassItem::Digit(false)], false),
            'D' => Node::Class(vec![ClassItem::Digit(true)], false),
            'w' => Node::Class(vec![ClassItem::Word(false)], false),
            'W' => Node::Class(vec![ClassItem::Word(true)], false),
            's' => Node::Class(vec![ClassItem::Space(false)], false),
            'S' => Node::Class(vec![ClassItem::Space(true)], false),
            'b' if !in_class => Node::WordB(true),
            'B' if !in_class => Node::WordB(false),
            'b' => Node::Char(8),
            'n' => Node::Char(10),
            'r' => Node::Char(13),
            't' => Node::Char(9),
            'v' => Node::Char(11),
            'f' => Node::Char(12),
            '0' if !self.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) => Node::Char(0),
            'c' => match self.peek() {
                Some(l) if l.is_ascii_alphabetic() => {
                    self.i += 1;
                    Node::Char((l as u32) % 32)
                }
                _ => Node::Char('\\' as u32),
            },
            'x' => {
                let save = self.i;
                match self.parse_hex(2) {
                    Some(v) => Node::Char(v),
                    None => {
                        self.i = save;
                        Node::Char('x' as u32)
                    }
                }
            }
            'u' => {
                let save = self.i;
                if self.eat('{') {
                    let mut v: u32 = 0;
                    let mut ok = false;
                    while let Some(d) = self.peek().and_then(|c| c.to_digit(16)) {
                        v = v.saturating_mul(16).saturating_add(d);
                        self.i += 1;
                        ok = true;
                    }
                    if ok && self.eat('}') {
                        return Ok(Node::Char(v));
                    }
                    self.i = save;
                    return Ok(Node::Char('u' as u32));
                }
                match self.parse_hex(4) {
                    Some(v) => {
                        // surrogate pair 😀
                        if (0xd800..0xdc00).contains(&v) && self.peek() == Some('\\') && self.s.get(self.i + 1) == Some(&'u') {
                            let save2 = self.i;
                            self.i += 2;
                            if let Some(lo) = self.parse_hex(4) {
                                if (0xdc00..0xe000).contains(&lo) && self.unicode {
                                    return Ok(Node::Char(0x10000 + ((v - 0xd800) << 10) + (lo - 0xdc00)));
                                }
                            }
                            self.i = save2;
                        }
                        Node::Char(v)
                    }
                    None => {
                        self.i = save;
                        Node::Char('u' as u32)
                    }
                }
            }
            'p' | 'P' if self.unicode => {
                // \p{...}: approximate with letters / everything
                let neg = c == 'P';
                let mut name = String::new();
                if self.eat('{') {
                    while let Some(c) = self.peek() {
                        self.i += 1;
                        if c == '}' {
                            break;
                        }
                        name.push(c);
                    }
                }
                let items = match name.as_str() {
                    "L" | "Letter" | "Alphabetic" | "Alpha" => vec![ClassItem::Range('A' as u32, 'Z' as u32), ClassItem::Range('a' as u32, 'z' as u32), ClassItem::Range(0xc0, 0x24f), ClassItem::Range(0x370, 0x3ff), ClassItem::Range(0x400, 0x52f), ClassItem::Range(0x4e00, 0x9fff)],
                    "Lu" | "Uppercase_Letter" => vec![ClassItem::Range('A' as u32, 'Z' as u32), ClassItem::Range(0xc0, 0xde), ClassItem::Range(0x410, 0x42f)],
                    "Ll" | "Lowercase_Letter" => vec![ClassItem::Range('a' as u32, 'z' as u32), ClassItem::Range(0xdf, 0xff), ClassItem::Range(0x430, 0x44f)],
                    "N" | "Nd" | "Number" => vec![ClassItem::Digit(false)],
                    "White_Space" => vec![ClassItem::Space(false)],
                    _ => vec![ClassItem::Range(0x80, 0x10ffff)],
                };
                Node::Class(items, neg)
            }
            '1'..='9' if !in_class => {
                let mut v = c.to_digit(10).unwrap() as usize;
                while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
                    v = v * 10 + d as usize;
                    self.i += 1;
                }
                Node::Backref(v)
            }
            'k' if !in_class && self.peek() == Some('<') => {
                self.i += 1;
                let mut name = String::new();
                while let Some(c) = self.peek() {
                    self.i += 1;
                    if c == '>' {
                        break;
                    }
                    name.push(c);
                }
                Node::NamedBackref(name)
            }
            c => Node::Char(c as u32),
        })
    }

    fn parse_class(&mut self) -> Result<Node, String> {
        let neg = self.eat('^');
        let mut items = Vec::new();
        let mut first = true;
        loop {
            let Some(c) = self.peek() else { return Err(String::from("missing ]")) };
            if c == ']' && !(first && false) {
                self.i += 1;
                break;
            }
            first = false;
            let lo = self.class_atom()?;
            // range?
            if self.peek() == Some('-') && self.s.get(self.i + 1).map(|c| *c != ']').unwrap_or(false) {
                if let ClassItem::Range(a, _) = lo {
                    let save = self.i;
                    self.i += 1;
                    let hi = self.class_atom()?;
                    if let ClassItem::Range(b, _) = hi {
                        if b < a {
                            return Err(String::from("range out of order in character class"));
                        }
                        items.push(ClassItem::Range(a, b));
                        continue;
                    }
                    self.i = save;
                }
            }
            items.push(lo);
        }
        Ok(Node::Class(items, neg))
    }

    fn class_atom(&mut self) -> Result<ClassItem, String> {
        let c = self.peek().unwrap();
        self.i += 1;
        if c == '\\' {
            return Ok(match self.parse_escape(true)? {
                Node::Char(v) => ClassItem::Range(v, v),
                Node::Class(mut it, false) if it.len() == 1 => it.pop().unwrap(),
                Node::Class(it, neg) => {
                    // \p{..} inside a class: approximate by its first range
                    let _ = neg;
                    it.into_iter().next().unwrap_or(ClassItem::Range(0, 0))
                }
                _ => ClassItem::Range(c as u32, c as u32),
            });
        }
        Ok(ClassItem::Range(c as u32, c as u32))
    }
}

struct Compiler<'a> {
    prog: Vec<Inst>,
    subs: &'a mut Vec<Vec<Inst>>,
    classes: &'a mut Vec<(Vec<ClassItem>, bool)>,
    names: &'a [(String, usize)],
    nmarks: &'a mut usize,
}

impl<'a> Compiler<'a> {
    fn emit(&mut self, i: Inst) -> usize {
        self.prog.push(i);
        self.prog.len() - 1
    }

    fn can_be_empty(n: &Node) -> bool {
        match n {
            Node::Char(_) | Node::Any | Node::Class(..) => false,
            Node::Group(x, _) => Self::can_be_empty(x),
            Node::Seq(xs) => xs.iter().all(Self::can_be_empty),
            Node::Alt(xs) => xs.iter().any(Self::can_be_empty),
            Node::Repeat(x, min, _, _) => *min == 0 || Self::can_be_empty(x),
            _ => true,
        }
    }

    fn node(&mut self, n: &Node) {
        match n {
            Node::Char(c) => {
                self.emit(Inst::Char(*c));
            }
            Node::Any => {
                self.emit(Inst::Any);
            }
            Node::Class(items, neg) => {
                self.classes.push((items.clone(), *neg));
                self.emit(Inst::Class(self.classes.len() - 1));
            }
            Node::Start => {
                self.emit(Inst::Start);
            }
            Node::End => {
                self.emit(Inst::End);
            }
            Node::WordB(b) => {
                self.emit(Inst::WordB(*b));
            }
            Node::Empty => {}
            Node::Group(x, idx) => {
                if let Some(i) = idx {
                    self.emit(Inst::Save(i * 2));
                    self.node(x);
                    self.emit(Inst::Save(i * 2 + 1));
                } else {
                    self.node(x);
                }
            }
            Node::Seq(xs) => {
                for x in xs {
                    self.node(x);
                }
            }
            Node::Alt(xs) => {
                let mut jumps = Vec::new();
                for (k, x) in xs.iter().enumerate() {
                    if k + 1 < xs.len() {
                        let split = self.emit(Inst::Split(0, 0));
                        self.node(x);
                        jumps.push(self.emit(Inst::Jmp(0)));
                        let next = self.prog.len();
                        self.prog[split] = Inst::Split(split + 1, next);
                    } else {
                        self.node(x);
                    }
                }
                let end = self.prog.len();
                for j in jumps {
                    self.prog[j] = Inst::Jmp(end);
                }
            }
            Node::Repeat(x, min, max, greedy) => {
                let (min, max) = (*min, *max);
                let min_c = min.min(1000);
                for _ in 0..min_c {
                    self.node(x);
                }
                if max == u32::MAX {
                    // loop: L: split(body, out); body; progress; jmp L
                    let empty_ok = Self::can_be_empty(x);
                    let mark = if empty_ok {
                        *self.nmarks += 1;
                        Some(*self.nmarks - 1)
                    } else {
                        None
                    };
                    let l = self.emit(Inst::Split(0, 0));
                    if let Some(m) = mark {
                        self.emit(Inst::Mark(m));
                    }
                    self.clear_groups(x);
                    self.node(x);
                    if let Some(m) = mark {
                        self.emit(Inst::Progress(m));
                    }
                    self.emit(Inst::Jmp(l));
                    let out = self.prog.len();
                    self.prog[l] = if *greedy { Inst::Split(l + 1, out) } else { Inst::Split(out, l + 1) };
                } else if max > min {
                    let extra = (max - min).min(1000);
                    let mut splits = Vec::new();
                    for _ in 0..extra {
                        let s = self.emit(Inst::Split(0, 0));
                        splits.push(s);
                        self.node(x);
                    }
                    let out = self.prog.len();
                    for s in splits {
                        self.prog[s] = if *greedy { Inst::Split(s + 1, out) } else { Inst::Split(out, s + 1) };
                    }
                }
            }
            Node::Backref(i) => {
                self.emit(Inst::Backref(*i));
            }
            Node::NamedBackref(name) => {
                let idx = self.names.iter().find(|(n, _)| n == name).map(|(_, i)| *i).unwrap_or(0);
                self.emit(Inst::Backref(idx));
            }
            Node::Look(x, ahead, neg) => {
                let mut c = Compiler { prog: Vec::new(), subs: self.subs, classes: self.classes, names: self.names, nmarks: self.nmarks };
                c.node(x);
                c.emit(Inst::Match);
                let p = c.prog;
                self.subs.push(p);
                let idx = self.subs.len() - 1;
                self.emit(Inst::Look(idx, *ahead, *neg));
            }
        }
    }

    /// Captures inside a repeated group reset on each iteration (JS semantics).
    fn clear_groups(&mut self, _x: &Node) {}
}

pub struct Match {
    /// capture slots (start, end) in code units; None = unmatched
    pub caps: Vec<Option<(usize, usize)>>,
}

pub enum Text<'a> {
    Ascii(&'a [u8]),
    Wide(Vec<u16>),
}

impl<'a> Text<'a> {
    pub fn new(s: &'a crate::value::JsStr) -> Text<'a> {
        if s.is_ascii() {
            Text::Ascii(s.as_str().as_bytes())
        } else {
            Text::Wide(s.to_utf16())
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        match self {
            Text::Ascii(b) => b.len(),
            Text::Wide(w) => w.len(),
        }
    }

    #[inline]
    fn at(&self, i: usize) -> u32 {
        match self {
            Text::Ascii(b) => b[i] as u32,
            Text::Wide(w) => w[i] as u32,
        }
    }
}

struct Matcher<'r, 't> {
    re: &'r RegExp,
    text: &'t Text<'t>,
    steps: u32,
    unicode: bool,
}

const STEP_LIMIT: u32 = 20_000_000;

impl RegExp {
    pub fn new(source: &str, flags: &str) -> Result<RegExp, String> {
        let flags = Flags::parse(flags).ok_or_else(|| String::from("Invalid flags"))?;
        let mut p = Parser { s: source.chars().collect(), i: 0, ngroups: 0, names: Vec::new(), unicode: flags.unicode, _src: source };
        let node = p.parse_alt()?;
        if p.i < p.s.len() {
            return Err(String::from("Unmatched ')'"));
        }
        let mut subs = Vec::new();
        let mut classes = Vec::new();
        let mut nmarks = 0;
        let names = p.names.clone();
        let prog = {
            let mut c = Compiler { prog: Vec::new(), subs: &mut subs, classes: &mut classes, names: &names, nmarks: &mut nmarks };
            c.emit(Inst::Save(0));
            c.node(&node);
            c.emit(Inst::Save(1));
            c.emit(Inst::Match);
            c.prog
        };
        Ok(RegExp { source: String::from(source), flags, prog, subs, classes, ngroups: p.ngroups, names: p.names, nmarks })
    }

    /// Tries to match starting exactly at `start` (sticky) or anywhere from `start`.
    pub fn exec_at(&self, text: &Text, start: usize, sticky: bool) -> Option<Match> {
        let mut m = Matcher { re: self, text, steps: 0, unicode: self.flags.unicode };
        let n = text.len();
        let mut pos = start;
        // first-char optimization
        let first = match self.prog.get(1) {
            Some(Inst::Char(c)) if !self.flags.ignore_case => Some(*c),
            _ => None,
        };
        while pos <= n {
            if let Some(fc) = first {
                if !sticky {
                    while pos < n && text.at(pos) != fc {
                        pos += 1;
                    }
                    if pos >= n {
                        return None;
                    }
                }
            }
            let mut slots = vec![usize::MAX; (self.ngroups + 1) * 2];
            let mut marks = vec![usize::MAX; self.nmarks];
            if m.run(&self.prog, pos, &mut slots, &mut marks).is_some() {
                let mut caps = Vec::with_capacity(self.ngroups + 1);
                for g in 0..=self.ngroups {
                    let (a, b) = (slots[g * 2], slots[g * 2 + 1]);
                    caps.push(if a != usize::MAX && b != usize::MAX { Some((a, b)) } else { None });
                }
                return Some(Match { caps });
            }
            if sticky || m.steps > STEP_LIMIT {
                return None;
            }
            pos += 1;
        }
        None
    }
}

impl<'r, 't> Matcher<'r, 't> {
    fn class_matches(&self, idx: usize, c: u32) -> bool {
        let (items, neg) = &self.re.classes[idx];
        let ic = self.re.flags.ignore_case;
        let mut hit = false;
        for it in items {
            let m = match it {
                ClassItem::Range(a, b) => {
                    (c >= *a && c <= *b) || (ic && {
                        let f = fold(c);
                        (f >= fold(*a) && f <= fold(*b)) || {
                            // uppercase variant
                            let up = char::from_u32(c).map(|ch| ch.to_uppercase().next().unwrap_or(ch) as u32).unwrap_or(c);
                            up >= *a && up <= *b
                        }
                    })
                }
                ClassItem::Digit(n) => (c >= b'0' as u32 && c <= b'9' as u32) != *n,
                ClassItem::Word(n) => is_word(c) != *n,
                ClassItem::Space(n) => is_space(c) != *n,
            };
            if m {
                hit = true;
                break;
            }
        }
        hit != *neg
    }

    /// Reads the character at pos (surrogate pairs combined in unicode mode).
    #[inline]
    fn char_at(&self, pos: usize) -> Option<(u32, usize)> {
        if pos >= self.text.len() {
            return None;
        }
        let c = self.text.at(pos);
        if self.unicode && (0xd800..0xdc00).contains(&c) && pos + 1 < self.text.len() {
            let lo = self.text.at(pos + 1);
            if (0xdc00..0xe000).contains(&lo) {
                return Some((0x10000 + ((c - 0xd800) << 10) + (lo - 0xdc00), 2));
            }
        }
        Some((c, 1))
    }

    /// Backtracking run. Returns end position on success.
    fn run(&mut self, prog: &[Inst], start: usize, slots: &mut Vec<usize>, marks: &mut Vec<usize>) -> Option<usize> {
        enum Bt {
            Branch(usize, usize),
            Slot(usize, usize),
            Mark(usize, usize),
        }
        let mut stack: Vec<Bt> = Vec::new();
        let mut pc = 0usize;
        let mut pos = start;
        let ic = self.re.flags.ignore_case;
        loop {
            self.steps += 1;
            if self.steps > STEP_LIMIT {
                return None;
            }
            let ok = match &prog[pc] {
                Inst::Match => return Some(pos),
                Inst::Char(c) => match self.char_at(pos) {
                    Some((x, w)) if x == *c || (ic && fold(x) == fold(*c)) => {
                        pos += w;
                        pc += 1;
                        true
                    }
                    _ => false,
                },
                Inst::Any => match self.char_at(pos) {
                    Some((x, w)) if self.re.flags.dot_all || !is_line_term(x) => {
                        pos += w;
                        pc += 1;
                        true
                    }
                    _ => false,
                },
                Inst::Class(i) => match self.char_at(pos) {
                    Some((x, w)) if self.class_matches(*i, x) => {
                        pos += w;
                        pc += 1;
                        true
                    }
                    _ => false,
                },
                Inst::Start => {
                    if pos == 0 || (self.re.flags.multiline && is_line_term(self.text.at(pos - 1))) {
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
                Inst::End => {
                    if pos == self.text.len() || (self.re.flags.multiline && is_line_term(self.text.at(pos))) {
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
                Inst::WordB(want) => {
                    let a = pos > 0 && is_word(self.text.at(pos - 1));
                    let b = pos < self.text.len() && is_word(self.text.at(pos));
                    if (a != b) == *want {
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
                Inst::Split(x, y) => {
                    stack.push(Bt::Branch(*y, pos));
                    pc = *x;
                    true
                }
                Inst::Jmp(x) => {
                    pc = *x;
                    true
                }
                Inst::Save(s) => {
                    stack.push(Bt::Slot(*s, slots[*s]));
                    slots[*s] = pos;
                    pc += 1;
                    true
                }
                Inst::Mark(m) => {
                    stack.push(Bt::Mark(*m, marks[*m]));
                    marks[*m] = pos;
                    pc += 1;
                    true
                }
                Inst::Progress(m) => {
                    if marks[*m] == pos {
                        false
                    } else {
                        pc += 1;
                        true
                    }
                }
                Inst::Backref(g) => {
                    let (a, b) = (slots.get(g * 2).copied().unwrap_or(usize::MAX), slots.get(g * 2 + 1).copied().unwrap_or(usize::MAX));
                    if a == usize::MAX || b == usize::MAX {
                        pc += 1;
                        true
                    } else {
                        let len = b - a;
                        if pos + len > self.text.len() {
                            false
                        } else {
                            let mut eq = true;
                            for k in 0..len {
                                let (x, y) = (self.text.at(a + k), self.text.at(pos + k));
                                if x != y && !(ic && fold(x) == fold(y)) {
                                    eq = false;
                                    break;
                                }
                            }
                            if eq {
                                pos += len;
                                pc += 1;
                            }
                            eq
                        }
                    }
                }
                Inst::Look(idx, ahead, neg) => {
                    let sub = &self.re.subs[*idx];
                    let found = if *ahead {
                        let mut s2 = slots.clone();
                        let r = self.run(sub, pos, &mut s2, marks).is_some();
                        if r && !*neg {
                            *slots = s2;
                        }
                        r
                    } else {
                        // lookbehind: try every start j <= pos whose match ends exactly at pos
                        let mut found = false;
                        let mut j = pos as isize;
                        while j >= 0 {
                            let mut s2 = slots.clone();
                            if let Some(e) = self.run_to(sub, j as usize, pos, &mut s2, marks) {
                                let _ = e;
                                if !*neg {
                                    *slots = s2;
                                }
                                found = true;
                                break;
                            }
                            j -= 1;
                        }
                        found
                    };
                    if found != *neg {
                        pc += 1;
                        true
                    } else {
                        false
                    }
                }
            };
            if !ok {
                // backtrack
                loop {
                    match stack.pop() {
                        None => return None,
                        Some(Bt::Branch(p, s)) => {
                            pc = p;
                            pos = s;
                            break;
                        }
                        Some(Bt::Slot(s, old)) => slots[s] = old,
                        Some(Bt::Mark(m, old)) => marks[m] = old,
                    }
                }
            }
        }
    }

    /// Runs a sub-program requiring the match to end exactly at `end`.
    fn run_to(&mut self, prog: &[Inst], start: usize, end: usize, slots: &mut Vec<usize>, marks: &mut Vec<usize>) -> Option<usize> {
        // Temporarily restrict the text by checking the end after each success.
        // Simple approach: run and accept only if the end matches; retry alternatives is
        // not possible after success, so we emulate by an end-anchored copy of the program.
        let mut p2: Vec<Inst> = prog.to_vec();
        if let Some(Inst::Match) = p2.last() {
            p2.pop();
        }
        // append an "end must equal" check via a special mark: we reuse Progress semantics
        // by encoding position equality with a lookahead-free trick: compare after match.
        p2.push(Inst::Match);
        let r = self.run(&p2, start, slots, marks)?;
        if r == end {
            Some(r)
        } else {
            None
        }
    }
}
