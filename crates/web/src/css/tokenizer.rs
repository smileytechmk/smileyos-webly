//! CSS Syntax Level 3 tokenizer (the parts that matter for real stylesheets).

use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(String),
    Function(String),
    AtKeyword(String),
    /// `#name`; the bool says it is a valid identifier (usable as an id selector).
    Hash(String, bool),
    Str(String),
    Url(String),
    BadUrl,
    Delim(char),
    Number(f32, bool),
    Percentage(f32),
    Dimension(f32, String),
    Ws,
    Colon,
    Semicolon,
    Comma,
    LBracket,
    RBracket,
    LParen,
    RParen,
    LBrace,
    RBrace,
    Cdo,
    Cdc,
}

impl Tok {
    pub fn is_ws(&self) -> bool {
        matches!(self, Tok::Ws)
    }

    pub fn ident(&self) -> Option<&str> {
        match self {
            Tok::Ident(s) => Some(s),
            _ => None,
        }
    }

    pub fn is_ident(&self, name: &str) -> bool {
        match self {
            Tok::Ident(s) => s.eq_ignore_ascii_case(name),
            _ => false,
        }
    }

    pub fn is_delim(&self, c: char) -> bool {
        matches!(self, Tok::Delim(d) if *d == c)
    }
}

#[cfg(test)]
fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

#[cfg(test)]
fn is_name(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || c == '-'
}

/// web-render S6 (web-speed 4.3): the tokenizer works on the bytes of the text (it was a `Vec<char>` of the whole
/// sheet, 4 bytes a character, and a `String` grown a character at a time for every name and number). Every
/// character the rules look at is ASCII; a byte of 0x80 or more is part of a name (CSS: any non-ASCII character is
/// a name character) - except a non-ASCII space where a token starts, which is decoded and treated as white space
/// like `char::is_whitespace` (the tokens are the same as the old character tokenizer's: `tests` compares them).
struct Lexer<'a> {
    src: &'a str,
    b: &'a [u8],
    i: usize,
}

/// Bytes of the white space character at `b[i..]` (ASCII or Unicode), 0 = none.
#[inline]
fn ws_len(src: &str, b: &[u8], i: usize) -> usize {
    match b.get(i) {
        Some(&c) if c < 0x80 => (c as char).is_whitespace() as usize,
        Some(_) => match src.get(i..).and_then(|r| r.chars().next()) {
            Some(ch) if ch.is_whitespace() => ch.len_utf8(),
            _ => 0,
        },
        None => 0,
    }
}

/// Bytes that are part of a name (letters, digits, `_`, `-`, any byte of a non-ASCII character).
static NAME_BYTE: [bool; 256] = {
    let mut t = [false; 256];
    let mut i = 0;
    while i < 256 {
        let c = i as u8;
        t[i] = c >= 0x80 || c.is_ascii_alphanumeric() || c == b'_' || c == b'-';
        i += 1;
    }
    t
};

#[inline]
fn is_name_byte(c: u8) -> bool {
    NAME_BYTE[c as usize]
}

/// Bytes of name characters from `i` on.
#[inline]
fn name_run(b: &[u8], i: usize) -> usize {
    let rest = b.get(i..).unwrap_or(&[]);
    rest.iter().position(|&c| !NAME_BYTE[c as usize]).unwrap_or(rest.len())
}

#[inline]
fn is_name_start_byte(c: u8) -> bool {
    c >= 0x80 || c.is_ascii_alphabetic() || c == b'_'
}

impl<'a> Lexer<'a> {
    #[inline]
    fn at(&self, k: usize) -> u8 {
        self.b.get(self.i + k).copied().unwrap_or(0)
    }

    #[inline]
    fn eof(&self) -> bool {
        self.i >= self.b.len()
    }

    /// The character at the current position (decoded; '\0' at the end).
    fn char_here(&self) -> char {
        self.src.get(self.i..).and_then(|r| r.chars().next()).unwrap_or('\0')
    }

    fn valid_escape(&self, k: usize) -> bool {
        self.at(k) == b'\\' && self.at(k + 1) != b'\n' && self.i + k + 1 < self.b.len()
    }

    fn starts_ident(&self, k: usize) -> bool {
        let c = self.at(k);
        if c == b'-' {
            let d = self.at(k + 1);
            (self.i + k + 1 < self.b.len() && is_name_start_byte(d)) || d == b'-' || self.valid_escape(k + 1)
        } else if self.i + k < self.b.len() && is_name_start_byte(c) {
            true
        } else {
            c == b'\\' && self.valid_escape(k)
        }
    }

    fn starts_number(&self) -> bool {
        let c = self.at(0);
        if c == b'+' || c == b'-' {
            self.at(1).is_ascii_digit() || (self.at(1) == b'.' && self.at(2).is_ascii_digit())
        } else if c == b'.' {
            self.at(1).is_ascii_digit()
        } else {
            c.is_ascii_digit()
        }
    }

    fn escape(&mut self) -> char {
        // at the char after '\\'
        let start = self.i;
        while self.i - start < 6 && self.at(0).is_ascii_hexdigit() {
            self.i += 1;
        }
        if self.i > start {
            let v = u32::from_str_radix(&self.src[start..self.i], 16).unwrap_or(0xFFFD);
            let w = ws_len(self.src, self.b, self.i);
            if w > 0 {
                self.i += w;
            }
            return if v == 0 || v > 0x10FFFF || (0xD800..0xE000).contains(&v) { '\u{FFFD}' } else { char::from_u32(v).unwrap_or('\u{FFFD}') };
        }
        if self.eof() {
            return '\u{FFFD}';
        }
        let c = self.char_here();
        self.i += c.len_utf8();
        c
    }

    fn name(&mut self) -> String {
        let start = self.i;
        self.i += name_run(self.b, self.i);
        if !(self.at(0) == b'\\' && self.valid_escape(0)) {
            return String::from(&self.src[start..self.i]);
        }
        // with escapes: built up
        let mut s = String::from(&self.src[start..self.i]);
        loop {
            let c = self.at(0);
            if self.i < self.b.len() && is_name_byte(c) {
                let from = self.i;
                self.i += name_run(self.b, self.i);
                s.push_str(&self.src[from..self.i]);
            } else if c == b'\\' && self.valid_escape(0) {
                self.i += 1;
                s.push(self.escape());
            } else {
                return s;
            }
        }
    }

    fn number(&mut self) -> (f32, bool) {
        let start = self.i;
        let mut int = true;
        if self.at(0) == b'+' || self.at(0) == b'-' {
            self.i += 1;
        }
        while self.at(0).is_ascii_digit() {
            self.i += 1;
        }
        if self.at(0) == b'.' && self.at(1).is_ascii_digit() {
            int = false;
            self.i += 1;
            while self.at(0).is_ascii_digit() {
                self.i += 1;
            }
        }
        let c = self.at(0);
        if (c == b'e' || c == b'E') && (self.at(1).is_ascii_digit() || ((self.at(1) == b'+' || self.at(1) == b'-') && self.at(2).is_ascii_digit())) {
            int = false;
            self.i += 1;
            if self.at(0) == b'+' || self.at(0) == b'-' {
                self.i += 1;
            }
            while self.at(0).is_ascii_digit() {
                self.i += 1;
            }
        }
        (self.src[start..self.i].parse::<f32>().unwrap_or(0.0), int)
    }

    fn string(&mut self, q: u8) -> Tok {
        let mut s = String::new();
        let mut from = self.i;
        loop {
            if self.eof() {
                s.push_str(&self.src[from..self.i]);
                return Tok::Str(s);
            }
            let c = self.b[self.i];
            if c == q {
                s.push_str(&self.src[from..self.i]);
                self.i += 1;
                return Tok::Str(s);
            }
            if c == b'\n' {
                s.push_str(&self.src[from..self.i]);
                return Tok::Str(s);
            }
            if c == b'\\' {
                s.push_str(&self.src[from..self.i]);
                self.i += 1;
                if !self.eof() {
                    if self.b[self.i] == b'\n' {
                        self.i += 1;
                    } else {
                        s.push(self.escape());
                    }
                }
                from = self.i;
                continue;
            }
            self.i += 1;
        }
    }

    fn url(&mut self) -> Tok {
        loop {
            let w = ws_len(self.src, self.b, self.i);
            if w == 0 {
                break;
            }
            self.i += w;
        }
        let mut s = String::new();
        loop {
            if self.eof() {
                return Tok::Url(s);
            }
            let c = self.b[self.i];
            let w = ws_len(self.src, self.b, self.i);
            if w > 0 {
                self.i += w;
                loop {
                    let w = ws_len(self.src, self.b, self.i);
                    if w == 0 {
                        break;
                    }
                    self.i += w;
                }
                if self.at(0) == b')' || self.eof() {
                    self.i += 1;
                    return Tok::Url(s);
                }
                return self.bad_url();
            }
            match c {
                b')' => {
                    self.i += 1;
                    return Tok::Url(s);
                }
                b'"' | b'\'' | b'(' => {
                    self.i += 1;
                    return self.bad_url();
                }
                b'\\' => {
                    self.i += 1;
                    if self.valid_escape(0) || !self.eof() {
                        s.push(self.escape());
                    } else {
                        return self.bad_url();
                    }
                }
                _ => {
                    let ch = self.char_here();
                    s.push(ch);
                    self.i += ch.len_utf8();
                }
            }
        }
    }

    fn bad_url(&mut self) -> Tok {
        while !self.eof() {
            let c = self.b[self.i];
            self.i += 1;
            if c == b')' {
                break;
            }
            if c == b'\\' && !self.eof() {
                // (the character after it, whole)
                let n = self.char_here().len_utf8();
                self.i += n;
            }
        }
        Tok::BadUrl
    }

    fn ident_like(&mut self) -> Tok {
        let name = self.name();
        if self.at(0) == b'(' {
            self.i += 1;
            if name.eq_ignore_ascii_case("url") {
                let mut k = self.i;
                loop {
                    let w = ws_len(self.src, self.b, k);
                    if w == 0 {
                        break;
                    }
                    k += w;
                }
                let c = self.b.get(k).copied().unwrap_or(0);
                if c == b'"' || c == b'\'' {
                    return Tok::Function(String::from("url"));
                }
                return self.url();
            }
            return Tok::Function(name.to_ascii_lowercase());
        }
        Tok::Ident(name)
    }

    fn next(&mut self) -> Option<Tok> {
        loop {
            if self.eof() {
                return None;
            }
            let c = self.b[self.i];
            // comments
            if c == b'/' && self.at(1) == b'*' {
                self.i += 2;
                while !self.eof() && !(self.b[self.i] == b'*' && self.at(1) == b'/') {
                    self.i += 1;
                }
                self.i = (self.i + 2).min(self.b.len());
                continue;
            }
            let w = ws_len(self.src, self.b, self.i);
            if w > 0 {
                self.i += w;
                loop {
                    let w = ws_len(self.src, self.b, self.i);
                    if w == 0 {
                        break;
                    }
                    self.i += w;
                }
                return Some(Tok::Ws);
            }
            if c == b'"' || c == b'\'' {
                self.i += 1;
                return Some(self.string(c));
            }
            if self.starts_number() {
                let (v, int) = self.number();
                if self.starts_ident(0) {
                    let unit = self.name();
                    return Some(Tok::Dimension(v, unit.to_ascii_lowercase()));
                }
                if self.at(0) == b'%' {
                    self.i += 1;
                    return Some(Tok::Percentage(v));
                }
                return Some(Tok::Number(v, int));
            }
            if self.starts_ident(0) {
                return Some(self.ident_like());
            }
            self.i += 1;
            return Some(match c {
                b'#' => {
                    if (self.i < self.b.len() && is_name_byte(self.at(0))) || self.valid_escape(0) {
                        let ident = self.starts_ident(0);
                        let n = self.name();
                        Tok::Hash(n, ident)
                    } else {
                        Tok::Delim('#')
                    }
                }
                b'@' => {
                    if self.starts_ident(0) {
                        Tok::AtKeyword(self.name().to_ascii_lowercase())
                    } else {
                        Tok::Delim('@')
                    }
                }
                b'(' => Tok::LParen,
                b')' => Tok::RParen,
                b'[' => Tok::LBracket,
                b']' => Tok::RBracket,
                b'{' => Tok::LBrace,
                b'}' => Tok::RBrace,
                b':' => Tok::Colon,
                b';' => Tok::Semicolon,
                b',' => Tok::Comma,
                b'<' if self.at(0) == b'!' && self.at(1) == b'-' && self.at(2) == b'-' => {
                    self.i += 3;
                    Tok::Cdo
                }
                b'-' if self.at(0) == b'-' && self.at(1) == b'>' => {
                    self.i += 2;
                    Tok::Cdc
                }
                c => Tok::Delim(c as char),
            });
        }
    }
}

pub fn tokenize(src: &str) -> Vec<Tok> {
    let mut lx = Lexer { src, b: src.as_bytes(), i: 0 };
    // about one token every 4 bytes in real sheets
    let mut out = Vec::with_capacity(src.len() / 4 + 4);
    // inside a `unicode-range:` declaration a range (`U+1E00-1EFF`, `U+4??`) is one ident token as written: as numbers
    // `1E00` is 1 and the hex digits are lost (web-render V3)
    let mut urange = false;
    loop {
        if urange {
            let c = lx.at(0);
            if (c == b'u' || c == b'U') && lx.at(1) == b'+' && (lx.at(2).is_ascii_hexdigit() || lx.at(2) == b'?') {
                let mut r = String::from("U+");
                lx.i += 2;
                while lx.at(0).is_ascii_hexdigit() || lx.at(0) == b'?' || (lx.at(0) == b'-' && lx.at(1).is_ascii_hexdigit()) {
                    r.push(lx.at(0) as char);
                    lx.i += 1;
                    if r.len() > 16 {
                        break;
                    }
                }
                out.push(Tok::Ident(r));
                continue;
            }
        }
        let Some(t) = lx.next() else { break };
        match &t {
            Tok::Colon => {
                urange = matches!(out.iter().rev().find(|x: &&Tok| !x.is_ws()), Some(Tok::Ident(n)) if n.eq_ignore_ascii_case("unicode-range"));
            }
            Tok::Semicolon | Tok::RBrace | Tok::LBrace => urange = false,
            _ => {}
        }
        out.push(t);
    }
    out
}

/// Tokens back to text (for custom-property values and debugging).
pub fn serialize(toks: &[Tok]) -> String {
    use core::fmt::Write;
    let mut s = String::new();
    for t in toks {
        match t {
            Tok::Ident(x) => s.push_str(x),
            Tok::Function(x) => {
                s.push_str(x);
                s.push('(');
            }
            Tok::AtKeyword(x) => {
                s.push('@');
                s.push_str(x);
            }
            Tok::Hash(x, _) => {
                s.push('#');
                s.push_str(x);
            }
            Tok::Str(x) => {
                s.push('"');
                s.push_str(x);
                s.push('"');
            }
            Tok::Url(x) => {
                s.push_str("url(");
                s.push_str(x);
                s.push(')');
            }
            Tok::BadUrl => s.push_str("url()"),
            Tok::Delim(c) => s.push(*c),
            Tok::Number(v, _) => {
                let _ = write!(s, "{}", v);
            }
            Tok::Percentage(v) => {
                let _ = write!(s, "{}%", v);
            }
            Tok::Dimension(v, u) => {
                let _ = write!(s, "{}{}", v, u);
            }
            Tok::Ws => s.push(' '),
            Tok::Colon => s.push(':'),
            Tok::Semicolon => s.push(';'),
            Tok::Comma => s.push(','),
            Tok::LBracket => s.push('['),
            Tok::RBracket => s.push(']'),
            Tok::LParen => s.push('('),
            Tok::RParen => s.push(')'),
            Tok::LBrace => s.push('{'),
            Tok::RBrace => s.push('}'),
            Tok::Cdo => s.push_str("<!--"),
            Tok::Cdc => s.push_str("-->"),
        }
    }
    s
}

/// The tokenizer before web-render S6 (on characters): `tokenize` must give the same tokens.
#[cfg(test)]
pub(crate) mod reference {
    use super::*;

    struct CharLexer<'a> {
        chars: Vec<char>,
        i: usize,
        _src: &'a str,
    }

    impl<'a> CharLexer<'a> {
        fn peek(&self, k: usize) -> char {
            self.chars.get(self.i + k).copied().unwrap_or('\0')
        }

        fn eof(&self) -> bool {
            self.i >= self.chars.len()
        }

        fn valid_escape(&self, k: usize) -> bool {
            self.peek(k) == '\\' && self.peek(k + 1) != '\n' && self.i + k + 1 < self.chars.len()
        }

        fn starts_ident(&self, k: usize) -> bool {
            let c = self.peek(k);
            if c == '-' {
                let d = self.peek(k + 1);
                is_name_start(d) || d == '-' || self.valid_escape(k + 1)
            } else if is_name_start(c) {
                true
            } else {
                c == '\\' && self.valid_escape(k)
            }
        }

        fn starts_number(&self) -> bool {
            let c = self.peek(0);
            if c == '+' || c == '-' {
                self.peek(1).is_ascii_digit() || (self.peek(1) == '.' && self.peek(2).is_ascii_digit())
            } else if c == '.' {
                self.peek(1).is_ascii_digit()
            } else {
                c.is_ascii_digit()
            }
        }

        fn escape(&mut self) -> char {
            // at the char after '\\'
            let mut hex = String::new();
            while hex.len() < 6 && self.peek(0).is_ascii_hexdigit() {
                hex.push(self.peek(0));
                self.i += 1;
            }
            if !hex.is_empty() {
                if self.peek(0).is_whitespace() {
                    self.i += 1;
                }
                let v = u32::from_str_radix(&hex, 16).unwrap_or(0xFFFD);
                return if v == 0 || v > 0x10FFFF || (0xD800..0xE000).contains(&v) { '\u{FFFD}' } else { char::from_u32(v).unwrap_or('\u{FFFD}') };
            }
            if self.eof() {
                return '\u{FFFD}';
            }
            let c = self.peek(0);
            self.i += 1;
            c
        }

        fn name(&mut self) -> String {
            let mut s = String::new();
            loop {
                let c = self.peek(0);
                if is_name(c) && !self.eof() {
                    s.push(c);
                    self.i += 1;
                } else if c == '\\' && self.valid_escape(0) {
                    self.i += 1;
                    s.push(self.escape());
                } else {
                    return s;
                }
            }
        }

        fn number(&mut self) -> (f32, bool) {
            let mut s = String::new();
            let mut int = true;
            if self.peek(0) == '+' || self.peek(0) == '-' {
                s.push(self.peek(0));
                self.i += 1;
            }
            while self.peek(0).is_ascii_digit() {
                s.push(self.peek(0));
                self.i += 1;
            }
            if self.peek(0) == '.' && self.peek(1).is_ascii_digit() {
                int = false;
                s.push('.');
                self.i += 1;
                while self.peek(0).is_ascii_digit() {
                    s.push(self.peek(0));
                    self.i += 1;
                }
            }
            let c = self.peek(0);
            if (c == 'e' || c == 'E')
                && (self.peek(1).is_ascii_digit() || ((self.peek(1) == '+' || self.peek(1) == '-') && self.peek(2).is_ascii_digit()))
            {
                int = false;
                s.push('e');
                self.i += 1;
                if self.peek(0) == '+' || self.peek(0) == '-' {
                    s.push(self.peek(0));
                    self.i += 1;
                }
                while self.peek(0).is_ascii_digit() {
                    s.push(self.peek(0));
                    self.i += 1;
                }
            }
            (s.parse::<f32>().unwrap_or(0.0), int)
        }

        fn string(&mut self, q: char) -> Tok {
            let mut s = String::new();
            loop {
                if self.eof() {
                    return Tok::Str(s);
                }
                let c = self.peek(0);
                self.i += 1;
                if c == q {
                    return Tok::Str(s);
                }
                if c == '\n' {
                    self.i -= 1;
                    return Tok::Str(s);
                }
                if c == '\\' {
                    if self.eof() {
                        continue;
                    }
                    if self.peek(0) == '\n' {
                        self.i += 1;
                        continue;
                    }
                    s.push(self.escape());
                    continue;
                }
                s.push(c);
            }
        }

        fn url(&mut self) -> Tok {
            while self.peek(0).is_whitespace() && !self.eof() {
                self.i += 1;
            }
            let mut s = String::new();
            loop {
                if self.eof() {
                    return Tok::Url(s);
                }
                let c = self.peek(0);
                self.i += 1;
                match c {
                    ')' => return Tok::Url(s),
                    c if c.is_whitespace() => {
                        while self.peek(0).is_whitespace() && !self.eof() {
                            self.i += 1;
                        }
                        if self.peek(0) == ')' || self.eof() {
                            self.i += 1;
                            return Tok::Url(s);
                        }
                        return self.bad_url();
                    }
                    '"' | '\'' | '(' => return self.bad_url(),
                    '\\' => {
                        if self.valid_escape(0) || !self.eof() {
                            s.push(self.escape());
                        } else {
                            return self.bad_url();
                        }
                    }
                    c => s.push(c),
                }
            }
        }

        fn bad_url(&mut self) -> Tok {
            while !self.eof() {
                let c = self.peek(0);
                self.i += 1;
                if c == ')' {
                    break;
                }
                if c == '\\' && !self.eof() {
                    self.i += 1;
                }
            }
            Tok::BadUrl
        }

        fn ident_like(&mut self) -> Tok {
            let name = self.name();
            if self.peek(0) == '(' {
                self.i += 1;
                if name.eq_ignore_ascii_case("url") {
                    let mut k = 0;
                    while self.peek(k).is_whitespace() {
                        k += 1;
                    }
                    let c = self.peek(k);
                    if c == '"' || c == '\'' {
                        return Tok::Function(String::from("url"));
                    }
                    return self.url();
                }
                return Tok::Function(name.to_ascii_lowercase());
            }
            Tok::Ident(name)
        }

        fn next(&mut self) -> Option<Tok> {
            if self.eof() {
                return None;
            }
            let c = self.peek(0);
            // comments
            if c == '/' && self.peek(1) == '*' {
                self.i += 2;
                while !self.eof() && !(self.peek(0) == '*' && self.peek(1) == '/') {
                    self.i += 1;
                }
                self.i = (self.i + 2).min(self.chars.len());
                return self.next();
            }
            if c.is_whitespace() {
                while !self.eof() && self.peek(0).is_whitespace() {
                    self.i += 1;
                }
                return Some(Tok::Ws);
            }
            if c == '"' || c == '\'' {
                self.i += 1;
                return Some(self.string(c));
            }
            if self.starts_number() {
                let (v, int) = self.number();
                if self.starts_ident(0) {
                    let unit = self.name();
                    return Some(Tok::Dimension(v, unit.to_ascii_lowercase()));
                }
                if self.peek(0) == '%' {
                    self.i += 1;
                    return Some(Tok::Percentage(v));
                }
                return Some(Tok::Number(v, int));
            }
            if self.starts_ident(0) {
                return Some(self.ident_like());
            }
            self.i += 1;
            Some(match c {
                '#' => {
                    if is_name(self.peek(0)) || self.valid_escape(0) {
                        let ident = self.starts_ident(0);
                        let n = self.name();
                        Tok::Hash(n, ident)
                    } else {
                        Tok::Delim('#')
                    }
                }
                '@' => {
                    if self.starts_ident(0) {
                        Tok::AtKeyword(self.name().to_ascii_lowercase())
                    } else {
                        Tok::Delim('@')
                    }
                }
                '(' => Tok::LParen,
                ')' => Tok::RParen,
                '[' => Tok::LBracket,
                ']' => Tok::RBracket,
                '{' => Tok::LBrace,
                '}' => Tok::RBrace,
                ':' => Tok::Colon,
                ';' => Tok::Semicolon,
                ',' => Tok::Comma,
                '<' if self.peek(0) == '!' && self.peek(1) == '-' && self.peek(2) == '-' => {
                    self.i += 3;
                    Tok::Cdo
                }
                '-' if self.peek(0) == '-' && self.peek(1) == '>' => {
                    self.i += 2;
                    Tok::Cdc
                }
                c => Tok::Delim(c),
            })
        }
    }

    pub(crate) fn tokenize_chars(src: &str) -> Vec<Tok> {
        let mut lx = CharLexer { chars: src.chars().collect(), i: 0, _src: src };
        let mut out = Vec::new();
        // inside a `unicode-range:` declaration a range (`U+1E00-1EFF`, `U+4??`) is one ident token as written: as numbers
        // `1E00` is 1 and the hex digits are lost (web-render V3)
        let mut urange = false;
        loop {
            if urange {
                let c = lx.peek(0);
                if (c == 'u' || c == 'U') && lx.peek(1) == '+' && (lx.peek(2).is_ascii_hexdigit() || lx.peek(2) == '?') {
                    let mut r = String::from("U+");
                    lx.i += 2;
                    while lx.peek(0).is_ascii_hexdigit() || lx.peek(0) == '?' || (lx.peek(0) == '-' && lx.peek(1).is_ascii_hexdigit()) {
                        r.push(lx.peek(0));
                        lx.i += 1;
                        if r.len() > 16 {
                            break;
                        }
                    }
                    out.push(Tok::Ident(r));
                    continue;
                }
            }
            let Some(t) = lx.next() else { break };
            match &t {
                Tok::Colon => {
                    urange = matches!(out.iter().rev().find(|x: &&Tok| !x.is_ws()), Some(Tok::Ident(n)) if n.eq_ignore_ascii_case("unicode-range"));
                }
                Tok::Semicolon | Tok::RBrace | Tok::LBrace => urange = false,
                _ => {}
            }
            out.push(t);
        }
        out
    }

}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(src: &str) {
        let (a, b) = (tokenize(src), reference::tokenize_chars(src));
        if a != b {
            let k = a.iter().zip(b.iter()).position(|(x, y)| x != y).unwrap_or(a.len().min(b.len()));
            panic!("tokens differ at {} of {:?}: bytes {:?} vs chars {:?}", k, src, a.get(k), b.get(k));
        }
    }

    #[test]
    fn bytes_give_the_char_tokens() {
        for src in [
            "a{color:red}", "@media (min-width:600px){.x>p+q~r{margin:-1.5e3px .5em +3%}}", "#id.cl[attr~=\"v\"]::before{content:'\\201C\\'' }",
            "url( a.png ) url(\"b c\") url(x y) url(a\\)b) url(", "@font-face{unicode-range:U+0000-00FF,U+4??;src:url(x.woff2)}",
            "\u{00a0}a\u{00a0}b\u{3000}c", "é{ü:ñ}", "\\31 23\\ x \\0 \\110000 \\D800", "<!-- --> -->", "1e 1e+ 1e+5 .5. 5.5.5 +-5 -.5em",
            "/* unclosed", "\"unclosed\nnext", "a\\\n", "--x:{[(;)]};", "\u{0}\u{1}#\u{fffd}", "url(\u{a0}x\u{a0})", "url( 'x' )", "#-a #--a #1a #\\31",
        ] {
            same(&src.replace("\\u{00a0}", "\u{00a0}"));
        }
    }

    /// `CSS_FILES=a.css:b.css cargo test --release --features render tokenizer_on_files -- --ignored --nocapture`:
    /// the same tokens as the character tokenizer on real sheets, and both times.
    #[test]
    #[ignore]
    fn tokenizer_on_files() {
        let list = std::env::var("CSS_FILES").unwrap_or_default();
        let (mut tb, mut tc, mut tp, mut bytes) = (0u128, 0u128, 0u128, 0usize);
        for f in list.split(':').filter(|f| !f.is_empty()) {
            let Ok(raw) = std::fs::read(f) else { continue };
            let src = String::from_utf8_lossy(&raw).into_owned();
            let t0 = std::time::Instant::now();
            let a = tokenize(&src);
            let t1 = std::time::Instant::now();
            let b = reference::tokenize_chars(&src);
            let t2 = std::time::Instant::now();
            assert!(a == b, "{}: tokens differ", f);
            tb += (t1 - t0).as_micros();
            tc += (t2 - t1).as_micros();
            bytes += src.len();
            let t3 = std::time::Instant::now();
            let _ = crate::css::parse_stylesheet(&src);
            tp += (std::time::Instant::now() - t3).as_micros();
        }
        std::println!("{} KB: tokens on bytes {} us, on chars {} us; whole parse (bytes) {} us", bytes / 1024, tb, tc, tp);
    }

    #[test]
    fn bytes_give_the_char_tokens_fuzz() {
        let pieces = ["a", "Z", "-", "_", "0", "9", ".", "+", "e", "E", "%", "#", "@", "(", ")", "[", "]", "{", "}", ":", ";", ",", "'", "\"", "\\", "/", "*", " ", "\n", "\t", "\r", "\u{a0}", "\u{3000}", "\u{2028}", "é", "ж", "😀", "url(", "U+", "unicode-range", "<!--", "-->", "\u{0}", "!", "px", "1e3"];
        let mut seed = 0x1234_5678u32;
        for _ in 0..20_000 {
            let mut s = String::new();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let n = 1 + (seed >> 24) as usize % 24;
            for _ in 0..n {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                s.push_str(pieces[(seed >> 16) as usize % pieces.len()]);
            }
            same(&s);
        }
    }
}
