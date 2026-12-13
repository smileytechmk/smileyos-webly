//! Heap census: where the memory of a VM goes, estimated from sizes and capacities
//! (diagnostics: the host replay tool `harshot`, the kernel's `JSMEM` census line).
//! It walks every live object, environment and function, so it takes a while on a big
//! page: call it on request, never per frame.

use alloc::sync::Arc;
use alloc::vec::Vec;
use core::mem::size_of;

use crate::bytecode::{Const, FuncCode};
use crate::lazy::{LazyCode, Names, Skel, SnapNode};
use crate::object::{Closure, Func, GenData, MapData, ObjKind, PromiseData, PropVal, Reaction, StackSnap};
use crate::util::{fx_map, FxMap};
use crate::value::{JsStr, Value};
use crate::vm::{Frame, Vm};

/// A number of things and the heap bytes they take.
#[derive(Default, Clone, Copy, Debug)]
pub struct Part {
    pub count: u32,
    pub bytes: usize,
}

impl Part {
    fn add(&mut self, bytes: usize) {
        self.count += 1;
        self.bytes += bytes;
    }
}

#[derive(Default, Clone, Debug)]
pub struct Census {
    /// the object table: count = slots (live or free), every slot holds a whole `Obj`
    pub table: Part,
    /// live objects
    pub objects: u32,
    /// property lists (count = properties)
    pub props: Part,
    /// hashed property indexes (objects with more than 8 properties)
    pub prop_index: Part,
    /// element vectors of arrays (count = arrays)
    pub arrays: Part,
    pub elems: u32,
    /// closures: the boxed closure record (the code is under `code`)
    pub closures: Part,
    /// Map / Set / WeakMap / WeakSet tables
    pub maps: Part,
    /// promises, generators (with their saved frames), regexps, buffers, iterators,
    /// errors, bound functions
    pub other: Part,
    /// distinct string texts held by values, properties, code constants (not atoms)
    pub strings: Part,
    /// scope environments (table + slots)
    pub envs: Part,
    /// property names and other interned strings (kept for the VM's life)
    pub atoms: Part,
    /// compiled functions (ops, constants, line tables)
    pub code: Part,
    /// lazy stubs (the stub, its skeleton tree, names, scope chain)
    pub stubs: Part,
    /// script texts kept for lazy compile / `toString` / error lines
    pub sources: Part,
    /// the interpreter's own stacks (running frames, pools)
    pub stacks: Part,
    /// objects by number of properties: 0, 1, 2, 3-4, 5-8, 9-16, 17-32, 33+
    pub prop_hist: [u32; 8],
}

impl Census {
    pub fn total(&self) -> usize {
        self.table.bytes
            + self.props.bytes
            + self.prop_index.bytes
            + self.arrays.bytes
            + self.closures.bytes
            + self.maps.bytes
            + self.other.bytes
            + self.strings.bytes
            + self.envs.bytes
            + self.atoms.bytes
            + self.code.bytes
            + self.stubs.bytes
            + self.sources.bytes
            + self.stacks.bytes
    }
}

/// Heap bytes of a hashbrown table (buckets of (key, value) + one control byte each).
pub fn map_bytes<K, V, S>(m: &hashbrown::HashMap<K, V, S>) -> usize {
    let cap = m.capacity();
    if cap == 0 {
        return 0;
    }
    let buckets = if cap < 8 { cap + 1 } else { cap / 7 * 8 };
    buckets * (size_of::<(K, V)>() + 1) + 16
}

fn vec_bytes<T>(v: &Vec<T>) -> usize {
    v.capacity() * size_of::<T>()
}

/// An `Arc<str>` of `len` bytes: two counters + the text, rounded to a word.
fn arc_text(len: usize) -> usize {
    let w = size_of::<usize>();
    (2 * w + len + w - 1) & !(w - 1)
}

struct Walk<'a> {
    vm: &'a Vm,
    /// what the allocator really takes for a block of n bytes
    round: fn(usize) -> usize,
    c: Census,
    strs: FxMap<usize, ()>,
    seen: FxMap<usize, ()>,
    todo: Vec<Arc<FuncCode>>,
}

impl<'a> Walk<'a> {
    /// The allocator's block for `n` bytes (none for 0).
    fn r(&self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.round)(n)
        }
    }

    /// true the first time a pointer is seen (strings have their own set)
    fn first(&mut self, p: usize) -> bool {
        self.seen.insert(p, ()).is_none()
    }

    fn text(&mut self, s: &JsStr) {
        let (p, n) = s.heap_id();
        if self.strs.insert(p, ()).is_none() {
            let b = self.r(JsStr::block_bytes(n));
            self.c.strings.add(b);
        }
    }

    fn val(&mut self, v: &Value) {
        if let Value::String(s) = v {
            self.text(s);
        }
    }

    fn vals(&mut self, v: &[Value]) {
        for x in v {
            self.val(x);
        }
    }

    fn func(&mut self, f: &Arc<FuncCode>) {
        if self.first(Arc::as_ptr(f) as usize) {
            self.todo.push(f.clone());
        }
    }

    fn skel(&mut self, s: &Arc<Skel>) {
        let mut stack = alloc::vec![s.clone()];
        while let Some(s) = stack.pop() {
            if !self.first(Arc::as_ptr(&s) as usize) {
                continue;
            }
            self.c.stubs.bytes += self.r(2 * size_of::<usize>() + size_of::<Skel>()) + self.r(s.refs_up.len() * 4) + self.r(s.children.capacity() * size_of::<Arc<Skel>>());
            for k in s.children.iter() {
                stack.push(k.clone());
            }
        }
    }

    fn names(&mut self, n: &Arc<Names>) {
        if self.first(Arc::as_ptr(n) as usize) {
            self.c.stubs.bytes += self.r(2 * size_of::<usize>() + size_of::<Names>()) + self.r(n.list.capacity() * size_of::<alloc::boxed::Box<str>>()) + n.list.iter().map(|s| self.r(s.len())).sum::<usize>();
        }
    }

    fn chain(&mut self, n: &Option<Arc<SnapNode>>) {
        let mut at = n.clone();
        while let Some(node) = at {
            if !self.first(Arc::as_ptr(&node) as usize) {
                break;
            }
            self.c.stubs.bytes += self.r(2 * size_of::<usize>() + size_of::<SnapNode>()) + self.r(node.binds.len() * size_of::<(alloc::boxed::Box<str>, u8, u16)>()) + node.binds.iter().map(|b| self.r(b.0.len())).sum::<usize>();
            at = node.parent.clone();
        }
    }

    fn source(&mut self, s: &Arc<str>) {
        if self.first(s.as_ptr() as usize) {
            let b = self.r(arc_text(s.len()));
            self.c.sources.add(b);
        }
    }

    /// Every function reachable from the ones found so far (constants hold the inner ones).
    fn drain_code(&mut self) {
        while let Some(f) = self.todo.pop() {
            let mut bytes = self.r(2 * size_of::<usize>() + size_of::<FuncCode>()) + self.r(vec_bytes(&f.ops)) + self.r(vec_bytes(&f.consts)) + self.r(vec_bytes(&f.lines)) + f.deps.iter().map(|d| self.r(d.capacity())).sum::<usize>();
            self.text(&f.name);
            for k in f.consts.iter() {
                match k {
                    Const::Str(s) => self.text(s),
                    Const::Regex(a, b) => {
                        self.text(a);
                        self.text(b);
                    }
                    Const::Func(g) => self.func(g),
                    Const::Template(cooked, raw) => {
                        bytes += self.r(vec_bytes(cooked)) + self.r(vec_bytes(raw));
                        for s in cooked.iter().flatten() {
                            self.text(s);
                        }
                        for s in raw.iter() {
                            self.text(s);
                        }
                    }
                    _ => {}
                }
            }
            if let Some(s) = &f.source {
                self.source(s);
            }
            self.source(&f.file);
            match &f.lazy {
                Some(l) => {
                    let b = bytes + self.r(size_of::<LazyCode>());
                    self.c.stubs.add(b);
                    self.skel(&l.skel);
                    self.names(&l.names);
                    self.chain(&l.chain);
                    if let Some(done) = l.slot.get(self.vm.serial, self.vm.cache_epoch) {
                        self.func(&done);
                    }
                }
                None => self.c.code.add(bytes),
            }
        }
    }

    fn frame(&mut self, f: &Frame) -> usize {
        self.func(&f.code);
        self.vals(&f.saved);
        self.val(&f.this);
        self.r(vec_bytes(&f.saved)) + self.r(vec_bytes(&f.handlers))
    }
}

impl Vm {
    /// Where this VM's heap goes (estimates; see `Census`), counting allocations at
    /// their requested size.
    pub fn census(&self) -> Census {
        self.census_with(|n| n)
    }

    /// The same, with `round` = the block the allocator really takes for n bytes (the
    /// kernel's heap rounds small blocks up to a power of two).
    pub fn census_with(&self, round: fn(usize) -> usize) -> Census {
        let mut w = Walk { vm: self, round, c: Census::default(), strs: fx_map(), seen: fx_map(), todo: Vec::new() };
        // atoms first: a value that shares an atom's text is not counted again
        w.c.atoms.count = self.atoms.strs.len() as u32;
        w.c.atoms.bytes = w.r(vec_bytes(&self.atoms.strs)) + w.r(map_bytes(&self.atoms.map));
        for s in self.atoms.strs.iter() {
            let (p, n) = s.heap_id();
            if w.strs.insert(p, ()).is_none() {
                w.c.atoms.bytes += w.r(JsStr::block_bytes(n));
            }
        }
        w.c.table = Part { count: self.objs.len() as u32, bytes: self.objs.bytes() };
        for o in self.objs.iter_live() {
            w.c.objects += 1;
            let n = o.props.len();
            let bucket = match n {
                0 => 0,
                1 => 1,
                2 => 2,
                3..=4 => 3,
                5..=8 => 4,
                9..=16 => 5,
                17..=32 => 6,
                _ => 7,
            };
            w.c.prop_hist[bucket] += 1;
            let (lists, index) = o.props.heap_bytes(round);
            w.c.props.count += o.props.len() as u32;
            w.c.props.bytes += lists;
            if index > 0 {
                w.c.prop_index.add(index);
            }
            for p in o.props.values() {
                if let PropVal::Data(v) = &p.val {
                    w.val(v);
                }
            }
            match &o.kind {
                ObjKind::Array(v) => {
                    let b = w.r(vec_bytes(v));
                    w.c.arrays.add(b);
                    w.c.elems += v.len() as u32;
                    w.vals(v);
                }
                ObjKind::Function(Func::Closure(b)) => {
                    let bytes = w.r(size_of::<Closure>()) + w.r(vec_bytes(&b.fields));
                    w.c.closures.add(bytes);
                    w.func(&b.code);
                }
                ObjKind::Function(Func::Bound(b)) => {
                    let bytes = w.r(size_of::<crate::object::BoundFn>()) + w.r(vec_bytes(&b.args));
                    w.c.other.add(bytes);
                    w.val(&b.this);
                    w.vals(&b.args);
                }
                ObjKind::Error(Some(snap)) => {
                    let bytes = w.r(size_of::<StackSnap>()) + w.r(snap.head.capacity()) + w.r(vec_bytes(&snap.frames));
                    w.c.other.add(bytes);
                    if let Some(t) = &snap.text {
                        w.text(t);
                    }
                }
                ObjKind::String(s) => w.text(s),
                ObjKind::RegExp(r) => {
                    let bytes = w.r(size_of::<crate::regexp::RegExp>()) + r.heap_bytes();
                    w.c.other.add(bytes);
                }
                ObjKind::Map(m) | ObjKind::Set(m) | ObjKind::WeakMap(m) | ObjKind::WeakSet(m) => {
                    let bytes = w.r(size_of::<MapData>()) + w.r(vec_bytes(&m.keys)) + w.r(vec_bytes(&m.vals)) + w.r(map_bytes(&m.index));
                    w.c.maps.add(bytes);
                    w.vals(&m.keys);
                    w.vals(&m.vals);
                }
                ObjKind::Promise(p) => {
                    let bytes = w.r(size_of::<PromiseData>()) + w.r(p.reactions.capacity() * size_of::<Reaction>());
                    w.c.other.add(bytes);
                    w.val(&p.value);
                }
                ObjKind::Generator(g) => {
                    let mut b = w.r(size_of::<GenData>()) + w.r(vec_bytes(&g.queue));
                    if let Some(f) = &g.frame {
                        b += w.r(size_of::<Frame>()) + w.frame(f);
                    }
                    w.c.other.add(b);
                }
                ObjKind::ArrayBuffer(b) => {
                    let bytes = w.r(b.capacity());
                    w.c.other.add(bytes);
                }
                ObjKind::ForIn { keys, .. } => {
                    let bytes = w.r(vec_bytes(keys));
                    w.c.other.add(bytes);
                    w.vals(keys);
                }
                ObjKind::StringIter { s, .. } | ObjKind::RegExpStringIter { s, .. } => w.text(s),
                ObjKind::IterRecord { next, .. } => w.val(next),
                _ => {}
            }
        }
        w.c.envs.bytes = w.r(vec_bytes(&self.envs));
        for e in self.envs.iter().flatten() {
            let bytes = w.r(vec_bytes(&e.slots));
            w.c.envs.add(bytes);
            w.vals(&e.slots);
        }
        let mut stacks = w.r(vec_bytes(&self.frames));
        for f in self.frames.iter() {
            stacks += w.frame(f);
        }
        w.vals(&self.stack);
        stacks += w.r(vec_bytes(&self.stack)) + self.args_pool.iter().map(|v| w.r(vec_bytes(v))).sum::<usize>();
        w.c.stacks = Part { count: self.frames.len() as u32, bytes: stacks };
        for f in self.lazy_owned.iter() {
            w.func(f);
        }
        for (a, b) in self.lazy_private.values() {
            w.func(a);
            w.func(b);
        }
        w.drain_code();
        w.c.sources.bytes += w.r(map_bytes(&self.line_tables)) + self.line_tables.values().map(|(_, l)| w.r(vec_bytes(l))).sum::<usize>();
        w.c
    }
}
