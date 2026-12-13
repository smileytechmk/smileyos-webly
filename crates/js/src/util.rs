//! Small helpers: a fast deterministic hasher (no randomness needed in the kernel).

use core::hash::{BuildHasher, Hasher};

#[derive(Default, Clone, Copy)]
pub struct FxHasher {
    hash: u32,
}

const SEED: u32 = 0x9e37_79b9;

impl FxHasher {
    #[inline]
    fn add(&mut self, w: u32) {
        self.hash = (self.hash.rotate_left(5) ^ w).wrapping_mul(SEED);
    }
}

impl Hasher for FxHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let mut chunks = bytes.chunks_exact(4);
        for c in &mut chunks {
            self.add(u32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        }
        for &b in chunks.remainder() {
            self.add(b as u32);
        }
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.add(i as u32);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.add(i);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.add(i as u32);
        self.add((i >> 32) as u32);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.add(i as u32);
    }
    #[inline]
    fn finish(&self) -> u64 {
        self.hash as u64
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct FxBuild;

impl BuildHasher for FxBuild {
    type Hasher = FxHasher;
    #[inline]
    fn build_hasher(&self) -> FxHasher {
        FxHasher::default()
    }
}

pub type FxMap<K, V> = hashbrown::HashMap<K, V, FxBuild>;
pub type FxSet<K> = hashbrown::HashSet<K, FxBuild>;

pub fn fx_map<K, V>() -> FxMap<K, V> {
    hashbrown::HashMap::with_hasher(FxBuild)
}

pub fn fx_set<K>() -> FxSet<K> {
    hashbrown::HashSet::with_hasher(FxBuild)
}

/// A fast 64-bit hash of a whole text (8 bytes a step, FxHash's mixing, with the length):
/// the key of the compiled-code cache and of the hosts' stylesheet caches, which always
/// compare the length and the name too.
pub fn content_hash(b: &[u8]) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let mut h: u64 = 0x9e37_79b9_7f4a_7c15 ^ (b.len() as u64);
    let mut words = b.chunks_exact(8);
    for w in &mut words {
        let v = u64::from_le_bytes([w[0], w[1], w[2], w[3], w[4], w[5], w[6], w[7]]);
        h = (h.rotate_left(5) ^ v).wrapping_mul(K);
    }
    for &x in words.remainder() {
        h = (h.rotate_left(5) ^ x as u64).wrapping_mul(K);
    }
    h
}
