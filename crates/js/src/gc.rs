//! Mark & sweep garbage collector. Runs only at safe points, when no native code holds
//! object ids on the Rust stack: between tasks (`maybe_gc`, chosen by the host) and between
//! two steps of a clean run (`Vm::gc_at_safe_point`: the outermost run of a host call made
//! with `call_collecting` / `run_jobs_collecting` / `eval_script_collecting`, what its
//! callers hold pinned in `Vm::pins`).

use alloc::vec::Vec;

use crate::object::*;
use crate::value::{ObjId, Value};
use crate::vm::{Frame, Job, Vm};

struct Marker {
    objs: Vec<u32>,
    envs: Vec<u32>,
    walked: Vec<u32>,
}

impl Marker {
    #[inline]
    fn val(&mut self, v: &Value) {
        if let Value::Object(o) = v {
            self.objs.push(o.0);
        }
    }
    #[inline]
    fn obj(&mut self, o: Option<ObjId>) {
        if let Some(o) = o {
            self.objs.push(o.0);
        }
    }
    fn frame(&mut self, f: &Frame) {
        // a running frame's slots are on `Vm::stack` (marked as a whole), a suspended one's here
        for v in &f.saved {
            self.val(v);
        }
        self.val(&f.this);
        self.val(&f.new_target);
        self.obj(f.callee);
        self.obj(f.home);
        if let Some(e) = f.env {
            self.envs.push(e);
        }
        for h in &f.handlers {
            if let Some(e) = h.env {
                self.envs.push(e);
            }
        }
    }
    fn reaction(&mut self, r: &Reaction) {
        self.val(&r.on_ok);
        self.val(&r.on_err);
        self.val(&r.target);
        self.obj(r.resume);
    }
}

impl Vm {
    /// Collects if enough objects were allocated since the last run: half as many as were
    /// alive after it, and sooner when that would come near the table's cap (`max_objs`).
    /// (Was `live_objs / 2`, which counts the garbage too: a collection came only once the
    /// live objects had doubled, and Facebook hit the 500K cap with ~330K alive.)
    pub fn maybe_gc(&mut self) -> bool {
        // (a table that could not grow - a script was stopped for "Out of memory" - is
        // collected at once: until then every new task would stop at its first allocation)
        if (self.alloc_since_gc < self.gc_threshold() && !self.grow_failed) || !self.frames.is_empty() || self.native_depth > 0 {
            return false;
        }
        self.gc();
        true
    }

    /// Allocations after which `maybe_gc` collects.
    pub fn gc_threshold(&self) -> u32 {
        let live = self.live_at_gc;
        let room = self.max_objs.saturating_sub(live);
        (live / 2).min(room / 2).max(20_000)
    }

    /// Allocations inside running scripts after which one is collected at a safe point: half
    /// the room left under the cap. Only a script that would fill the table soon pays for
    /// it - a page's usual garbage waits for the collection between tasks (`maybe_gc`): on
    /// bbc.com collecting at `gc_threshold` inside its long tasks cost ~8 % more time.
    pub fn in_task_gc_threshold(&self) -> u32 {
        let room = self.max_objs.saturating_sub(self.live_at_gc);
        (room / 2).max(20_000)
    }

    pub fn gc(&mut self) {
        let t0 = self.prof.now();
        let tc = self.clock_us();
        let before = self.live_objs;
        self.gc_inner();
        if self.prof.on {
            self.prof.gcs += 1;
            self.prof.gc_us += self.prof.now().saturating_sub(t0);
        }
        if let Some(f) = self.on_gc {
            f(before, self.live_objs, self.clock_us().saturating_sub(tc), self.in_task_gc);
        }
    }

    fn gc_inner(&mut self) {
        // a value stack that deep calls made big gets small again while nothing runs
        if self.frames.is_empty() && self.stack.is_empty() && self.stack.capacity() > crate::vm::STACK_KEEP {
            self.stack = Vec::with_capacity(crate::vm::STACK_START);
        }
        let mut m = Marker { objs: Vec::new(), envs: Vec::new(), walked: Vec::new() };
        // tables a native walks by position right now (Map / Set forEach): not squeezed
        for o in &self.walking {
            m.objs.push(o.0);
            m.walked.push(o.0);
        }
        for o in &self.native_stack {
            m.objs.push(o.0);
        }
        m.objs.push(self.global.0);
        for v in &self.roots {
            m.val(v);
        }
        for v in &self.pins {
            m.val(v);
        }
        for (v, _) in self.global_lex.values() {
            m.val(v);
        }
        for o in self.templates.values() {
            m.objs.push(o.0);
        }
        for v in self.modules.values() {
            m.val(v);
        }
        if let Some(o) = self.import_meta {
            m.objs.push(o.0);
        }
        for v in &self.unhandled {
            m.val(v);
        }
        for v in &self.stack {
            m.val(v);
        }
        for f in &self.frames {
            m.frame(f);
        }
        for j in &self.jobs {
            match j {
                Job::Reaction { reaction, arg, .. } => {
                    m.reaction(reaction);
                    m.val(arg);
                }
                Job::Thenable { promise, thenable, then } => {
                    m.objs.push(promise.0);
                    m.val(thenable);
                    m.val(then);
                }
                Job::Call(f, args) => {
                    m.val(f);
                    for a in args {
                        m.val(a);
                    }
                }
            }
        }
        // intrinsics are in roots (builtins::init)
        loop {
            if let Some(o) = m.objs.pop() {
                let Some(obj) = self.objs.get_mut(o as usize).and_then(|x| x.as_mut()) else { continue };
                if obj.mark {
                    continue;
                }
                obj.mark = true;
                let obj = self.objs[o as usize].as_ref().unwrap();
                m.obj(obj.proto);
                for p in obj.props.values() {
                    match &p.val {
                        PropVal::Data(v) => m.val(v),
                        PropVal::Accessor(acc) => {
                            m.obj(acc.getter());
                            m.obj(acc.setter());
                        }
                    }
                }
                match &obj.kind {
                    ObjKind::Array(v) => {
                        for x in v {
                            m.val(x);
                        }
                    }
                    ObjKind::Function(Func::Closure(c)) => {
                        if let Some(e) = c.env {
                            m.envs.push(e);
                        }
                        m.obj(c.home);
                        m.val(&c.captured_new_target);
                        for (k, f) in &c.fields {
                            m.val(k);
                            m.obj(*f);
                        }
                    }
                    ObjKind::Function(Func::Bound(b)) => {
                        m.objs.push(b.target.0);
                        m.val(&b.this);
                        for a in &b.args {
                            m.val(a);
                        }
                    }
                    ObjKind::Map(d) | ObjKind::Set(d) | ObjKind::WeakMap(d) | ObjKind::WeakSet(d) => {
                        for k in &d.keys {
                            m.val(k);
                        }
                        for v in &d.vals {
                            m.val(v);
                        }
                    }
                    ObjKind::Promise(p) => {
                        m.val(&p.value);
                        for r in &p.reactions {
                            m.reaction(r);
                        }
                    }
                    ObjKind::Generator(g) => {
                        if let Some(f) = &g.frame {
                            m.frame(f);
                        }
                        m.obj(g.promise);
                        for (_, v, p) in &g.queue {
                            m.val(v);
                            m.objs.push(p.0);
                        }
                    }
                    ObjKind::Proxy { target, handler } => {
                        m.objs.push(target.0);
                        m.objs.push(handler.0);
                    }
                    ObjKind::TypedArray { buffer, .. } | ObjKind::DataView { buffer, .. } => m.objs.push(buffer.0),
                    ObjKind::ArrayIter { obj, .. } => m.objs.push(obj.0),
                    ObjKind::MapIter { obj, done, .. } => {
                        m.objs.push(obj.0);
                        if !*done {
                            m.walked.push(obj.0);
                        }
                    }
                    ObjKind::RegExpStringIter { re, .. } => m.objs.push(re.0),
                    ObjKind::IterRecord { iter, next, .. } => {
                        m.objs.push(iter.0);
                        m.val(next);
                    }
                    ObjKind::ArrayFastIter { arr, .. } => m.objs.push(arr.0),
                    ObjKind::ForIn { keys, obj, .. } => {
                        for k in keys {
                            m.val(k);
                        }
                        m.objs.push(obj.0);
                    }
                    _ => {}
                }
                continue;
            }
            if let Some(e) = m.envs.pop() {
                let Some(env) = self.envs.get_mut(e as usize).and_then(|x| x.as_mut()) else { continue };
                if env.mark {
                    continue;
                }
                env.mark = true;
                let env = self.envs[e as usize].as_ref().unwrap();
                for v in &env.slots {
                    m.val(v);
                }
                if let Some(p) = env.parent {
                    m.envs.push(p);
                }
                continue;
            }
            break;
        }
        // sweep
        let mut live = 0;
        let mut freed = Vec::new();
        for (i, slot) in self.objs.iter_mut().enumerate() {
            if let Some(o) = slot {
                if o.mark {
                    o.mark = false;
                    live += 1;
                    if let ObjKind::Map(d) | ObjKind::Set(d) | ObjKind::WeakMap(d) | ObjKind::WeakSet(d) = &mut o.kind {
                        if d.keys.len() - d.live as usize >= 32 && !m.walked.contains(&(i as u32)) {
                            d.compact();
                        }
                    }
                } else {
                    *slot = None;
                    freed.push(i as u32);
                }
            }
        }
        self.free.extend(freed);
        let mut freed = Vec::new();
        for (i, slot) in self.envs.iter_mut().enumerate() {
            if let Some(e) = slot {
                if e.mark {
                    e.mark = false;
                } else {
                    *slot = None;
                    freed.push(i as u32);
                }
            }
        }
        self.env_free.extend(freed);
        self.live_objs = live;
        self.live_at_gc = live;
        self.gc_runs = self.gc_runs.wrapping_add(1);
        self.alloc_since_gc = 0;
        self.grow_failed = false;
    }
}
