//! Short strings of the syntax tree (names, property keys, small literals) without a heap
//! block of their own: up to `INLINE` bytes live in the value itself (22 on 64-bit, 10 on
//! 32-bit, so a `Name` is as big as a `String`), longer ones in a `Box<str>`. Making or
//! cloning a short one copies bytes instead of allocating: the parser made a `String` for
//! every identifier and cloned it on the way (web-speed-2 R3: 60 % of its allocations).

use alloc::boxed::Box;
use alloc::string::String;
use core::borrow::Borrow;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::ops::Deref;

const INLINE: usize = 3 * core::mem::size_of::<usize>() - 2;

#[derive(Clone)]
pub struct Name(Repr);

#[derive(Clone)]
enum Repr {
    Inline(u8, [u8; INLINE]),
    Heap(Box<str>),
}

const _: () = assert!(core::mem::size_of::<Name>() == core::mem::size_of::<String>());

impl Name {
    #[inline]
    pub fn new(s: &str) -> Name {
        if s.len() <= INLINE {
            let mut buf = [0u8; INLINE];
            buf[..s.len()].copy_from_slice(s.as_bytes());
            Name(Repr::Inline(s.len() as u8, buf))
        } else {
            Name(Repr::Heap(Box::from(s)))
        }
    }

    /// `src[st..e]`: like `new(&src[st..e])`, but a short one is copied as a fixed block of
    /// `INLINE` bytes when the source has them (one move instead of a copy of any length;
    /// the bytes after the name are never read).
    #[inline]
    pub fn from_src(src: &str, st: usize, e: usize) -> Name {
        let b = src.as_bytes();
        if st <= e && e - st <= INLINE && st + INLINE <= b.len() && src.is_char_boundary(st) && src.is_char_boundary(e) {
            let mut buf = [0u8; INLINE];
            buf.copy_from_slice(&b[st..st + INLINE]);
            Name(Repr::Inline((e - st) as u8, buf))
        } else {
            Name::new(&src[st..e])
        }
    }

    /// `src[st..e]` without the checks of `from_src`.
    /// # Safety
    /// `st <= e <= src.len()` and the bytes `st..e` are ASCII (the lexer's identifier loop).
    #[inline]
    pub(crate) unsafe fn from_ascii(src: &[u8], st: usize, e: usize) -> Name {
        debug_assert!(st <= e && e <= src.len() && src[st..e].is_ascii());
        if e - st <= INLINE && st + INLINE <= src.len() {
            let mut buf = [0u8; INLINE];
            buf.copy_from_slice(&src[st..st + INLINE]);
            Name(Repr::Inline((e - st) as u8, buf))
        } else {
            // SAFETY: ASCII bytes are UTF-8 (the caller's promise)
            Name::new(unsafe { core::str::from_utf8_unchecked(src.get_unchecked(st..e)) })
        }
    }

    /// Kept in the value itself (nothing to free).
    #[inline]
    pub fn is_inline(&self) -> bool {
        matches!(self.0, Repr::Inline(..))
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        match &self.0 {
            // SAFETY: the bytes were copied from a `&str` and cut at its length
            Repr::Inline(n, buf) => unsafe { core::str::from_utf8_unchecked(&buf[..*n as usize]) },
            Repr::Heap(b) => b,
        }
    }

    pub fn into_string(self) -> String {
        match self.0 {
            Repr::Inline(..) => String::from(self.as_str()),
            Repr::Heap(b) => String::from(b),
        }
    }
}

impl Default for Name {
    fn default() -> Name {
        Name(Repr::Inline(0, [0u8; INLINE]))
    }
}

impl Deref for Name {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl AsRef<str> for Name {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl Borrow<str> for Name {
    fn borrow(&self) -> &str {
        self.as_str()
    }
}

impl From<&str> for Name {
    #[inline]
    fn from(s: &str) -> Name {
        Name::new(s)
    }
}

impl From<String> for Name {
    fn from(s: String) -> Name {
        if s.len() <= INLINE {
            Name::new(&s)
        } else {
            Name(Repr::Heap(s.into_boxed_str()))
        }
    }
}

impl From<&String> for Name {
    fn from(s: &String) -> Name {
        Name::new(s)
    }
}

impl From<Name> for String {
    fn from(n: Name) -> String {
        n.into_string()
    }
}

impl PartialEq for Name {
    #[inline]
    fn eq(&self, o: &Name) -> bool {
        self.as_str() == o.as_str()
    }
}

impl Eq for Name {}

impl PartialEq<str> for Name {
    #[inline]
    fn eq(&self, o: &str) -> bool {
        self.as_str() == o
    }
}

impl PartialEq<&str> for Name {
    #[inline]
    fn eq(&self, o: &&str) -> bool {
        self.as_str() == *o
    }
}

impl PartialEq<String> for Name {
    fn eq(&self, o: &String) -> bool {
        self.as_str() == o.as_str()
    }
}

impl PartialEq<Name> for str {
    fn eq(&self, o: &Name) -> bool {
        self == o.as_str()
    }
}

impl PartialEq<Name> for &str {
    fn eq(&self, o: &Name) -> bool {
        *self == o.as_str()
    }
}

impl PartialOrd for Name {
    fn partial_cmp(&self, o: &Name) -> Option<core::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

impl Ord for Name {
    fn cmp(&self, o: &Name) -> core::cmp::Ordering {
        self.as_str().cmp(o.as_str())
    }
}

// the same hash as the `str` it holds, so sets of names can be asked with a `&str`
impl Hash for Name {
    #[inline]
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.as_str().hash(h)
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self.as_str(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_and_long_names() {
        for s in ["", "a", "abcdefghij", "abcdefghijk", "abcdefghijklmnopqrstuv", "abcdefghijklmnopqrstuvw", "ünïcödé names are fine too"] {
            let n = Name::new(s);
            assert_eq!(n.as_str(), s);
            assert_eq!(n.clone(), n);
            assert_eq!(Name::from(String::from(s)), n);
            assert_eq!(n.clone().into_string(), s);
        }
        assert!(Name::new("a") < Name::new("b"));
        let src = "var abc = \"x\"; ünï abcdefghijklmnopqrstuvwxyz";
        let u = src.find('ü').unwrap();
        let long = src.find("abcdefg").unwrap();
        for (st, e) in [(0, 3), (4, 7), (10, 13), (u, u + 5), (long, src.len()), (long, long + 22), (src.len() - 3, src.len())] {
            let n = Name::from_src(src, st, e);
            assert_eq!(n.as_str(), &src[st..e]);
            assert_eq!(n, Name::new(&src[st..e]));
        }
    }
}
