//! Web fonts: a font file as a page gives it - WOFF 2 (Brotli + the `glyf` / `loca` /
//! `hmtx` transforms of the W3C spec), WOFF 1 (zlib per table) or plain TrueType / OpenType - turned into the plain
//! TrueType / OpenType file the font parser reads. Never panics on a broken file (an error instead); sizes are
//! checked against `max` before anything is made.

#![no_std]
extern crate alloc;

use alloc::vec;
use alloc::vec::Vec;

/// What kind of file it is (by its first bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Woff2,
    Woff,
    /// TrueType outlines (`0x00010000` / `true`)
    TrueType,
    /// CFF outlines (`OTTO`)
    OpenType,
    /// a font collection (`ttcf`): not taken
    Collection,
    Unknown,
}

pub fn kind(b: &[u8]) -> Kind {
    match b.get(0..4) {
        Some(b"wOF2") => Kind::Woff2,
        Some(b"wOFF") => Kind::Woff,
        Some([0, 1, 0, 0]) | Some(b"true") => Kind::TrueType,
        Some(b"OTTO") => Kind::OpenType,
        Some(b"ttcf") => Kind::Collection,
        _ => Kind::Unknown,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    /// not a font we read
    Format,
    /// cut short or a value out of range
    Broken,
    /// bigger than `max`
    TooBig,
    /// the compressed data did not unpack
    Unpack,
}

/// The TrueType / OpenType bytes of web font `b`; at most `max` bytes are made.
#[cfg(feature="portable")]
pub fn decode(b: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    decode_with(b,max,|data,orig| miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(data, orig).map_err(|_| Error::Unpack))
}

/// Embed a bounded inflater, e.g. one that yields to a host scheduler.
pub fn decode_with(b:&[u8],max:usize,inflate:fn(&[u8],usize)->Result<Vec<u8>,Error>)->Result<Vec<u8>,Error>{
    match kind(b) {
        Kind::Woff2 => woff2(b, max),
        Kind::Woff => woff1(b, max,inflate),
        Kind::TrueType | Kind::OpenType => {
            if b.len() > max {
                return Err(Error::TooBig);
            }
            Ok(b.to_vec())
        }
        _ => Err(Error::Format),
    }
}

// ---------------------------------------------------------------- reading

struct R<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> R<'a> {
    fn new(b: &'a [u8]) -> R<'a> {
        R { b, i: 0 }
    }
    fn u8(&mut self) -> Result<u8, Error> {
        let v = *self.b.get(self.i).ok_or(Error::Broken)?;
        self.i += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16, Error> {
        let s = self.b.get(self.i..self.i + 2).ok_or(Error::Broken)?;
        self.i += 2;
        Ok(u16::from_be_bytes([s[0], s[1]]))
    }
    fn i16(&mut self) -> Result<i16, Error> {
        Ok(self.u16()? as i16)
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let s = self.b.get(self.i..self.i + 4).ok_or(Error::Broken)?;
        self.i += 4;
        Ok(u32::from_be_bytes([s[0], s[1], s[2], s[3]]))
    }
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.i.checked_add(n).ok_or(Error::Broken)?;
        let s = self.b.get(self.i..end).ok_or(Error::Broken)?;
        self.i = end;
        Ok(s)
    }
    /// UIntBase128 (WOFF2): 1-5 bytes, 7 bits each, no leading zero byte, at most 2^32 - 1
    fn base128(&mut self) -> Result<u32, Error> {
        let mut v: u32 = 0;
        for k in 0..5 {
            let c = self.u8()?;
            if k == 0 && c == 0x80 {
                return Err(Error::Broken);
            }
            if v & 0xFE00_0000 != 0 {
                return Err(Error::Broken);
            }
            v = (v << 7) | (c & 0x7F) as u32;
            if c & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err(Error::Broken)
    }
    /// 255UInt16 (WOFF2)
    fn u255(&mut self) -> Result<u16, Error> {
        let c = self.u8()?;
        Ok(match c {
            253 => self.u16()?,
            254 => self.u8()? as u16 + 506,
            255 => self.u8()? as u16 + 253,
            _ => c as u16,
        })
    }
}

fn be16(b: &[u8], at: usize) -> Option<u16> {
    let s = b.get(at..at + 2)?;
    Some(u16::from_be_bytes([s[0], s[1]]))
}

// ---------------------------------------------------------------- writing an sfnt

/// Tables -> a TrueType / OpenType file (records sorted by tag, tables 4-byte aligned, checksums).
fn sfnt(flavor: u32, mut tables: Vec<([u8; 4], Vec<u8>)>, max: usize) -> Result<Vec<u8>, Error> {
    tables.sort_by(|a, b| a.0.cmp(&b.0));
    let n = tables.len();
    if n == 0 || n > 0xFFFF {
        return Err(Error::Broken);
    }
    let mut total = 12 + 16 * n;
    for (_, d) in &tables {
        total = total.checked_add((d.len() + 3) & !3).ok_or(Error::TooBig)?;
    }
    if total > max {
        return Err(Error::TooBig);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(total).map_err(|_| Error::TooBig)?;
    out.extend_from_slice(&flavor.to_be_bytes());
    out.extend_from_slice(&(n as u16).to_be_bytes());
    let mut es = 0u16;
    while (1usize << (es + 1)) <= n {
        es += 1;
    }
    let sr = (1u16 << es) * 16;
    out.extend_from_slice(&sr.to_be_bytes());
    out.extend_from_slice(&es.to_be_bytes());
    out.extend_from_slice(&((n as u16) * 16 - sr).to_be_bytes());
    let mut off = 12 + 16 * n;
    for (tag, d) in &tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&checksum(d).to_be_bytes());
        out.extend_from_slice(&(off as u32).to_be_bytes());
        out.extend_from_slice(&(d.len() as u32).to_be_bytes());
        off += (d.len() + 3) & !3;
    }
    for (_, d) in &tables {
        out.extend_from_slice(d);
        while out.len() % 4 != 0 {
            out.push(0);
        }
    }
    Ok(out)
}

fn checksum(d: &[u8]) -> u32 {
    let mut s: u32 = 0;
    for c in d.chunks(4) {
        let mut w = [0u8; 4];
        w[..c.len()].copy_from_slice(c);
        s = s.wrapping_add(u32::from_be_bytes(w));
    }
    s
}

// ---------------------------------------------------------------- WOFF 1

fn woff1(b: &[u8], max: usize,inflate:fn(&[u8],usize)->Result<Vec<u8>,Error>) -> Result<Vec<u8>, Error> {
    let mut r = R::new(b);
    r.u32()?;
    let flavor = r.u32()?;
    let _length = r.u32()?;
    let num = r.u16()? as usize;
    r.u16()?;
    let total = r.u32()? as usize;
    if total > max {
        return Err(Error::TooBig);
    }
    r.i = 44;
    let mut tables = Vec::with_capacity(num);
    let mut sum = 0usize;
    for _ in 0..num {
        let tag = r.take(4)?;
        let off = r.u32()? as usize;
        let comp = r.u32()? as usize;
        let orig = r.u32()? as usize;
        let _cs = r.u32()?;
        sum = sum.saturating_add(orig);
        if orig > max || sum > max || comp > orig {
            return Err(Error::TooBig);
        }
        let data = b.get(off..off.checked_add(comp).ok_or(Error::Broken)?).ok_or(Error::Broken)?;
        let t = if comp < orig {
            let v = inflate(data,orig)?;
            if v.len() != orig {
                return Err(Error::Broken);
            }
            v
        } else {
            data.to_vec()
        };
        tables.push(([tag[0], tag[1], tag[2], tag[3]], t));
    }
    sfnt(flavor, tables, max)
}

// ---------------------------------------------------------------- WOFF 2

const KNOWN: [&[u8; 4]; 63] = [
    b"cmap", b"head", b"hhea", b"hmtx", b"maxp", b"name", b"OS/2", b"post", b"cvt ", b"fpgm", b"glyf", b"loca", b"prep", b"CFF ", b"VORG", b"EBDT",
    b"EBLC", b"gasp", b"hdmx", b"kern", b"LTSH", b"PCLT", b"VDMX", b"vhea", b"vmtx", b"BASE", b"GDEF", b"GPOS", b"GSUB", b"EBSC", b"JSTF", b"MATH",
    b"CBDT", b"CBLC", b"COLR", b"CPAL", b"SVG ", b"sbix", b"acnt", b"avar", b"bdat", b"bloc", b"bsln", b"cvar", b"fdsc", b"feat", b"fmtx", b"fvar",
    b"gvar", b"hsty", b"just", b"lcar", b"mort", b"morx", b"opbd", b"prop", b"trak", b"Zapf", b"Silf", b"Glat", b"Gloc", b"Feat", b"Sill",
];

struct Entry {
    tag: [u8; 4],
    orig: usize,
    /// bytes in the unpacked stream
    len: usize,
    transformed: bool,
}

fn woff2(b: &[u8], max: usize) -> Result<Vec<u8>, Error> {
    let mut r = R::new(b);
    r.u32()?;
    let flavor = r.u32()?;
    let _length = r.u32()?;
    let num = r.u16()? as usize;
    r.u16()?;
    let total_sfnt = r.u32()? as usize;
    let comp = r.u32()? as usize;
    r.i = 48;
    if num == 0 || total_sfnt > max.saturating_mul(2) {
        return Err(Error::TooBig);
    }
    if flavor == u32::from_be_bytes(*b"ttcf") {
        return Err(Error::Format);
    }
    let mut dir = Vec::with_capacity(num);
    let mut stream_len = 0usize;
    for _ in 0..num {
        let flags = r.u8()?;
        let tag = if flags & 0x3F == 0x3F {
            let t = r.take(4)?;
            [t[0], t[1], t[2], t[3]]
        } else {
            *KNOWN[(flags & 0x3F) as usize]
        };
        let ver = flags >> 6;
        let orig = r.base128()? as usize;
        let glyf_loca = &tag == b"glyf" || &tag == b"loca";
        let transformed = if glyf_loca { ver != 3 } else { ver != 0 };
        let len = if transformed { r.base128()? as usize } else { orig };
        if &tag == b"loca" && transformed && len != 0 {
            return Err(Error::Broken);
        }
        if orig > max || len > max {
            return Err(Error::TooBig);
        }
        stream_len = stream_len.checked_add(len).ok_or(Error::TooBig)?;
        dir.push(Entry { tag, orig, len, transformed });
    }
    if stream_len > max {
        return Err(Error::TooBig);
    }
    let packed = r.take(comp)?;
    let data = brotli(packed, stream_len)?;
    // the tables as they are in the stream
    let mut at = 0usize;
    let mut raw: Vec<(&[u8; 4], &[u8], bool, usize)> = Vec::with_capacity(num);
    for e in &dir {
        let s = data.get(at..at + e.len).ok_or(Error::Broken)?;
        raw.push((&e.tag, s, e.transformed, e.orig));
        at += e.len;
    }
    let find = |t: &[u8; 4]| raw.iter().find(|x| x.0 == t);
    let mut tables: Vec<([u8; 4], Vec<u8>)> = Vec::with_capacity(num);
    // glyf + loca (transformed): rebuilt together; the bounding boxes' xMin go to a transformed hmtx
    let mut x_mins: Option<Vec<i16>> = None;
    let mut index_format = None;
    if let Some(&(_, g, true, _)) = find(b"glyf") {
        let (glyf, loca, mins, fmt) = rebuild_glyf(g, max)?;
        x_mins = Some(mins);
        index_format = Some(fmt);
        tables.push((*b"glyf", glyf));
        tables.push((*b"loca", loca));
    }
    for &(tag, s, transformed, orig) in &raw {
        if (tag == b"glyf" || tag == b"loca") && transformed {
            continue;
        }
        if tag == b"glyf" || tag == b"loca" {
            tables.push((*tag, s.to_vec()));
            continue;
        }
        if tag == b"hmtx" && transformed {
            let hhea = find(b"hhea").map(|x| x.1).ok_or(Error::Broken)?;
            let maxp = find(b"maxp").map(|x| x.1).ok_or(Error::Broken)?;
            let mins = x_mins.as_ref().ok_or(Error::Broken)?;
            tables.push((*b"hmtx", rebuild_hmtx(s, hhea, maxp, mins, orig)?));
            continue;
        }
        if transformed {
            return Err(Error::Format);
        }
        let mut t = s.to_vec();
        // head.indexToLocFormat follows the rebuilt loca
        if tag == b"head" {
            if let (Some(f), true) = (index_format, t.len() >= 52) {
                t[50..52].copy_from_slice(&f.to_be_bytes());
            }
        }
        tables.push((*tag, t));
    }
    sfnt(flavor, tables, max)
}

/// Brotli memory on the heap within a budget (the crate's own stack pool panics when it runs out; an allocation
/// past the budget or a failed one gives an empty piece, which the decoder turns into an error).
struct Heap<T> {
    left: alloc::rc::Rc<core::cell::Cell<usize>>,
    _t: core::marker::PhantomData<T>,
}

#[derive(Default)]
struct Mem<T>(Vec<T>);

impl<T> brotli_decompressor::SliceWrapper<T> for Mem<T> {
    fn slice(&self) -> &[T] {
        &self.0
    }
}

impl<T> brotli_decompressor::SliceWrapperMut<T> for Mem<T> {
    fn slice_mut(&mut self) -> &mut [T] {
        &mut self.0
    }
}

impl<T: Clone + Default> brotli_decompressor::Allocator<T> for Heap<T> {
    type AllocatedMemory = Mem<T>;
    fn alloc_cell(&mut self, len: usize) -> Mem<T> {
        let bytes = len.saturating_mul(core::mem::size_of::<T>().max(1));
        if bytes > self.left.get() {
            return Mem(Vec::new());
        }
        let mut v = Vec::new();
        if v.try_reserve_exact(len).is_err() {
            return Mem(Vec::new());
        }
        v.resize(len, T::default());
        self.left.set(self.left.get() - bytes);
        Mem(v)
    }
    fn free_cell(&mut self, data: Mem<T>) {
        let bytes = data.0.len().saturating_mul(core::mem::size_of::<T>().max(1));
        self.left.set(self.left.get() + bytes);
    }
}

/// Brotli unpacking into exactly `len` bytes. The window the stream asks for (RFC 7932 9.1) bounds the memory:
/// at most the window + 4 MB of tables.
fn brotli(packed: &[u8], len: usize) -> Result<Vec<u8>, Error> {
    use brotli_decompressor::{BrotliDecompressStream, BrotliResult, BrotliState, HuffmanCode};
    let b0 = *packed.first().ok_or(Error::Broken)?;
    let wbits = if b0 & 1 == 0 {
        16
    } else if (b0 >> 1) & 7 != 0 {
        17 + ((b0 >> 1) & 7) as u32
    } else {
        match (b0 >> 4) & 7 {
            0 => 17,
            1 => return Err(Error::Format),
            m => 8 + m as u32,
        }
    };
    let budget = (1usize << wbits) + (4 << 20);
    if budget > 24 << 20 {
        return Err(Error::TooBig);
    }
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| Error::TooBig)?;
    out.resize(len, 0u8);
    let left = alloc::rc::Rc::new(core::cell::Cell::new(budget));
    let mut st = BrotliState::new(
        Heap::<u8> { left: left.clone(), _t: core::marker::PhantomData },
        Heap::<u32> { left: left.clone(), _t: core::marker::PhantomData },
        Heap::<HuffmanCode> { left: left.clone(), _t: core::marker::PhantomData },
    );
    let (mut avail_in, mut in_off, mut avail_out, mut out_off, mut total) = (packed.len(), 0usize, len, 0usize, 0usize);
    let r = BrotliDecompressStream(&mut avail_in, &mut in_off, packed, &mut avail_out, &mut out_off, &mut out, &mut total, &mut st);
    match r {
        BrotliResult::ResultSuccess if out_off == len => Ok(out),
        BrotliResult::ResultSuccess | BrotliResult::NeedsMoreOutput | BrotliResult::NeedsMoreInput => Err(Error::Broken),
        BrotliResult::ResultFailure => Err(Error::Unpack),
    }
}

// ---------------------------------------------------------------- glyf / loca

const ON_CURVE: u8 = 0x01;
const X_SHORT: u8 = 0x02;
const Y_SHORT: u8 = 0x04;
const X_SAME_OR_POS: u8 = 0x10;
const Y_SAME_OR_POS: u8 = 0x20;
const OVERLAP_SIMPLE: u8 = 0x40;

fn with_sign(flag: u8, v: i32) -> i32 {
    if flag & 1 != 0 {
        v
    } else {
        -v
    }
}

/// (glyf, loca, xMin of every glyph, loca format)
fn rebuild_glyf(t: &[u8], max: usize) -> Result<(Vec<u8>, Vec<u8>, Vec<i16>, u16), Error> {
    let mut h = R::new(t);
    h.u16()?;
    let options = h.u16()?;
    let n = h.u16()? as usize;
    let fmt = h.u16()?;
    if fmt > 1 {
        return Err(Error::Broken);
    }
    let mut sizes = [0usize; 7];
    for s in sizes.iter_mut() {
        *s = h.u32()? as usize;
    }
    let mut take = |k: usize| -> Result<&[u8], Error> { h.take(sizes[k]) };
    let n_contour = take(0)?;
    let n_points = take(1)?;
    let flags = take(2)?;
    let glyphs = take(3)?;
    let composite = take(4)?;
    let bbox_all = take(5)?;
    let instr = take(6)?;
    let overlap = if options & 1 != 0 { Some(h.take((n + 7) >> 3)?) } else { None };
    if n_contour.len() < 2 * n {
        return Err(Error::Broken);
    }
    let bm_len = ((n + 31) >> 5) << 2;
    let bbox_bits = bbox_all.get(..bm_len).ok_or(Error::Broken)?;
    let mut bbox = R::new(&bbox_all[bm_len..]);
    let mut np = R::new(n_points);
    let mut fl = R::new(flags);
    let mut gs = R::new(glyphs);
    let mut cs = R::new(composite);
    let mut is = R::new(instr);
    let bit = |bits: &[u8], i: usize| bits.get(i >> 3).map(|b| b & (0x80 >> (i & 7)) != 0).unwrap_or(false);

    let mut glyf: Vec<u8> = Vec::new();
    let mut offs: Vec<usize> = Vec::with_capacity(n + 1);
    let mut x_mins = vec![0i16; n];
    let mut pts: Vec<(i32, i32, bool)> = Vec::new();
    let mut ends: Vec<u16> = Vec::new();
    for g in 0..n {
        offs.push(glyf.len());
        let nc = i16::from_be_bytes([n_contour[2 * g], n_contour[2 * g + 1]]);
        let has_bbox = bit(bbox_bits, g);
        if nc == 0 {
            if has_bbox {
                return Err(Error::Broken);
            }
            continue;
        }
        if nc > 0 {
            // a simple glyph: contours, points (triplets), instructions
            ends.clear();
            pts.clear();
            let mut end: i32 = -1;
            for _ in 0..nc {
                end += np.u255()? as i32;
                if end > 0xFFFF {
                    return Err(Error::Broken);
                }
                ends.push(end as u16);
            }
            let count = (end + 1) as usize;
            if count > 0xFFFF {
                return Err(Error::Broken);
            }
            let (mut x, mut y) = (0i32, 0i32);
            for _ in 0..count {
                let f = fl.u8()?;
                let on = f >> 7 == 0;
                let f = f & 0x7F;
                let (dx, dy) = if f < 10 {
                    (0, with_sign(f, (((f & 14) as i32) << 7) + gs.u8()? as i32))
                } else if f < 20 {
                    (with_sign(f, ((((f - 10) & 14) as i32) << 7) + gs.u8()? as i32), 0)
                } else if f < 84 {
                    let b0 = (f - 20) as i32;
                    let b1 = gs.u8()? as i32;
                    (with_sign(f, 1 + (b0 & 0x30) + (b1 >> 4)), with_sign(f >> 1, 1 + ((b0 & 0x0C) << 2) + (b1 & 0x0F)))
                } else if f < 120 {
                    let b0 = (f - 84) as i32;
                    let (p, q) = (gs.u8()? as i32, gs.u8()? as i32);
                    (with_sign(f, 1 + ((b0 / 12) << 8) + p), with_sign(f >> 1, 1 + (((b0 % 12) >> 2) << 8) + q))
                } else if f < 124 {
                    let (p, q, s) = (gs.u8()? as i32, gs.u8()? as i32, gs.u8()? as i32);
                    (with_sign(f, (p << 4) + (q >> 4)), with_sign(f >> 1, ((q & 0x0F) << 8) + s))
                } else {
                    let (p, q, s, u) = (gs.u8()? as i32, gs.u8()? as i32, gs.u8()? as i32, gs.u8()? as i32);
                    (with_sign(f, (p << 8) + q), with_sign(f >> 1, (s << 8) + u))
                };
                x += dx;
                y += dy;
                if x.abs() > 0x7FFF || y.abs() > 0x7FFF {
                    return Err(Error::Broken);
                }
                pts.push((x, y, on));
            }
            let ilen = gs.u255()? as usize;
            let code = is.take(ilen)?;
            let (x0, y0, x1, y1) = if has_bbox {
                (bbox.i16()?, bbox.i16()?, bbox.i16()?, bbox.i16()?)
            } else {
                let mut b = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
                for &(px, py, _) in &pts {
                    b = (b.0.min(px), b.1.min(py), b.2.max(px), b.3.max(py));
                }
                (b.0 as i16, b.1 as i16, b.2 as i16, b.3 as i16)
            };
            x_mins[g] = x0;
            glyf.extend_from_slice(&nc.to_be_bytes());
            for v in [x0, y0, x1, y1] {
                glyf.extend_from_slice(&v.to_be_bytes());
            }
            for e in &ends {
                glyf.extend_from_slice(&e.to_be_bytes());
            }
            glyf.extend_from_slice(&(ilen as u16).to_be_bytes());
            glyf.extend_from_slice(code);
            // flags, then x and y deltas in the plain TrueType packing
            let overlap_first = overlap.map(|o| bit(o, g)).unwrap_or(false);
            let (mut lx, mut ly) = (0i32, 0i32);
            let start = glyf.len();
            let mut xs: Vec<u8> = Vec::with_capacity(count * 2);
            let mut ys: Vec<u8> = Vec::with_capacity(count * 2);
            for (k, &(px, py, on)) in pts.iter().enumerate() {
                let (dx, dy) = (px - lx, py - ly);
                lx = px;
                ly = py;
                let mut f = if on { ON_CURVE } else { 0 };
                if k == 0 && overlap_first {
                    f |= OVERLAP_SIMPLE;
                }
                if dx == 0 {
                    f |= X_SAME_OR_POS;
                } else if dx > -256 && dx < 256 {
                    f |= X_SHORT;
                    if dx > 0 {
                        f |= X_SAME_OR_POS;
                    }
                    xs.push(dx.unsigned_abs() as u8);
                } else {
                    xs.extend_from_slice(&(dx as i16).to_be_bytes());
                }
                if dy == 0 {
                    f |= Y_SAME_OR_POS;
                } else if dy > -256 && dy < 256 {
                    f |= Y_SHORT;
                    if dy > 0 {
                        f |= Y_SAME_OR_POS;
                    }
                    ys.push(dy.unsigned_abs() as u8);
                } else {
                    ys.extend_from_slice(&(dy as i16).to_be_bytes());
                }
                glyf.push(f);
            }
            let _ = start;
            glyf.extend_from_slice(&xs);
            glyf.extend_from_slice(&ys);
        } else if nc == -1 {
            // a composite glyph: its components as they are, its box given
            if !has_bbox {
                return Err(Error::Broken);
            }
            let (x0, y0, x1, y1) = (bbox.i16()?, bbox.i16()?, bbox.i16()?, bbox.i16()?);
            x_mins[g] = x0;
            let from = cs.i;
            let mut instructions = false;
            loop {
                let f = cs.u16()?;
                cs.u16()?;
                cs.take(if f & 0x0001 != 0 { 4 } else { 2 })?;
                if f & 0x0008 != 0 {
                    cs.take(2)?;
                } else if f & 0x0040 != 0 {
                    cs.take(4)?;
                } else if f & 0x0080 != 0 {
                    cs.take(8)?;
                }
                instructions |= f & 0x0100 != 0;
                if f & 0x0020 == 0 {
                    break;
                }
            }
            let parts = &composite[from..cs.i];
            glyf.extend_from_slice(&nc.to_be_bytes());
            for v in [x0, y0, x1, y1] {
                glyf.extend_from_slice(&v.to_be_bytes());
            }
            glyf.extend_from_slice(parts);
            if instructions {
                let ilen = gs.u255()? as usize;
                glyf.extend_from_slice(&(ilen as u16).to_be_bytes());
                glyf.extend_from_slice(is.take(ilen)?);
            }
        } else {
            return Err(Error::Broken);
        }
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
        if glyf.len() > max {
            return Err(Error::TooBig);
        }
    }
    offs.push(glyf.len());
    let mut loca = Vec::with_capacity((n + 1) * if fmt == 0 { 2 } else { 4 });
    for &o in &offs {
        if fmt == 0 {
            if o / 2 > 0xFFFF {
                return Err(Error::TooBig);
            }
            loca.extend_from_slice(&((o / 2) as u16).to_be_bytes());
        } else {
            loca.extend_from_slice(&(o as u32).to_be_bytes());
        }
    }
    Ok((glyf, loca, x_mins, fmt))
}

// ---------------------------------------------------------------- hmtx

fn rebuild_hmtx(t: &[u8], hhea: &[u8], maxp: &[u8], x_mins: &[i16], orig: usize) -> Result<Vec<u8>, Error> {
    let n_glyphs = be16(maxp, 4).ok_or(Error::Broken)? as usize;
    let n_metrics = (be16(hhea, 34).ok_or(Error::Broken)? as usize).min(n_glyphs);
    if n_metrics == 0 || x_mins.len() < n_glyphs {
        return Err(Error::Broken);
    }
    let mut r = R::new(t);
    let flags = r.u8()?;
    if flags & 0xFC != 0 || flags & 3 == 0 {
        return Err(Error::Broken);
    }
    let mut adv = Vec::with_capacity(n_metrics);
    for _ in 0..n_metrics {
        adv.push(r.u16()?);
    }
    let mut out = Vec::with_capacity(orig.max(4 * n_metrics + 2 * (n_glyphs - n_metrics)));
    let mut lsb = Vec::with_capacity(n_glyphs);
    for g in 0..n_metrics {
        lsb.push(if flags & 1 == 0 { r.i16()? } else { x_mins[g] });
    }
    for g in n_metrics..n_glyphs {
        lsb.push(if flags & 2 == 0 { r.i16()? } else { x_mins[g] });
    }
    for g in 0..n_metrics {
        out.extend_from_slice(&adv[g].to_be_bytes());
        out.extend_from_slice(&lsb[g].to_be_bytes());
    }
    for v in &lsb[n_metrics..] {
        out.extend_from_slice(&v.to_be_bytes());
    }
    Ok(out)
}
