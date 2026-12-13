//! The VM's object table, stored in fixed-size chunks.
//!
//! A single `Vec<Option<Obj>>` had to realloc to grow: old AND new block alive at
//! once, one contiguous block of tens of MB. On apps.apple.com that took the table
//! 23 MB -> 28 MB (refused) -> 46 MB (refused, kernel panic). Chunks never move, each
//! is a few hundred KB, and growing by one chunk never copies the table.

use alloc::vec::Vec;
use core::ops::{Index, IndexMut};

use crate::object::Obj;

pub const CHUNK_BITS: u32 = 12;
/// Entries per chunk.
pub const CHUNK: usize = 1 << CHUNK_BITS;
const MASK: usize = CHUNK - 1;
/// Bytes one chunk takes.
pub const CHUNK_BYTES: usize = CHUNK * core::mem::size_of::<Option<Obj>>();

pub struct ObjTable {
    chunks: Vec<Vec<Option<Obj>>>,
    len: usize,
    /// One chunk allocated up front, used only when the allocator refuses a new one,
    /// so the script can be stopped instead of taking the kernel down.
    spare: Option<Vec<Option<Obj>>>,
    /// Times the spare chunk had to be used (diagnostics).
    pub spare_used: u32,
}

impl ObjTable {
    pub fn new() -> ObjTable {
        let mut t = ObjTable { chunks: Vec::new(), len: 0, spare: None, spare_used: 0 };
        let mut s = Vec::new();
        if s.try_reserve_exact(CHUNK).is_ok() {
            t.spare = Some(s);
        }
        t
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[inline]
    pub fn capacity(&self) -> usize {
        self.chunks.len() * CHUNK
    }

    /// Bytes held by the table (chunks + spare).
    pub fn bytes(&self) -> usize {
        (self.chunks.len() + self.spare.is_some() as usize) * CHUNK_BYTES
    }

    #[inline]
    pub fn get(&self, i: usize) -> Option<&Option<Obj>> {
        self.chunks.get(i >> CHUNK_BITS).and_then(|c| c.get(i & MASK))
    }

    #[inline]
    pub fn get_mut(&mut self, i: usize) -> Option<&mut Option<Obj>> {
        self.chunks.get_mut(i >> CHUNK_BITS).and_then(|c| c.get_mut(i & MASK))
    }

    /// Adds one chunk. false = the allocator refused (nothing changed).
    pub fn try_grow(&mut self) -> bool {
        if self.chunks.try_reserve(1).is_err() {
            return false;
        }
        let mut c = Vec::new();
        if c.try_reserve_exact(CHUNK).is_err() {
            return false;
        }
        self.chunks.push(c);
        true
    }

    /// Appends an entry and returns its index. Err = no memory even for the spare.
    pub fn push(&mut self, o: Option<Obj>) -> Result<u32, Option<Obj>> {
        if self.len == self.capacity() && !self.try_grow() {
            match self.spare.take() {
                Some(s) if self.chunks.try_reserve(1).is_ok() => {
                    self.spare_used += 1;
                    self.chunks.push(s);
                }
                s => {
                    self.spare = s;
                    return Err(o);
                }
            }
        }
        // the chunk has CHUNK entries reserved: this push never reallocates
        self.chunks[self.len >> CHUNK_BITS].push(o);
        self.len += 1;
        Ok(self.len as u32 - 1)
    }

    /// Live objects (diagnostics).
    pub fn iter_live(&self) -> impl Iterator<Item = &Obj> {
        self.chunks.iter().flat_map(|c| c.iter()).filter_map(|o| o.as_ref()).filter(|o| !matches!(o.kind, crate::object::ObjKind::Free))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Option<Obj>> {
        self.chunks.iter_mut().flat_map(|c| c.iter_mut())
    }
}

impl Index<usize> for ObjTable {
    type Output = Option<Obj>;
    #[inline]
    fn index(&self, i: usize) -> &Option<Obj> {
        &self.chunks[i >> CHUNK_BITS][i & MASK]
    }
}

impl IndexMut<usize> for ObjTable {
    #[inline]
    fn index_mut(&mut self, i: usize) -> &mut Option<Obj> {
        &mut self.chunks[i >> CHUNK_BITS][i & MASK]
    }
}
