//! Heap objects, properties, environments.

use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::cell::Cell;

use crate::bytecode::FuncCode;
use crate::util::{fx_map, FxMap};
use crate::value::{Atom, JsStr, ObjId, SymId, Value};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum PropKey {
    Atom(Atom),
    Index(u32),
    Sym(SymId),
}

pub const WRITABLE: u8 = 1;
pub const ENUMERABLE: u8 = 2;
pub const CONFIGURABLE: u8 = 4;
pub const DEFAULT_FLAGS: u8 = WRITABLE | ENUMERABLE | CONFIGURABLE;
/// builtin methods: writable + configurable, not enumerable
pub const HIDDEN: u8 = WRITABLE | CONFIGURABLE;

/// Getter / setter pair of an accessor property (`NONE` = absent): 8 bytes, so a
/// `PropVal` is no bigger than a `Value`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Acc {
    g: u32,
    s: u32,
}

impl Acc {
    const NONE: u32 = u32::MAX;

    pub fn new(getter: Option<ObjId>, setter: Option<ObjId>) -> Acc {
        Acc { g: getter.map(|o| o.0).unwrap_or(Acc::NONE), s: setter.map(|o| o.0).unwrap_or(Acc::NONE) }
    }

    #[inline]
    pub fn getter(self) -> Option<ObjId> {
        if self.g == Acc::NONE {
            None
        } else {
            Some(ObjId(self.g))
        }
    }

    #[inline]
    pub fn setter(self) -> Option<ObjId> {
        if self.s == Acc::NONE {
            None
        } else {
            Some(ObjId(self.s))
        }
    }
}

#[derive(Clone, Debug)]
pub enum PropVal {
    Data(Value),
    Accessor(Acc),
}

/// A property as a value (what `insert` takes and `PropRef::cloned` gives).
#[derive(Clone, Debug)]
pub struct Prop {
    pub val: PropVal,
    pub flags: u8,
}

impl Prop {
    pub fn data(v: Value, flags: u8) -> Prop {
        Prop { val: PropVal::Data(v), flags }
    }
    pub fn accessor(getter: Option<ObjId>, setter: Option<ObjId>, flags: u8) -> Prop {
        Prop { val: PropVal::Accessor(Acc::new(getter, setter)), flags }
    }
    pub fn enumerable(&self) -> bool {
        self.flags & ENUMERABLE != 0
    }
    pub fn writable(&self) -> bool {
        self.flags & WRITABLE != 0
    }
    pub fn configurable(&self) -> bool {
        self.flags & CONFIGURABLE != 0
    }
}

/// A stored property, borrowed.
#[derive(Clone, Copy, Debug)]
pub struct PropRef<'a> {
    pub val: &'a PropVal,
    pub flags: u8,
}

impl<'a> PropRef<'a> {
    pub fn enumerable(&self) -> bool {
        self.flags & ENUMERABLE != 0
    }
    pub fn writable(&self) -> bool {
        self.flags & WRITABLE != 0
    }
    pub fn configurable(&self) -> bool {
        self.flags & CONFIGURABLE != 0
    }
    pub fn cloned(&self) -> Prop {
        Prop { val: self.val.clone(), flags: self.flags }
    }
}

/// A stored property, borrowed for a change of its value or flags.
pub struct PropMut<'a> {
    pub val: &'a mut PropVal,
    key: &'a mut u32,
}

impl<'a> PropMut<'a> {
    pub fn flags(&self) -> u8 {
        ((*self.key >> FLAG_SHIFT) & 7) as u8
    }
    pub fn set_flags(&mut self, flags: u8) {
        *self.key = (*self.key & KEY_MASK) | ((flags as u32 & 7) << FLAG_SHIFT);
    }
    pub fn writable(&self) -> bool {
        self.flags() & WRITABLE != 0
    }
    pub fn configurable(&self) -> bool {
        self.flags() & CONFIGURABLE != 0
    }
}

// A key and its flags packed into one u32: kind (2 bits: atom / index / symbol / kept in
// `Ext::big`), the three flag bits, the id (27 bits). A key whose id does not fit (an
// index of 2^27 or more) is kept whole in `Ext::big` and its entry holds its place there.
const KIND_SHIFT: u32 = 30;
const FLAG_SHIFT: u32 = 27;
const ID_MASK: u32 = (1 << FLAG_SHIFT) - 1;
const KEY_MASK: u32 = !(7 << FLAG_SHIFT);
const KIND_BIG: u32 = 3;

/// Objects with more properties than this get a hashed index.
pub const INDEX_MIN: usize = 32;
const EMPTY_SLOT: u32 = u32::MAX;

#[derive(Clone, Debug)]
struct Entry {
    val: PropVal,
    /// packed key + flags (see `KIND_SHIFT`)
    key: u32,
}

/// The rare parts of a property list: the hashed index of a big object, keys that do not
/// pack into 27 bits, the key mask of a list with `MASK_MIN` entries or more.
#[derive(Clone, Debug, Default)]
struct Ext {
    /// open addressing, a power of two long, at most half full: entry positions
    /// (`EMPTY_SLOT` = free)
    index: Vec<u32>,
    big: Vec<PropKey>,
    /// R4.2b: the `key_bit` of every key the list holds (and of keys removed since), kept
    /// from `MASK_MIN` entries on; 0 = not kept. A key whose bit is clear is not in the
    /// list, so a lookup that ends "not there" needs no search (Object.prototype's 11
    /// entries were searched 1.5 million times on bbc.com).
    mask: u64,
}

/// A list gets its key mask (`Ext::mask`) when it reaches this many entries.
const MASK_MIN: usize = 8;

/// The bit of a packed key in `Ext::mask`.
#[inline(always)]
fn key_bit(key: u32) -> u64 {
    1u64 << (key.wrapping_mul(0x9E37_79B1) >> 26)
}

/// Where property names were found last (R4.2a): for every atom
/// the two entry positions where a lookup last found it in a list without an index (low
/// byte = the latest). Objects made by the same code keep their properties in the same
/// order, so a name is nearly always where it was the time before (bbc.com: 94 % with one
/// place, 98 % with two). Only a guess: the entry at a place is checked, and when it holds
/// another key the list is searched as before - a stale guess costs a compare, never a
/// wrong answer. One table per VM (atom ids are per VM), grown by `fit`.
#[derive(Default)]
pub struct NameSlots(Vec<Cell<u16>>);

impl NameSlots {
    #[inline]
    pub fn get(&self, atom: u32) -> Option<&Cell<u16>> {
        self.0.get(atom as usize)
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Room for the first `n` atoms (and a little more, so it does not grow at every name).
    pub fn fit(&mut self, n: usize) {
        if self.0.len() < n {
            self.0.resize(n + n / 4 + 64, Cell::new(0));
        }
    }

    pub fn heap_bytes(&self) -> usize {
        self.0.capacity() * 2
    }
}

/// Insertion-ordered property list: one entry per property (packed key + flags, value:
/// 16 bytes on i686), searched in a line; an object with more than `INDEX_MIN`
/// properties also gets a hashed index.
#[derive(Default, Clone, Debug)]
pub struct PropMap {
    list: Vec<Entry>,
    ext: Option<Box<Ext>>,
}

#[inline]
fn pack(k: &PropKey) -> Option<u32> {
    let (kind, id) = match *k {
        PropKey::Atom(a) => (0, a.0),
        PropKey::Index(i) => (1, i),
        PropKey::Sym(s) => (2, s.0),
    };
    if id > ID_MASK {
        None
    } else {
        Some((kind << KIND_SHIFT) | id)
    }
}

#[inline]
fn slot_of(key: u32, bits: u32) -> usize {
    (key.wrapping_mul(0x9E37_79B1) >> (32 - bits)) as usize
}

impl PropMap {
    pub fn new() -> PropMap {
        PropMap { list: Vec::new(), ext: None }
    }

    /// Room for `n` properties up front (an object literal, a parsed JSON object).
    pub fn with_capacity(n: usize) -> PropMap {
        PropMap { list: Vec::with_capacity(n), ext: None }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.list.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    fn unpack(&self, key: u32) -> PropKey {
        let id = key & ID_MASK;
        match (key & KEY_MASK) >> KIND_SHIFT {
            0 => PropKey::Atom(Atom(id)),
            1 => PropKey::Index(id),
            2 => PropKey::Sym(SymId(id)),
            _ => self.ext.as_ref().and_then(|e| e.big.get(id as usize).copied()).unwrap_or(PropKey::Index(u32::MAX)),
        }
    }

    /// The packed key (no flags) of `k` as stored here, if it can be here.
    #[inline]
    fn packed(&self, k: &PropKey) -> Option<u32> {
        match pack(k) {
            Some(p) => Some(p),
            None => {
                let b = self.ext.as_ref()?.big.iter().position(|x| x == k)?;
                Some((KIND_BIG << KIND_SHIFT) | b as u32)
            }
        }
    }

    #[inline]
    fn find(&self, k: &PropKey) -> Option<usize> {
        self.find_plain(k)
    }

    /// The entry of the atom key `atom`, first at the place it was found last (`NameSlots`):
    /// a few instructions when the guess is right. A key stored with another id (a key of
    /// `Ext::big`) never equals an atom id here and goes the slow way, which finds it.
    #[inline(always)]
    pub fn find_atom(&self, atom: u32, slot: &Cell<u16>) -> Option<usize> {
        let h = slot.get();
        let a = (h & 0xFF) as usize;
        if a < self.list.len() && self.list[a].key & KEY_MASK == atom {
            #[cfg(feature = "opstats")]
            propstats::count(&propstats::SLOT1);
            return Some(a);
        }
        self.find_atom_slow(atom, slot, h)
    }

    /// `find_atom` when the last place was wrong: the place before it, then a search (the
    /// hashed index of a big list, else the list), and the place found is remembered.
    #[inline(never)]
    fn find_atom_slow(&self, atom: u32, slot: &Cell<u16>, h: u16) -> Option<usize> {
        let a = h & 0xFF;
        let b = (h >> 8) as usize;
        if b < self.list.len() && self.list[b].key & KEY_MASK == atom {
            #[cfg(feature = "opstats")]
            propstats::count(&propstats::SLOT2);
            slot.set((a << 8) | b as u16);
            return Some(b);
        }
        let i = self.find(&PropKey::Atom(Atom(atom)))?;
        if i < 256 {
            slot.set((a << 8) | i as u16);
        }
        Some(i)
    }

    #[inline(always)]
    fn find_with(&self, k: &PropKey, slots: &NameSlots) -> Option<usize> {
        if let PropKey::Atom(at) = k {
            if let Some(slot) = slots.get(at.0) {
                return self.find_atom(at.0, slot);
            }
        }
        self.find(k)
    }

    /// `get` that checks the places names were found before (`NameSlots`): the same answer,
    /// most of the time without searching the list.
    #[inline(always)]
    pub fn lookup(&self, k: &PropKey, slots: &NameSlots) -> Option<PropRef<'_>> {
        self.find_with(k, slots).map(|i| {
            let e = &self.list[i];
            PropRef { val: &e.val, flags: ((e.key >> FLAG_SHIFT) & 7) as u8 }
        })
    }

    /// `get_mut` with the places names were found before (`NameSlots`).
    #[inline(always)]
    pub fn lookup_mut(&mut self, k: &PropKey, slots: &NameSlots) -> Option<PropMut<'_>> {
        match self.find_with(k, slots) {
            Some(i) => {
                let e = &mut self.list[i];
                Some(PropMut { val: &mut e.val, key: &mut e.key })
            }
            None => None,
        }
    }

    /// The value of entry `i` (an index `find_atom` gave).
    #[inline(always)]
    pub fn val_at(&self, i: usize) -> &PropVal {
        &self.list[i].val
    }

    #[inline]
    fn find_plain(&self, k: &PropKey) -> Option<usize> {
        let want = self.packed(k)?;
        if let Some(ext) = &self.ext {
            if ext.mask & key_bit(want) == 0 && ext.mask != 0 {
                #[cfg(feature = "opstats")]
                propstats::count(&propstats::MASKED);
                return None;
            }
            if !ext.index.is_empty() {
                #[cfg(feature = "opstats")]
                propstats::count(&propstats::INDEXED);
                let bits = ext.index.len().trailing_zeros();
                let mask = ext.index.len() - 1;
                let mut at = slot_of(want, bits);
                loop {
                    let i = ext.index[at];
                    if i == EMPTY_SLOT {
                        return None;
                    }
                    if self.list[i as usize].key & KEY_MASK == want {
                        return Some(i as usize);
                    }
                    at = (at + 1) & mask;
                }
            }
        }
        let r = self.list.iter().position(|e| e.key & KEY_MASK == want);
        #[cfg(feature = "opstats")]
        propstats::plain(self, r);
        r
    }

    #[inline]
    pub fn get(&self, k: &PropKey) -> Option<PropRef<'_>> {
        self.find(k).map(|i| {
            let e = &self.list[i];
            PropRef { val: &e.val, flags: ((e.key >> FLAG_SHIFT) & 7) as u8 }
        })
    }

    #[inline]
    pub fn get_mut(&mut self, k: &PropKey) -> Option<PropMut<'_>> {
        match self.find(k) {
            Some(i) => {
                let e = &mut self.list[i];
                Some(PropMut { val: &mut e.val, key: &mut e.key })
            }
            None => None,
        }
    }

    pub fn contains(&self, k: &PropKey) -> bool {
        self.find(k).is_some()
    }

    pub fn insert(&mut self, k: PropKey, p: Prop) {
        let flags = (p.flags as u32 & 7) << FLAG_SHIFT;
        if let Some(i) = self.find(&k) {
            let e = &mut self.list[i];
            e.val = p.val;
            e.key = (e.key & KEY_MASK) | flags;
            return;
        }
        #[cfg(feature = "opstats")]
        {
            propstats::INSERT_NEW.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
            propstats::INSERT_STEPS.fetch_add(self.list.len() as u64, core::sync::atomic::Ordering::Relaxed);
        }
        // a key kept in `big` keeps its place there when it is deleted and added again
        let key = match self.packed(&k) {
            Some(key) => key,
            None => {
                let ext = self.ext.get_or_insert_with(Default::default);
                ext.big.push(k);
                (KIND_BIG << KIND_SHIFT) | (ext.big.len() as u32 - 1)
            }
        };
        if self.list.len() == self.list.capacity() {
            // small lists grow 1, 2, 4, 8 ... (most objects have a few properties)
            let more = self.list.capacity().max(1);
            self.list.reserve_exact(more);
        }
        let i = self.list.len() as u32;
        self.list.push(Entry { val: p.val, key: key | flags });
        let n = self.list.len();
        let room = self.ext.as_ref().map(|e| e.index.len()).unwrap_or(0);
        if room > 0 && n * 2 <= room {
            let ext = self.ext.as_mut().unwrap();
            let bits = ext.index.len().trailing_zeros();
            let mask = ext.index.len() - 1;
            let mut at = slot_of(key, bits);
            while ext.index[at] != EMPTY_SLOT {
                at = (at + 1) & mask;
            }
            ext.index[at] = i;
        } else if n > INDEX_MIN {
            self.reindex();
        }
        // a kept mask takes every new key, also after removes made the list short again
        if self.ext.as_ref().map_or(false, |e| e.mask != 0) {
            if let Some(ext) = self.ext.as_mut() {
                ext.mask |= key_bit(key);
            }
        } else if n >= MASK_MIN {
            let list = &self.list;
            let ext = self.ext.get_or_insert_with(Default::default);
            ext.mask = list.iter().fold(0, |m, e| m | key_bit(e.key & KEY_MASK));
        }
    }

    /// Builds the hashed index again (twice as many slots as properties, a power of two),
    /// or drops it when the list is short.
    fn reindex(&mut self) {
        let n = self.list.len();
        if n <= INDEX_MIN {
            if let Some(ext) = &mut self.ext {
                ext.index = Vec::new();
                if ext.big.is_empty() && ext.mask == 0 {
                    self.ext = None;
                }
            }
            return;
        }
        let room = (n * 2).next_power_of_two();
        let bits = room.trailing_zeros();
        let mask = room - 1;
        let mut index = alloc::vec![EMPTY_SLOT; room];
        for (i, e) in self.list.iter().enumerate() {
            let mut at = slot_of(e.key & KEY_MASK, bits);
            while index[at] != EMPTY_SLOT {
                at = (at + 1) & mask;
            }
            index[at] = i as u32;
        }
        self.ext.get_or_insert_with(Default::default).index = index;
    }

    pub fn remove(&mut self, k: &PropKey) -> Option<Prop> {
        let i = self.find(k)?;
        let e = self.list.remove(i);
        if self.ext.as_ref().map(|x| !x.index.is_empty()).unwrap_or(false) {
            self.reindex();
        }
        Some(Prop { val: e.val, flags: ((e.key >> FLAG_SHIFT) & 7) as u8 })
    }

    /// The keys in insertion order.
    pub fn keys(&self) -> impl Iterator<Item = PropKey> + '_ {
        self.list.iter().map(move |e| self.unpack(e.key))
    }

    pub fn iter(&self) -> impl Iterator<Item = (PropKey, PropRef<'_>)> + '_ {
        self.list.iter().map(move |e| (self.unpack(e.key), PropRef { val: &e.val, flags: ((e.key >> FLAG_SHIFT) & 7) as u8 }))
    }

    pub fn values(&self) -> impl Iterator<Item = PropRef<'_>> + '_ {
        self.list.iter().map(|e| PropRef { val: &e.val, flags: ((e.key >> FLAG_SHIFT) & 7) as u8 })
    }

    /// Changes the flags of every property (`Object.freeze` / `seal`): f(flags, is data) -> flags.
    pub fn map_flags(&mut self, f: impl Fn(u8, bool) -> u8) {
        for e in self.list.iter_mut() {
            let old = ((e.key >> FLAG_SHIFT) & 7) as u8;
            let new = f(old, matches!(e.val, PropVal::Data(_)));
            e.key = (e.key & KEY_MASK) | ((new as u32 & 7) << FLAG_SHIFT);
        }
    }

    /// Gives back the room of a list that stopped growing (the collector calls it for
    /// lists with at least twice the room they use).
    pub fn shrink(&mut self) {
        if self.list.capacity() >= 2 * self.list.len().max(1) {
            self.list.shrink_to_fit();
        }
    }

    /// Heap bytes: (the list, the rare parts: index + big keys) (census); `round` = the
    /// block the allocator takes for n bytes.
    pub fn heap_bytes(&self, round: fn(usize) -> usize) -> (usize, usize) {
        let r = |n: usize| if n == 0 { 0 } else { round(n) };
        let list = r(self.list.capacity() * core::mem::size_of::<Entry>());
        let ext = self.ext.as_ref().map(|e| r(core::mem::size_of::<Ext>()) + r(e.index.capacity() * 4) + r(e.big.capacity() * core::mem::size_of::<PropKey>())).unwrap_or(0);
        (list, ext)
    }
}

pub type NativeFn = fn(&mut crate::vm::Vm, &CallInfo, &[Value]) -> Result<Value, Value>;

pub struct CallInfo {
    pub this: Value,
    /// Undefined for plain calls, the constructor for `new`.
    pub new_target: Value,
    pub callee: ObjId,
    pub data: u32,
}

#[derive(Clone)]
pub enum Func {
    Closure(Box<Closure>),
    Native { f: NativeFn, data: u32, ctor: bool },
    /// boxed: bound functions are rare, and the box keeps every object slot small
    Bound(Box<BoundFn>),
}

#[derive(Clone)]
pub struct BoundFn {
    pub target: ObjId,
    pub this: Value,
    pub args: Vec<Value>,
}

#[derive(Clone)]
pub struct Closure {
    pub code: Arc<FuncCode>,
    pub env: Option<u32>,
    /// Object the method was defined on (for `super`).
    pub home: Option<ObjId>,
    /// Class constructors: throw when called without new.
    pub class_ctor: bool,
    pub derived: bool,
    /// Instance field initializers: (key, value function)
    pub fields: Vec<(Value, Option<ObjId>)>,
    /// Arrow functions: new.target / home captured at creation.
    pub captured_new_target: Value,
    /// Constructors: properties of the last object `new` made with it (R4.2c): the next
    /// one gets that room up front.
    pub ctor_props: u8,
}

#[derive(Clone)]
pub struct MapData {
    pub keys: Vec<Value>,
    pub vals: Vec<Value>,
    /// hash of key -> indices (removed entries become Empty)
    pub index: FxMap<MapKey, u32>,
    pub live: u32,
    pub dead_front: u32,
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum MapKey {
    Undef,
    Null,
    Bool(bool),
    Num(u64),
    Str(JsStr),
    Sym(u32),
    Obj(u32),
    Big(JsStr),
}

impl MapKey {
    pub fn of(v: &Value) -> MapKey {
        match v {
            Value::Undefined | Value::Empty => MapKey::Undef,
            Value::Null => MapKey::Null,
            Value::Bool(b) => MapKey::Bool(*b),
            Value::Number(n) => {
                let n = if *n == 0.0 { 0.0 } else { *n };
                if n.is_nan() {
                    MapKey::Num(0x7ff8_0000_0000_0000)
                } else {
                    MapKey::Num(n.to_bits())
                }
            }
            Value::String(s) => MapKey::Str(s.clone()),
            Value::Symbol(s) => MapKey::Sym(s.0),
            Value::Object(o) => MapKey::Obj(o.0),
            Value::BigInt(b) => MapKey::Big(JsStr::from_string(b.to_string_radix(16))),
        }
    }
}

impl MapData {
    pub fn new() -> MapData {
        MapData { keys: Vec::new(), vals: Vec::new(), index: fx_map(), live: 0, dead_front: 0 }
    }

    pub fn find(&self, k: &Value) -> Option<usize> {
        self.index.get(&MapKey::of(k)).map(|&i| i as usize)
    }

    pub fn get(&self, k: &Value) -> Option<&Value> {
        self.find(k).map(|i| &self.vals[i])
    }

    pub fn set(&mut self, k: Value, v: Value) {
        if let Some(i) = self.find(&k) {
            self.vals[i] = v;
            return;
        }
        let k = if let Value::Number(n) = k { if n == 0.0 { Value::Number(0.0) } else { k } } else { k };
        self.index.insert(MapKey::of(&k), self.keys.len() as u32);
        self.keys.push(k);
        self.vals.push(v);
        self.live += 1;
    }

    pub fn delete(&mut self, k: &Value) -> bool {
        let mk = MapKey::of(k);
        if let Some(i) = self.index.remove(&mk) {
            self.keys[i as usize] = Value::Empty;
            self.vals[i as usize] = Value::Undefined;
            self.live -= 1;
            if i == self.dead_front {
                let mut dead = i as usize + 1;
                while dead < self.keys.len() && matches!(self.keys[dead], Value::Empty) {
                    dead += 1;
                }
                self.dead_front = dead as u32;
            }
            true
        } else {
            false
        }
    }

    pub fn entry_from(&self, from: u32) -> Option<(u32, &Value, &Value)> {
        let mut at = from.max(self.dead_front) as usize;
        while at < self.keys.len() {
            if !matches!(self.keys[at], Value::Empty) {
                return Some((at as u32 + 1, &self.keys[at], &self.vals[at]));
            }
            at += 1;
        }
        None
    }

    pub fn compact(&mut self) {
        let dead = self.keys.len() - self.live as usize;
        if dead < 32 || dead * 2 < self.keys.len() {
            return;
        }
        let mut moved = alloc::vec![0u32; self.keys.len()];
        let mut keys = Vec::with_capacity(self.live as usize);
        let mut vals = Vec::with_capacity(self.live as usize);
        for (i, (k, v)) in self.keys.drain(..).zip(self.vals.drain(..)).enumerate() {
            if !matches!(k, Value::Empty) {
                moved[i] = keys.len() as u32;
                keys.push(k);
                vals.push(v);
            }
        }
        for at in self.index.values_mut() {
            *at = moved[*at as usize];
        }
        self.keys = keys;
        self.vals = vals;
        self.dead_front = 0;
    }

    pub fn clear(&mut self) {
        for k in self.keys.iter_mut() {
            *k = Value::Empty;
        }
        for v in self.vals.iter_mut() {
            *v = Value::Undefined;
        }
        self.index.clear();
        self.live = 0;
        self.dead_front = self.keys.len() as u32;
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PromiseState {
    Pending,
    Fulfilled,
    Rejected,
}

#[derive(Clone)]
pub struct PromiseData {
    pub state: PromiseState,
    pub value: Value,
    /// (on_fulfilled, on_rejected, derived promise capability (promise, resolve, reject))
    pub reactions: Vec<Reaction>,
    pub handled: bool,
}

#[derive(Clone)]
pub struct Reaction {
    pub on_ok: Value,
    pub on_err: Value,
    /// target promise to resolve with the handler result (or Undefined)
    pub target: Value,
    /// internal continuation (async function resume): frame holder object
    pub resume: Option<ObjId>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GenState {
    SuspendedStart,
    SuspendedYield,
    Running,
    Done,
}

pub struct GenData {
    pub state: GenState,
    pub frame: Option<Box<crate::vm::Frame>>,
    /// async function: the result promise
    pub promise: Option<ObjId>,
    pub is_async: bool,
    /// async generator request queue: (kind 0 next/1 throw/2 return, value, promise)
    pub queue: Vec<(u8, Value, ObjId)>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum IterKind {
    Keys,
    Values,
    Entries,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum TypedKind {
    Int8,
    Uint8,
    Uint8Clamped,
    Int16,
    Uint16,
    Int32,
    Uint32,
    Float32,
    Float64,
}

impl TypedKind {
    pub fn size(self) -> usize {
        match self {
            TypedKind::Int8 | TypedKind::Uint8 | TypedKind::Uint8Clamped => 1,
            TypedKind::Int16 | TypedKind::Uint16 => 2,
            TypedKind::Int32 | TypedKind::Uint32 | TypedKind::Float32 => 4,
            TypedKind::Float64 => 8,
        }
    }
}

pub struct StackSnap {
    pub head: alloc::string::String,
    pub frames: Vec<(Arc<FuncCode>, u32)>,
    pub text: Option<JsStr>,
}

pub enum ObjKind {
    Ordinary,
    Array(Vec<Value>),
    Function(Func),
    Error(Option<Box<StackSnap>>),
    Boolean(bool),
    Number(f64),
    String(JsStr),
    Symbol(SymId),
    BigInt(alloc::sync::Arc<crate::bigint::BigInt>),
    Date(f64),
    RegExp(Box<crate::regexp::RegExp>),
    Map(Box<MapData>),
    Set(Box<MapData>),
    WeakMap(Box<MapData>),
    WeakSet(Box<MapData>),
    Promise(Box<PromiseData>),
    Arguments,
    Generator(Box<GenData>),
    Proxy { target: ObjId, handler: ObjId },
    ArrayBuffer(Vec<u8>),
    TypedArray { kind: TypedKind, buffer: ObjId, offset: u32, length: u32 },
    DataView { buffer: ObjId, offset: u32, length: u32 },
    /// Iterators over builtin collections.
    ArrayIter { obj: ObjId, idx: u32, kind: IterKind, done: bool },
    StringIter { s: JsStr, idx: u32 },
    MapIter { obj: ObjId, idx: u32, kind: IterKind, done: bool },
    RegExpStringIter { re: ObjId, s: JsStr, global: bool, unicode: bool, done: bool },
    /// Internal iterator record used by for-of / destructuring.
    IterRecord { iter: ObjId, next: Value, done: bool },
    /// Fast path: iterating a plain array with the default iterator.
    ArrayFastIter { arr: ObjId, idx: u32 },
    ForIn { keys: Vec<Value>, idx: u32, obj: ObjId },
    /// Objects created by the embedding (DOM wrappers...).
    Host { tag: u32, id: u32 },
    /// Free slot in the heap.
    Free,
}

pub struct Obj {
    pub proto: Option<ObjId>,
    pub props: PropMap,
    pub kind: ObjKind,
    pub extensible: bool,
    /// class tag for Object.prototype.toString / error objects etc.
    pub class: u8,
    pub mark: bool,
}

impl Obj {
    pub fn new(kind: ObjKind, proto: Option<ObjId>) -> Obj {
        Obj { proto, props: PropMap::new(), kind, extensible: true, class: 0, mark: false }
    }

    /// `new` with room for `n` properties (R4.2c).
    pub fn with_room(kind: ObjKind, proto: Option<ObjId>, n: usize) -> Obj {
        let props = if n == 0 { PropMap::new() } else { PropMap::with_capacity(n) };
        Obj { proto, props, kind, extensible: true, class: 0, mark: false }
    }

    /// Name of the object's kind (diagnostics).
    pub fn kind_name(&self) -> &'static str {
        match &self.kind {
            ObjKind::Ordinary => "Ordinary",
            ObjKind::Array(_) => "Array",
            ObjKind::Function(Func::Closure(_)) => "Closure",
            ObjKind::Function(Func::Native { .. }) => "Native",
            ObjKind::Function(Func::Bound(_)) => "Bound",
            ObjKind::Error(_) => "Error",
            ObjKind::Boolean(_) | ObjKind::Number(_) | ObjKind::String(_) | ObjKind::Symbol(_) | ObjKind::BigInt(_) => "Wrapper",
            ObjKind::Date(_) => "Date",
            ObjKind::RegExp(_) => "RegExp",
            ObjKind::Map(_) => "Map",
            ObjKind::Set(_) => "Set",
            ObjKind::WeakMap(_) => "WeakMap",
            ObjKind::WeakSet(_) => "WeakSet",
            ObjKind::Promise(_) => "Promise",
            ObjKind::Arguments => "Arguments",
            ObjKind::Generator(_) => "Generator",
            ObjKind::Proxy { .. } => "Proxy",
            ObjKind::ArrayBuffer(_) => "ArrayBuffer",
            ObjKind::TypedArray { .. } => "TypedArray",
            ObjKind::DataView { .. } => "DataView",
            ObjKind::ArrayIter { .. } | ObjKind::StringIter { .. } | ObjKind::MapIter { .. } | ObjKind::RegExpStringIter { .. } | ObjKind::IterRecord { .. } | ObjKind::ArrayFastIter { .. } | ObjKind::ForIn { .. } => "Iterator",
            ObjKind::Host { .. } => "Host",
            ObjKind::Free => "Free",
        }
    }

    pub fn is_callable(&self) -> bool {
        match &self.kind {
            ObjKind::Function(_) => true,
            ObjKind::Proxy { .. } => self.class == CLASS_CALLABLE_PROXY,
            _ => false,
        }
    }
}

pub const CLASS_CALLABLE_PROXY: u8 = 1;

pub struct Env {
    pub slots: Vec<Value>,
    pub parent: Option<u32>,
    pub mark: bool,
}


/// Property lookup counts (cargo feature `opstats`, host measurements only): how searches
/// of a list end (hashed index, found, not there) and how often a remembered place of a
/// name (`NameSlots`) was right. Printed with the `opstats` lines of the `JSPROF` report.
#[cfg(feature = "opstats")]
pub mod propstats {
    use super::PropMap;
    use core::sync::atomic::{AtomicU64, Ordering::Relaxed};
    pub static INDEXED: AtomicU64 = AtomicU64::new(0);
    pub static MASKED: AtomicU64 = AtomicU64::new(0);
    pub static HIT: AtomicU64 = AtomicU64::new(0);
    pub static HIT_STEPS: AtomicU64 = AtomicU64::new(0);
    pub static MISS: AtomicU64 = AtomicU64::new(0);
    pub static MISS_STEPS: AtomicU64 = AtomicU64::new(0);
    pub static SLOT1: AtomicU64 = AtomicU64::new(0);
    pub static SLOT2: AtomicU64 = AtomicU64::new(0);
    pub static INSERT_NEW: AtomicU64 = AtomicU64::new(0);
    pub static INSERT_STEPS: AtomicU64 = AtomicU64::new(0);
    pub static MISS_LEN: [AtomicU64; 34] = [const { AtomicU64::new(0) }; 34];

    #[inline(never)]
    pub fn count(c: &AtomicU64) {
        c.fetch_add(1, Relaxed);
    }

    #[inline(never)]
    pub fn plain(m: &PropMap, r: Option<usize>) {
        match r {
            Some(i) => {
                HIT.fetch_add(1, Relaxed);
                HIT_STEPS.fetch_add(i as u64 + 1, Relaxed);
            }
            None => {
                MISS.fetch_add(1, Relaxed);
                MISS_STEPS.fetch_add(m.list.len() as u64, Relaxed);
                MISS_LEN[m.list.len().min(33)].fetch_add(1, Relaxed);
            }
        }
    }

    pub fn report() -> alloc::vec::Vec<alloc::string::String> {
        use alloc::format;
        let g = |a: &AtomicU64| a.load(Relaxed);
        let (hit, miss, s1, s2) = (g(&HIT), g(&MISS), g(&SLOT1), g(&SLOT2));
        let mut out = alloc::vec::Vec::new();
        out.push(format!("propstats: lookups {} = remembered place {} + second place {} + key mask says not there {} + hashed index {} + searched and found {} (avg {:.1} entries) + searched, not there {} (avg {:.1} entries)",
            s1 + s2 + g(&MASKED) + g(&INDEXED) + hit + miss, s1, s2, g(&MASKED), g(&INDEXED), hit, g(&HIT_STEPS) as f64 / hit.max(1) as f64, miss, g(&MISS_STEPS) as f64 / miss.max(1) as f64));
        out.push(format!("propstats: entries searched: found {} + not there {} (of these new keys {}: {} entries)",
            g(&HIT_STEPS), g(&MISS_STEPS), g(&INSERT_NEW), g(&INSERT_STEPS)));
        let len: alloc::vec::Vec<alloc::string::String> = MISS_LEN.iter().map(|a| format!("{}", g(a))).collect();
        out.push(format!("propstats: not there, list length 0..33: [{}]", len.join(",")));
        out
    }
}
