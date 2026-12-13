//! Compile a function only when it is first called ("lazy compile").
//!
//! The first parse of a script still reads every function (syntax errors are found up
//! front), but the tree of a function that is not called right away is dropped as soon as
//! it is read: only a `Skel` stays (where it is in the source, its flags, the names it uses
//! from outside, and the skels of the lazy functions inside it). The compiler turns a skel
//! into a stub `FuncCode` that carries the scopes it can see (`SnapNode`, only the
//! bindings that live in heap environments). The first call parses the function again
//! from the source - the lazy functions inside it are jumped over with their skels - and
//! compiles it exactly as an eager compile would have.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use crate::bytecode::FuncCode;
use crate::util::{fx_map, FxMap};

// ---- Skel flags
pub const F_ARROW: u32 = 1 << 0;
pub const F_ASYNC: u32 = 1 << 1;
pub const F_GEN: u32 = 1 << 2;
pub const F_METHOD: u32 = 1 << 3;
/// final strictness of the function
pub const F_STRICT: u32 = 1 << 4;
/// the function's own `arguments` object is used
pub const F_USES_ARGS: u32 = 1 << 5;
/// `this` of this (non-arrow) function is used by arrows inside it
pub const F_ARROW_THIS: u32 = 1 << 6;
/// arrow: uses the lexical `this` (directly or through inner arrows)
pub const F_THIS_UP: u32 = 1 << 7;
/// arrow: uses the enclosing function's `arguments`
pub const F_ARGS_UP: u32 = 1 << 8;
/// context of the parent (an arrow's parameters are parsed there)
pub const F_P_ASYNC: u32 = 1 << 9;
pub const F_P_GEN: u32 = 1 << 10;
pub const F_P_STRICT: u32 = 1 << 11;
pub const F_SIMPLE: u32 = 1 << 12;
/// FnKind in bits 16..19
pub const KIND_SHIFT: u32 = 16;

/// What is left of a function whose tree was dropped after the first parse.
#[derive(Debug)]
pub struct Skel {
    /// byte offset of the `(` of the parameters (function forms) or of the `=>` (arrows):
    /// where a re-parse of the parent jumps over this function
    pub key: u32,
    /// source range of the whole function (`toString`, error positions)
    pub start: u32,
    pub end: u32,
    /// line at the re-parse start (`key` for function forms, `start` for arrows)
    pub line: u32,
    /// line at `end` (where the lexer continues after a jump)
    pub end_line: u32,
    pub flags: u32,
    /// `length`: parameters before the first default / rest
    pub nparams: u16,
    /// names this function uses from outside (ids into the script's `Names`), the
    /// parent captures bindings with these names
    pub refs_up: Box<[u32]>,
    /// lazy functions inside this one (nearest lazy ancestor = this), in source order
    pub children: Vec<Arc<Skel>>,
}

impl Skel {
    pub fn has(&self, f: u32) -> bool {
        self.flags & f != 0
    }
    pub fn kind_bits(&self) -> u32 {
        (self.flags >> KIND_SHIFT) & 7
    }
}

/// Identifier names used by the skels of one script.
#[derive(Debug, Default)]
pub struct Names {
    pub list: Vec<Box<str>>,
}

impl Names {
    pub fn get(&self, id: u32) -> &str {
        self.list.get(id as usize).map(|s| &**s).unwrap_or("")
    }
}

/// Builds `Names` while the first parse runs.
#[derive(Default)]
pub struct NamesBuilder {
    pub list: Vec<Box<str>>,
    map: Option<FxMap<Box<str>, u32>>,
}

impl NamesBuilder {
    pub fn id(&mut self, s: &str) -> u32 {
        let map = self.map.get_or_insert_with(fx_map);
        if let Some(&i) = map.get(s) {
            return i;
        }
        let i = self.list.len() as u32;
        self.list.push(Box::from(s));
        map.insert(Box::from(s), i);
        i
    }

    pub fn finish(self) -> Names {
        let mut list = self.list;
        list.shrink_to_fit();
        Names { list }
    }
}

/// One scope with a heap environment that a lazy function can see. Only the bindings
/// living in that environment are kept (the analysis guarantees that every outer name a
/// function uses lives in an environment); sorted by name for binary search.
#[derive(Debug)]
pub struct SnapNode {
    pub parent: Option<Arc<SnapNode>>,
    /// (name, binding kind as the compiler numbers it, env slot)
    pub binds: Box<[(Box<str>, u8, u16)]>,
}

impl SnapNode {
    pub fn find(&self, name: &str) -> Option<(u8, u16)> {
        self.binds.binary_search_by(|b| (*b.0).cmp(name)).ok().map(|i| (self.binds[i].1, self.binds[i].2))
    }
}

/// Owner mark of a slot whose code was handed to the code cache (`Vm` publishing a script or
/// going away): any VM whose atom table extends the cache snapshot of the slot's epoch may
/// use it, so the next pages of a site do not compile the same functions again.
pub const SHARED: u32 = u32::MAX;

/// The compiled code of a lazy function, owned by one VM at a time (atom ids inside code
/// belong to the VM that compiled it) or shared through the code cache (`SHARED`). Other
/// VMs keep their own copy (see `Vm`).
pub struct LazySlot {
    owner: AtomicU32,
    /// `SHARED` slots: the code cache epoch whose atom snapshot has every atom of the code
    epoch: AtomicU32,
    code: AtomicPtr<FuncCode>,
}

impl LazySlot {
    pub const fn new() -> LazySlot {
        LazySlot { owner: AtomicU32::new(0), epoch: AtomicU32::new(0), code: AtomicPtr::new(core::ptr::null_mut()) }
    }

    /// The code compiled by VM `serial` (if it owns this slot), or shared code that a VM
    /// whose atom table extends the snapshot of cache epoch `epoch` may run.
    pub fn get(&self, serial: u32, epoch: u32) -> Option<Arc<FuncCode>> {
        let owner = self.owner.load(Ordering::Acquire);
        if owner != serial && !(owner == SHARED && epoch != 0 && self.epoch.load(Ordering::Acquire) <= epoch) {
            return None;
        }
        let p = self.code.load(Ordering::Acquire);
        if p.is_null() {
            return None;
        }
        // SAFETY: `p` came from Arc::into_raw in `claim` and stays alive until `release`
        // (only the owner calls release, and the owner is the caller here; a shared slot is
        // never released, its code lives as long as the slot).
        unsafe {
            Arc::increment_strong_count(p);
            Some(Arc::from_raw(p))
        }
    }

    /// Stores `code` for VM `serial` if the slot is free. false = owned by another VM.
    pub fn claim(&self, serial: u32, code: &Arc<FuncCode>) -> bool {
        if self.owner.compare_exchange(0, serial, Ordering::AcqRel, Ordering::Acquire).is_err() {
            return false;
        }
        let p = Arc::into_raw(code.clone()) as *mut FuncCode;
        let old = self.code.swap(p, Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: a pointer stored by an earlier claim that was not released
            unsafe { drop(Arc::from_raw(old)) };
        }
        true
    }

    /// The owner hands its code to every VM whose atom table extends the cache snapshot of
    /// `epoch` (that snapshot holds every atom the code uses). false = not the owner.
    pub fn share(&self, serial: u32, epoch: u32) -> bool {
        if self.owner.load(Ordering::Acquire) != serial || self.code.load(Ordering::Acquire).is_null() {
            return false;
        }
        self.epoch.store(epoch, Ordering::Release);
        self.owner.store(SHARED, Ordering::Release);
        true
    }

    /// The owner gives the slot back (its VM is going away).
    pub fn release(&self, serial: u32) {
        if self.owner.load(Ordering::Acquire) != serial {
            return;
        }
        let old = self.code.swap(core::ptr::null_mut(), Ordering::AcqRel);
        if !old.is_null() {
            // SAFETY: stored by `claim`
            unsafe { drop(Arc::from_raw(old)) };
        }
        self.owner.store(0, Ordering::Release);
    }
}

impl Drop for LazySlot {
    fn drop(&mut self) {
        let p = *self.code.get_mut();
        if !p.is_null() {
            // SAFETY: stored by `claim`
            unsafe { drop(Arc::from_raw(p)) };
        }
    }
}

/// Everything a stub needs to be compiled later.
pub struct LazyCode {
    pub skel: Arc<Skel>,
    pub names: Arc<Names>,
    pub chain: Option<Arc<SnapNode>>,
    pub slot: LazySlot,
}

/// Process-wide switch (the host can turn lazy compile off to compare).
static LAZY_ON: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(true);

pub fn set_lazy_compile(on: bool) {
    LAZY_ON.store(on, Ordering::Relaxed);
}

pub fn lazy_compile() -> bool {
    LAZY_ON.load(Ordering::Relaxed)
}

/// Functions shorter than this (source bytes) are compiled right away: a stub would not
/// be smaller and a second parse would cost more than it saves.
pub const MIN_LAZY_BYTES: usize = 96;

/// Counters for diagnostics (kernel `JSMEM` lines, host `jsmem` tool).
pub static STUBS_MADE: AtomicU32 = AtomicU32::new(0);
pub static LAZY_COMPILED: AtomicU32 = AtomicU32::new(0);
pub static LAZY_BYTES: AtomicU32 = AtomicU32::new(0);

pub fn stats() -> (u32, u32, u32) {
    (STUBS_MADE.load(Ordering::Relaxed), LAZY_COMPILED.load(Ordering::Relaxed), LAZY_BYTES.load(Ordering::Relaxed))
}
