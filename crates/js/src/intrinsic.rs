//! Well-known library functions recognised at compile time and run natively.
//!
//! Emotion (CSS-in-JS used by BBC, MUI, ...) hashes every serialized style string with
//! murmur2 (`@emotion/hash`) on each render: on BBC Bitesize that loop was ~45% of all
//! interpreter steps during React hydration. The JS is pure 32-bit integer math over
//! `charCodeAt`, so a native version returns the very same string. styled-components (bbc.com)
//! does the same with its own hash and its `flatten`: together ~half of the 89 M steps bbc.com
//! needed to hydrate its home page. A native version may give up (None) for any input it does
//! not cover exactly; the JavaScript then runs as written.

use alloc::string::String;
use alloc::vec::Vec;

/// `@emotion/hash`: function(str) -> base-36 murmur2
pub const EMOTION_HASH: u8 = 1;

/// TweetNaCl `M(o, a, b)`: multiply two field elements (16 limbs in a Float64Array) mod
/// 2^255 - 19. X25519 calls it ~2800 times per key agreement and it is ~95% of the
/// interpreter steps of a sealed box (login forms that encrypt the password: Facebook,
/// Instagram): ~12 million steps each without this.
pub const NACL_GF_MUL: u8 = 2;

/// styled-components `phash(h, x)` (minified: `for(var r=t.length;r;)e=33*e^t.charCodeAt(--r)`):
/// hashes the CSS of every styled component on every render. bbc.com: ~20 % of all
/// interpreter steps while React hydrates its home page.
pub const SC_HASH: u8 = 3;

/// styled-components v6 `flatten(chunk, executionContext, styleSheet, stylis)`: called for
/// every rule part of every styled component on every render, mostly with strings and
/// arrays of them (bbc.com: with its helpers ~35 % of the steps). Run natively for strings,
/// numbers, booleans, null / undefined and plain arrays of them; anything else (a function,
/// a styled component, keyframes, a style object) runs the JS.
pub const SC_FLATTEN: u8 = 4;

/// styled-components `joinStringArray(arr, sep)` (`if(0===e.length)return"";for(var r=e[0],...`):
/// joins the flattened parts of every rule on every render with `+=` (each one copies the
/// string so far). Native for a plain array of strings and no separator or a string one.
pub const SC_JOIN: u8 = 5;

/// styled-components `interleave(strings, interpolations)` (the `css` helper's template parts
/// and values one after the other): native for plain arrays.
pub const SC_INTERLEAVE: u8 = 6;

/// Which intrinsic (if any) the function source `src[range]` is. Cheap checks first; only
/// functions with all the markers of the library code qualify.
pub fn detect(src: &str, range: (u32, u32), nparams: u16) -> u8 {
    let (a, b) = (range.0 as usize, range.1 as usize);
    if b <= a || b > src.len() || !src.is_char_boundary(a) || !src.is_char_boundary(b) {
        return 0;
    }
    if nparams == 2 && b - a <= 160 {
        let f = &src[a..b];
        if f.contains("charCodeAt(--") {
            return if is_sc_hash(f) { SC_HASH } else { 0 };
        }
        if f.contains(".push(") {
            return if matches_fn(f, 2, INTERLEAVE) { SC_INTERLEAVE } else { 0 };
        }
        if f.contains("return\"\"") || f.contains("return''") {
            return if matches_fn(f, 2, JOIN) { SC_JOIN } else { 0 };
        }
        return 0;
    }
    if nparams == 4 && b - a >= 300 && b - a <= 1200 {
        let f = &src[a..b];
        let markers = [
            "styledComponentId",
            "isReactComponent",
            ".inject(",
            ".getName(",
            "Array.prototype.concat.apply(",
            ".map(function(",
            ".toString()",
            "Array.isArray(",
            "return[]",
        ];
        return if markers.iter().all(|m| f.contains(m)) { SC_FLATTEN } else { 0 };
    }
    if nparams == 3 && b - a >= 2500 && b - a <= 12000 {
        // the unrolled multiply of nacl-fast.js: 256 products, 15 folds by 38, then two
        // carry passes of 16 limbs (`v = t + c + 65535; c = Math.floor(v / 65536); t = v - c * 65536`)
        let f = &src[a..b];
        if f.matches("65536").count() == 64 && f.matches("65535").count() == 32 && f.matches("Math.floor").count() == 32 && f.matches("38").count() >= 15 && f.matches("37").count() >= 2 {
            return NACL_GF_MUL;
        }
        return 0;
    }
    if nparams != 1 || b - a > 900 || b - a < 200 {
        return 0;
    }
    let f = &src[a..b];
    if f.contains("1540483477") && f.contains("59797") && f.contains("toString(36)") && f.matches("charCodeAt").count() >= 5 && f.contains(">>>13") && f.contains(">>>15") && f.contains(">>>24") {
        return EMOTION_HASH;
    }
    0
}

/// The tokens of a short piece of minified code (identifiers and numbers, `--`, `=>`, single
/// punctuators; whitespace dropped). None for anything outside ASCII.
fn tokens(f: &str) -> Option<Vec<&str>> {
    let b = f.as_bytes();
    let word = |c: u8| c.is_ascii_alphanumeric() || c == b'_' || c == b'$';
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if !c.is_ascii() {
            return None;
        }
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if word(c) {
            while i < b.len() && word(b[i]) {
                i += 1;
            }
        } else if (c == b'-' && b.get(i + 1) == Some(&b'-')) || (c == b'=' && b.get(i + 1) == Some(&b'>')) {
            i += 2;
        } else {
            i += 1;
        }
        out.push(&f[start..i]);
    }
    Some(out)
}

struct Toks<'a> {
    t: Vec<&'a str>,
    i: usize,
}

impl<'a> Toks<'a> {
    fn lit(&mut self, s: &str) -> bool {
        if self.t.get(self.i) == Some(&s) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn ident(&mut self) -> Option<&'a str> {
        let x = *self.t.get(self.i)?;
        let b = x.as_bytes();
        if b[0].is_ascii_digit() || matches!(x, "var" | "let" | "const" | "for" | "return" | "function") {
            return None;
        }
        self.i += 1;
        Some(x)
    }
}

/// Body of styled-components' `joinStringArray(a, t)` after its `{`, as `seq` patterns.
const JOIN: &str = "if ( 0 = = = $a . length ) return @q @q ; for ( @decl $r = $a [ 0 ] , $n = 1 ; $n < $a . length ; $n + + ) $r + = $b ? $b + $a [ $n ] : $a [ $n ] ; return $r ?; }";
/// Body of styled-components' `interleave(e, t)` after its `{`.
const INTERLEAVE: &str = "for ( @decl $r = [ $a [ 0 ] ] , $n = 0 , $o = $b . length ; $n < $o ; $n + = 1 ) $r . push ( $b [ $n ] , $a [ $n + 1 ] ) ; return $r ?; }";

/// `function [name](a, b, ...) {` or `(a, b, ...) => {` followed by `body` (see `seq`); the
/// parameters are `$a`, `$b`, ... in the body.
fn matches_fn(f: &str, nparams: usize, body: &'static str) -> bool {
    let Some(t) = tokens(f) else { return false };
    let mut c = Toks { t, i: 0 };
    let arrow = !c.lit("function");
    if !arrow && c.t.get(c.i) != Some(&"(") && c.ident().is_none() {
        return false;
    }
    if !c.lit("(") {
        return false;
    }
    const NAMES: [&str; 4] = ["$a", "$b", "$c", "$d"];
    let mut binds: Vec<(&'static str, &str)> = Vec::new();
    for k in 0..nparams.min(NAMES.len()) {
        if k > 0 && !c.lit(",") {
            return false;
        }
        let Some(p) = c.ident() else { return false };
        if binds.iter().any(|(_, x)| *x == p) {
            return false;
        }
        binds.push((NAMES[k], p));
    }
    if !(c.lit(")") && (!arrow || c.lit("=>")) && c.lit("{")) {
        return false;
    }
    seq(&mut c, body, &mut binds) && c.i == c.t.len()
}

/// Matches the tokens from `c.i` on against `pat` (space separated): a literal token; `$x` = an
/// identifier (its first use binds it, later uses must be the same one, and two names are
/// never the same identifier); `@decl` = `var` or `let`; `@q` = a quote (the same one each
/// time); `?;` = an optional `;`.
fn seq<'a>(c: &mut Toks<'a>, pat: &'static str, binds: &mut Vec<(&'static str, &'a str)>) -> bool {
    let mut quote: Option<&str> = None;
    for p in pat.split(' ') {
        match p {
            "@decl" => {
                if !(c.lit("var") || c.lit("let")) {
                    return false;
                }
            }
            "@q" => {
                let Some(t) = c.t.get(c.i).copied() else { return false };
                if !(t == "\"" || t == "'") || quote.map_or(false, |q| q != t) {
                    return false;
                }
                quote = Some(t);
                c.i += 1;
            }
            "?;" => {
                c.lit(";");
            }
            _ if p.starts_with('$') => {
                let known = binds.iter().find(|(n, _)| *n == p).map(|(_, x)| *x);
                match known {
                    Some(x) => {
                        if !c.lit(x) {
                            return false;
                        }
                    }
                    None => {
                        let Some(x) = c.ident() else { return false };
                        if binds.iter().any(|(_, y)| *y == x) {
                            return false;
                        }
                        binds.push((p, x));
                    }
                }
            }
            _ => {
                if !c.lit(p) {
                    return false;
                }
            }
        }
    }
    true
}

/// `function(h,x){for(var i=x.length;i;)h=33*h^x.charCodeAt(--i);return h}` with any names,
/// an optional function name, `let`, `h*33`, or as an arrow `(h,x)=>{...}`.
fn is_sc_hash(f: &str) -> bool {
    let Some(t) = tokens(f) else { return false };
    let mut c = Toks { t, i: 0 };
    let arrow = !c.lit("function");
    if !arrow && c.t.get(c.i) != Some(&"(") && c.ident().is_none() {
        return false;
    }
    if !c.lit("(") {
        return false;
    }
    let Some(h) = c.ident() else { return false };
    if !c.lit(",") {
        return false;
    }
    let Some(x) = c.ident() else { return false };
    if !(c.lit(")") && (!arrow || c.lit("=>")) && c.lit("{") && c.lit("for") && c.lit("(") && (c.lit("var") || c.lit("let"))) {
        return false;
    }
    let Some(i) = c.ident() else { return false };
    if h == x || i == h || i == x {
        return false;
    }
    if !(c.lit("=") && c.lit(x) && c.lit(".") && c.lit("length") && c.lit(";") && c.lit(i) && c.lit(";") && c.lit(")") && c.lit(h) && c.lit("=")) {
        return false;
    }
    let at = c.i;
    if !(c.lit("33") && c.lit("*") && c.lit(h)) {
        c.i = at;
        if !(c.lit(h) && c.lit("*") && c.lit("33")) {
            return false;
        }
    }
    if !(c.lit("^") && c.lit(x) && c.lit(".") && c.lit("charCodeAt") && c.lit("(") && c.lit("--") && c.lit(i) && c.lit(")") && c.lit(";") && c.lit("return") && c.lit(h)) {
        return false;
    }
    c.lit(";");
    c.lit("}") && c.i == c.t.len()
}

/// styled-components `phash(h, x)` exactly like the JavaScript: `x` read from its last UTF-16
/// code unit to its first, `h = (33 * h) ^ unit` (ToInt32 of the product; the first `h` may be
/// any number, after that it is a 32-bit integer and the product exact, so it wraps). An empty
/// `x` gives `h` back untouched.
pub fn sc_hash(h: f64, x: &str) -> f64 {
    if x.is_empty() {
        return h;
    }
    let first = |h: f64, c: u16| crate::value::to_int32(33.0 * h) ^ c as i32;
    let mut v;
    if x.is_ascii() {
        let mut it = x.bytes().rev();
        v = first(h, it.next().unwrap_or(0) as u16);
        for c in it {
            v = v.wrapping_mul(33) ^ c as i32;
        }
    } else {
        let u: Vec<u16> = x.encode_utf16().collect();
        let mut it = u.iter().rev();
        v = first(h, *it.next().unwrap_or(&0));
        for c in it {
            v = v.wrapping_mul(33) ^ *c as i32;
        }
    }
    v as f64
}

const M: u32 = 0x5bd1_e995;

/// murmur2 exactly like @emotion/hash (UTF-16 code units, low byte of each).
pub fn emotion_hash(s: &str) -> String {
    let mut h: u32 = 0;
    let mut buf = [0u32; 4];
    let mut n = 0;
    for c in s.encode_utf16() {
        buf[n] = (c & 0xff) as u32;
        n += 1;
        if n == 4 {
            let mut k = buf[0] | buf[1] << 8 | buf[2] << 16 | buf[3] << 24;
            k = k.wrapping_mul(M);
            k ^= k >> 24;
            h = k.wrapping_mul(M) ^ h.wrapping_mul(M);
            n = 0;
        }
    }
    if n == 3 {
        h ^= buf[2] << 16;
    }
    if n >= 2 {
        h ^= buf[1] << 8;
    }
    if n >= 1 {
        h ^= buf[0];
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^= h >> 15;
    to_base36(h)
}

fn to_base36(mut v: u32) -> String {
    if v == 0 {
        return String::from("0");
    }
    let mut d = [0u8; 8];
    let mut i = d.len();
    while v > 0 {
        i -= 1;
        let x = (v % 36) as u8;
        d[i] = if x < 10 { b'0' + x } else { b'a' + x - 10 };
        v /= 36;
    }
    String::from(core::str::from_utf8(&d[i..]).unwrap_or("0"))
}

/// `M(o, a, b)` of nacl-fast.js on 16 limbs each: the same sequence of double operations
/// as the JavaScript, so the result is the same bit for bit.
pub fn nacl_gf_mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    let mut t = [0f64; 31];
    for i in 0..16 {
        let v = a[i];
        for j in 0..16 {
            t[i + j] += v * b[j];
        }
    }
    for i in 0..15 {
        t[i] += 38.0 * t[i + 16];
    }
    for _ in 0..2 {
        let mut c = 1.0f64;
        for x in t.iter_mut().take(16) {
            let v = *x + c + 65535.0;
            c = libm::floor(v / 65536.0);
            *x = v - c * 65536.0;
        }
        t[0] += c - 1.0 + 37.0 * (c - 1.0);
    }
    let mut out = [0f64; 16];
    out.copy_from_slice(&t[..16]);
    out
}
