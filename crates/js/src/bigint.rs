//! Arbitrary-precision integers for the JS `BigInt` type.
//!
//! Sign + magnitude, little-endian u32 limbs, always normalized (no high zero limbs,
//! zero is never negative). Bitwise ops use two's complement semantics like JS.
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use core::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BigInt {
    neg: bool,
    mag: Vec<u32>,
}

fn trim(v: &mut Vec<u32>) {
    while v.last() == Some(&0) {
        v.pop();
    }
}

fn mag_cmp(a: &[u32], b: &[u32]) -> Ordering {
    if a.len() != b.len() {
        return a.len().cmp(&b.len());
    }
    for i in (0..a.len()).rev() {
        if a[i] != b[i] {
            return a[i].cmp(&b[i]);
        }
    }
    Ordering::Equal
}

fn mag_add(a: &[u32], b: &[u32]) -> Vec<u32> {
    let (a, b) = if a.len() >= b.len() { (a, b) } else { (b, a) };
    let mut out = Vec::with_capacity(a.len() + 1);
    let mut carry = 0u64;
    for i in 0..a.len() {
        let s = a[i] as u64 + *b.get(i).unwrap_or(&0) as u64 + carry;
        out.push(s as u32);
        carry = s >> 32;
    }
    if carry != 0 {
        out.push(carry as u32);
    }
    out
}

/// a - b, requires a >= b
fn mag_sub(a: &[u32], b: &[u32]) -> Vec<u32> {
    let mut out = Vec::with_capacity(a.len());
    let mut borrow = 0i64;
    for i in 0..a.len() {
        let mut d = a[i] as i64 - *b.get(i).unwrap_or(&0) as i64 - borrow;
        if d < 0 {
            d += 1 << 32;
            borrow = 1;
        } else {
            borrow = 0;
        }
        out.push(d as u32);
    }
    trim(&mut out);
    out
}

fn mag_mul(a: &[u32], b: &[u32]) -> Vec<u32> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    let mut out = vec![0u32; a.len() + b.len()];
    for i in 0..a.len() {
        let mut carry = 0u64;
        let ai = a[i] as u64;
        if ai == 0 {
            continue;
        }
        for j in 0..b.len() {
            let t = ai * b[j] as u64 + out[i + j] as u64 + carry;
            out[i + j] = t as u32;
            carry = t >> 32;
        }
        let mut k = i + b.len();
        while carry != 0 {
            let t = out[k] as u64 + carry;
            out[k] = t as u32;
            carry = t >> 32;
            k += 1;
        }
    }
    trim(&mut out);
    out
}

fn mag_divrem_small(a: &[u32], d: u32) -> (Vec<u32>, u32) {
    let mut q = vec![0u32; a.len()];
    let mut r = 0u64;
    for i in (0..a.len()).rev() {
        let cur = (r << 32) | a[i] as u64;
        q[i] = (cur / d as u64) as u32;
        r = cur % d as u64;
    }
    trim(&mut q);
    (q, r as u32)
}

fn mag_shl(a: &[u32], n: usize) -> Vec<u32> {
    if a.is_empty() {
        return Vec::new();
    }
    let (w, b) = (n / 32, (n % 32) as u32);
    let mut out = vec![0u32; w];
    if b == 0 {
        out.extend_from_slice(a);
    } else {
        let mut carry = 0u32;
        for &x in a {
            out.push((x << b) | carry);
            carry = x >> (32 - b);
        }
        if carry != 0 {
            out.push(carry);
        }
    }
    out
}

/// (a >> n, any nonzero bit shifted out)
fn mag_shr(a: &[u32], n: usize) -> (Vec<u32>, bool) {
    let (w, b) = (n / 32, (n % 32) as u32);
    if w >= a.len() {
        return (Vec::new(), !a.is_empty());
    }
    let mut lost = a[..w].iter().any(|&x| x != 0);
    let src = &a[w..];
    let mut out = Vec::with_capacity(src.len());
    if b == 0 {
        out.extend_from_slice(src);
    } else {
        lost |= src[0] & ((1u32 << b) - 1) != 0;
        for i in 0..src.len() {
            let hi = if i + 1 < src.len() { src[i + 1] << (32 - b) } else { 0 };
            out.push((src[i] >> b) | hi);
        }
    }
    trim(&mut out);
    (out, lost)
}

/// Knuth algorithm D. Returns (quotient, remainder). `b` must be non-empty.
fn mag_divrem(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if mag_cmp(a, b) == Ordering::Less {
        return (Vec::new(), a.to_vec());
    }
    if b.len() == 1 {
        let (q, r) = mag_divrem_small(a, b[0]);
        let mut r = vec![r];
        trim(&mut r);
        return (q, r);
    }
    let s = b[b.len() - 1].leading_zeros() as usize;
    let v = mag_shl(b, s);
    let mut u = mag_shl(a, s);
    if u.len() == a.len() {
        u.push(0);
    }
    let n = v.len();
    let m = u.len() - n;
    let mut q = vec![0u32; m];
    let base = 1u64 << 32;
    for j in (0..m).rev() {
        let num = ((u[j + n] as u64) << 32) | u[j + n - 1] as u64;
        let mut qhat = num / v[n - 1] as u64;
        let mut rhat = num % v[n - 1] as u64;
        while qhat >= base || qhat * v[n - 2] as u64 > ((rhat << 32) | u[j + n - 2] as u64) {
            qhat -= 1;
            rhat += v[n - 1] as u64;
            if rhat >= base {
                break;
            }
        }
        // multiply and subtract
        let mut borrow: i64 = 0;
        let mut carry: u64 = 0;
        for i in 0..n {
            let p = qhat * v[i] as u64 + carry;
            carry = p >> 32;
            let t = u[i + j] as i64 - borrow - (p & 0xffff_ffff) as i64;
            u[i + j] = t as u32;
            borrow = if t < 0 { 1 } else { 0 };
        }
        let t = u[j + n] as i64 - borrow - carry as i64;
        u[j + n] = t as u32;
        if t < 0 {
            // add back
            qhat -= 1;
            let mut c = 0u64;
            for i in 0..n {
                let s2 = u[i + j] as u64 + v[i] as u64 + c;
                u[i + j] = s2 as u32;
                c = s2 >> 32;
            }
            u[j + n] = u[j + n].wrapping_add(c as u32);
        }
        q[j] = qhat as u32;
    }
    trim(&mut q);
    u.truncate(n);
    trim(&mut u);
    let (r, _) = mag_shr(&u, s);
    (q, r)
}

impl BigInt {
    pub fn zero() -> BigInt {
        BigInt { neg: false, mag: Vec::new() }
    }
    fn from_parts(neg: bool, mut mag: Vec<u32>) -> BigInt {
        trim(&mut mag);
        let neg = neg && !mag.is_empty();
        BigInt { neg, mag }
    }
    pub fn from_u64(v: u64) -> BigInt {
        BigInt::from_parts(false, vec![v as u32, (v >> 32) as u32])
    }
    pub fn from_i64(v: i64) -> BigInt {
        BigInt::from_parts(v < 0, {
            let u = v.unsigned_abs();
            vec![u as u32, (u >> 32) as u32]
        })
    }
    pub fn is_zero(&self) -> bool {
        self.mag.is_empty()
    }
    pub fn is_negative(&self) -> bool {
        self.neg
    }

    /// Exact conversion of an integral finite f64; None for fractions/NaN/Infinity.
    pub fn from_f64(n: f64) -> Option<BigInt> {
        if !n.is_finite() || libm::trunc(n) != n {
            return None;
        }
        let bits = n.to_bits();
        let neg = bits >> 63 != 0;
        let exp = ((bits >> 52) & 0x7ff) as i64;
        if exp == 0 {
            return Some(BigInt::zero()); // zero or subnormal (not integral unless 0)
        }
        let mant = (bits & ((1u64 << 52) - 1)) | (1u64 << 52);
        let e = exp - 1075; // value = mant * 2^e
        let m = BigInt::from_u64(mant);
        let r = if e >= 0 { m.shl(e as usize) } else { BigInt::from_parts(false, mag_shr(&m.mag, (-e) as usize).0) };
        Some(if neg { r.neg() } else { r })
    }

    pub fn to_f64(&self) -> f64 {
        let mut r = 0.0f64;
        for &l in self.mag.iter().rev() {
            r = r * 4294967296.0 + l as f64;
        }
        if self.neg {
            -r
        } else {
            r
        }
    }

    /// Low 64 bits (two's complement), like BigInt.asUintN(64, x).
    pub fn to_u64_wrapping(&self) -> u64 {
        let lo = *self.mag.first().unwrap_or(&0) as u64 | (*self.mag.get(1).unwrap_or(&0) as u64) << 32;
        if self.neg {
            lo.wrapping_neg()
        } else {
            lo
        }
    }

    /// Parse digits in `radix` (no prefix, no sign); `_` separators are skipped.
    pub fn parse_radix(s: &str, radix: u32) -> Option<BigInt> {
        let mut mag: Vec<u32> = Vec::new();
        let mut any = false;
        for c in s.chars() {
            if c == '_' {
                continue;
            }
            let d = c.to_digit(radix)?;
            any = true;
            // mag = mag * radix + d
            let mut carry = d as u64;
            for l in mag.iter_mut() {
                let t = *l as u64 * radix as u64 + carry;
                *l = t as u32;
                carry = t >> 32;
            }
            if carry != 0 {
                mag.push(carry as u32);
            }
        }
        if !any {
            return None;
        }
        Some(BigInt::from_parts(false, mag))
    }

    /// Numeric literal text as produced by the lexer (`123`, `0xff`, `0o7`, `0b1`).
    pub fn parse_literal(s: &str) -> Option<BigInt> {
        let b = s.as_bytes();
        if b.len() > 2 && b[0] == b'0' {
            match b[1] {
                b'x' | b'X' => return BigInt::parse_radix(&s[2..], 16),
                b'o' | b'O' => return BigInt::parse_radix(&s[2..], 8),
                b'b' | b'B' => return BigInt::parse_radix(&s[2..], 2),
                _ => {}
            }
        }
        BigInt::parse_radix(s, 10)
    }

    /// StringToBigInt: whitespace trimmed, empty -> 0n, optional sign for decimal.
    pub fn from_js_string(s: &str) -> Option<BigInt> {
        let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
        if t.is_empty() {
            return Some(BigInt::zero());
        }
        if t.contains('_') {
            return None;
        }
        let b = t.as_bytes();
        if b.len() > 2 && b[0] == b'0' && matches!(b[1], b'x' | b'X' | b'o' | b'O' | b'b' | b'B') {
            return BigInt::parse_literal(t);
        }
        let (neg, digits) = match b[0] {
            b'-' => (true, &t[1..]),
            b'+' => (false, &t[1..]),
            _ => (false, t),
        };
        let v = BigInt::parse_radix(digits, 10)?;
        Some(if neg { v.neg() } else { v })
    }

    pub fn to_string_radix(&self, radix: u32) -> String {
        if self.mag.is_empty() {
            return String::from("0");
        }
        // Chunked: divide by radix^k that fits in u32.
        let mut chunk = radix;
        let mut k = 1;
        while (chunk as u64) * (radix as u64) <= u32::MAX as u64 {
            chunk *= radix;
            k += 1;
        }
        let mut digits: Vec<u8> = Vec::new();
        let mut cur = self.mag.clone();
        while !cur.is_empty() {
            let (q, mut r) = mag_divrem_small(&cur, chunk);
            for _ in 0..k {
                let d = r % radix;
                r /= radix;
                digits.push(if d < 10 { b'0' + d as u8 } else { b'a' + (d - 10) as u8 });
                if q.is_empty() && r == 0 {
                    break;
                }
            }
            cur = q;
        }
        while digits.len() > 1 && *digits.last().unwrap() == b'0' {
            digits.pop();
        }
        if self.neg {
            digits.push(b'-');
        }
        digits.reverse();
        String::from_utf8(digits).unwrap_or_default()
    }

    pub fn neg(&self) -> BigInt {
        BigInt::from_parts(!self.neg, self.mag.clone())
    }

    pub fn add(&self, o: &BigInt) -> BigInt {
        if self.neg == o.neg {
            return BigInt::from_parts(self.neg, mag_add(&self.mag, &o.mag));
        }
        match mag_cmp(&self.mag, &o.mag) {
            Ordering::Equal => BigInt::zero(),
            Ordering::Greater => BigInt::from_parts(self.neg, mag_sub(&self.mag, &o.mag)),
            Ordering::Less => BigInt::from_parts(o.neg, mag_sub(&o.mag, &self.mag)),
        }
    }

    pub fn sub(&self, o: &BigInt) -> BigInt {
        self.add(&o.neg())
    }

    pub fn mul(&self, o: &BigInt) -> BigInt {
        BigInt::from_parts(self.neg != o.neg, mag_mul(&self.mag, &o.mag))
    }

    /// Truncating division; None when dividing by zero.
    pub fn divrem(&self, o: &BigInt) -> Option<(BigInt, BigInt)> {
        if o.is_zero() {
            return None;
        }
        let (q, r) = mag_divrem(&self.mag, &o.mag);
        Some((BigInt::from_parts(self.neg != o.neg, q), BigInt::from_parts(self.neg, r)))
    }

    /// Exponent must be non-negative; None if the result would be absurdly large.
    pub fn pow(&self, e: &BigInt) -> Option<BigInt> {
        if e.neg {
            return None;
        }
        if e.is_zero() {
            return Some(BigInt::from_u64(1));
        }
        if self.is_zero() || (self.mag.len() == 1 && self.mag[0] == 1) {
            let odd = e.mag[0] & 1 == 1;
            return Some(if self.neg && !odd { self.neg() } else { self.clone() });
        }
        if e.mag.len() > 1 || (e.mag[0] as u64) * (self.bit_len() as u64) > 1 << 24 {
            return None;
        }
        let mut n = e.mag[0];
        let mut base = self.clone();
        let mut acc = BigInt::from_u64(1);
        while n > 0 {
            if n & 1 == 1 {
                acc = acc.mul(&base);
            }
            n >>= 1;
            if n > 0 {
                base = base.mul(&base);
            }
        }
        Some(acc)
    }

    pub fn bit_len(&self) -> usize {
        match self.mag.last() {
            None => 0,
            Some(&top) => self.mag.len() * 32 - top.leading_zeros() as usize,
        }
    }

    pub fn shl(&self, n: usize) -> BigInt {
        BigInt::from_parts(self.neg, mag_shl(&self.mag, n))
    }

    /// Arithmetic shift right (floor division by 2^n).
    pub fn shr(&self, n: usize) -> BigInt {
        let (m, lost) = mag_shr(&self.mag, n);
        if self.neg && lost {
            BigInt::from_parts(true, mag_add(&m, &[1]))
        } else {
            BigInt::from_parts(self.neg, m)
        }
    }

    /// Shift by a signed amount (left if positive). None if absurdly large.
    pub fn shift_left_signed(&self, n: &BigInt) -> Option<BigInt> {
        if n.mag.len() > 1 {
            if n.neg {
                return Some(if self.neg { BigInt::from_i64(-1) } else { BigInt::zero() });
            }
            return if self.is_zero() { Some(BigInt::zero()) } else { None };
        }
        let amt = *n.mag.first().unwrap_or(&0) as usize;
        if n.neg {
            Some(self.shr(amt))
        } else if amt > 1 << 24 && !self.is_zero() {
            None
        } else {
            Some(self.shl(amt))
        }
    }

    fn to_twos(&self, len: usize) -> Vec<u32> {
        let mut v = self.mag.clone();
        v.resize(len, 0);
        if self.neg {
            let mut carry = 1u64;
            for l in v.iter_mut() {
                let t = (!*l) as u64 + carry;
                *l = t as u32;
                carry = t >> 32;
            }
        }
        v
    }

    fn from_twos(mut v: Vec<u32>) -> BigInt {
        let neg = v.last().map(|&t| t >> 31 == 1).unwrap_or(false);
        if neg {
            let mut carry = 1u64;
            for l in v.iter_mut() {
                let t = (!*l) as u64 + carry;
                *l = t as u32;
                carry = t >> 32;
            }
        }
        BigInt::from_parts(neg, v)
    }

    fn bitop(&self, o: &BigInt, f: impl Fn(u32, u32) -> u32) -> BigInt {
        let len = self.mag.len().max(o.mag.len()) + 1;
        let a = self.to_twos(len);
        let b = o.to_twos(len);
        BigInt::from_twos(a.iter().zip(b.iter()).map(|(x, y)| f(*x, *y)).collect())
    }
    pub fn and(&self, o: &BigInt) -> BigInt {
        self.bitop(o, |x, y| x & y)
    }
    pub fn or(&self, o: &BigInt) -> BigInt {
        self.bitop(o, |x, y| x | y)
    }
    pub fn xor(&self, o: &BigInt) -> BigInt {
        self.bitop(o, |x, y| x ^ y)
    }
    pub fn not(&self) -> BigInt {
        // ~x == -x - 1
        self.neg().sub(&BigInt::from_u64(1))
    }

    /// BigInt.asUintN
    pub fn as_uint_n(&self, bits: usize) -> BigInt {
        if bits == 0 {
            return BigInt::zero();
        }
        let len = self.mag.len().max(bits.div_ceil(32)) + 1;
        let mut v = self.to_twos(len);
        v.truncate(bits.div_ceil(32));
        let rem = bits % 32;
        if rem != 0 {
            if let Some(top) = v.last_mut() {
                *top &= (1u32 << rem) - 1;
            }
        }
        BigInt::from_parts(false, v)
    }

    /// BigInt.asIntN
    pub fn as_int_n(&self, bits: usize) -> BigInt {
        if bits == 0 {
            return BigInt::zero();
        }
        let u = self.as_uint_n(bits);
        if u.bit_len() == bits {
            u.sub(&BigInt::from_u64(1).shl(bits))
        } else {
            u
        }
    }

    pub fn cmp(&self, o: &BigInt) -> Ordering {
        match (self.neg, o.neg) {
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
            (false, false) => mag_cmp(&self.mag, &o.mag),
            (true, true) => mag_cmp(&o.mag, &self.mag),
        }
    }

    /// Compare with a Number (NaN -> None).
    pub fn cmp_f64(&self, n: f64) -> Option<Ordering> {
        if n.is_nan() {
            return None;
        }
        if n == f64::INFINITY {
            return Some(Ordering::Less);
        }
        if n == f64::NEG_INFINITY {
            return Some(Ordering::Greater);
        }
        let fl = libm::floor(n);
        let b = BigInt::from_f64(fl)?;
        Some(match self.cmp(&b) {
            Ordering::Equal if fl != n => Ordering::Less,
            o => o,
        })
    }

    pub fn hash32(&self) -> u32 {
        let mut h: u32 = if self.neg { 0x9e37_79b9 } else { 0 };
        for &l in &self.mag {
            h = h.rotate_left(5) ^ l;
            h = h.wrapping_mul(0x0100_0193);
        }
        h
    }
}

#[cfg(test)]
mod t {
    use super::*;
    fn b(s: &str) -> BigInt {
        BigInt::from_js_string(s).unwrap()
    }
    #[test]
    fn arith() {
        let x = b("123456789012345678901234567890");
        let y = b("-987654321987654321");
        assert_eq!(x.mul(&y).to_string_radix(10), "-121932631246761163237311385323609205901126352690");
        let (q, r) = x.divrem(&y).unwrap();
        assert_eq!(q.to_string_radix(10), "-124999998748");
        assert_eq!(r.to_string_radix(10), "432099904777777782");
        assert_eq!(q.mul(&y).add(&r), x);
        assert_eq!(b("255").to_string_radix(16), "ff");
        assert_eq!(b("-5").shr(1).to_string_radix(10), "-3");
        assert_eq!(b("-1").as_uint_n(64).to_string_radix(16), "ffffffffffffffff");
        assert_eq!(b("18446744073709551615").as_int_n(64).to_string_radix(10), "-1");
        assert_eq!(b("-6").and(&b("3")).to_string_radix(10), "2");
        assert_eq!(b("-6").or(&b("3")).to_string_radix(10), "-5");
        assert_eq!(b("-6").xor(&b("3")).to_string_radix(10), "-7");
        assert_eq!(b("5").not().to_string_radix(10), "-6");
        assert_eq!(b("2").pow(&b("100")).unwrap().to_string_radix(10), "1267650600228229401496703205376");
        assert_eq!(BigInt::from_f64(9007199254740993.0).unwrap().to_string_radix(10), "9007199254740992");
        assert_eq!(BigInt::from_f64(-1e20).unwrap().to_string_radix(10), "-100000000000000000000");
        assert_eq!(b("0x1f").to_string_radix(10), "31");
        assert_eq!(b("10").cmp_f64(10.5), Some(Ordering::Less));
        assert_eq!(b("11").cmp_f64(10.5), Some(Ordering::Greater));
        // large division
        let p = b("340282366920938463463374607431768211457");
        let d = b("18446744073709551629");
        let (q, r) = p.divrem(&d).unwrap();
        assert_eq!(q.mul(&d).add(&r), p);
        assert!(r.cmp(&d) == Ordering::Less);
    }
    #[test]
    fn divrem_fuzz() {
        let mut seed: u64 = 0x1234_5678_9abc_def0;
        let mut next = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..3000 {
            let la = (next() % 6) as usize + 1;
            let lb = (next() % 4) as usize + 1;
            let mut a = BigInt::zero();
            for _ in 0..la {
                a = a.shl(64).add(&BigInt::from_u64(next()));
            }
            let mut b = BigInt::zero();
            for _ in 0..lb {
                b = b.shl(64).add(&BigInt::from_u64(next() >> (next() % 64)));
            }
            if b.is_zero() {
                continue;
            }
            if next() & 1 == 1 {
                a = a.neg();
            }
            let (q, r) = a.divrem(&b).unwrap();
            assert_eq!(q.mul(&b).add(&r), a);
            assert!(mag_cmp(&r.mag, &b.mag) == Ordering::Less);
            assert_eq!(BigInt::from_js_string(&a.to_string_radix(10)).unwrap(), a);
            assert_eq!(BigInt::parse_radix(&b.to_string_radix(16), 16).unwrap(), b);
        }
    }
}
