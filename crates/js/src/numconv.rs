//! Number <-> string conversions with JavaScript rules.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

/// Number::toString() (radix 10), shortest round-trip digits.
pub fn num_to_str(v: f64) -> String {
    if v.is_nan() {
        return String::from("NaN");
    }
    if v == 0.0 {
        return String::from("0");
    }
    if v.is_infinite() {
        return String::from(if v > 0.0 { "Infinity" } else { "-Infinity" });
    }
    if v < 0.0 {
        let mut s = String::from("-");
        s.push_str(&num_to_str(-v));
        return s;
    }
    // integers that fit exactly: fast path
    if v < 1e21 && v == (v as u64) as f64 {
        return format!("{}", v as u64);
    }
    // Shortest digits + exponent via core's formatter: "d.ddde±x"
    let e = format!("{:e}", v);
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let k = digits.len() as i32;
    let n = exp + 1; // decimal point position
    let mut out = String::new();
    if k <= n && n <= 21 {
        out.push_str(&digits);
        for _ in 0..(n - k) {
            out.push('0');
        }
    } else if 0 < n && n <= 21 {
        out.push_str(&digits[..n as usize]);
        out.push('.');
        out.push_str(&digits[n as usize..]);
    } else if -6 < n && n <= 0 {
        out.push_str("0.");
        for _ in 0..(-n) {
            out.push('0');
        }
        out.push_str(&digits);
    } else {
        out.push_str(&digits[..1]);
        if k > 1 {
            out.push('.');
            out.push_str(&digits[1..]);
        }
        out.push('e');
        let e = n - 1;
        out.push(if e < 0 { '-' } else { '+' });
        out.push_str(&format!("{}", if e < 0 { -e } else { e }));
    }
    out
}

/// Number.prototype.toString(radix) for radix != 10.
pub fn num_to_radix(v: f64, radix: u32) -> String {
    if v.is_nan() {
        return String::from("NaN");
    }
    if v.is_infinite() {
        return String::from(if v > 0.0 { "Infinity" } else { "-Infinity" });
    }
    if v == 0.0 {
        return String::from("0");
    }
    let neg = v < 0.0;
    let v = if neg { -v } else { v };
    let mut int = libm::floor(v);
    let mut frac = v - int;
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut ib: Vec<u8> = Vec::new();
    if int == 0.0 {
        ib.push(b'0');
    }
    while int >= 1.0 {
        let d = libm::fmod(int, radix as f64) as usize;
        ib.push(digits[d]);
        int = libm::floor(int / radix as f64);
    }
    ib.reverse();
    let mut s = String::new();
    if neg {
        s.push('-');
    }
    s.push_str(core::str::from_utf8(&ib).unwrap_or("0"));
    if frac > 0.0 {
        s.push('.');
        let mut n = 0;
        while frac > 0.0 && n < 52 {
            frac *= radix as f64;
            let d = libm::floor(frac);
            s.push(digits[d as usize] as char);
            frac -= d;
            n += 1;
        }
    }
    s
}

fn is_js_ws(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{feff}' | '\u{2028}' | '\u{2029}') || c.is_whitespace()
}

pub fn trim_js(s: &str) -> &str {
    s.trim_matches(is_js_ws)
}

/// ToNumber(string)
pub fn str_to_num(s: &str) -> f64 {
    let t = trim_js(s);
    if t.is_empty() {
        return 0.0;
    }
    let b = t.as_bytes();
    if b.len() > 2 && b[0] == b'0' {
        let radix = match b[1] {
            b'x' | b'X' => 16,
            b'o' | b'O' => 8,
            b'b' | b'B' => 2,
            _ => 0,
        };
        if radix != 0 {
            let mut v = 0.0;
            for &c in &b[2..] {
                match (c as char).to_digit(radix) {
                    Some(d) => v = v * radix as f64 + d as f64,
                    None => return f64::NAN,
                }
            }
            return v;
        }
    }
    match t {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    // Rust accepts "inf", "nan", "infinity": reject letters other than e/E.
    for &c in b {
        if !(c.is_ascii_digit() || c == b'.' || c == b'e' || c == b'E' || c == b'+' || c == b'-') {
            return f64::NAN;
        }
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// parseFloat
pub fn parse_float(s: &str) -> f64 {
    let t = s.trim_start_matches(is_js_ws);
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    if t[i..].starts_with("Infinity") {
        return if b.first() == Some(&b'-') { f64::NEG_INFINITY } else { f64::INFINITY };
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i == ds || (i == ds + 1 && b[ds] == b'.') {
        return f64::NAN;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let es = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > es {
            i = j;
        }
    }
    let mut num = String::from(&t[..i]);
    if num.ends_with('.') {
        num.push('0');
    }
    if num.starts_with('.') || num.starts_with("-.") || num.starts_with("+.") {
        num = num.replacen('.', "0.", 1);
    }
    num.parse::<f64>().unwrap_or(f64::NAN)
}

/// parseInt
pub fn parse_int(s: &str, radix: i32) -> f64 {
    let t = s.trim_start_matches(is_js_ws);
    let mut b = t.as_bytes();
    let mut neg = false;
    if !b.is_empty() && (b[0] == b'+' || b[0] == b'-') {
        neg = b[0] == b'-';
        b = &b[1..];
    }
    let mut r = radix;
    if r == 0 {
        r = 10;
        if b.len() >= 2 && b[0] == b'0' && (b[1] == b'x' || b[1] == b'X') {
            r = 16;
            b = &b[2..];
        }
    } else if r == 16 && b.len() >= 2 && b[0] == b'0' && (b[1] == b'x' || b[1] == b'X') {
        b = &b[2..];
    }
    if !(2..=36).contains(&r) {
        return f64::NAN;
    }
    let mut v = 0.0f64;
    let mut any = false;
    for &c in b {
        match (c as char).to_digit(r as u32) {
            Some(d) => {
                v = v * r as f64 + d as f64;
                any = true;
            }
            None => break,
        }
    }
    if !any {
        return f64::NAN;
    }
    if neg {
        -v
    } else {
        v
    }
}

/// Is `s` a canonical array index ("0", "1", ... no leading zeros, < 2^32-1)?
pub fn array_index(s: &str) -> Option<u32> {
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 10 {
        return None;
    }
    if b[0] == b'0' {
        return if b.len() == 1 { Some(0) } else { None };
    }
    let mut v: u64 = 0;
    for &c in b {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v * 10 + (c - b'0') as u64;
    }
    if v < 4_294_967_295 {
        Some(v as u32)
    } else {
        None
    }
}

/// Number.prototype.toFixed
pub fn to_fixed(v: f64, digits: usize) -> String {
    if v.is_nan() {
        return String::from("NaN");
    }
    let av = if v < 0.0 { -v } else { v };
    if av >= 1e21 {
        return num_to_str(v);
    }
    let s = format!("{:.*}", digits, v);
    if s.starts_with("-") && s[1..].chars().all(|c| c == '0' || c == '.') {
        return String::from(&s[1..]);
    }
    s
}

pub fn to_precision(v: f64, p: usize) -> String {
    if v.is_nan() || v.is_infinite() {
        return num_to_str(v);
    }
    if v == 0.0 {
        let mut s = String::from("0");
        if p > 1 {
            s.push('.');
            for _ in 1..p {
                s.push('0');
            }
        }
        return s;
    }
    let e = format!("{:.*e}", p - 1, v);
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap_or(0);
    if exp < -6 || exp >= p as i32 {
        let mut s = String::from(mant);
        s.push('e');
        s.push(if exp < 0 { '-' } else { '+' });
        s.push_str(&format!("{}", if exp < 0 { -exp } else { exp }));
        return s;
    }
    let decimals = (p as i32 - 1 - exp).max(0) as usize;
    format!("{:.*}", decimals, v)
}

pub fn to_exponential(v: f64, digits: Option<usize>) -> String {
    if v.is_nan() || v.is_infinite() {
        return num_to_str(v);
    }
    let e = match digits {
        Some(d) => format!("{:.*e}", d, v),
        None => format!("{:e}", v),
    };
    let (mant, exp) = e.split_once('e').unwrap();
    let exp: i32 = exp.parse().unwrap_or(0);
    let mut s = String::from(mant);
    s.push('e');
    s.push(if exp < 0 { '-' } else { '+' });
    s.push_str(&format!("{}", if exp < 0 { -exp } else { exp }));
    s
}
