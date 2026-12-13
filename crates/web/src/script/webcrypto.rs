//! Crypto primitives behind `crypto.subtle` and `crypto.getRandomValues`.
//!
//! Only the math lives here; keys, promises and parameter checks are in `prelude.js`
//! (section "crypto"). Supported: SHA-1 / 256 / 384 / 512, HMAC, PBKDF2, HKDF and AES in
//! GCM / CBC / CTR / KW mode. Public-key algorithms (RSA, ECDSA, ECDH) are not here: the
//! prelude answers NotSupportedError for them.
//!
//! Nothing in this file may log its inputs: they are keys and passwords.

use alloc::vec;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};

use aes::cipher::generic_array::GenericArray;
use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use ghash::universal_hash::UniversalHash;
use sha2::Digest;

// ------------------------------------------------------------------ random

/// The host's secure random source (`set_random_source`), 0 = none.
static RANDOM: AtomicUsize = AtomicUsize::new(0);
/// State of the stand-in generator used when the host gave no source (host tools, tests).
static WEAK: AtomicUsize = AtomicUsize::new(0x9E37_79B9);

/// The embedder's secure random generator (the kernel CSPRNG). Without one, random values
/// come from a plain generator that is fine for tests and NOT for secrets.
pub fn set_random_source(f: fn(&mut [u8])) {
    RANDOM.store(f as usize, Ordering::Relaxed);
}

pub fn has_random_source() -> bool {
    RANDOM.load(Ordering::Relaxed) != 0
}

pub fn random_fill(out: &mut [u8]) {
    let p = RANDOM.load(Ordering::Relaxed);
    if p != 0 {
        // SAFETY: only `set_random_source` stores here, and it stores a `fn(&mut [u8])`
        let f: fn(&mut [u8]) = unsafe { core::mem::transmute::<usize, fn(&mut [u8])>(p) };
        f(out);
        return;
    }
    let mut s = WEAK.load(Ordering::Relaxed) as u32 | 1;
    for b in out.iter_mut() {
        s ^= s << 13;
        s ^= s >> 17;
        s ^= s << 5;
        *b = (s >> 11) as u8;
    }
    WEAK.store(s as usize, Ordering::Relaxed);
}

// ------------------------------------------------------------------ hashes

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub fn parse(name: &str) -> Option<Hash> {
        let n = name.trim();
        if n.eq_ignore_ascii_case("SHA-1") {
            Some(Hash::Sha1)
        } else if n.eq_ignore_ascii_case("SHA-256") {
            Some(Hash::Sha256)
        } else if n.eq_ignore_ascii_case("SHA-384") {
            Some(Hash::Sha384)
        } else if n.eq_ignore_ascii_case("SHA-512") {
            Some(Hash::Sha512)
        } else {
            None
        }
    }

    /// Input block size in bytes (HMAC pads the key to it).
    pub fn block(self) -> usize {
        match self {
            Hash::Sha1 | Hash::Sha256 => 64,
            Hash::Sha384 | Hash::Sha512 => 128,
        }
    }

    /// Digest size in bytes.
    pub fn size(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }
}

/// A running hash of one of the four kinds (cloned to reuse the HMAC pad states).
#[derive(Clone)]
enum Running {
    S1(Sha1),
    S256(sha2::Sha256),
    S384(sha2::Sha384),
    S512(sha2::Sha512),
}

impl Running {
    fn new(h: Hash) -> Running {
        match h {
            Hash::Sha1 => Running::S1(Sha1::new()),
            Hash::Sha256 => Running::S256(sha2::Sha256::new()),
            Hash::Sha384 => Running::S384(sha2::Sha384::new()),
            Hash::Sha512 => Running::S512(sha2::Sha512::new()),
        }
    }

    fn update(&mut self, d: &[u8]) {
        match self {
            Running::S1(s) => s.update(d),
            Running::S256(s) => s.update(d),
            Running::S384(s) => s.update(d),
            Running::S512(s) => s.update(d),
        }
    }

    fn finish(self) -> Vec<u8> {
        match self {
            Running::S1(s) => s.finish().to_vec(),
            Running::S256(s) => s.finalize().to_vec(),
            Running::S384(s) => s.finalize().to_vec(),
            Running::S512(s) => s.finalize().to_vec(),
        }
    }
}

pub fn digest(h: Hash, data: &[u8]) -> Vec<u8> {
    let mut r = Running::new(h);
    r.update(data);
    r.finish()
}

/// SHA-1 (FIPS 180-4). Only here because old protocols still ask for it.
#[derive(Clone)]
struct Sha1 {
    h: [u32; 5],
    buf: [u8; 64],
    fill: usize,
    total: u64,
}

impl Sha1 {
    fn new() -> Sha1 {
        Sha1 { h: [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0], buf: [0; 64], fill: 0, total: 0 }
    }

    fn block(h: &mut [u32; 5], b: &[u8]) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([b[i * 4], b[i * 4 + 1], b[i * 4 + 2], b[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut bb, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((bb & c) | (!bb & d), 0x5A82_7999u32),
                20..=39 => (bb ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((bb & c) | (bb & d) | (c & d), 0x8F1B_BCDC),
                _ => (bb ^ c ^ d, 0xCA62_C1D6),
            };
            let t = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = bb.rotate_left(30);
            bb = a;
            a = t;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(bb);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }

    fn update(&mut self, mut d: &[u8]) {
        self.total = self.total.wrapping_add(d.len() as u64);
        if self.fill > 0 {
            let n = (64 - self.fill).min(d.len());
            self.buf[self.fill..self.fill + n].copy_from_slice(&d[..n]);
            self.fill += n;
            d = &d[n..];
            if self.fill < 64 {
                return;
            }
            let b = self.buf;
            Sha1::block(&mut self.h, &b);
            self.fill = 0;
        }
        while d.len() >= 64 {
            Sha1::block(&mut self.h, &d[..64]);
            d = &d[64..];
        }
        self.buf[..d.len()].copy_from_slice(d);
        self.fill = d.len();
    }

    fn finish(mut self) -> [u8; 20] {
        let bits = self.total.wrapping_mul(8);
        self.update(&[0x80]);
        while self.fill != 56 {
            self.update(&[0]);
        }
        self.update(&bits.to_be_bytes());
        let mut out = [0u8; 20];
        for i in 0..5 {
            out[i * 4..i * 4 + 4].copy_from_slice(&self.h[i].to_be_bytes());
        }
        out
    }
}

// ------------------------------------------------------------------ HMAC / PBKDF2 / HKDF

/// The two half-done hashes of an HMAC key (inner pad, outer pad).
fn hmac_states(h: Hash, key: &[u8]) -> (Running, Running) {
    let bs = h.block();
    let mut k = vec![0u8; bs];
    if key.len() > bs {
        let d = digest(h, key);
        k[..d.len()].copy_from_slice(&d);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut inner = Running::new(h);
    let mut outer = Running::new(h);
    let ipad: Vec<u8> = k.iter().map(|b| b ^ 0x36).collect();
    let opad: Vec<u8> = k.iter().map(|b| b ^ 0x5c).collect();
    inner.update(&ipad);
    outer.update(&opad);
    (inner, outer)
}

fn hmac_with(states: &(Running, Running), parts: &[&[u8]]) -> Vec<u8> {
    let mut i = states.0.clone();
    for p in parts {
        i.update(p);
    }
    let d = i.finish();
    let mut o = states.1.clone();
    o.update(&d);
    o.finish()
}

pub fn hmac(h: Hash, key: &[u8], data: &[u8]) -> Vec<u8> {
    hmac_with(&hmac_states(h, key), &[data])
}

/// PBKDF2 (RFC 8018). `iterations` is capped by the caller.
pub fn pbkdf2(h: Hash, password: &[u8], salt: &[u8], iterations: u32, len: usize) -> Vec<u8> {
    let st = hmac_states(h, password);
    let mut out = Vec::with_capacity(len);
    let mut block = 1u32;
    while out.len() < len {
        let mut u = hmac_with(&st, &[salt, &block.to_be_bytes()]);
        let mut t = u.clone();
        for _ in 1..iterations.max(1) {
            u = hmac_with(&st, &[&u]);
            for (a, b) in t.iter_mut().zip(u.iter()) {
                *a ^= *b;
            }
        }
        let n = (len - out.len()).min(t.len());
        out.extend_from_slice(&t[..n]);
        block = block.wrapping_add(1);
    }
    out
}

/// HKDF (RFC 5869). None when more than 255 blocks are asked for.
pub fn hkdf(h: Hash, key: &[u8], salt: &[u8], info: &[u8], len: usize) -> Option<Vec<u8>> {
    if len > 255 * h.size() {
        return None;
    }
    let zero = vec![0u8; h.size()];
    let prk = hmac(h, if salt.is_empty() { &zero } else { salt }, key);
    let st = hmac_states(h, &prk);
    let mut out = Vec::with_capacity(len);
    let mut prev: Vec<u8> = Vec::new();
    let mut n = 1u8;
    while out.len() < len {
        prev = hmac_with(&st, &[&prev, info, &[n]]);
        let take = (len - out.len()).min(prev.len());
        out.extend_from_slice(&prev[..take]);
        n = n.wrapping_add(1);
    }
    Some(out)
}

// ------------------------------------------------------------------ AES

enum Aes {
    A128(aes::Aes128),
    A192(aes::Aes192),
    A256(aes::Aes256),
}

impl Aes {
    fn new(key: &[u8]) -> Option<Aes> {
        match key.len() {
            16 => Some(Aes::A128(aes::Aes128::new(GenericArray::from_slice(key)))),
            24 => Some(Aes::A192(aes::Aes192::new(GenericArray::from_slice(key)))),
            32 => Some(Aes::A256(aes::Aes256::new(GenericArray::from_slice(key)))),
            _ => None,
        }
    }

    fn enc(&self, b: &mut [u8; 16]) {
        let g = GenericArray::from_mut_slice(b);
        match self {
            Aes::A128(c) => c.encrypt_block(g),
            Aes::A192(c) => c.encrypt_block(g),
            Aes::A256(c) => c.encrypt_block(g),
        }
    }

    fn dec(&self, b: &mut [u8; 16]) {
        let g = GenericArray::from_mut_slice(b);
        match self {
            Aes::A128(c) => c.decrypt_block(g),
            Aes::A192(c) => c.decrypt_block(g),
            Aes::A256(c) => c.decrypt_block(g),
        }
    }
}

/// XOR `data` with the key stream of counter blocks; the low `bits` of the block count up.
fn ctr_xor(aes: &Aes, counter: &[u8; 16], bits: u32, data: &mut [u8]) {
    let start = u128::from_be_bytes(*counter);
    let mask: u128 = if bits >= 128 { u128::MAX } else { (1u128 << bits) - 1 };
    let mut n: u128 = 0;
    for chunk in data.chunks_mut(16) {
        let c = (start & !mask) | ((start & mask).wrapping_add(n) & mask);
        let mut ks = c.to_be_bytes();
        aes.enc(&mut ks);
        for (d, k) in chunk.iter_mut().zip(ks.iter()) {
            *d ^= *k;
        }
        n = n.wrapping_add(1);
    }
}

/// AES-CTR (the same both ways). `bits` = how many low bits of the block are the counter.
pub fn aes_ctr(key: &[u8], counter: &[u8], bits: u32, data: &[u8]) -> Option<Vec<u8>> {
    let aes = Aes::new(key)?;
    if counter.len() != 16 || bits == 0 || bits > 128 {
        return None;
    }
    let mut c = [0u8; 16];
    c.copy_from_slice(counter);
    let mut out = data.to_vec();
    ctr_xor(&aes, &c, bits, &mut out);
    Some(out)
}

/// AES-CBC with PKCS#7 padding. None for a bad key / iv / padding.
pub fn aes_cbc(encrypt: bool, key: &[u8], iv: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let aes = Aes::new(key)?;
    if iv.len() != 16 {
        return None;
    }
    let mut prev = [0u8; 16];
    prev.copy_from_slice(iv);
    if encrypt {
        let pad = 16 - data.len() % 16;
        let mut out = data.to_vec();
        out.extend(core::iter::repeat(pad as u8).take(pad));
        for chunk in out.chunks_mut(16) {
            let mut b = [0u8; 16];
            for i in 0..16 {
                b[i] = chunk[i] ^ prev[i];
            }
            aes.enc(&mut b);
            chunk.copy_from_slice(&b);
            prev = b;
        }
        Some(out)
    } else {
        if data.is_empty() || data.len() % 16 != 0 {
            return None;
        }
        let mut out = Vec::with_capacity(data.len());
        for chunk in data.chunks(16) {
            let mut b = [0u8; 16];
            b.copy_from_slice(chunk);
            let c = b;
            aes.dec(&mut b);
            for i in 0..16 {
                b[i] ^= prev[i];
            }
            out.extend_from_slice(&b);
            prev = c;
        }
        let pad = *out.last()? as usize;
        if pad == 0 || pad > 16 || pad > out.len() || out[out.len() - pad..].iter().any(|&p| p as usize != pad) {
            return None;
        }
        out.truncate(out.len() - pad);
        Some(out)
    }
}

fn ghash_of(h: &[u8; 16], aad: &[u8], ct: &[u8]) -> [u8; 16] {
    let mut g = ghash::GHash::new(GenericArray::from_slice(h));
    g.update_padded(aad);
    g.update_padded(ct);
    let mut lens = [0u8; 16];
    lens[..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
    lens[8..].copy_from_slice(&((ct.len() as u64) * 8).to_be_bytes());
    g.update_padded(&lens);
    let t = g.finalize();
    let mut out = [0u8; 16];
    out.copy_from_slice(t.as_slice());
    out
}

/// AES-GCM (NIST SP 800-38D), any iv length, tag of `tag_len` bytes (4..=16) appended to
/// the ciphertext as WebCrypto does. Decrypt answers None when the tag does not match.
pub fn aes_gcm(encrypt: bool, key: &[u8], iv: &[u8], data: &[u8], aad: &[u8], tag_len: usize) -> Option<Vec<u8>> {
    let aes = Aes::new(key)?;
    if iv.is_empty() || !(4..=16).contains(&tag_len) {
        return None;
    }
    let mut h = [0u8; 16];
    aes.enc(&mut h);
    let j0: [u8; 16] = if iv.len() == 12 {
        let mut j = [0u8; 16];
        j[..12].copy_from_slice(iv);
        j[15] = 1;
        j
    } else {
        let mut g = ghash::GHash::new(GenericArray::from_slice(&h));
        g.update_padded(iv);
        let mut lens = [0u8; 16];
        lens[8..].copy_from_slice(&((iv.len() as u64) * 8).to_be_bytes());
        g.update_padded(&lens);
        let t = g.finalize();
        let mut j = [0u8; 16];
        j.copy_from_slice(t.as_slice());
        j
    };
    let mut first = j0;
    let n = u32::from_be_bytes([j0[12], j0[13], j0[14], j0[15]]).wrapping_add(1);
    first[12..].copy_from_slice(&n.to_be_bytes());
    let mut mask = j0;
    aes.enc(&mut mask);
    if encrypt {
        let mut out = data.to_vec();
        ctr_xor(&aes, &first, 32, &mut out);
        let mut tag = ghash_of(&h, aad, &out);
        for i in 0..16 {
            tag[i] ^= mask[i];
        }
        out.extend_from_slice(&tag[..tag_len]);
        Some(out)
    } else {
        if data.len() < tag_len {
            return None;
        }
        let (ct, tag) = data.split_at(data.len() - tag_len);
        let mut want = ghash_of(&h, aad, ct);
        for i in 0..16 {
            want[i] ^= mask[i];
        }
        // compare without an early exit
        let mut diff = 0u8;
        for i in 0..tag_len {
            diff |= want[i] ^ tag[i];
        }
        if diff != 0 {
            return None;
        }
        let mut out = ct.to_vec();
        ctr_xor(&aes, &first, 32, &mut out);
        Some(out)
    }
}

/// AES key wrap (RFC 3394). None for a bad length or a failed integrity check.
pub fn aes_kw(wrap: bool, key: &[u8], data: &[u8]) -> Option<Vec<u8>> {
    let aes = Aes::new(key)?;
    if wrap {
        if data.len() < 16 || data.len() % 8 != 0 {
            return None;
        }
        let n = data.len() / 8;
        let mut a = [0xA6u8; 8];
        let mut r = data.to_vec();
        for j in 0..6u64 {
            for i in 0..n {
                let mut b = [0u8; 16];
                b[..8].copy_from_slice(&a);
                b[8..].copy_from_slice(&r[i * 8..i * 8 + 8]);
                aes.enc(&mut b);
                let t = (n as u64) * j + i as u64 + 1;
                a.copy_from_slice(&b[..8]);
                for (x, y) in a.iter_mut().zip(t.to_be_bytes().iter()) {
                    *x ^= *y;
                }
                r[i * 8..i * 8 + 8].copy_from_slice(&b[8..]);
            }
        }
        let mut out = a.to_vec();
        out.extend_from_slice(&r);
        Some(out)
    } else {
        if data.len() < 24 || data.len() % 8 != 0 {
            return None;
        }
        let n = data.len() / 8 - 1;
        let mut a = [0u8; 8];
        a.copy_from_slice(&data[..8]);
        let mut r = data[8..].to_vec();
        for j in (0..6u64).rev() {
            for i in (0..n).rev() {
                let t = (n as u64) * j + i as u64 + 1;
                let mut b = [0u8; 16];
                b[..8].copy_from_slice(&a);
                for (x, y) in b[..8].iter_mut().zip(t.to_be_bytes().iter()) {
                    *x ^= *y;
                }
                b[8..].copy_from_slice(&r[i * 8..i * 8 + 8]);
                aes.dec(&mut b);
                a.copy_from_slice(&b[..8]);
                r[i * 8..i * 8 + 8].copy_from_slice(&b[8..]);
            }
        }
        if a != [0xA6u8; 8] {
            return None;
        }
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> alloc::string::String {
        b.iter().map(|x| alloc::format!("{:02x}", x)).collect()
    }

    fn unhex(s: &str) -> Vec<u8> {
        (0..s.len() / 2).map(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap()).collect()
    }

    #[test]
    fn digests() {
        assert_eq!(hex(&digest(Hash::Sha1, b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(hex(&digest(Hash::Sha1, b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")), "84983e441c3bd26ebaae4aa1f95129e5e54670f1");
        assert_eq!(hex(&digest(Hash::Sha256, b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(&digest(Hash::Sha384, b"abc")), "cb00753f45a35e8bb5a03d699ac65007272c32ab0eded1631a8b605a43ff5bed8086072ba1e7cc2358baeca134c825a7");
        assert_eq!(hex(&digest(Hash::Sha512, b"")), "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e");
    }

    #[test]
    fn hmac_and_kdfs() {
        // RFC 4231 case 2, RFC 2202 case 2
        assert_eq!(hex(&hmac(Hash::Sha256, b"Jefe", b"what do ya want for nothing?")), "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843");
        assert_eq!(hex(&hmac(Hash::Sha1, b"Jefe", b"what do ya want for nothing?")), "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79");
        // RFC 6070 case 2 (SHA-1), RFC 7914 section 11 (SHA-256, c = 1)
        assert_eq!(hex(&pbkdf2(Hash::Sha1, b"password", b"salt", 2, 20)), "ea6c014dc72d6f8ccd1ed92ace1d41f0d8de8957");
        assert_eq!(hex(&pbkdf2(Hash::Sha256, b"passwd", b"salt", 1, 64)), "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783");
        // RFC 5869 case 1
        let okm = hkdf(Hash::Sha256, &unhex("0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b0b"), &unhex("000102030405060708090a0b0c"), &unhex("f0f1f2f3f4f5f6f7f8f9"), 42).unwrap();
        assert_eq!(hex(&okm), "3cb25f25faacd57a90434f64d0362f2a2d2d0a90cf1a5a4c5db02d56ecc4c5bf34007208d5b887185865");
    }

    #[test]
    fn aes_modes() {
        // NIST GCM test case 4 (AES-128, 96-bit iv, aad)
        let key = unhex("feffe9928665731c6d6a8f9467308308");
        let iv = unhex("cafebabefacedbaddecaf888");
        let pt = unhex("d9313225f88406e5a55909c5aff5269a86a7a9531534f7da2e4c303d8a318a721c3c0c95956809532fcf0e2449a6b525b16aedf5aa0de657ba637b39");
        let aad = unhex("feedfacedeadbeeffeedfacedeadbeefabaddad2");
        let ct = aes_gcm(true, &key, &iv, &pt, &aad, 16).unwrap();
        assert_eq!(hex(&ct), "42831ec2217774244b7221b784d0d49ce3aa212f2c02a4e035c17e2329aca12e21d514b25466931c7d8f6a5aac84aa051ba30b396a0aac973d58e0915bc94fbc3221a5db94fae95ae7121a47");
        assert_eq!(aes_gcm(false, &key, &iv, &ct, &aad, 16).unwrap(), pt);
        let mut bad = ct.clone();
        bad[3] ^= 1;
        assert!(aes_gcm(false, &key, &iv, &bad, &aad, 16).is_none());
        // NIST GCM test case 6 (iv longer than 96 bits)
        let iv6 = unhex("9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a728c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b");
        let ct6 = aes_gcm(true, &key, &iv6, &pt, &aad, 16).unwrap();
        assert_eq!(hex(&ct6[ct6.len() - 16..]), "619cc5aefffe0bfa462af43c1699d050");
        // NIST SP 800-38A F.2.1 (CBC-AES128, first block) + PKCS#7 round trip
        let k = unhex("2b7e151628aed2a6abf7158809cf4f3c");
        let c = aes_cbc(true, &k, &unhex("000102030405060708090a0b0c0d0e0f"), &unhex("6bc1bee22e409f96e93d7e117393172a")).unwrap();
        assert_eq!(hex(&c[..16]), "7649abac8119b246cee98e9b12e9197d");
        assert_eq!(aes_cbc(false, &k, &unhex("000102030405060708090a0b0c0d0e0f"), &c).unwrap(), unhex("6bc1bee22e409f96e93d7e117393172a"));
        // NIST SP 800-38A F.5.1 (CTR-AES128)
        let s = aes_ctr(&k, &unhex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff"), 128, &unhex("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51")).unwrap();
        assert_eq!(hex(&s), "874d6191b620e3261bef6864990db6ce9806f66b7970fdff8617187bb9fffdff");
        // RFC 3394 4.1 (128-bit data with a 128-bit key)
        let w = aes_kw(true, &unhex("000102030405060708090a0b0c0d0e0f"), &unhex("00112233445566778899aabbccddeeff")).unwrap();
        assert_eq!(hex(&w), "1fa68b0a8112b447aef34bd8fb5a7b829d3e862371d2cfe5");
        assert_eq!(aes_kw(false, &unhex("000102030405060708090a0b0c0d0e0f"), &w).unwrap(), unhex("00112233445566778899aabbccddeeff"));
    }
}
