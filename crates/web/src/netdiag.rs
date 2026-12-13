//! Describe what a page sends and what it gets back WITHOUT the values (login debugging).
//!
//! `body_shape` answers field names and value LENGTHS only; `redact` cuts token-like runs
//! out of a short error answer. Neither may ever return a typed value: request bodies hold
//! passwords. (`#PWD_...:<version>` is a format tag, not a value: it tells whether the
//! page encrypted the password before sending it.)

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

/// Form fields whose value is a plain label of the request (shown, when it is a short word).
const SHOWN: [&str; 3] = ["fb_api_req_friendly_name", "doc_id", "grant_type"];

const MAX_SHAPE: usize = 1400;

fn pct_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let hex = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    };
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => match (hex(b[i + 1]), hex(b[i + 2])) {
                (Some(h), Some(l)) => {
                    out.push(h * 16 + l);
                    i += 2;
                }
                _ => out.push(b'%'),
            },
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// "#PWD_BROWSER:5" for a value like "#PWD_BROWSER:5:1759470000:AbCd..." (tag + version
/// only), None for anything else.
fn pwd_tag(v: &str) -> Option<&str> {
    if !v.starts_with("#PWD_") {
        return None;
    }
    let a = v.find(':')?;
    if a > 40 || !v[1..a].bytes().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_') {
        return None;
    }
    let rest = &v[a + 1..];
    let b = rest.find(':')?;
    if b == 0 || b > 3 || !rest[..b].bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(&v[..a + 1 + b])
}

fn string_shape(out: &mut String, v: &str) {
    match pwd_tag(v) {
        Some(t) => {
            let _ = write!(out, "{} s{}", t, v.chars().count());
        }
        None => {
            let _ = write!(out, "s{}", v.chars().count());
        }
    }
}

struct Json<'a> {
    b: &'a [u8],
    i: usize,
    out: String,
}

impl Json<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && self.b[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    /// The text of the string at `i` (escapes kept as one character each).
    fn string(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut raw: Vec<u8> = Vec::new();
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'"' => {
                    self.i += 1;
                    return Some(String::from_utf8_lossy(&raw).into_owned());
                }
                b'\\' => {
                    let e = *self.b.get(self.i + 1)?;
                    self.i += if e == b'u' { 6 } else { 2 };
                    raw.push(if e == b'u' { b'?' } else { e });
                }
                c => {
                    raw.push(c);
                    self.i += 1;
                }
            }
        }
        None
    }

    fn value(&mut self, depth: usize) -> bool {
        self.ws();
        if self.out.len() > MAX_SHAPE || depth > 12 {
            return false;
        }
        match self.b.get(self.i).copied() {
            Some(b'{') => {
                self.i += 1;
                self.out.push('{');
                loop {
                    self.ws();
                    if self.b.get(self.i) == Some(&b'}') {
                        self.i += 1;
                        break;
                    }
                    let Some(k) = self.string() else { return false };
                    let cut = k.char_indices().nth(40).map(|x| x.0).unwrap_or(k.len());
                    self.out.push_str(&k[..cut]);
                    self.out.push(':');
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return false;
                    }
                    self.i += 1;
                    if !self.value(depth + 1) {
                        return false;
                    }
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => {
                            self.i += 1;
                            self.out.push(',');
                        }
                        Some(b'}') => {}
                        _ => return false,
                    }
                }
                self.out.push('}');
                true
            }
            Some(b'[') => {
                self.i += 1;
                self.out.push('[');
                loop {
                    self.ws();
                    if self.b.get(self.i) == Some(&b']') {
                        self.i += 1;
                        break;
                    }
                    if !self.value(depth + 1) {
                        return false;
                    }
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => {
                            self.i += 1;
                            self.out.push(',');
                        }
                        Some(b']') => {}
                        _ => return false,
                    }
                }
                self.out.push(']');
                true
            }
            Some(b'"') => {
                let Some(v) = self.string() else { return false };
                // a string that is JSON itself (GraphQL variables inside JSON)
                if v.starts_with('{') && v.len() > 2 {
                    self.out.push_str("json");
                }
                string_shape(&mut self.out, &v);
                true
            }
            Some(c) if c == b't' || c == b'f' || c == b'n' || c == b'-' || c.is_ascii_digit() => {
                let start = self.i;
                while self.i < self.b.len() && !matches!(self.b[self.i], b',' | b'}' | b']') && !self.b[self.i].is_ascii_whitespace() {
                    self.i += 1;
                }
                self.out.push_str(match c {
                    b't' | b'f' => "bool",
                    b'n' => "null",
                    _ => "num",
                });
                self.i > start
            }
            _ => false,
        }
    }
}

fn json_shape(text: &str) -> String {
    let mut j = Json { b: text.as_bytes(), i: 0, out: String::new() };
    if !j.value(0) {
        j.out.push_str(" ?");
    }
    j.out
}

/// Field names and value lengths of a request body ("s14" = a 14 character string).
pub fn body_shape(body: &[u8]) -> String {
    let Ok(text) = core::str::from_utf8(body) else {
        return alloc::format!("binary, {} bytes", body.len());
    };
    let t = text.trim_start();
    let mut out = String::new();
    if t.starts_with('{') || t.starts_with('[') {
        out.push_str("json ");
        out.push_str(&json_shape(t));
    } else if t.contains('=') && !t.contains('\n') {
        out.push_str("form ");
        for (n, pair) in t.split('&').enumerate() {
            if out.len() > MAX_SHAPE {
                break;
            }
            if n > 0 {
                out.push(' ');
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let k = pct_decode(k);
            let cut = k.char_indices().nth(40).map(|x| x.0).unwrap_or(k.len());
            let v = pct_decode(v);
            out.push_str(&k[..cut]);
            if v.starts_with('{') || v.starts_with('[') {
                out.push('=');
                out.push_str(&json_shape(&v));
            } else if SHOWN.contains(&k.as_str()) && v.len() <= 60 && v.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'.' || c == b'-') {
                out.push('=');
                out.push_str(&v);
            } else {
                out.push(':');
                string_shape(&mut out, &v);
            }
        }
    } else {
        let _ = write!(out, "text, {} bytes", body.len());
    }
    if out.len() > MAX_SHAPE {
        let cut = (0..=MAX_SHAPE).rev().find(|&i| out.is_char_boundary(i)).unwrap_or(0);
        out.truncate(cut);
        out.push_str(" ...");
    }
    out
}

/// An address for a log line: the query and fragment are replaced by their length.
/// Sign-in flows carry one-time tokens there (`?encrypted_context=...`, `?code=...`).
pub fn log_url(url: &str) -> String {
    let cut = url.find(['?', '#']).unwrap_or(url.len());
    let mut out = String::from(&url[..cut]);
    if cut < url.len() {
        let _ = write!(out, "{}<{}>", &url[cut..cut + 1], url.len() - cut - 1);
    }
    out
}

/// The first `max` characters of an answer with every token-like run (20+ letters /
/// digits / `_-+/=%.`) replaced by its length: session ids and keys never reach a log.
pub fn redact(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut run = String::new();
    let mut n = 0;
    let flush = |out: &mut String, run: &mut String| {
        if run.chars().count() >= 20 {
            let _ = write!(out, "<{}>", run.chars().count());
        } else {
            out.push_str(run);
        }
        run.clear();
    };
    for c in text.chars() {
        if n >= max {
            break;
        }
        n += 1;
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '/' | '=' | '%' | '.') {
            run.push(c);
        } else {
            flush(&mut out, &mut run);
            out.push(if c == '\n' || c == '\r' { ' ' } else { c });
        }
    }
    flush(&mut out, &mut run);
    out
}

/// True for a short word that can be shown in a log as it is: an event or message name such
/// as `challenge-loaded` (a letter first, then letters, spaces and `_-.:/`, at most 24, no
/// digit - tokens and ids have digits and are long).
pub fn word_like(s: &str) -> bool {
    let b = s.as_bytes();
    !b.is_empty() && b.len() <= 24 && b[0].is_ascii_alphabetic() && b.iter().all(|c| c.is_ascii_alphabetic() || matches!(c, b' ' | b'_' | b'-' | b'.' | b':' | b'/'))
}

/// The shape of a JSON text for a log (FRAMEDIAG, temporary): keys and value kinds, strings
/// as `str(length)` unless `word_like`, numbers as `num`. A key is shown when it is at most
/// 24 characters without a run of 6 digits. None when `text` is not a JSON object or array.
pub fn message_shape(text: &str) -> Option<String> {
    let t = text.trim();
    if !(t.starts_with('{') || t.starts_with('[')) {
        return None;
    }
    let mut p = MsgShape { b: t.as_bytes(), i: 0, out: String::new() };
    p.value(0)?;
    p.ws();
    if p.i != p.b.len() {
        return None;
    }
    if p.out.len() > 360 {
        let cut = p.out.char_indices().nth(360).map(|x| x.0).unwrap_or(p.out.len());
        p.out.truncate(cut);
        p.out.push('…');
    }
    Some(p.out)
}

struct MsgShape<'a> {
    b: &'a [u8],
    i: usize,
    out: String,
}

impl MsgShape<'_> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    /// A string at `i` (after its quote): its text, escapes kept as they are (shape only).
    fn string(&mut self) -> Option<String> {
        self.i += 1;
        let start = self.i;
        while self.i < self.b.len() {
            match self.b[self.i] {
                b'"' => {
                    let s = String::from_utf8_lossy(&self.b[start..self.i]).into_owned();
                    self.i += 1;
                    return Some(s);
                }
                b'\\' => self.i += 2,
                _ => self.i += 1,
            }
        }
        None
    }

    fn value(&mut self, depth: u32) -> Option<()> {
        self.ws();
        let c = *self.b.get(self.i)?;
        match c {
            b'{' => {
                self.i += 1;
                let (mut n, mut shown) = (0usize, 0usize);
                let deep = depth >= 3;
                if !deep {
                    self.out.push('{');
                }
                loop {
                    self.ws();
                    match self.b.get(self.i)? {
                        b'}' => {
                            self.i += 1;
                            break;
                        }
                        b',' => {
                            self.i += 1;
                            continue;
                        }
                        b'"' => {}
                        _ => return None,
                    }
                    let key = self.string()?;
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return None;
                    }
                    self.i += 1;
                    n += 1;
                    let show = !deep && shown < 12;
                    if show {
                        if shown > 0 {
                            self.out.push(',');
                        }
                        shown += 1;
                        let digits = key.as_bytes().windows(6).any(|w| w.iter().all(u8::is_ascii_digit));
                        if key.chars().count() <= 24 && !digits {
                            self.out.push_str(&key);
                        } else {
                            let _ = write!(self.out, "<{}>", key.chars().count());
                        }
                        self.out.push(':');
                        self.value(depth + 1)?;
                    } else {
                        let keep = self.out.len();
                        self.value(depth + 1)?;
                        self.out.truncate(keep);
                    }
                }
                if deep {
                    let _ = write!(self.out, "{{{}}}", n);
                } else {
                    if n > shown {
                        let _ = write!(self.out, ",+{}", n - shown);
                    }
                    self.out.push('}');
                }
            }
            b'[' => {
                self.i += 1;
                let mut n = 0usize;
                let keep = self.out.len();
                let mut first = String::new();
                loop {
                    self.ws();
                    match self.b.get(self.i)? {
                        b']' => {
                            self.i += 1;
                            break;
                        }
                        b',' => {
                            self.i += 1;
                            continue;
                        }
                        _ => {}
                    }
                    let at = self.out.len();
                    self.value(depth + 1)?;
                    if n == 0 && depth < 3 {
                        first = String::from(&self.out[at..]);
                    }
                    self.out.truncate(at);
                    n += 1;
                }
                self.out.truncate(keep);
                if first.is_empty() {
                    let _ = write!(self.out, "[{}]", n);
                } else {
                    let _ = write!(self.out, "[{}: {}{}]", n, first, if n > 1 { ",…" } else { "" });
                }
            }
            b'"' => {
                let s = self.string()?;
                if word_like(&s) {
                    let _ = write!(self.out, "\"{}\"", s);
                } else {
                    let _ = write!(self.out, "str({})", s.chars().count());
                }
            }
            b't' | b'f' | b'n' => {
                let word: &[u8] = if c == b't' { b"true" } else if c == b'f' { b"false" } else { b"null" };
                if !self.b[self.i..].starts_with(word) {
                    return None;
                }
                self.i += word.len();
                self.out.push_str(if c == b'n' { "null" } else { "bool" });
            }
            b'-' | b'0'..=b'9' => {
                while self.i < self.b.len() && matches!(self.b[self.i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                    self.i += 1;
                }
                self.out.push_str("num");
            }
            _ => return None,
        }
        Some(())
    }
}

/// What a big script file holds, from its static code only (FRAMEDIAG / JSDIAG, temporary):
/// how many Facebook-style modules (`__d("Name"`), the first names, how often it names
/// `WebAssembly`, and its longest run of base64-like characters (a packed data blob).
pub fn bundle_shape(src: &[u8]) -> String {
    let mut out = String::new();
    let mut names: Vec<&str> = Vec::new();
    let mut modules = 0usize;
    let mut i = 0usize;
    while let Some(p) = find(&src[i..], b"__d(\"") {
        let start = i + p + 5;
        modules += 1;
        if names.len() < 8 {
            let end = src[start..].iter().take(80).position(|&c| c == b'"').map(|e| start + e);
            if let Some(end) = end {
                if let Ok(name) = core::str::from_utf8(&src[start..end]) {
                    if name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'$' | b'-')) {
                        names.push(name);
                    }
                }
            }
        }
        i = start;
    }
    let wasm = count(src, b"WebAssembly");
    let (mut run, mut best) = (0usize, 0usize);
    for &c in src {
        if c.is_ascii_alphanumeric() || matches!(c, b'+' | b'/' | b'=') {
            run += 1;
            if run > best {
                best = run;
            }
        } else {
            run = 0;
        }
    }
    let _ = write!(out, "{} KB, {} modules", src.len() / 1024, modules);
    if !names.is_empty() {
        let _ = write!(out, " (first: {})", names.join(", "));
    }
    let _ = write!(out, ", 'WebAssembly' x{}, longest base64-like run {} KB", wasm, best / 1024);
    out
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || hay.len() < needle.len() {
        return None;
    }
    let first = needle[0];
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        match hay[i..hay.len() - needle.len() + 1].iter().position(|&c| c == first) {
            Some(p) => {
                let at = i + p;
                if &hay[at..at + needle.len()] == needle {
                    return Some(at);
                }
                i = at + 1;
            }
            None => return None,
        }
    }
    None
}

fn count(hay: &[u8], needle: &[u8]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while let Some(p) = find(&hay[i..], needle) {
        n += 1;
        i += p + needle.len();
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_body_shows_names_and_lengths_only() {
        let body = b"av=0&__user=0&lsd=AVqSecretToken1234&fb_api_req_friendly_name=useLoginMutation&variables=%7B%22input%22%3A%7B%22email%22%3A%22kid%40example.com%22%2C%22encrypted_password%22%3A%7B%22sensitive_string_value%22%3A%22%23PWD_BROWSER%3A5%3A1759470000%3AQWJjZGVmZ2g%3D%22%7D%2C%22n%22%3A3%2C%22ok%22%3Atrue%2C%22list%22%3A%5B1%2C%22a%22%5D%7D%7D&doc_id=12345&pass=hunter2secret";
        let s = body_shape(body);
        assert_eq!(s, "form av:s1 __user:s1 lsd:s18 fb_api_req_friendly_name=useLoginMutation variables={input:{email:s15,encrypted_password:{sensitive_string_value:#PWD_BROWSER:5 s38},n:num,ok:bool,list:[num,s1]}} doc_id=12345 pass:s13");
        for secret in ["kid@example.com", "hunter2", "AVqSecret", "QWJj", "1759470000"] {
            assert!(!s.contains(secret), "{}", s);
        }
    }

    #[test]
    fn message_json_shape_shows_words_never_tokens() {
        let token = "03AFcWeA7x9QwErTyUiOpAsDfGhJkL1234567890zXcVbNm";
        let msg = alloc::format!(r#"{{"type":"emit","message":"challenge-loaded","data":{{"token":"{}","width":300,"ok":true,"list":[1,2],"deep":{{"a":{{"b":{{"c":1}}}}}}}},"key":"2BF0FE95-9FB3-45E0-9CB9-3F5B5A8465B1"}}"#, token);
        let s = message_shape(&msg).unwrap();
        assert_eq!(s, r#"{type:"emit",message:"challenge-loaded",data:{token:str(47),width:num,ok:bool,list:[2: num,…],deep:{a:{1}}},key:str(36)}"#);
        assert!(!s.contains("03AF") && !s.contains("2BF0"));
        assert_eq!(message_shape("[]").as_deref(), Some("[0]"));
        assert_eq!(message_shape("hello"), None);
        assert_eq!(message_shape("{\"a\":1} x"), None);
        assert!(word_like("enforcement loaded") && !word_like("abc123") && !word_like("x".repeat(25).as_str()));
    }

    #[test]
    fn json_body_and_plain_password_tag() {
        let s = body_shape(br##"{"user":"someone","enc_password":"#PWD_INSTAGRAM_BROWSER:0:1759470000:plain text pw","opt":null}"##);
        assert_eq!(s, "json {user:s7,enc_password:#PWD_INSTAGRAM_BROWSER:0 s49,opt:null}");
        assert!(!s.contains("plain"));
        assert_eq!(body_shape(&[0xff, 0xfe, 0x00]), "binary, 3 bytes");
        assert_eq!(body_shape(b"{\"a\": tru"), "json {a:bool ?");
        // a made-up tag is not echoed
        assert_eq!(body_shape(b"p=%23PWD_my+secret%3A1%3Ax"), "form p:s18");
    }

    #[test]
    fn logged_addresses_lose_their_query() {
        assert_eq!(log_url("https://site.example/two_step/?encrypted_context=AWQ-secret&x=1"), "https://site.example/two_step/?<32>");
        assert_eq!(log_url("https://site.example/a#token=abc"), "https://site.example/a#<9>");
        assert_eq!(log_url("https://site.example/a"), "https://site.example/a");
    }

    #[test]
    fn answers_lose_their_tokens() {
        let r = redact("{\"errors\":[{\"message\":\"The login information is incorrect.\",\"code\":1348131,\"session\":\"AbCdEfGhIjKlMnOpQrStUvWxYz012345\"}]}", 400);
        assert!(r.contains("The login information is incorrect."), "{}", r);
        assert!(r.contains("<32>") && !r.contains("AbCdEf"), "{}", r);
        assert_eq!(redact("abcdefghij", 4), "abcd");
    }

    #[test]
    fn bundle_shape_names_modules_and_blobs() {
        let src = b";/*FB_PKG_DELIM*/\n__d(\"CometLogin.react\",[\"react\"],(function(){}));__d(\"bad name!\",[]);__d(\"Wasm\",[],(function(){var b=\"QUFBQUFBQUFB\";WebAssembly.instantiate(b)}));";
        assert_eq!(bundle_shape(src), "0 KB, 3 modules (first: CometLogin.react, Wasm), 'WebAssembly' x1, longest base64-like run 0 KB");
        assert_eq!(bundle_shape(b"var a=1;"), "0 KB, 0 modules, 'WebAssembly' x0, longest base64-like run 0 KB");
    }
}
