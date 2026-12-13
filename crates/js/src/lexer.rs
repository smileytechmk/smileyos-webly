//! Tokenizer. The parser drives it one token at a time and asks for a rescan when
//! a `/` turns out to start a regular expression or a `}` continues a template.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use crate::name::Name;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    /// Identifier or keyword. `escaped` = contained a \u escape (then it's never a keyword).
    Ident(Name, bool),
    PrivateName(Name),
    /// index into `PUNCT_TEXT` (`p!("=>")`)
    Punct(u8),
    Num(f64),
    BigInt(String),
    Str(Name),
    /// Template chunk: (cooked (None if it had an invalid escape), raw), `tail` = ends with
    /// backtick. Boxed like `Regex` (pattern, flags): every token is as big as its biggest kind.
    Template(Box<(Option<String>, String)>, bool),
    Regex(Box<(String, String)>),
    Eof,
}

impl Tok {
    /// Holds nothing on the heap (most tokens): overwriting it needs no drop.
    #[inline]
    fn is_plain(&self) -> bool {
        match self {
            Tok::Punct(_) | Tok::Num(_) | Tok::Eof => true,
            Tok::Ident(n, _) | Tok::Str(n) => n.is_inline(),
            _ => false,
        }
    }

    /// `*self = new`, without the call into the drop code when the old token is plain.
    #[inline]
    fn set(&mut self, new: Tok) {
        if self.is_plain() {
            // SAFETY: the old value owns nothing, so skipping its drop leaks nothing
            unsafe { core::ptr::write(self, new) }
        } else {
            *self = new;
        }
    }
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub start: usize,
    pub end: usize,
    /// A line terminator came before this token (for ASI and restricted productions).
    pub nl_before: bool,
    /// Line (1-based) of the token start.
    pub line: u32,
}

/// A lexer error, boxed: a `Result` of the lexer stays one word (returned in a register,
/// checked with one compare per token).
#[derive(Debug, Clone)]
pub struct LexError(Box<LexErrorInfo>);

#[derive(Debug, Clone)]
pub struct LexErrorInfo {
    pub msg: String,
    pub pos: usize,
    pub line: u32,
}

impl core::ops::Deref for LexError {
    type Target = LexErrorInfo;
    fn deref(&self) -> &LexErrorInfo {
        &self.0
    }
}

impl LexError {
    pub fn into_info(self) -> LexErrorInfo {
        *self.0
    }
}

pub struct Lexer<'a> {
    pub src: &'a str,
    b: &'a [u8],
    pub pos: usize,
    pub line: u32,
}

/// Punctuators: a token holds the index into this table (`p!("=>")` gives it at compile
/// time), so the parser compares a byte, not text (web-speed-2 R3).
pub const PUNCT_TEXT: [&str; 59] = [">>>=", ">>>", ">>=", ">>", ">=", ">", "...", ".", "===", "=>", "==", "=", "!==", "!=", "!", "**=", "*=", "**", "*", "<<=", "<=", "<<", "<", "&&=", "&&", "&=", "&", "||=", "||", "|=", "|", "??=", "??", "?.", "?", "++", "+=", "+", "--", "-=", "-", "/=", "/", "%=", "%", "^=", "^", "{", "}", "(", ")", "[", "]", ";", ",", "~", ":", "@", "#"];

/// The `PUNCT_TEXT` index of a punctuator, as a constant (also in patterns).
macro_rules! p {
    (">>>=") => {
        0u8
    };
    (">>>") => {
        1u8
    };
    (">>=") => {
        2u8
    };
    (">>") => {
        3u8
    };
    (">=") => {
        4u8
    };
    (">") => {
        5u8
    };
    ("...") => {
        6u8
    };
    (".") => {
        7u8
    };
    ("===") => {
        8u8
    };
    ("=>") => {
        9u8
    };
    ("==") => {
        10u8
    };
    ("=") => {
        11u8
    };
    ("!==") => {
        12u8
    };
    ("!=") => {
        13u8
    };
    ("!") => {
        14u8
    };
    ("**=") => {
        15u8
    };
    ("*=") => {
        16u8
    };
    ("**") => {
        17u8
    };
    ("*") => {
        18u8
    };
    ("<<=") => {
        19u8
    };
    ("<=") => {
        20u8
    };
    ("<<") => {
        21u8
    };
    ("<") => {
        22u8
    };
    ("&&=") => {
        23u8
    };
    ("&&") => {
        24u8
    };
    ("&=") => {
        25u8
    };
    ("&") => {
        26u8
    };
    ("||=") => {
        27u8
    };
    ("||") => {
        28u8
    };
    ("|=") => {
        29u8
    };
    ("|") => {
        30u8
    };
    ("??=") => {
        31u8
    };
    ("??") => {
        32u8
    };
    ("?.") => {
        33u8
    };
    ("?") => {
        34u8
    };
    ("++") => {
        35u8
    };
    ("+=") => {
        36u8
    };
    ("+") => {
        37u8
    };
    ("--") => {
        38u8
    };
    ("-=") => {
        39u8
    };
    ("-") => {
        40u8
    };
    ("/=") => {
        41u8
    };
    ("/") => {
        42u8
    };
    ("%=") => {
        43u8
    };
    ("%") => {
        44u8
    };
    ("^=") => {
        45u8
    };
    ("^") => {
        46u8
    };
    ("{") => {
        47u8
    };
    ("}") => {
        48u8
    };
    ("(") => {
        49u8
    };
    (")") => {
        50u8
    };
    ("[") => {
        51u8
    };
    ("]") => {
        52u8
    };
    (";") => {
        53u8
    };
    (",") => {
        54u8
    };
    ("~") => {
        55u8
    };
    (":") => {
        56u8
    };
    ("@") => {
        57u8
    };
    ("#") => {
        58u8
    };
}
pub(crate) use p;



/// ASCII identifier bytes: 1 = may start a name (letters, `$`, `_`), 2 = may only go on
/// (digits); 0 = ends it (and every byte of 128 or more, which takes the slow path)
static ID_BYTE: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 128 {
        let c = i as u8;
        if c.is_ascii_alphabetic() || c == b'$' || c == b'_' {
            t[i] = 1;
        } else if c.is_ascii_digit() {
            t[i] = 2;
        }
        i += 1;
    }
    t
};

/// What a token that starts with this byte is, for the fast paths of `next_into`:
/// an ASCII identifier, a punctuator that `scan_punct` reads alone (`.` only when no digit
/// follows), or anything else (`scan`).
const LEAD_OTHER: u8 = 0;
const LEAD_IDENT: u8 = 1;
const LEAD_PUNCT: u8 = 2;
static LEAD: [u8; 256] = {
    let mut t = [LEAD_OTHER; 256];
    let mut i = 0;
    while i < 128 {
        let c = i as u8;
        if c.is_ascii_alphabetic() || c == b'$' || c == b'_' {
            t[i] = LEAD_IDENT;
        } else if matches!(
            c,
            b'{' | b'}' | b'(' | b')' | b'[' | b']' | b';' | b',' | b'~' | b':' | b'@' | b'.' | b'=' | b'!' | b'*' | b'<' | b'&' | b'|' | b'>' | b'?' | b'+' | b'-' | b'/' | b'%' | b'^'
        ) {
            t[i] = LEAD_PUNCT;
        }
        i += 1;
    }
    t
};

/// Bytes `skip_trivia` may have to look at: white space, line ends, `/` (comments), `<`
/// (`<!--`), `-` (`-->`) and every byte of 128 or more (Unicode spaces and line ends)
static TRIVIA_START: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        let c = i as u8;
        if c >= 128 || matches!(c, b' ' | b'\t' | 0x0b | 0x0c | b'\n' | b'\r' | b'/' | b'<' | b'-') {
            t[i] = 1;
        }
        i += 1;
    }
    t
};

fn is_id_start(c: char) -> bool {
    c == '$' || c == '_' || c.is_ascii_alphabetic() || (c as u32 > 127 && c.is_alphabetic())
}

fn is_id_part(c: char) -> bool {
    c == '$' || c == '_' || c.is_ascii_alphanumeric() || c == '\u{200c}' || c == '\u{200d}' || (c as u32 > 127 && (c.is_alphanumeric() || is_combining(c)))
}

fn is_combining(c: char) -> bool {
    let u = c as u32;
    (0x300..=0x36f).contains(&u) || (0x1ab0..=0x1aff).contains(&u) || (0x20d0..=0x20ff).contains(&u) || (0xfe20..=0xfe2f).contains(&u)
}

fn is_ws(c: char) -> bool {
    matches!(c, '\t' | '\u{b}' | '\u{c}' | ' ' | '\u{a0}' | '\u{feff}') || (c as u32 > 127 && c.is_whitespace() && !is_lt(c))
}

fn is_lt(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

impl<'a> Lexer<'a> {
    pub fn new(src: &'a str) -> Lexer<'a> {
        let mut l = Lexer { src, b: src.as_bytes(), pos: 0, line: 1 };
        // hashbang
        if l.b.starts_with(b"#!") {
            while l.pos < l.b.len() && l.b[l.pos] != b'\n' {
                l.pos += 1;
            }
        }
        l
    }

    #[cold]
    #[inline(never)]
    fn err(&self, msg: &str) -> LexError {
        LexError(Box::new(LexErrorInfo { msg: String::from(msg), pos: self.pos, line: self.line }))
    }

    fn peek_char(&self) -> Option<char> {
        self.src[self.pos..].chars().next()
    }

    fn char_at(&self, p: usize) -> Option<char> {
        if p >= self.b.len() {
            None
        } else {
            self.src[p..].chars().next()
        }
    }

    /// Skips whitespace and comments. Returns true if a line terminator was crossed.
    fn skip_trivia(&mut self) -> Result<bool, LexError> {
        let mut nl = false;
        loop {
            if self.pos >= self.b.len() {
                return Ok(nl);
            }
            let c = self.b[self.pos];
            match c {
                b' ' | b'\t' | 0x0b | 0x0c => self.pos += 1,
                b'\n' => {
                    self.pos += 1;
                    self.line += 1;
                    nl = true;
                }
                b'\r' => {
                    self.pos += 1;
                    if self.pos < self.b.len() && self.b[self.pos] == b'\n' {
                        self.pos += 1;
                    }
                    self.line += 1;
                    nl = true;
                }
                b'/' if self.pos + 1 < self.b.len() && self.b[self.pos + 1] == b'/' => {
                    self.pos += 2;
                    while self.pos < self.b.len() {
                        let c = self.b[self.pos];
                        if c == b'\n' || c == b'\r' {
                            break;
                        }
                        if c >= 0x80 {
                            let ch = self.peek_char().unwrap();
                            if is_lt(ch) {
                                break;
                            }
                            self.pos += ch.len_utf8();
                        } else {
                            self.pos += 1;
                        }
                    }
                }
                b'/' if self.pos + 1 < self.b.len() && self.b[self.pos + 1] == b'*' => {
                    self.pos += 2;
                    loop {
                        if self.pos >= self.b.len() {
                            return Err(self.err("unterminated comment"));
                        }
                        let c = self.b[self.pos];
                        if c == b'*' && self.pos + 1 < self.b.len() && self.b[self.pos + 1] == b'/' {
                            self.pos += 2;
                            break;
                        }
                        if c == b'\n' {
                            self.line += 1;
                            nl = true;
                            self.pos += 1;
                        } else if c == b'\r' {
                            nl = true;
                            self.pos += 1;
                        } else if c >= 0x80 {
                            let ch = self.peek_char().unwrap();
                            if is_lt(ch) {
                                nl = true;
                            }
                            self.pos += ch.len_utf8();
                        } else {
                            self.pos += 1;
                        }
                    }
                }
                // HTML-like comments `<!--` (script top level in browsers)
                b'<' if self.b[self.pos..].starts_with(b"<!--") => {
                    while self.pos < self.b.len() && self.b[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                b'-' if (nl || self.pos == 0) && self.b[self.pos..].starts_with(b"-->") => {
                    while self.pos < self.b.len() && self.b[self.pos] != b'\n' {
                        self.pos += 1;
                    }
                }
                _ if c >= 0x80 => {
                    let ch = self.peek_char().unwrap();
                    if is_lt(ch) {
                        nl = true;
                        self.line += 1;
                        self.pos += ch.len_utf8();
                    } else if is_ws(ch) {
                        self.pos += ch.len_utf8();
                    } else {
                        return Ok(nl);
                    }
                }
                _ => return Ok(nl),
            }
        }
    }

    pub fn next_token(&mut self) -> Result<Token, LexError> {
        let mut t = Token { tok: Tok::Eof, start: 0, end: 0, nl_before: false, line: 0 };
        self.next_into(&mut t)?;
        Ok(t)
    }

    /// The next token, written over `t` (the parser's current one: no 56-byte token is
    /// moved through a `Result` per token).
    #[inline]
    pub fn next_into(&mut self, t: &mut Token) -> Result<(), LexError> {
        // minified code: most tokens follow the last one directly
        let nl = match self.b.get(self.pos) {
            Some(&c) if TRIVIA_START[c as usize] == 0 => false,
            _ => self.skip_trivia()?,
        };
        let start = self.pos;
        t.line = self.line;
        t.start = start;
        t.nl_before = nl;
        // the two kinds most tokens are, right here; everything else through `scan`
        let b = self.b;
        match b.get(start).map(|&c| (c, LEAD[c as usize])) {
            Some((_, LEAD_IDENT)) => {
                let mut e = start + 1;
                while e < b.len() && ID_BYTE[b[e] as usize] != 0 {
                    e += 1;
                }
                if e >= b.len() || (b[e] < 128 && b[e] != b'\\') {
                    self.pos = e;
                    // SAFETY: every byte of start..e passed ID_BYTE (ASCII)
                    t.tok.set(Tok::Ident(unsafe { Name::from_ascii(b, start, e) }, false));
                } else {
                    t.tok.set(self.scan()?);
                }
            }
            Some((c, LEAD_PUNCT)) if c != b'.' || !b.get(start + 1).is_some_and(|d| d.is_ascii_digit()) => {
                match self.scan_punct(c) {
                    Some(code) => t.tok.set(Tok::Punct(code)),
                    None => return Err(self.err("unexpected character")),
                }
            }
            _ => t.tok.set(self.scan()?),
        }
        t.end = self.pos;
        if (start >> 14) != (self.pos >> 14) {
            crate::vm::compile_hook();
        }
        Ok(())
    }

    fn scan(&mut self) -> Result<Tok, LexError> {
        if self.pos >= self.b.len() {
            return Ok(Tok::Eof);
        }
        let c = self.b[self.pos];
        match c {
            b'a'..=b'z' | b'A'..=b'Z' | b'_' | b'$' => {
                let (name, esc) = self.scan_ident_name()?;
                Ok(Tok::Ident(name, esc))
            }
            b'"' | b'\'' => self.scan_string(c),
            b'`' => {
                self.pos += 1;
                self.scan_template()
            }
            b'0'..=b'9' => self.scan_number(),
            b'.' if self.pos + 1 < self.b.len() && self.b[self.pos + 1].is_ascii_digit() => self.scan_number(),
            b'#' if self.pos + 1 < self.b.len() => {
                let save = self.pos;
                self.pos += 1;
                if let Some(ch) = self.peek_char() {
                    if is_id_start(ch) || ch == '\\' {
                        let (name, _) = self.scan_ident_name()?;
                        return Ok(Tok::PrivateName(name));
                    }
                }
                self.pos = save + 1;
                Ok(Tok::Punct(p!("#")))
            }
            b'\\' => {
                let (name, esc) = self.scan_ident_name()?;
                Ok(Tok::Ident(name, esc))
            }
            _ if c < 128 => match self.scan_punct(c) {
                Some(code) => Ok(Tok::Punct(code)),
                None => Err(self.err("unexpected character")),
            },
            _ => {
                let ch = self.peek_char().unwrap();
                if is_id_start(ch) {
                    let (name, esc) = self.scan_ident_name()?;
                    return Ok(Tok::Ident(name, esc));
                }
                Err(self.err("unexpected character"))
            }
        }
    }

    /// The longest punctuator at `pos` (first byte `c`), decided by the next bytes.
    #[inline]
    fn scan_punct(&mut self, c: u8) -> Option<u8> {
        let at = |k: usize| self.b.get(self.pos + k).copied().unwrap_or(0);
        let (n1, n2) = (at(1), at(2));
        // `x`, `x=`, `xx`, `xx=` for x in * < & | ? (shapes shared by several punctuators)
        let pair = |one: u8, assign: u8, two: u8, two_assign: u8| -> (u8, usize) {
            if n1 == c {
                if n2 == b'=' {
                    (two_assign, 3)
                } else {
                    (two, 2)
                }
            } else if n1 == b'=' {
                (assign, 2)
            } else {
                (one, 1)
            }
        };
        let (code, len) = match c {
            b'{' => (p!("{"), 1),
            b'}' => (p!("}"), 1),
            b'(' => (p!("("), 1),
            b')' => (p!(")"), 1),
            b'[' => (p!("["), 1),
            b']' => (p!("]"), 1),
            b';' => (p!(";"), 1),
            b',' => (p!(","), 1),
            b'~' => (p!("~"), 1),
            b':' => (p!(":"), 1),
            b'@' => (p!("@"), 1),
            b'#' => (p!("#"), 1),
            b'.' => {
                if n1 == b'.' && n2 == b'.' {
                    (p!("..."), 3)
                } else {
                    (p!("."), 1)
                }
            }
            b'=' => match n1 {
                b'=' if n2 == b'=' => (p!("==="), 3),
                b'=' => (p!("=="), 2),
                b'>' => (p!("=>"), 2),
                _ => (p!("="), 1),
            },
            b'!' => match n1 {
                b'=' if n2 == b'=' => (p!("!=="), 3),
                b'=' => (p!("!="), 2),
                _ => (p!("!"), 1),
            },
            b'*' => pair(p!("*"), p!("*="), p!("**"), p!("**=")),
            b'<' => pair(p!("<"), p!("<="), p!("<<"), p!("<<=")),
            b'&' => pair(p!("&"), p!("&="), p!("&&"), p!("&&=")),
            b'|' => pair(p!("|"), p!("|="), p!("||"), p!("||=")),
            b'>' => match (n1, n2, at(3)) {
                (b'>', b'>', b'=') => (p!(">>>="), 4),
                (b'>', b'>', _) => (p!(">>>"), 3),
                (b'>', b'=', _) => (p!(">>="), 3),
                (b'>', _, _) => (p!(">>"), 2),
                (b'=', _, _) => (p!(">="), 2),
                _ => (p!(">"), 1),
            },
            b'?' => match n1 {
                b'?' if n2 == b'=' => (p!("??="), 3),
                b'?' => (p!("??"), 2),
                // `?.` followed by a digit is `?` then `.5`
                b'.' if !n2.is_ascii_digit() => (p!("?."), 2),
                _ => (p!("?"), 1),
            },
            b'+' => match n1 {
                b'+' => (p!("++"), 2),
                b'=' => (p!("+="), 2),
                _ => (p!("+"), 1),
            },
            b'-' => match n1 {
                b'-' => (p!("--"), 2),
                b'=' => (p!("-="), 2),
                _ => (p!("-"), 1),
            },
            b'/' if n1 == b'=' => (p!("/="), 2),
            b'/' => (p!("/"), 1),
            b'%' if n1 == b'=' => (p!("%="), 2),
            b'%' => (p!("%"), 1),
            b'^' if n1 == b'=' => (p!("^="), 2),
            b'^' => (p!("^"), 1),
            _ => return None,
        };
        self.pos += len;
        Some(code)
    }

    fn scan_ident_name(&mut self) -> Result<(Name, bool), LexError> {
        // ASCII fast path: take the whole run as one slice (a short name needs no heap block)
        let st = self.pos;
        let b = self.b;
        let mut e = st;
        if e < b.len() && ID_BYTE[b[e] as usize] == 1 {
            e += 1;
            while e < b.len() && ID_BYTE[b[e] as usize] != 0 {
                e += 1;
            }
        }
        self.pos = e;
        if e >= b.len() || (b[e] < 128 && b[e] != b'\\') {
            // SAFETY: every byte of st..e passed ID_BYTE (ASCII letters, digits, `$`, `_`)
            return Ok((unsafe { Name::from_ascii(b, st, e) }, false));
        }
        let mut s = String::from(&self.src[st..e]);
        let mut esc = false;
        let mut first = e == st;
        loop {
            let Some(ch) = self.peek_char() else { break };
            if ch == '\\' {
                if self.b.get(self.pos + 1) != Some(&b'u') {
                    return Err(self.err("bad escape in identifier"));
                }
                self.pos += 2;
                let cp = self.scan_unicode_escape_body()?;
                s.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
                esc = true;
            } else if (first && is_id_start(ch)) || (!first && is_id_part(ch)) {
                s.push(ch);
                self.pos += ch.len_utf8();
            } else {
                break;
            }
            first = false;
        }
        Ok((Name::from(s), esc))
    }

    /// After `\u`: `XXXX` or `{X...}`.
    fn scan_unicode_escape_body(&mut self) -> Result<u32, LexError> {
        if self.b.get(self.pos) == Some(&b'{') {
            self.pos += 1;
            let mut v: u32 = 0;
            let mut n = 0;
            while let Some(&c) = self.b.get(self.pos) {
                if c == b'}' {
                    break;
                }
                let d = (c as char).to_digit(16).ok_or_else(|| self.err("bad unicode escape"))?;
                v = v.saturating_mul(16).saturating_add(d);
                self.pos += 1;
                n += 1;
            }
            if n == 0 || self.b.get(self.pos) != Some(&b'}') || v > 0x10ffff {
                return Err(self.err("bad unicode escape"));
            }
            self.pos += 1;
            Ok(v)
        } else {
            let mut v = 0;
            for _ in 0..4 {
                let c = *self.b.get(self.pos).ok_or_else(|| self.err("bad unicode escape"))?;
                let d = (c as char).to_digit(16).ok_or_else(|| self.err("bad unicode escape"))?;
                v = v * 16 + d;
                self.pos += 1;
            }
            Ok(v)
        }
    }

    /// Reads one escape after a backslash; pushes into `out`. Returns false on an invalid
    /// escape (templates keep going with cooked = None).
    fn scan_escape(&mut self, out: &mut String, pending_hi: &mut Option<u32>) -> Result<bool, LexError> {
        let Some(ch) = self.peek_char() else { return Err(self.err("unterminated string")) };
        self.pos += ch.len_utf8();
        let mut push_cp = |out: &mut String, cp: u32, pending_hi: &mut Option<u32>| {
            if (0xd800..0xdc00).contains(&cp) {
                if let Some(h) = pending_hi.take() {
                    let _ = h;
                    out.push('\u{fffd}');
                }
                *pending_hi = Some(cp);
                return;
            }
            if (0xdc00..0xe000).contains(&cp) {
                if let Some(h) = pending_hi.take() {
                    let c = 0x10000 + ((h - 0xd800) << 10) + (cp - 0xdc00);
                    out.push(char::from_u32(c).unwrap_or('\u{fffd}'));
                } else {
                    out.push('\u{fffd}');
                }
                return;
            }
            if pending_hi.take().is_some() {
                out.push('\u{fffd}');
            }
            out.push(char::from_u32(cp).unwrap_or('\u{fffd}'));
        };
        match ch {
            'n' => push_cp(out, 10, pending_hi),
            't' => push_cp(out, 9, pending_hi),
            'r' => push_cp(out, 13, pending_hi),
            'b' => push_cp(out, 8, pending_hi),
            'f' => push_cp(out, 12, pending_hi),
            'v' => push_cp(out, 11, pending_hi),
            '0' if !self.b.get(self.pos).map(|c| c.is_ascii_digit()).unwrap_or(false) => push_cp(out, 0, pending_hi),
            '0'..='7' => {
                // legacy octal
                let mut v = ch.to_digit(8).unwrap();
                for _ in 0..2 {
                    match self.b.get(self.pos) {
                        Some(&c) if (b'0'..=b'7').contains(&c) && v * 8 + ((c - b'0') as u32) < 256 => {
                            v = v * 8 + (c - b'0') as u32;
                            self.pos += 1;
                        }
                        _ => break,
                    }
                }
                push_cp(out, v, pending_hi);
            }
            '8' | '9' => push_cp(out, ch as u32, pending_hi),
            'x' => {
                let mut v = 0;
                for _ in 0..2 {
                    match self.b.get(self.pos).and_then(|&c| (c as char).to_digit(16)) {
                        Some(d) => {
                            v = v * 16 + d;
                            self.pos += 1;
                        }
                        None => return Ok(false),
                    }
                }
                push_cp(out, v, pending_hi);
            }
            'u' => match self.scan_unicode_escape_body() {
                Ok(cp) => push_cp(out, cp, pending_hi),
                Err(_) => return Ok(false),
            },
            '\r' => {
                if self.b.get(self.pos) == Some(&b'\n') {
                    self.pos += 1;
                }
                self.line += 1;
            }
            '\n' | '\u{2028}' | '\u{2029}' => {
                self.line += 1;
            }
            c => push_cp(out, c as u32, pending_hi),
        }
        Ok(true)
    }

    fn scan_string(&mut self, q: u8) -> Result<Tok, LexError> {
        self.pos += 1;
        // fast path: no escape before the closing quote = a slice of the source
        let st = self.pos;
        let mut e = st;
        while let Some(&c) = self.b.get(e) {
            if c == q {
                self.pos = e + 1;
                return Ok(Tok::Str(Name::from_src(self.src, st, e)));
            }
            if c == b'\\' || c == b'\n' || c == b'\r' {
                break;
            }
            e += 1;
        }
        let mut out = String::new();
        let mut hi: Option<u32> = None;
        loop {
            let Some(&c) = self.b.get(self.pos) else { return Err(self.err("unterminated string")) };
            if c == q {
                self.pos += 1;
                break;
            }
            match c {
                b'\\' => {
                    self.pos += 1;
                    if !self.scan_escape(&mut out, &mut hi)? {
                        return Err(self.err("bad escape"));
                    }
                    continue;
                }
                b'\n' | b'\r' => return Err(self.err("unterminated string")),
                _ => {}
            }
            if hi.take().is_some() {
                out.push('\u{fffd}');
            }
            // copy a run of plain bytes
            let st = self.pos;
            while let Some(&c) = self.b.get(self.pos) {
                if c == q || c == b'\\' || c == b'\n' || c == b'\r' {
                    break;
                }
                self.pos += 1;
            }
            out.push_str(&self.src[st..self.pos]);
        }
        if hi.is_some() {
            out.push('\u{fffd}');
        }
        Ok(Tok::Str(Name::from(out)))
    }

    /// Scans a template chunk starting right after '`' or '}'.
    fn scan_template(&mut self) -> Result<Tok, LexError> {
        let mut cooked = String::new();
        let mut ok = true;
        let raw_start = self.pos;
        let mut hi: Option<u32> = None;
        loop {
            let Some(&c) = self.b.get(self.pos) else { return Err(self.err("unterminated template")) };
            match c {
                b'`' => {
                    let raw = self.src[raw_start..self.pos].replace("\r\n", "\n").replace('\r', "\n");
                    self.pos += 1;
                    if hi.is_some() {
                        cooked.push('\u{fffd}');
                    }
                    return Ok(Tok::Template(Box::new((if ok { Some(cooked) } else { None }, raw)), true));
                }
                b'$' if self.b.get(self.pos + 1) == Some(&b'{') => {
                    let raw = self.src[raw_start..self.pos].replace("\r\n", "\n").replace('\r', "\n");
                    self.pos += 2;
                    if hi.is_some() {
                        cooked.push('\u{fffd}');
                    }
                    return Ok(Tok::Template(Box::new((if ok { Some(cooked) } else { None }, raw)), false));
                }
                b'\\' => {
                    self.pos += 1;
                    if !self.scan_escape(&mut cooked, &mut hi)? {
                        ok = false;
                    }
                }
                b'\r' => {
                    self.pos += 1;
                    if self.b.get(self.pos) == Some(&b'\n') {
                        self.pos += 1;
                    }
                    self.line += 1;
                    cooked.push('\n');
                }
                _ => {
                    if hi.take().is_some() {
                        cooked.push('\u{fffd}');
                    }
                    let ch = self.peek_char().unwrap();
                    if ch == '\n' {
                        self.line += 1;
                    }
                    cooked.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn scan_number(&mut self) -> Result<Tok, LexError> {
        let st = self.pos;
        let b = self.b;
        if b[self.pos] == b'0' && self.pos + 1 < b.len() {
            let radix = match b[self.pos + 1] {
                b'x' | b'X' => 16,
                b'o' | b'O' => 8,
                b'b' | b'B' => 2,
                _ => 0,
            };
            if radix != 0 {
                self.pos += 2;
                let mut v: f64 = 0.0;
                let mut digits = String::new();
                while let Some(&c) = b.get(self.pos) {
                    if c == b'_' {
                        self.pos += 1;
                        continue;
                    }
                    match (c as char).to_digit(radix) {
                        Some(d) => {
                            v = v * radix as f64 + d as f64;
                            digits.push(c as char);
                            self.pos += 1;
                        }
                        None => break,
                    }
                }
                if b.get(self.pos) == Some(&b'n') {
                    self.pos += 1;
                    return Ok(Tok::BigInt(String::from(&self.src[st..self.pos - 1])));
                }
                self.check_after_number()?;
                return Ok(Tok::Num(v));
            }
            // legacy octal 0777 (only digits 0-7) / decimal with leading zero
            if b[self.pos + 1].is_ascii_digit() {
                let mut p = self.pos + 1;
                let mut octal = true;
                while p < b.len() && b[p].is_ascii_digit() {
                    if b[p] >= b'8' {
                        octal = false;
                    }
                    p += 1;
                }
                if octal {
                    let mut v = 0.0;
                    for &c in &b[self.pos + 1..p] {
                        v = v * 8.0 + (c - b'0') as f64;
                    }
                    self.pos = p;
                    return Ok(Tok::Num(v));
                }
            }
        }
        // fast path: a plain integer of up to 15 digits (exact in an f64) needs no text copy
        {
            let mut p = self.pos;
            let mut v: u64 = 0;
            while p < b.len() && b[p].is_ascii_digit() && p - self.pos < 15 {
                v = v * 10 + (b[p] - b'0') as u64;
                p += 1;
            }
            if p > self.pos && !matches!(b.get(p), Some(b'0'..=b'9' | b'.' | b'e' | b'E' | b'_' | b'n')) {
                self.pos = p;
                self.check_after_number()?;
                return Ok(Tok::Num(v as f64));
            }
        }
        let mut s = String::new();
        let mut is_int = true;
        while let Some(&c) = b.get(self.pos) {
            if c.is_ascii_digit() {
                s.push(c as char);
                self.pos += 1;
            } else if c == b'_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        if b.get(self.pos) == Some(&b'n') && is_int {
            self.pos += 1;
            return Ok(Tok::BigInt(s));
        }
        if b.get(self.pos) == Some(&b'.') {
            is_int = false;
            s.push('.');
            self.pos += 1;
            while let Some(&c) = b.get(self.pos) {
                if c.is_ascii_digit() {
                    s.push(c as char);
                    self.pos += 1;
                } else if c == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }
        if matches!(b.get(self.pos), Some(&b'e') | Some(&b'E')) {
            let save = self.pos;
            let mut e = String::from("e");
            self.pos += 1;
            if matches!(b.get(self.pos), Some(&b'+') | Some(&b'-')) {
                e.push(b[self.pos] as char);
                self.pos += 1;
            }
            let mut any = false;
            while let Some(&c) = b.get(self.pos) {
                if c.is_ascii_digit() {
                    e.push(c as char);
                    self.pos += 1;
                    any = true;
                } else {
                    break;
                }
            }
            if any {
                s.push_str(&e);
            } else {
                self.pos = save;
            }
        }
        let _ = is_int;
        if s.starts_with('.') {
            s.insert(0, '0');
        }
        if s.ends_with('.') {
            s.push('0');
        }
        self.check_after_number()?;
        let v: f64 = s.parse().map_err(|_| self.err("bad number"))?;
        Ok(Tok::Num(v))
    }

    fn check_after_number(&self) -> Result<(), LexError> {
        if let Some(ch) = self.char_at(self.pos) {
            if is_id_start(ch) || ch.is_ascii_digit() {
                return Err(self.err("identifier starts immediately after number"));
            }
        }
        Ok(())
    }

    /// Re-reads a regular expression literal starting at `start` (the '/').
    pub fn rescan_regex(&mut self, start: usize) -> Result<Token, LexError> {
        self.pos = start + 1;
        let mut in_class = false;
        let mut pat = String::new();
        loop {
            let Some(ch) = self.peek_char() else { return Err(self.err("unterminated regex")) };
            if is_lt(ch) {
                return Err(self.err("unterminated regex"));
            }
            self.pos += ch.len_utf8();
            match ch {
                '\\' => {
                    pat.push('\\');
                    let Some(n) = self.peek_char() else { return Err(self.err("unterminated regex")) };
                    if is_lt(n) {
                        return Err(self.err("unterminated regex"));
                    }
                    pat.push(n);
                    self.pos += n.len_utf8();
                    continue;
                }
                '[' => in_class = true,
                ']' => in_class = false,
                '/' if !in_class => break,
                _ => {}
            }
            pat.push(ch);
        }
        let mut flags = String::new();
        while let Some(ch) = self.peek_char() {
            if is_id_part(ch) {
                flags.push(ch);
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        Ok(Token { tok: Tok::Regex(Box::new((pat, flags))), start, end: self.pos, nl_before: false, line: self.line })
    }

    /// Re-reads a template continuation starting at `start` (the '}').
    pub fn rescan_template(&mut self, start: usize) -> Result<Token, LexError> {
        self.pos = start + 1;
        let line = self.line;
        let t = self.scan_template()?;
        Ok(Token { tok: t, start, end: self.pos, nl_before: false, line })
    }
}

/// Tokenizes a whole source (for tests).
pub fn tokenize(src: &str) -> Result<Vec<Tok>, LexError> {
    let mut l = Lexer::new(src);
    let mut v = Vec::new();
    loop {
        let t = l.next_token()?;
        if t.tok == Tok::Eof {
            break;
        }
        v.push(t.tok);
    }
    Ok(v)
}
