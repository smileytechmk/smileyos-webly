//! Values and strings.

use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::Layout;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::ptr::NonNull;
use alloc::boxed::Box;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct ObjId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct SymId(pub u32);

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Atom(pub u32);

pub struct JsStr {
    p: NonNull<StrHead>,
}

// SAFETY: the block is immutable after it is built and its counts are atomic (like Arc<str>);
// an append buffer only grows behind what any string reads.
unsafe impl Send for JsStr {}
unsafe impl Sync for JsStr {}

/// Header of a string block. The UTF-8 text follows it, or (`buf` set) lives in a shared
/// append buffer of which this string is the first `bytes` bytes.
#[repr(C)]
struct StrHead {
    rc: AtomicU32,
    bytes: u32,
    /// UTF-16 length; `ASCII` bit = every byte is ASCII
    len16: u32,
    /// null = the text follows this header; else the append buffer that holds it
    buf: *mut Buf,
    /// positions inside a long non-ASCII string, built on the first indexed read (null =
    /// none yet): `[n, unit_0, byte_0, unit_1, byte_1, ..]`, entry k = the first char at or
    /// after UTF-16 index `k * INDEX_STEP`
    index: AtomicPtr<u32>,
}

// SAFETY: the raw pointers are owned by the block and only used through JsStr (see below)
unsafe impl Sync for StrHead {}

/// An append buffer: text that strings share as prefixes of it. `s + t` where `s` is the
/// longest string of the buffer and `t` fits writes `t` behind it (a new header, the same
/// buffer), so building a long string piece by piece costs the pieces, not a copy of the
/// whole string each time (the engine has no ropes; before 10-17 a 100 K-piece string cost
/// ~50 GB of copying, which stalled reCAPTCHA's worker for minutes). Strings that still
/// hold the shorter prefixes stay right: nothing before `used` ever changes.
#[repr(C)]
struct Buf {
    rc: AtomicU32,
    cap: u32,
    used: AtomicU32,
}

const ASCII: u32 = 1 << 31;
/// `len16` bit: this string came out of `concat` (the next concat of it starts an append
/// buffer; a one-off `a + b` stays a plain block)
const GREW: u32 = 1 << 30;
const FLAGS: u32 = ASCII | GREW;
/// A concatenation this long (bytes) goes into an append buffer.
const APPEND_MIN: u32 = 256;
/// Non-ASCII strings of this many UTF-16 units get a position index on their first indexed
/// read; one entry per `INDEX_STEP` units.
const INDEX_MIN: u32 = 128;
const INDEX_STEP: usize = 32;

/// The empty string: one block for all of them, never freed (it starts with 2^30 counts).
static EMPTY: StrHead = StrHead { rc: AtomicU32::new(1 << 30), bytes: 0, len16: ASCII, buf: core::ptr::null_mut(), index: AtomicPtr::new(core::ptr::null_mut()) };

/// Immutable JS string (stored as UTF-8; lengths and indices follow UTF-16 rules).
/// One pointer to a shared block (count, sizes, text): a `Value` is 12 bytes on i686
/// (16 on x86_64) instead of 16 (24) with a counted `Arc<str>` + lengths beside it.
impl JsStr {
    fn layout(bytes: usize) -> Layout {
        match Layout::from_size_align(core::mem::size_of::<StrHead>() + bytes, core::mem::align_of::<StrHead>()) {
            Ok(l) => l,
            Err(_) => alloc::alloc::handle_alloc_error(Layout::new::<StrHead>()),
        }
    }

    fn buf_layout(cap: usize) -> Layout {
        match Layout::from_size_align(core::mem::size_of::<Buf>() + cap, core::mem::align_of::<Buf>()) {
            Ok(l) => l,
            Err(_) => alloc::alloc::handle_alloc_error(Layout::new::<Buf>()),
        }
    }

    /// A block for `parts` joined (count 1), the text inline.
    fn build(parts: &[&str], len16: u32, ascii: bool) -> JsStr {
        JsStr::build_flags(parts, len16, if ascii { ASCII } else { 0 })
    }

    fn build_flags(parts: &[&str], len16: u32, flags: u32) -> JsStr {
        let bytes: usize = parts.iter().map(|s| s.len()).sum();
        if bytes == 0 {
            return JsStr::empty();
        }
        let l = JsStr::layout(bytes);
        // SAFETY: `l` has a non-zero size; the header and the text are written before use
        unsafe {
            let raw = alloc::alloc::alloc(l) as *mut StrHead;
            let Some(p) = NonNull::new(raw) else { alloc::alloc::handle_alloc_error(l) };
            raw.write(StrHead { rc: AtomicU32::new(1), bytes: bytes as u32, len16: len16 | flags, buf: core::ptr::null_mut(), index: AtomicPtr::new(core::ptr::null_mut()) });
            let mut at = (raw as *mut u8).add(core::mem::size_of::<StrHead>());
            for s in parts {
                core::ptr::copy_nonoverlapping(s.as_ptr(), at, s.len());
                at = at.add(s.len());
            }
            JsStr { p }
        }
    }

    /// A string that is the first `bytes` bytes of `buf` (takes one count of it).
    unsafe fn view(buf: *mut Buf, bytes: u32, len16: u32, flags: u32) -> JsStr {
        let l = JsStr::layout(0);
        let raw = alloc::alloc::alloc(l) as *mut StrHead;
        let Some(p) = NonNull::new(raw) else { alloc::alloc::handle_alloc_error(l) };
        raw.write(StrHead { rc: AtomicU32::new(1), bytes, len16: len16 | flags, buf, index: AtomicPtr::new(core::ptr::null_mut()) });
        JsStr { p }
    }

    fn empty() -> JsStr {
        EMPTY.rc.fetch_add(1, Ordering::Relaxed);
        JsStr { p: NonNull::from(&EMPTY) }
    }

    #[inline]
    fn head(&self) -> &StrHead {
        // SAFETY: `p` points to a live block while this JsStr exists
        unsafe { self.p.as_ref() }
    }

    #[inline]
    fn text_ptr(&self) -> *const u8 {
        let h = self.head();
        // SAFETY: inline text follows the header; a buffer's text follows its header
        unsafe {
            if h.buf.is_null() {
                (self.p.as_ptr() as *const u8).add(core::mem::size_of::<StrHead>())
            } else {
                (h.buf as *const u8).add(core::mem::size_of::<Buf>())
            }
        }
    }

    pub fn new(s: &str) -> JsStr {
        let ascii = s.is_ascii();
        let len16 = if ascii { s.len() as u32 } else { s.chars().map(|c| c.len_utf16() as u32).sum() };
        JsStr::build(&[s], len16, ascii)
    }

    pub fn from_string(s: String) -> JsStr {
        JsStr::new(&s)
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        let h = self.head();
        // SAFETY: the text holds `bytes` bytes of valid UTF-8 (a buffer's first `bytes` bytes
        // never change after they were written)
        unsafe { core::str::from_utf8_unchecked(core::slice::from_raw_parts(self.text_ptr(), h.bytes as usize)) }
    }

    /// (address of the shared text, its bytes): tells copies of one string apart from
    /// equal strings (heap census).
    pub fn heap_id(&self) -> (usize, usize) {
        (self.p.as_ptr() as usize, self.head().bytes as usize)
    }

    /// Heap bytes of a string block with `bytes` bytes of text (census).
    pub fn block_bytes(bytes: usize) -> usize {
        core::mem::size_of::<StrHead>() + bytes
    }

    /// Length in UTF-16 code units.
    #[inline]
    pub fn len(&self) -> usize {
        (self.head().len16 & !FLAGS) as usize
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.head().bytes == 0
    }

    #[inline]
    pub fn is_ascii(&self) -> bool {
        self.head().len16 & ASCII != 0
    }

    pub fn ptr_eq(a: &JsStr, b: &JsStr) -> bool {
        a.p == b.p
    }

    /// The position index of a long non-ASCII string (built on first use), or None for a
    /// short one.
    fn index(&self) -> Option<&[u32]> {
        let h = self.head();
        if h.len16 & ASCII != 0 || (h.len16 & !FLAGS) < INDEX_MIN {
            return None;
        }
        let mut t = h.index.load(Ordering::Acquire);
        if t.is_null() {
            let s = self.as_str();
            let n = (self.len() + INDEX_STEP - 1) / INDEX_STEP;
            let mut v: Vec<u32> = Vec::with_capacity(1 + 2 * n);
            v.push(n as u32);
            let mut next = 0usize;
            let mut unit = 0usize;
            for (bi, c) in s.char_indices() {
                // entry k = the char that holds unit k * STEP (a surrogate pair that straddles
                // the boundary starts one unit before it: an entry at the next char put the
                // walk one unit past its target - `u[i - n]` underflowed, Facebook 10-18)
                let units = c.len_utf16();
                while next < n && unit + units > next * INDEX_STEP {
                    v.push(unit as u32);
                    v.push(bi as u32);
                    next += 1;
                }
                unit += units;
            }
            while next < n {
                v.push(unit as u32);
                v.push(s.len() as u32);
                next += 1;
            }
            let b: Box<[u32]> = v.into_boxed_slice();
            let raw = Box::into_raw(b) as *mut u32;
            match h.index.compare_exchange(core::ptr::null_mut(), raw, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => t = raw,
                Err(other) => {
                    // SAFETY: ours was never shared; the table's length is its first entry
                    unsafe { drop(Box::from_raw(core::ptr::slice_from_raw_parts_mut(raw, 1 + 2 * n))) };
                    t = other;
                }
            }
        }
        // SAFETY: a live table of `1 + 2 * n` entries, never changed after it was installed
        unsafe {
            let n = *t as usize;
            Some(core::slice::from_raw_parts(t, 1 + 2 * n))
        }
    }

    /// A (UTF-16 index, byte offset) at or before `i16` to start walking from.
    #[inline]
    fn seek(&self, i16: usize) -> (usize, usize) {
        match self.index() {
            Some(t) => {
                let n = t[0] as usize;
                let k = (i16 / INDEX_STEP).min(n.saturating_sub(1));
                if n == 0 {
                    (0, 0)
                } else {
                    (t[1 + 2 * k] as usize, t[2 + 2 * k] as usize)
                }
            }
            None => (0, 0),
        }
    }

    /// UTF-16 code unit at index.
    pub fn code_unit(&self, i: usize) -> Option<u16> {
        if i >= self.len() {
            return None;
        }
        if self.is_ascii() {
            return Some(self.as_str().as_bytes()[i] as u16);
        }
        let (mut n, b) = self.seek(i);
        let mut buf = [0u16; 2];
        for c in self.as_str()[b..].chars() {
            let u = c.encode_utf16(&mut buf);
            if i < n + u.len() {
                return Some(u[i - n]);
            }
            n += u.len();
        }
        None
    }

    pub fn to_utf16(&self) -> Vec<u16> {
        self.as_str().encode_utf16().collect()
    }

    pub fn from_utf16(u: &[u16]) -> JsStr {
        JsStr::from_string(String::from_utf16_lossy(u))
    }

    /// Substring by UTF-16 indices [a, b).
    pub fn substring(&self, a: usize, b: usize) -> JsStr {
        let b = if b > self.len() { self.len() } else { b };
        if a >= b {
            return JsStr::empty();
        }
        if a == 0 && b == self.len() {
            return self.clone();
        }
        if self.is_ascii() {
            return JsStr::build(&[&self.as_str()[a..b]], (b - a) as u32, true);
        }
        let (ba, bb) = (self.byte_index(a), self.byte_index(b));
        match (ba, bb) {
            (Some(x), Some(y)) => JsStr::new(&self.as_str()[x..y]),
            _ => {
                let u = self.to_utf16();
                JsStr::from_utf16(&u[a..b])
            }
        }
    }

    /// Byte offset of a UTF-16 index if it falls on a char boundary.
    pub fn byte_index(&self, i16: usize) -> Option<usize> {
        let s = self.as_str();
        if self.is_ascii() {
            return if i16 <= s.len() { Some(i16) } else { None };
        }
        let (mut n, b) = self.seek(i16);
        for (bi, c) in s[b..].char_indices() {
            if n == i16 {
                return Some(b + bi);
            }
            if n > i16 {
                return None;
            }
            n += c.len_utf16();
        }
        if n == i16 {
            Some(s.len())
        } else {
            None
        }
    }

    /// UTF-16 index of a byte offset.
    pub fn index16_of_byte(&self, b: usize) -> usize {
        if self.is_ascii() {
            return b;
        }
        // the last index entry whose byte offset is at or before b
        let (unit, from) = match self.index() {
            Some(t) => {
                let n = t[0] as usize;
                let (mut lo, mut hi) = (0usize, n);
                while lo < hi {
                    let mid = (lo + hi) / 2;
                    if (t[2 + 2 * mid] as usize) <= b {
                        lo = mid + 1;
                    } else {
                        hi = mid;
                    }
                }
                if lo == 0 {
                    (0, 0)
                } else {
                    (t[1 + 2 * (lo - 1)] as usize, t[2 + 2 * (lo - 1)] as usize)
                }
            }
            None => (0, 0),
        };
        unit + self.as_str()[from..b].chars().map(|c| c.len_utf16()).sum::<usize>()
    }

    pub fn concat(a: &JsStr, b: &JsStr) -> JsStr {
        if a.is_empty() {
            return b.clone();
        }
        if b.is_empty() {
            return a.clone();
        }
        let (ab, bb) = (a.head().bytes, b.head().bytes);
        let Some(total) = ab.checked_add(bb) else { alloc::alloc::handle_alloc_error(JsStr::layout(0)) };
        let len16 = (a.len() + b.len()) as u32;
        let flags = GREW | if a.is_ascii() && b.is_ascii() { ASCII } else { 0 };
        let buf = a.head().buf;
        // SAFETY: a live buffer that `a` holds a count of; only the bytes behind `used` are
        // written, and `used` moves after them (nothing any string reads changes)
        unsafe {
            if !buf.is_null() {
                let bf = &*buf;
                if bf.used.load(Ordering::Relaxed) == ab && total <= bf.cap {
                    let at = (buf as *mut u8).add(core::mem::size_of::<Buf>() + ab as usize);
                    core::ptr::copy_nonoverlapping(b.as_str().as_ptr(), at, bb as usize);
                    bf.used.store(total, Ordering::Release);
                    bf.rc.fetch_add(1, Ordering::Relaxed);
                    return JsStr::view(buf, total, len16, flags);
                }
            }
            if total >= APPEND_MIN && a.head().len16 & GREW != 0 {
                let cap = total.saturating_mul(2).min(u32::MAX - 64);
                let l = JsStr::buf_layout(cap as usize);
                let raw = alloc::alloc::alloc(l) as *mut Buf;
                if raw.is_null() {
                    alloc::alloc::handle_alloc_error(l);
                }
                raw.write(Buf { rc: AtomicU32::new(1), cap, used: AtomicU32::new(total) });
                let at = (raw as *mut u8).add(core::mem::size_of::<Buf>());
                core::ptr::copy_nonoverlapping(a.as_str().as_ptr(), at, ab as usize);
                core::ptr::copy_nonoverlapping(b.as_str().as_ptr(), at.add(ab as usize), bb as usize);
                return JsStr::view(raw, total, len16, flags);
            }
        }
        JsStr::build_flags(&[a.as_str(), b.as_str()], len16, flags)
    }
}

impl Clone for JsStr {
    #[inline]
    fn clone(&self) -> JsStr {
        self.head().rc.fetch_add(1, Ordering::Relaxed);
        JsStr { p: self.p }
    }
}

impl Drop for JsStr {
    #[inline]
    fn drop(&mut self) {
        if self.head().rc.fetch_sub(1, Ordering::Release) != 1 {
            return;
        }
        core::sync::atomic::fence(Ordering::Acquire);
        let h = self.head();
        let bytes = h.bytes as usize;
        let buf = h.buf;
        let index = h.index.load(Ordering::Acquire);
        // SAFETY: the last count is gone; the block was allocated by `build` (text inline)
        // or `view` (text in `buf`) with these layouts (the shared empty block never gets
        // here: it starts with 2^30 counts); the index table's length is its first entry
        unsafe {
            if !index.is_null() {
                let n = *index as usize;
                drop(Box::from_raw(core::ptr::slice_from_raw_parts_mut(index, 1 + 2 * n)));
            }
            if buf.is_null() {
                alloc::alloc::dealloc(self.p.as_ptr() as *mut u8, JsStr::layout(bytes));
            } else {
                alloc::alloc::dealloc(self.p.as_ptr() as *mut u8, JsStr::layout(0));
                if (*buf).rc.fetch_sub(1, Ordering::Release) == 1 {
                    core::sync::atomic::fence(Ordering::Acquire);
                    let cap = (*buf).cap as usize;
                    alloc::alloc::dealloc(buf as *mut u8, JsStr::buf_layout(cap));
                }
            }
        }
    }
}

impl PartialEq for JsStr {
    fn eq(&self, o: &JsStr) -> bool {
        self.p == o.p || self.as_str() == o.as_str()
    }
}

impl Eq for JsStr {}

impl Hash for JsStr {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.as_str().hash(h)
    }
}

impl PartialOrd for JsStr {
    fn partial_cmp(&self, o: &JsStr) -> Option<core::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for JsStr {
    fn cmp(&self, o: &JsStr) -> core::cmp::Ordering {
        if self.is_ascii() && o.is_ascii() {
            return self.as_str().cmp(o.as_str());
        }
        // UTF-16 code unit order
        self.as_str().encode_utf16().cmp(o.as_str().encode_utf16())
    }
}

impl core::borrow::Borrow<str> for JsStr {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Debug for JsStr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl fmt::Display for JsStr {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for JsStr {
    fn from(s: &str) -> JsStr {
        JsStr::new(s)
    }
}

impl From<String> for JsStr {
    fn from(s: String) -> JsStr {
        JsStr::from_string(s)
    }
}

#[derive(Clone, Debug)]
pub enum Value {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(JsStr),
    Symbol(SymId),
    Object(ObjId),
    BigInt(alloc::sync::Arc<crate::bigint::BigInt>),
    /// Internal: uninitialized binding (TDZ) / array hole. Never visible to scripts.
    Empty,
}

impl Default for Value {
    fn default() -> Value {
        Value::Undefined
    }
}

impl Value {
    #[inline]
    pub fn is_undefined(&self) -> bool {
        matches!(self, Value::Undefined)
    }
    #[inline]
    pub fn is_nullish(&self) -> bool {
        matches!(self, Value::Undefined | Value::Null)
    }
    #[inline]
    pub fn as_object(&self) -> Option<ObjId> {
        match self {
            Value::Object(o) => Some(*o),
            _ => None,
        }
    }
    #[inline]
    pub fn is_object(&self) -> bool {
        matches!(self, Value::Object(_))
    }
    pub fn str(s: &str) -> Value {
        Value::String(JsStr::new(s))
    }
    pub fn string(s: String) -> Value {
        Value::String(JsStr::from_string(s))
    }
    #[inline]
    pub fn num(n: f64) -> Value {
        Value::Number(n)
    }
    #[inline]
    pub fn int(n: i32) -> Value {
        Value::Number(n as f64)
    }
    /// ToBoolean
    pub fn truthy(&self) -> bool {
        match self {
            Value::Undefined | Value::Null | Value::Empty => false,
            Value::Bool(b) => *b,
            Value::Number(n) => !(*n == 0.0 || n.is_nan()),
            Value::String(s) => !s.is_empty(),
            Value::BigInt(b) => !b.is_zero(),
            Value::Symbol(_) | Value::Object(_) => true,
        }
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Undefined | Value::Empty => "undefined",
            Value::Null => "object",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Symbol(_) => "symbol",
            Value::Object(_) => "object",
            Value::BigInt(_) => "bigint",
        }
    }
}

/// SameValueZero (Map/Set keys, includes)
pub fn same_value_zero(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x == y || (x.is_nan() && y.is_nan()),
        _ => strict_equals(a, b),
    }
}

/// SameValue (Object.is)
pub fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => {
            if x.is_nan() && y.is_nan() {
                return true;
            }
            if *x == 0.0 && *y == 0.0 {
                return x.is_sign_negative() == y.is_sign_negative();
            }
            x == y
        }
        _ => strict_equals(a, b),
    }
}

pub fn strict_equals(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Undefined, Value::Undefined) | (Value::Null, Value::Null) => true,
        (Value::Empty, Value::Empty) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Symbol(x), Value::Symbol(y)) => x == y,
        (Value::Object(x), Value::Object(y)) => x == y,
        (Value::BigInt(x), Value::BigInt(y)) => x == y,
        _ => false,
    }
}

/// ToInt32
pub fn to_int32(n: f64) -> i32 {
    if n.is_nan() || n.is_infinite() {
        return 0;
    }
    if n >= -2147483648.0 && n <= 2147483647.0 {
        return n as i32;
    }
    let t = libm::trunc(n);
    let m = libm::fmod(t, 4294967296.0);
    let m = if m < 0.0 { m + 4294967296.0 } else { m };
    (m as u64 as u32) as i32
}

pub fn to_uint32(n: f64) -> u32 {
    to_int32(n) as u32
}

/// ToIntegerOrInfinity
pub fn to_integer(n: f64) -> f64 {
    if n.is_nan() {
        0.0
    } else {
        libm::trunc(n)
    }
}

/// Clamp a relative index (slice/splice style) into [0, len].
pub fn rel_index(v: f64, len: usize) -> usize {
    let len_f = len as f64;
    let r = to_integer(v);
    if r < 0.0 {
        let x = len_f + r;
        if x < 0.0 {
            0
        } else {
            x as usize
        }
    } else if r > len_f {
        len
    } else {
        r as usize
    }
}
