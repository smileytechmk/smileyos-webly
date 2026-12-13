//! The virtual machine: heap, frames and the bytecode interpreter.

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::any::Any;

use crate::atoms::{a, Interner};
use crate::bytecode::{CodeKind, Const, FuncCode, Op};
use crate::object::*;
use crate::util::{fx_map, FxMap};
use crate::value::*;

pub type JsResult<T> = Result<T, Value>;

pub struct Handler {
    pub pc: u32,
    /// stack height above the frame's `base` when the handler was set up
    pub sp: u32,
    pub env: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FrameKind {
    Normal,
    Construct,
    /// generator / async body: yields and awaits leave the run loop
    Resumable,
}

/// A running function. Its arguments, locals and temporaries live on `Vm::stack` (R4.3a):
/// `argc` arguments from `args_at`, the locals from `base` (temporaries above them); when the
/// frame ends the stack is cut back to `ret_at` (the callee and `this` a call step left under
/// the arguments go with it). A frame off the stack (a generator or async function between
/// two runs, or not started yet) keeps those slots in `saved` and its positions relative to
/// the start of `saved`.
pub struct Frame {
    pub code: Arc<FuncCode>,
    pub pc: usize,
    pub args_at: u32,
    pub argc: u32,
    pub base: u32,
    pub ret_at: u32,
    pub env: Option<u32>,
    pub this: Value,
    pub callee: Option<ObjId>,
    pub new_target: Value,
    pub home: Option<ObjId>,
    pub handlers: Vec<Handler>,
    pub kind: FrameKind,
    pub saved: Vec<Value>,
}

pub enum Exit {
    Return(Value),
    Yield(Value, Box<Frame>),
    Await(Value, Box<Frame>),
}

pub enum Job {
    Reaction { reaction: Reaction, arg: Value, ok: bool },
    Thenable { promise: ObjId, thenable: Value, then: Value },
    Call(Value, Vec<Value>),
}

#[derive(Clone)]
pub struct SymData {
    pub desc: Option<JsStr>,
    pub private: bool,
    pub registered: bool,
}

/// Well-known symbols (fixed ids).
pub mod sym {
    use crate::value::SymId;
    pub const ITERATOR: SymId = SymId(0);
    pub const ASYNC_ITERATOR: SymId = SymId(1);
    pub const HAS_INSTANCE: SymId = SymId(2);
    pub const TO_PRIMITIVE: SymId = SymId(3);
    pub const TO_STRING_TAG: SymId = SymId(4);
    pub const SPECIES: SymId = SymId(5);
    pub const IS_CONCAT_SPREADABLE: SymId = SymId(6);
    pub const UNSCOPABLES: SymId = SymId(7);
    pub const MATCH: SymId = SymId(8);
    pub const MATCH_ALL: SymId = SymId(9);
    pub const REPLACE: SymId = SymId(10);
    pub const SEARCH: SymId = SymId(11);
    pub const SPLIT: SymId = SymId(12);
    pub const NAMES: &[&str] = &[
        "Symbol.iterator",
        "Symbol.asyncIterator",
        "Symbol.hasInstance",
        "Symbol.toPrimitive",
        "Symbol.toStringTag",
        "Symbol.species",
        "Symbol.isConcatSpreadable",
        "Symbol.unscopables",
        "Symbol.match",
        "Symbol.matchAll",
        "Symbol.replace",
        "Symbol.search",
        "Symbol.split",
    ];
}

#[derive(Default, Clone, Copy)]
pub struct Intrinsics {
    pub object_proto: u32,
    pub function_proto: u32,
    pub array_proto: u32,
    pub string_proto: u32,
    pub number_proto: u32,
    pub boolean_proto: u32,
    pub symbol_proto: u32,
    pub bigint_proto: u32,
    pub error_proto: u32,
    pub type_error_proto: u32,
    pub range_error_proto: u32,
    pub syntax_error_proto: u32,
    pub reference_error_proto: u32,
    pub eval_error_proto: u32,
    pub uri_error_proto: u32,
    pub aggregate_error_proto: u32,
    pub iterator_proto: u32,
    pub async_iterator_proto: u32,
    pub array_iter_proto: u32,
    pub string_iter_proto: u32,
    pub map_iter_proto: u32,
    pub set_iter_proto: u32,
    pub regexp_string_iter_proto: u32,
    pub generator_proto: u32,
    pub async_generator_proto: u32,
    pub generator_function_proto: u32,
    pub async_function_proto: u32,
    pub async_generator_function_proto: u32,
    pub promise_proto: u32,
    pub promise_ctor: u32,
    pub regexp_proto: u32,
    pub date_proto: u32,
    pub map_proto: u32,
    pub set_proto: u32,
    pub weakmap_proto: u32,
    pub weakset_proto: u32,
    pub arraybuffer_proto: u32,
    pub dataview_proto: u32,
    pub typed_protos: [u32; 9],
    pub typed_array_proto: u32,
    pub array_ctor: u32,
    pub object_ctor: u32,
    pub function_ctor: u32,
    /// `Function.prototype.call` / `.apply` (a call through them is entered like a plain one)
    pub fn_call: u32,
    pub fn_apply: u32,
    pub array_values: u32,
    pub proxy_ctor: u32,
    pub eval_fn: u32,
    pub throw_type_error: u32,
    pub error_stack_get: u32,
    pub error_stack_set: u32,
}

impl Intrinsics {
    #[inline]
    pub fn id(v: u32) -> ObjId {
        ObjId(v)
    }
}

/// Hooks for embedder-defined exotic objects (DOM style / dataset...).
pub type HostGet = fn(&mut Vm, ObjId, u32, u32, &PropKey) -> Option<JsResult<Value>>;
pub type HostSet = fn(&mut Vm, ObjId, u32, u32, &PropKey, &Value) -> Option<JsResult<()>>;
pub type HostKeys = fn(&mut Vm, ObjId, u32, u32) -> Option<Vec<PropKey>>;
/// Host hook called while parsing / compiling big scripts (every ~16 KB of source and
/// every compiled function) - a cooperative host yields there (see `set_compile_hook`).
static COMPILE_HOOK: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(0);

/// Install the parse / compile hook (process-wide; must not panic or re-enter the VM).
pub fn set_compile_hook(f: fn()) {
    COMPILE_HOOK.store(f as usize, core::sync::atomic::Ordering::Relaxed);
}

#[inline]
pub(crate) fn compile_hook() {
    let p = COMPILE_HOOK.load(core::sync::atomic::Ordering::Relaxed);
    if p != 0 {
        // SAFETY: only set_compile_hook stores here, always from a `fn()`.
        let f: fn() = unsafe { core::mem::transmute::<usize, fn()>(p) };
        f();
    }
}

pub type ModuleLoader = fn(&mut Vm, &str, &str) -> JsResult<Value>;

pub struct Vm {
    pub objs: crate::objtable::ObjTable,
    pub(crate) free: Vec<u32>,
    pub envs: Vec<Option<Env>>,
    pub(crate) env_free: Vec<u32>,
    pub atoms: Interner,
    pub symbols: Vec<SymData>,
    pub sym_registry: FxMap<JsStr, SymId>,
    pub intr: Intrinsics,
    pub global: ObjId,
    pub global_lex: FxMap<u32, (Value, bool)>,
    pub frames: Vec<Frame>,
    /// the value stack of every running frame (R4.3a): arguments, locals and temporaries
    pub(crate) stack: Vec<Value>,
    pub(crate) args_pool: Vec<Vec<Value>>,
    pub jobs: VecDeque<Job>,
    pub roots: Vec<Value>,
    pub templates: FxMap<(usize, u32), ObjId>,
    /// remaining interpreter steps for the current task (0 = unlimited)
    pub budget: u64,
    /// host hook: true when the machine is low on memory (checked every few thousand
    /// allocations and before the object table grows, with the bytes that growth
    /// needs; the running script is then stopped with "Out of memory")
    pub mem_low: Option<fn(usize) -> bool>,
    /// the last task was stopped because memory ran low
    pub oom: bool,
    /// the object table could not grow any more (no retry until the next GC)
    pub grow_failed: bool,
    /// where the last stopped script was (out of memory / took too long); the host logs it
    pub stop_trace: Option<String>,
    pub steps: u64,
    /// the step at which `step_check` runs next (slice hook, profiler sample, budget)
    check_at: u64,
    pub terminated: bool,
    pub native_depth: u32,
    pub alloc_since_gc: u32,
    /// objects alive after the last collection + those allocated since (an upper bound)
    pub live_objs: u32,
    /// objects alive right after the last collection (paces the next one)
    pub live_at_gc: u32,
    /// collections so far
    pub gc_runs: u32,
    /// `run` calls active now (a native function or an operation that calls back into JS
    /// adds one)
    pub run_depth: u32,
    /// the next `run` is the outermost run of a host call that holds nothing the collector
    /// cannot see (`call_collecting`, `run_jobs_collecting`, `eval_script_collecting`)
    pub(crate) next_run_clean: bool,
    /// the innermost run is such a run: a collection may come between two of its steps
    run_clean: bool,
    /// `run_jobs` marks the runs of its jobs clean (inside `run_jobs_collecting`)
    pub(crate) collect_jobs: bool,
    /// host calls that allow collections inside running scripts, active now
    collecting: u32,
    /// a collection is due at the next safe point
    gc_wanted: bool,
    /// values kept alive while a run may collect (the job being run, a host call's
    /// arguments, an async function's promise): roots while they are here
    pub pins: Vec<Value>,
    /// collections made at safe points inside running scripts (diag)
    pub gc_in_task: u32,
    /// natives on the stack that are inside `call_back` (they hold nothing the collector
    /// cannot see): a clean run may be collected under them
    safe_natives: u32,
    /// set by a call step right before `call`: the native it enters was called by script
    /// code (its arguments were on the value stack; nothing of the VM's own Rust code holds
    /// objects across it), cleared by `call` itself
    call_from_code: bool,
    /// the native running now was entered from script code (see `call_from_code`): only
    /// such a native may run a clean callback (`call_back`, a generator's `next`) - one the
    /// VM's own helpers call (`iterate_to_vec`, a `toString`) runs under Rust code that holds
    /// objects of its own
    native_from_code: bool,
    /// Map / Set tables a native walks by position right now (`forEach`): the collector
    /// keeps them and does not squeeze them
    pub walking: Vec<ObjId>,
    /// the natives running now, outermost first (diag: which native a stopped script sat
    /// under; also roots - a native's own function object stays alive while it runs)
    pub native_stack: Vec<ObjId>,
    /// TASKDIAG (temporary): collections inside the running task and their time (us, when
    /// `prof.clock_us` is set), reset by `begin_task`; the task's start on that clock
    pub task_gcs: u32,
    pub task_gc_us: u64,
    pub task_t0_us: u64,
    /// test aid: ask for a safe-point collection every this many allocations (0 = off)
    pub gc_stress: u32,
    /// hard cap on the object table (500K = about 44 MB of entries on i686); the host's
    /// `mem_low` decides before that when memory runs short
    pub max_objs: u32,
    pub host: Option<Box<dyn Any + Send>>,
    pub host_get: Option<HostGet>,
    pub host_set: Option<HostSet>,
    pub host_keys: Option<HostKeys>,
    pub module_loader: Option<ModuleLoader>,
    pub console: Option<fn(&mut Vm, u8, &str)>,
    /// HYDRDIAG (temporary): called with the head ("name: message") of every `new Error(..)`
    pub error_hook: Option<fn(&mut Vm, &str)>,
    /// THROWDIAG (temporary): called with every value thrown, before it unwinds (also the
    /// ones the page's own code catches). Must not run JS.
    pub throw_hook: Option<fn(&Vm, &Value)>,
    pub now_ms: Option<fn() -> f64>,
    pub rng_state: u64,
    pub unhandled: Vec<Value>,
    /// uncaught errors from jobs (reported by the host)
    pub errors: Vec<String>,
    pub modules: FxMap<JsStr, Value>,
    /// arguments for the module being started (own namespace, import.meta, dependency namespaces)
    pub module_args: Vec<Value>,
    pub import_meta: Option<ObjId>,
    pub call_depth: u32,
    /// diagnostics profiler (off unless the host enables it)
    pub prof: crate::prof::Prof,
    /// calls answered by a native intrinsic (see intrinsic.rs)
    pub intrinsic_calls: u64,
    /// host hook called every few thousand interpreter steps of a long task
    /// (the host uses it to keep downloads / the network moving)
    /// true = stop the running script now (as if its step budget ran out)
    pub on_slice: Option<fn(&Vm) -> bool>,
    /// host hook called right before and right after a collection inside a running script
    /// (a long, uncuttable piece of work): the host ends its time slice there, so the frame
    /// loop gets a turn on both sides of it
    pub on_pause: Option<fn()>,
    /// a collection from `gc_at_safe_point` runs now (for `on_gc`)
    pub(crate) in_task_gc: bool,
    /// host hook after every collection: (objects before, objects alive after, us, inside a
    /// running script) - for the host's log
    pub on_gc: Option<fn(u32, u32, u64, bool)>,
    /// compiled-code cache (see `set_code_cache`): snapshot epoch this VM's atom table extends
    pub(crate) cache_epoch: u32,
    code_cache: bool,
    pub(crate) line_tables: FxMap<usize, (Arc<str>, Vec<u32>)>,
    /// lazy compile (see `lazy.rs`): this VM's number (owner mark of stub slots), the
    /// stubs whose slot it owns, and its own copies where another VM owns the slot
    pub(crate) serial: u32,
    pub(crate) lazy_owned: Vec<Arc<FuncCode>>,
    pub(crate) lazy_private: FxMap<usize, (Arc<FuncCode>, Arc<FuncCode>)>,
    /// atoms in the table when this VM last compiled something: compiled code uses no atom
    /// past it (the code cache keeps the table only that far when the VM goes away)
    code_atoms: usize,
    /// lives as long as the VM: cache entries it runs hold a `Weak` of it (`CacheEntry::users`)
    cache_life: Arc<()>,
    /// where each property name was found last (R4.2a, `object.rs::NameSlots`)
    pub(crate) name_slots: crate::object::NameSlots,
}

unsafe impl Send for Vm {}

static VM_SERIAL: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(1);

/// Compiling one function needs about this many times its source for a moment (its tree;
/// the functions inside it stay stubs).
const LAZY_COMPILE_FACTOR: usize = 12;

impl Drop for Vm {
    fn drop(&mut self) {
        // compiled code of lazy functions holds this VM's atom ids: hand it to the code cache
        // together with the atom table (the next pages of the site run it), else give the
        // slots back
        if self.code_cache && !self.lazy_owned.is_empty() {
            let (my_epoch, code_atoms) = (self.cache_epoch, self.code_atoms);
            let mut atoms = core::mem::take(&mut self.atoms);
            let epoch = CODE_CACHE
                .with(move |c| {
                    if !c.on || c.epoch != my_epoch {
                        return None;
                    }
                    // the snapshot this table extends stays a prefix of the next one
                    let keep = code_atoms.max(c.atoms.as_ref().map(|a| a.len()).unwrap_or(0));
                    if keep > ATOM_SNAPSHOT_MAX {
                        // years of pages: start over with an empty table
                        c.reset();
                        return None;
                    }
                    atoms.truncate(keep);
                    c.atoms = Some(atoms);
                    c.epoch += 1;
                    Some(c.epoch)
                })
                .flatten();
            if let Some(e) = epoch {
                for stub in self.lazy_owned.drain(..) {
                    if let Some(l) = &stub.lazy {
                        l.slot.share(self.serial, e);
                    }
                }
            }
        }
        for stub in self.lazy_owned.drain(..) {
            if let Some(l) = &stub.lazy {
                l.slot.release(self.serial);
            }
        }
    }
}

#[inline(always)]
fn arrow_target(c: &Closure) -> Value {
    if c.code.kind == CodeKind::Arrow {
        c.captured_new_target.clone()
    } else {
        Value::Undefined
    }
}

pub const MAX_CALL_DEPTH: u32 = 400;
const STACK_FRAMES: usize = 12;
const POOL_MAX: usize = 64;
const POOL_ARGS_KEEP: usize = 64;
/// room the value stack starts with (values); it grows as deep calls need it
pub(crate) const STACK_START: usize = 1024;
/// a stack that grew past this many values is made small again when no frame runs
pub(crate) const STACK_KEEP: usize = 16 * 1024;

impl Vm {
    pub fn new() -> Vm {
        Self::new_with(Interner::new())
    }

    /// Like `new`, but when the host enabled the code cache the atom table starts
    /// from the shared snapshot, so compiled code cached by earlier VMs (same atom
    /// ids) can be reused instead of parsing the same scripts again.
    pub fn new_cached() -> Vm {
        // (atom table to start from, its snapshot epoch); no snapshot yet = fresh table
        // that may become the first snapshot of the current epoch
        let seed = CODE_CACHE.with(|c| if c.on { Some((c.atoms.clone(), c.epoch)) } else { None }).flatten();
        match seed {
            Some((atoms, epoch)) => {
                let mut vm = Self::new_with(atoms.unwrap_or_else(Interner::new));
                vm.cache_epoch = epoch;
                vm.code_cache = true;
                vm
            }
            None => Self::new_with(Interner::new()),
        }
    }

    fn new_with(atoms: Interner) -> Vm {
        let mut vm = Vm {
            objs: crate::objtable::ObjTable::new(),
            free: Vec::new(),
            envs: Vec::new(),
            env_free: Vec::new(),
            atoms,
            symbols: Vec::new(),
            sym_registry: fx_map(),
            intr: Intrinsics::default(),
            global: ObjId(0),
            global_lex: fx_map(),
            frames: Vec::new(),
            stack: Vec::with_capacity(STACK_START),
            args_pool: Vec::new(),
            jobs: VecDeque::new(),
            roots: Vec::new(),
            templates: fx_map(),
            budget: 0,
            mem_low: None,
            oom: false,
            grow_failed: false,
            stop_trace: None,
            steps: 0,
            check_at: 0,
            terminated: false,
            native_depth: 0,
            alloc_since_gc: 0,
            live_at_gc: 0,
            gc_runs: 0,
            run_depth: 0,
            next_run_clean: false,
            run_clean: false,
            collect_jobs: false,
            collecting: 0,
            gc_wanted: false,
            pins: Vec::new(),
            gc_in_task: 0,
            safe_natives: 0,
            call_from_code: false,
            native_from_code: false,
            walking: Vec::new(),
            native_stack: Vec::new(),
            task_gcs: 0,
            task_gc_us: 0,
            task_t0_us: 0,
            gc_stress: 0,
            live_objs: 0,
            max_objs: 500_000,
            host: None,
            host_get: None,
            host_set: None,
            host_keys: None,
            module_loader: None,
            console: None,
            error_hook: None,
            throw_hook: None,
            now_ms: None,
            rng_state: 0x2545_f491_4f6c_dd1d,
            unhandled: Vec::new(),
            errors: Vec::new(),
            modules: fx_map(),
            module_args: Vec::new(),
            import_meta: None,
            call_depth: 0,
            prof: crate::prof::Prof::new(),
            intrinsic_calls: 0,
            on_slice: None,
            on_pause: None,
            in_task_gc: false,
            on_gc: None,
            cache_epoch: 0,
            code_cache: false,
            line_tables: fx_map(),
            serial: {
                let mut n = VM_SERIAL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                if n == 0 {
                    n = VM_SERIAL.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                }
                n
            },
            lazy_owned: Vec::new(),
            lazy_private: fx_map(),
            code_atoms: 0,
            cache_life: Arc::new(()),
            name_slots: crate::object::NameSlots::default(),
        };
        for n in sym::NAMES {
            vm.symbols.push(SymData { desc: Some(JsStr::new(n)), private: false, registered: false });
        }
        crate::builtins::init(&mut vm);
        vm
    }

    // ------------------------------------------------------------------ heap

    pub fn alloc(&mut self, o: Obj) -> ObjId {
        /// Entries kept in reserve so the script can still finish its current step
        /// after the table refused to grow.
        const SLACK: usize = 4096;
        if self.prof.on {
            self.prof.objs += 1;
        }
        self.alloc_since_gc += 1;
        self.live_objs += 1;
        // a long script that would soon fill the table with garbage: collect at its next
        // safe point when the host allows it (`call_collecting` ...)
        if self.collecting != 0 && !self.gc_wanted && ((self.alloc_since_gc & 2047 == 0 && self.alloc_since_gc >= self.in_task_gc_threshold()) || (self.gc_stress != 0 && self.alloc_since_gc % self.gc_stress == 0)) {
            self.gc_wanted = true;
            self.check_at = 0;
        }
        // The object table must never take the kernel down. It is chunked (no big
        // realloc), grows a chunk SLACK entries ahead, only with the host's consent, and
        // a refusal stops the script. While it stays full (grow_failed, until a GC frees
        // slots), every new task is stopped at its first allocation - before this, a
        // refusal was remembered and the next task ran unguarded into a panic.
        let (len, cap) = (self.objs.len(), self.objs.capacity());
        let near = self.free.is_empty() && len + SLACK >= cap;
        if (near && !self.grow_failed) || self.alloc_since_gc & 2047 == 0 {
            let need = if near { crate::objtable::CHUNK_BYTES } else { 0 };
            let refused = (near && len >= self.max_objs as usize) || self.mem_low.map(|f| f(need)).unwrap_or(false);
            let ok = !refused && (!near || self.objs.try_grow());
            if !ok {
                self.stop_oom();
                if near {
                    self.grow_failed = true;
                }
            }
        } else if near {
            self.stop_oom();
        }
        if let Some(i) = self.free.pop() {
            self.objs[i as usize] = Some(o);
            ObjId(i)
        } else {
            match self.objs.push(Some(o)) {
                Ok(i) => ObjId(i),
                Err(_) => panic!("JS object table: out of memory at {} objects", len),
            }
        }
    }

    /// Stops the running script at its next step with "Out of memory".
    fn stop_oom(&mut self) {
        self.oom = true;
        self.budget = self.steps + 1;
        self.check_at = 0;
    }

    #[inline]
    pub fn obj(&self, id: ObjId) -> &Obj {
        self.objs[id.0 as usize].as_ref().expect("dangling object")
    }

    #[inline]
    pub fn obj_mut(&mut self, id: ObjId) -> &mut Obj {
        self.objs[id.0 as usize].as_mut().expect("dangling object")
    }

    pub fn alloc_env(&mut self, slots: Vec<Value>, parent: Option<u32>) -> u32 {
        if self.prof.on {
            self.prof.envs += 1;
        }
        let e = Env { slots, parent, mark: false };
        if let Some(i) = self.env_free.pop() {
            self.envs[i as usize] = Some(e);
            i
        } else {
            self.envs.push(Some(e));
            self.envs.len() as u32 - 1
        }
    }

    #[inline]
    pub fn env(&self, id: u32) -> &Env {
        self.envs[id as usize].as_ref().expect("dangling env")
    }

    #[inline]
    pub fn env_mut(&mut self, id: u32) -> &mut Env {
        self.envs[id as usize].as_mut().expect("dangling env")
    }

    pub fn new_object_with_proto(&mut self, proto: Option<ObjId>) -> ObjId {
        self.alloc(Obj::new(ObjKind::Ordinary, proto))
    }

    pub fn new_object(&mut self) -> ObjId {
        let p = ObjId(self.intr.object_proto);
        self.alloc(Obj::new(ObjKind::Ordinary, Some(p)))
    }

    /// `new_object` with room for `n` properties (an object literal; R4.2c): no regrowth
    /// 1 -> 2 -> 4 -> 8 ... while it is filled.
    pub fn new_object_room(&mut self, n: usize) -> ObjId {
        let p = ObjId(self.intr.object_proto);
        self.alloc(Obj::with_room(ObjKind::Ordinary, Some(p), n))
    }

    pub fn new_array(&mut self, v: Vec<Value>) -> ObjId {
        let p = ObjId(self.intr.array_proto);
        self.alloc(Obj::new(ObjKind::Array(v), Some(p)))
    }

    pub fn intern(&mut self, s: &str) -> Atom {
        self.atoms.intern(s)
    }

    pub fn atom_str(&self, a: Atom) -> JsStr {
        self.atoms.get(a).clone()
    }

    pub fn new_symbol(&mut self, desc: Option<JsStr>, private: bool) -> SymId {
        self.symbols.push(SymData { desc, private, registered: false });
        SymId(self.symbols.len() as u32 - 1)
    }

    pub fn host_ref<T: 'static>(&self) -> Option<&T> {
        self.host.as_ref().and_then(|h| h.downcast_ref::<T>())
    }

    pub fn host_mut<T: 'static>(&mut self) -> Option<&mut T> {
        self.host.as_mut().and_then(|h| h.downcast_mut::<T>())
    }

    pub fn random(&mut self) -> f64 {
        // xorshift64*
        let mut x = self.rng_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        let r = x.wrapping_mul(0x2545_f491_4f6c_dd1d);
        (r >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn now(&self) -> f64 {
        match self.now_ms {
            Some(f) => f(),
            None => 0.0,
        }
    }

    // ------------------------------------------------------------------ errors

    pub fn make_error(&mut self, proto: u32, msg: &str) -> Value {
        let o = self.alloc(Obj::new(ObjKind::Error(None), Some(ObjId(proto))));
        self.obj_mut(o).props.insert(PropKey::Atom(a::MESSAGE), Prop::data(Value::str(msg), HIDDEN));
        let name = match self.get(o, PropKey::Atom(a::NAME)) {
            Ok(Value::String(s)) => s,
            _ => JsStr::new("Error"),
        };
        self.pend_stack(o, format!("{}: {}", name, msg));
        Value::Object(o)
    }

    pub fn stack_trace(&mut self, head: &str) -> String {
        let snap = self.capture_stack(String::from(head));
        self.stack_text(&snap)
    }

    pub fn capture_stack(&self, head: String) -> Box<StackSnap> {
        let mut frames = Vec::with_capacity(self.frames.len().min(STACK_FRAMES));
        for f in self.frames.iter().rev().take(STACK_FRAMES) {
            frames.push((f.code.clone(), f.pc.saturating_sub(1) as u32));
        }
        Box::new(StackSnap { head, frames, text: None })
    }

    pub fn pend_stack(&mut self, o: ObjId, head: String) {
        let key = PropKey::Atom(a::STACK);
        let (g, s) = (self.intr.error_stack_get, self.intr.error_stack_set);
        if g == 0 || !matches!(self.obj(o).kind, ObjKind::Error(_)) {
            let text = self.stack_trace(&head);
            self.obj_mut(o).props.insert(key, Prop::data(Value::string(text), HIDDEN));
            return;
        }
        let snap = self.capture_stack(head);
        let obj = self.obj_mut(o);
        obj.kind = ObjKind::Error(Some(snap));
        obj.props.insert(key, Prop::accessor(Some(ObjId(g)), Some(ObjId(s)), CONFIGURABLE));
    }

    pub fn settle_stack(&mut self, o: ObjId) -> Value {
        let snap = match &mut self.obj_mut(o).kind {
            ObjKind::Error(slot) => slot.take(),
            _ => None,
        };
        let Some(mut snap) = snap else { return Value::Undefined };
        let text = match snap.text.take() {
            Some(t) => t,
            None => JsStr::from_string(self.stack_text(&snap)),
        };
        let key = PropKey::Atom(a::STACK);
        let getter = Some(ObjId(self.intr.error_stack_get));
        let obj = self.obj_mut(o);
        let own = match obj.props.get(&key) {
            Some(PropRef { val: PropVal::Accessor(acc), flags }) if acc.getter() == getter => Some(flags),
            _ => None,
        };
        match own {
            Some(flags) if flags & CONFIGURABLE != 0 => {
                obj.props.insert(key, Prop::data(Value::String(text.clone()), HIDDEN));
            }
            Some(_) => {
                snap.head = String::new();
                snap.frames = Vec::new();
                snap.text = Some(text.clone());
                obj.kind = ObjKind::Error(Some(snap));
            }
            None => {}
        }
        Value::String(text)
    }

    fn line_table(&mut self, src: &Arc<str>) -> &[u32] {
        let key = Arc::as_ptr(src) as *const u8 as usize;
        &self.line_tables.entry(key).or_insert_with(|| (src.clone(), crate::bytecode::line_starts(src))).1
    }

    pub fn stack_text(&mut self, snap: &StackSnap) -> String {
        let mut s = String::from(snap.head.as_str());
        for (code, pc) in &snap.frames {
            let (mut line, mut off) = code.pos_at(*pc as usize);
            let name = if code.name.is_empty() { "<anonymous>" } else { code.name.as_str() };
            match &code.source {
                Some(src) => {
                    let starts = self.line_table(src);
                    if line == 0 {
                        // no statement marker before this op (e.g. an expression-bodied function):
                        // point at the function itself instead of the useless "0:1"
                        let st = (code.src_range.0 as usize).min(src.len());
                        if src.is_char_boundary(st) {
                            off = st as u32;
                            line = crate::bytecode::line_col(starts, off).0;
                        }
                    }
                    let col = crate::bytecode::line_col(starts, (off as usize).min(src.len()) as u32).1;
                    s.push_str(&format!("\n    at {} ({}:{}:{})", name, code.file, line, col));
                }
                None => s.push_str(&format!("\n    at {} ({}:{} @{})", name, code.file, line, off)),
            }
        }
        s
    }

    pub fn type_error(&mut self, msg: &str) -> Value {
        let p = self.intr.type_error_proto;
        self.make_error(p, msg)
    }

    pub fn range_error(&mut self, msg: &str) -> Value {
        let p = self.intr.range_error_proto;
        self.make_error(p, msg)
    }

    pub fn reference_error(&mut self, msg: &str) -> Value {
        let p = self.intr.reference_error_proto;
        self.make_error(p, msg)
    }

    pub fn syntax_error(&mut self, msg: &str) -> Value {
        let p = self.intr.syntax_error_proto;
        self.make_error(p, msg)
    }

    pub fn throw_type<T>(&mut self, msg: &str) -> JsResult<T> {
        Err(self.type_error(msg))
    }

    pub fn throw_range<T>(&mut self, msg: &str) -> JsResult<T> {
        Err(self.range_error(msg))
    }

    // ------------------------------------------------------------------ functions

    pub fn new_native(&mut self, name: &str, len: u32, f: NativeFn, data: u32, ctor: bool) -> ObjId {
        let p = ObjId(self.intr.function_proto);
        let o = self.alloc(Obj::new(ObjKind::Function(Func::Native { f, data, ctor }), Some(p)));
        let obj = self.obj_mut(o);
        obj.props.insert(PropKey::Atom(a::LENGTH), Prop::data(Value::Number(len as f64), CONFIGURABLE));
        obj.props.insert(PropKey::Atom(a::NAME), Prop::data(Value::str(name), CONFIGURABLE));
        o
    }

    pub fn make_closure(&mut self, code: Arc<FuncCode>, env: Option<u32>, home: Option<ObjId>) -> ObjId {
        let proto = match (code.kind, code.is_async, code.is_generator) {
            (_, true, true) => self.intr.async_generator_function_proto,
            (_, false, true) => self.intr.generator_function_proto,
            (_, true, false) => self.intr.async_function_proto,
            _ => self.intr.function_proto,
        };
        let is_ctor_kind = matches!(code.kind, CodeKind::ClassConstructor | CodeKind::DerivedConstructor);
        let name = code.name.clone();
        let nparams = code.nparams;
        let needs_proto = (matches!(code.kind, CodeKind::Normal) && !code.is_async) || code.is_generator;
        let is_gen = code.is_generator;
        let is_async_gen = code.is_async && code.is_generator;
        let clo = Closure {
            code,
            env,
            home,
            class_ctor: is_ctor_kind,
            derived: false,
            fields: Vec::new(),
            captured_new_target: Value::Undefined,
            ctor_props: 0,
        };
        let o = self.alloc(Obj::new(ObjKind::Function(Func::Closure(Box::new(clo))), Some(ObjId(proto))));
        {
            let obj = self.obj_mut(o);
            obj.props.insert(PropKey::Atom(a::LENGTH), Prop::data(Value::Number(nparams as f64), CONFIGURABLE));
            obj.props.insert(PropKey::Atom(a::NAME), Prop::data(Value::String(name), CONFIGURABLE));
        }
        if needs_proto {
            // eager prototype object (generators get an instance prototype)
            let pp = if is_async_gen {
                ObjId(self.intr.async_generator_proto)
            } else if is_gen {
                ObjId(self.intr.generator_proto)
            } else {
                ObjId(self.intr.object_proto)
            };
            let po = self.alloc(Obj::new(ObjKind::Ordinary, Some(pp)));
            if !is_gen {
                self.obj_mut(po).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(o), HIDDEN));
            }
            self.obj_mut(o).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(po), WRITABLE));
        }
        o
    }

    pub fn is_callable(&self, v: &Value) -> bool {
        match v {
            Value::Object(o) => self.obj(*o).is_callable(),
            _ => false,
        }
    }

    pub fn is_constructor(&self, v: &Value) -> bool {
        match v {
            Value::Object(o) => match &self.obj(*o).kind {
                ObjKind::Function(Func::Closure(c)) => {
                    matches!(c.code.kind, CodeKind::Normal | CodeKind::ClassConstructor | CodeKind::DerivedConstructor) && !c.code.is_async && !c.code.is_generator
                }
                ObjKind::Function(Func::Native { ctor, .. }) => *ctor,
                ObjKind::Function(Func::Bound(b)) => self.is_constructor(&Value::Object(b.target)),
                ObjKind::Proxy { target, .. } => self.is_constructor(&Value::Object(*target)),
                _ => false,
            },
            _ => false,
        }
    }

    /// Calls a function value (from native code or the host).
    pub fn call(&mut self, f: &Value, this: Value, args: &[Value]) -> JsResult<Value> {
        let from_code = core::mem::replace(&mut self.call_from_code, false);
        let Value::Object(fo) = f else {
            return self.throw_type(&format!("{} is not a function", self.debug_value(f)));
        };
        let fo = *fo;
        if self.call_depth > MAX_CALL_DEPTH {
            return self.throw_range("Maximum call stack size exceeded");
        }
        let kind = match &self.obj(fo).kind {
            ObjKind::Function(Func::Native { f, data, .. }) => Some((*f, *data)),
            ObjKind::Function(_) => None,
            ObjKind::Proxy { .. } if self.obj(fo).is_callable() => {
                // (its trap's run is not the clean run of a host call: the proxy code holds
                // objects on the Rust stack)
                self.next_run_clean = false;
                return self.proxy_call(fo, this, args);
            }
            _ => {
                return self.throw_type(&format!("{} is not a function", self.debug_value(f)));
            }
        };
        if let Some((nf, data)) = kind {
            // what a native calls back is never a clean run (it holds objects on the Rust stack)
            self.next_run_clean = false;
            let t0 = if self.prof.on && self.native_depth == 0 { self.prof.now() } else { 0 };
            self.native_depth += 1;
            self.call_depth += 1;
            let outer_from_code = core::mem::replace(&mut self.native_from_code, from_code);
            self.native_stack.push(fo);
            let info = CallInfo { this, new_target: Value::Undefined, callee: fo, data };
            let r = nf(self, &info, args);
            self.native_stack.pop();
            self.native_from_code = outer_from_code;
            self.native_depth -= 1;
            self.call_depth -= 1;
            if t0 != 0 {
                self.prof_native(fo, t0);
            }
            return r;
        }
        let (bound, clo) = match &self.obj(fo).kind {
            ObjKind::Function(Func::Bound(b)) => (Some((b.target, b.this.clone(), b.args.clone())), None),
            ObjKind::Function(Func::Closure(c)) => (None, Some((c.code.clone(), c.env, c.home, arrow_target(c), c.class_ctor))),
            _ => unreachable!(),
        };
        if let Some((t, bthis, mut bargs)) = bound {
            bargs.extend_from_slice(args);
            return self.call(&Value::Object(t), bthis, &bargs);
        }
        let (code, env, home, arrow_nt, class_ctor) = clo.unwrap();
        let code = self.ready_code(fo, code)?;
        if class_ctor {
            return self.throw_type(&format!("Class constructor {} cannot be invoked without 'new'", code.name));
        }
        if code.intrinsic != 0 {
            if let Some(v) = self.run_intrinsic(code.intrinsic, args) {
                return Ok(v);
            }
        }
        let at = self.stack.len();
        self.stack.extend_from_slice(args);
        self.enter_frame(fo, code, env, home, arrow_nt, this, args.len(), at, Value::Undefined, FrameKind::Normal);
        self.run_entered(fo)
    }

    /// Runs the closure frame just entered (the top one): generators and async functions
    /// leave the stack and get their special treatment.
    fn run_entered(&mut self, fo: ObjId) -> JsResult<Value> {
        let (is_generator, is_async) = {
            let c = &self.frames.last().unwrap().code;
            (c.is_generator, c.is_async)
        };
        if is_generator || is_async {
            let mut frame = self.stash_top();
            frame.kind = FrameKind::Resumable;
            if is_generator {
                return Ok(self.make_generator(fo, frame, is_async));
            }
            return self.start_async(frame);
        }
        let base = self.frames.len() - 1;
        self.call_depth += 1;
        let r = self.run(base);
        self.call_depth -= 1;
        match r {
            Ok(Exit::Return(v)) => Ok(v),
            Ok(_) => self.throw_type("unexpected suspension"),
            Err(e) => Err(e),
        }
    }

    // ------------------------------------------------------------------ lazy compile

    /// The code to run for a closure: a lazy stub is compiled on its first call.
    #[inline]
    fn ready_code(&mut self, fo: ObjId, code: Arc<FuncCode>) -> JsResult<Arc<FuncCode>> {
        if code.lazy.is_none() {
            return Ok(code);
        }
        self.lazy_resolve(fo, code)
    }

    #[inline(never)]
    fn lazy_resolve(&mut self, fo: ObjId, stub: Arc<FuncCode>) -> JsResult<Arc<FuncCode>> {
        let compiled = match self.lazy_lookup(&stub) {
            Some(c) => c,
            None => self.lazy_compile(&stub)?,
        };
        // later calls of this closure skip the lookup
        if let ObjKind::Function(Func::Closure(c)) = &mut self.obj_mut(fo).kind {
            if Arc::ptr_eq(&c.code, &stub) {
                c.code = compiled.clone();
            }
        }
        Ok(compiled)
    }

    /// Code this VM already compiled for a stub.
    fn lazy_lookup(&self, stub: &Arc<FuncCode>) -> Option<Arc<FuncCode>> {
        let l = stub.lazy.as_ref()?;
        if let Some(c) = l.slot.get(self.serial, self.cache_epoch) {
            return Some(c);
        }
        self.lazy_private.get(&(Arc::as_ptr(stub) as usize)).map(|e| e.1.clone())
    }

    fn lazy_compile(&mut self, stub: &Arc<FuncCode>) -> JsResult<Arc<FuncCode>> {
        let Some(l) = stub.lazy.as_ref() else { return Ok(stub.clone()) };
        let Some(src) = stub.source.clone() else {
            return Err(self.syntax_error("lazy function without source"));
        };
        // the host keeps its kernel alive: a function this big needs room for its tree
        let bytes = stub.src_range.1.saturating_sub(stub.src_range.0) as usize;
        if bytes > 64 * 1024 {
            if let Some(low) = self.mem_low {
                if low(bytes.saturating_mul(LAZY_COMPILE_FACTOR)) {
                    self.stop_oom();
                    return Err(self.range_error("Out of memory: no room to compile a function"));
                }
            }
        }
        let c0 = self.prof.clock();
        let t0 = self.prof.now();
        let func = match crate::parser::parse_lazy(&src, &l.skel, &l.names) {
            Ok(f) => f,
            Err(e) => {
                let m = format!("{} ({}:{})", e.msg, stub.file, e.line);
                return Err(self.syntax_error(&m));
            }
        };
        let t1 = self.prof.now();
        let r = crate::compiler::compile_lazy(&func, src.clone(), stub.file.clone(), &mut self.atoms, l.chain.clone(), l.names.clone(), stub.name.as_str());
        drop(func);
        let code = match r {
            Ok(c) => c,
            Err(e) => {
                let m = format!("{} ({}:{})", e.msg, stub.file, e.line);
                return Err(self.syntax_error(&m));
            }
        };
        if self.prof.on {
            let t2 = self.prof.now();
            self.prof.parse_us += t1.saturating_sub(t0);
            self.prof.compile_us += t2.saturating_sub(t1);
            self.prof.lazy_fns += 1;
        }
        crate::prof::add_load_us(self.prof.clock().saturating_sub(c0));
        crate::lazy::LAZY_COMPILED.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        crate::lazy::LAZY_BYTES.fetch_add(stub.src_range.1.saturating_sub(stub.src_range.0), core::sync::atomic::Ordering::Relaxed);
        self.code_atoms = self.atoms.len();
        if l.slot.claim(self.serial, &code) {
            self.lazy_owned.push(stub.clone());
        } else {
            self.lazy_private.insert(Arc::as_ptr(stub) as usize, (stub.clone(), code.clone()));
        }
        Ok(code)
    }

    /// Compiles a stub now (tests / tools): the same code its first call would get.
    pub fn compile_stub(&mut self, stub: &Arc<FuncCode>) -> JsResult<Arc<FuncCode>> {
        if stub.lazy.is_none() {
            return Ok(stub.clone());
        }
        match self.lazy_lookup(stub) {
            Some(c) => Ok(c),
            None => self.lazy_compile(stub),
        }
    }

    /// (stubs whose code this VM owns, private copies) for diagnostics.
    pub fn lazy_counts(&self) -> (usize, usize) {
        (self.lazy_owned.len(), self.lazy_private.len())
    }

    /// Enters a closure frame whose `argc` arguments are the top of the stack: its locals go on
    /// top of them, and the stack is cut back to `ret_at` when it ends.
    #[allow(clippy::too_many_arguments)]
    #[inline(always)]
    fn enter_frame(&mut self, fo: ObjId, code: Arc<FuncCode>, env: Option<u32>, home: Option<ObjId>, arrow_nt: Value, this: Value, argc: usize, ret_at: usize, new_target: Value, kind: FrameKind) {
        let arrow = code.kind == CodeKind::Arrow;
        let this = if arrow {
            Value::Undefined
        } else if code.strict {
            this
        } else {
            match this {
                Value::Undefined | Value::Null => Value::Object(self.global),
                Value::Object(_) => this,
                other => self.to_object(&other).map(Value::Object).unwrap_or(Value::Undefined),
            }
        };
        let base = self.stack.len();
        // the locals start as undefined (`resize` / `extend` go through a call each time)
        let nl = code.nlocals as usize;
        self.stack.reserve(nl);
        for _ in 0..nl {
            self.stack.push(Value::Undefined);
        }
        let new_target = if arrow { arrow_nt } else { new_target };
        let (args_at, argc, base, ret_at) = ((base - argc) as u32, argc as u32, base as u32, ret_at as u32);
        self.frames.push(Frame { code, pc: 0, args_at, argc, base, ret_at, env, this, callee: Some(fo), new_target, home, handlers: Vec::new(), kind, saved: Vec::new() });
    }

    /// Ends the top frame: its slots (and what its call step left under them) leave the stack.
    #[inline]
    fn pop_frame(&mut self) {
        let n = self.frames.len();
        if n == 0 {
            return;
        }
        // dropped in place: `pop` would move the whole frame out first
        let ret_at = self.frames[n - 1].ret_at as usize;
        self.frames.truncate(n - 1);
        self.stack.truncate(ret_at);
    }

    /// Ends every frame above `base` (an error nothing caught, a stopped script).
    fn drop_frames_to(&mut self, base: usize) {
        while self.frames.len() > base {
            self.pop_frame();
        }
    }

    /// Takes the top frame off the stack (a generator / async function that suspends or has
    /// not started): its slots move into `saved`, its positions become relative to them.
    fn stash_top(&mut self) -> Frame {
        let mut f = self.frames.pop().unwrap();
        f.saved = self.stack.split_off(f.args_at as usize);
        self.stack.truncate(f.ret_at as usize);
        f.base -= f.args_at;
        f.args_at = 0;
        f.ret_at = 0;
        f
    }

    /// Puts a frame taken off the stack back on top of it as the running frame.
    fn unstash(&mut self, mut f: Frame) {
        let at = self.stack.len() as u32;
        let saved = core::mem::take(&mut f.saved);
        self.stack.extend(saved);
        f.args_at += at;
        f.base += at;
        f.ret_at = at;
        self.frames.push(f);
    }

    /// The `i`th argument of the running frame (host diagnostics).
    pub fn top_arg(&self, i: usize) -> Option<&Value> {
        let f = self.frames.last()?;
        if i < f.argc as usize {
            self.stack.get(f.args_at as usize + i)
        } else {
            None
        }
    }

    #[inline]
    fn recycle_args(&mut self, mut args: Vec<Value>) {
        if self.args_pool.len() < POOL_MAX && args.capacity() <= POOL_ARGS_KEEP {
            args.clear();
            self.args_pool.push(args);
        }
    }

    /// `new f(...args)` with an explicit new.target.
    pub fn construct(&mut self, f: &Value, args: &[Value], new_target: &Value) -> JsResult<Value> {
        let from_code = core::mem::replace(&mut self.call_from_code, false);
        let Value::Object(fo) = f else {
            return self.throw_type(&format!("{} is not a constructor", self.debug_value(f)));
        };
        let fo = *fo;
        if !self.is_constructor(f) {
            return self.throw_type(&format!("{} is not a constructor", self.debug_value(f)));
        }
        if self.call_depth > MAX_CALL_DEPTH {
            return self.throw_range("Maximum call stack size exceeded");
        }
        enum K {
            Native(NativeFn, u32),
            Bound(ObjId, Vec<Value>),
            Clo(Arc<FuncCode>, Option<u32>, Option<ObjId>, bool, u8),
            Proxy,
        }
        let k = match &self.obj(fo).kind {
            ObjKind::Function(Func::Native { f, data, .. }) => K::Native(*f, *data),
            ObjKind::Function(Func::Bound(b)) => K::Bound(b.target, b.args.clone()),
            ObjKind::Function(Func::Closure(c)) => K::Clo(c.code.clone(), c.env, c.home, !c.fields.is_empty(), c.ctor_props),
            ObjKind::Proxy { .. } => K::Proxy,
            _ => return self.throw_type("not a constructor"),
        };
        self.next_run_clean = false;
        match k {
            K::Native(nf, data) => {
                let t0 = if self.prof.on && self.native_depth == 0 { self.prof.now() } else { 0 };
                self.native_depth += 1;
                self.call_depth += 1;
                let info = CallInfo { this: Value::Undefined, new_target: new_target.clone(), callee: fo, data };
                let outer_from_code = core::mem::replace(&mut self.native_from_code, from_code);
                self.native_stack.push(fo);
                let r = nf(self, &info, args);
                self.native_stack.pop();
                self.native_from_code = outer_from_code;
                self.native_depth -= 1;
                self.call_depth -= 1;
                if t0 != 0 {
                    self.prof_native(fo, t0);
                }
                r
            }
            K::Bound(t, mut bargs) => {
                bargs.extend_from_slice(args);
                let nt = if let Value::Object(n) = new_target {
                    if *n == fo {
                        Value::Object(t)
                    } else {
                        new_target.clone()
                    }
                } else {
                    Value::Object(t)
                };
                self.construct(&Value::Object(t), &bargs, &nt)
            }
            K::Proxy => self.proxy_construct(fo, args, new_target),
            K::Clo(code, env, home, has_fields, room) => {
                let code = self.ready_code(fo, code)?;
                let derived = code.kind == CodeKind::DerivedConstructor;
                let this = if derived {
                    Value::Empty
                } else {
                    let proto = self.proto_from_ctor(new_target, self.intr.object_proto)?;
                    // room for as many properties as this constructor's last object got (R4.2c)
                    let o = self.alloc(Obj::with_room(ObjKind::Ordinary, Some(proto), room as usize));
                    // class fields
                    if has_fields {
                        self.init_fields(fo, o)?;
                    }
                    Value::Object(o)
                };
                let made = this.as_object();
                let at = self.stack.len();
                self.stack.extend_from_slice(args);
                let base = self.frames.len();
                self.enter_frame(fo, code, env, home, Value::Undefined, this, args.len(), at, new_target.clone(), FrameKind::Construct);
                self.call_depth += 1;
                let r = self.run(base);
                self.call_depth -= 1;
                if let Some(o) = made {
                    self.learn_ctor_room(fo, o);
                }
                match r {
                    Ok(Exit::Return(v)) => Ok(v),
                    Ok(_) => self.throw_type("unexpected suspension"),
                    Err(e) => Err(e),
                }
            }
        }
    }

    /// R4.2c: remembers on the constructor how many properties its object got, so the next
    /// one is made with that room (at most 32: an object that grows later grows as before).
    fn learn_ctor_room(&mut self, f: ObjId, o: ObjId) {
        let n = match self.objs[o.0 as usize].as_ref() {
            Some(obj) => obj.props.len().min(32) as u8,
            None => return,
        };
        if let Some(obj) = self.objs[f.0 as usize].as_mut() {
            if let ObjKind::Function(Func::Closure(c)) = &mut obj.kind {
                c.ctor_props = n;
            }
        }
    }

    /// Prototype for an object created by constructor `nt` (falls back to an intrinsic).
    pub fn proto_from_ctor(&mut self, nt: &Value, fallback: u32) -> JsResult<ObjId> {
        if let Value::Object(n) = nt {
            let p = self.get(*n, PropKey::Atom(a::PROTOTYPE))?;
            if let Value::Object(p) = p {
                return Ok(p);
            }
        }
        Ok(ObjId(fallback))
    }

    /// Runs the instance field initializers of class constructor `ctor` on `obj`.
    pub fn init_fields(&mut self, ctor: ObjId, obj: ObjId) -> JsResult<()> {
        let fields = match &self.obj(ctor).kind {
            ObjKind::Function(Func::Closure(c)) => c.fields.clone(),
            _ => return Ok(()),
        };
        for (key, f) in fields {
            let v = match f {
                Some(f) => self.call(&Value::Object(f), Value::Object(obj), &[])?,
                None => Value::Undefined,
            };
            let k = self.to_property_key(&key)?;
            self.define_data(obj, k, v, DEFAULT_FLAGS);
        }
        Ok(())
    }

    // ------------------------------------------------------------------ generators

    fn make_generator(&mut self, fo: ObjId, frame: Frame, is_async: bool) -> Value {
        let fallback = if is_async { self.intr.async_generator_proto } else { self.intr.generator_proto };
        let proto = match self.get(fo, PropKey::Atom(a::PROTOTYPE)) {
            Ok(Value::Object(p)) => p,
            _ => ObjId(fallback),
        };
        let g = GenData { state: GenState::SuspendedStart, frame: Some(Box::new(frame)), promise: None, is_async, queue: Vec::new() };
        Value::Object(self.alloc(Obj::new(ObjKind::Generator(Box::new(g)), Some(proto))))
    }

    /// Resumes a suspended frame. `mode`: 0 next(value), 1 throw(value).
    pub fn resume_frame(&mut self, frame: Box<Frame>, value: Value, mode: u8, first: bool) -> JsResult<Exit> {
        let base = self.frames.len();
        self.unstash(*frame);
        if !first && mode == 0 {
            self.stack.push(value.clone());
        }
        self.call_depth += 1;
        if mode == 1 {
            // throw into the frame
            if !self.find_handler_in_top(value.clone()) {
                self.pop_frame();
                self.call_depth -= 1;
                return Err(value);
            }
        }
        let r = self.run(base);
        self.call_depth -= 1;
        r
    }

    /// Looks for a handler in the top frame only; sets it up and returns true.
    fn find_handler_in_top(&mut self, exc: Value) -> bool {
        let f = self.frames.last_mut().unwrap();
        if let Some(h) = f.handlers.pop() {
            let at = f.base as usize + h.sp as usize;
            f.pc = h.pc as usize;
            f.env = h.env;
            self.stack.truncate(at);
            self.stack.push(exc);
            true
        } else {
            false
        }
    }

    pub fn generator_resume(&mut self, gen: ObjId, value: Value, mode: u8) -> JsResult<Value> {
        let (state, frame) = match &mut self.obj_mut(gen).kind {
            ObjKind::Generator(g) => {
                let st = g.state;
                if st == GenState::Running {
                    (st, None)
                } else {
                    (st, g.frame.take())
                }
            }
            _ => return self.throw_type("not a generator"),
        };
        if state == GenState::Running {
            return self.throw_type("Generator is already running");
        }
        let done_result = |vm: &mut Vm, v: Value| -> Value { Value::Object(vm.iter_result(v, true)) };
        if state == GenState::Done || frame.is_none() {
            return match mode {
                1 => Err(value),
                2 => Ok(done_result(self, value)),
                _ => Ok(done_result(self, Value::Undefined)),
            };
        }
        let frame = frame.unwrap();
        if state == GenState::SuspendedStart && mode != 0 {
            self.set_gen_state(gen, GenState::Done);
            return if mode == 1 { Err(value) } else { Ok(done_result(self, value)) };
        }
        if mode == 2 {
            // return(): simplified (finally blocks are not run)
            self.set_gen_state(gen, GenState::Done);
            return Ok(done_result(self, value));
        }
        self.set_gen_state(gen, GenState::Running);
        // the body runs like the code that called next(): collected at its safe points when
        // that code is (the `next` native is a safe one: it holds only `gen`, pinned here)
        let mark = self.pins.len();
        self.pins.push(Value::Object(gen));
        let safe = self.native_from_code && self.native_depth > self.safe_natives;
        if safe {
            self.safe_natives += 1;
        }
        self.next_run_clean = safe && self.nested_clean();
        let r = self.resume_frame(frame, value, mode, state == GenState::SuspendedStart);
        self.next_run_clean = false;
        if safe {
            self.safe_natives -= 1;
        }
        self.unpin_to(mark);
        match r {
            Ok(Exit::Yield(v, f)) => {
                if let ObjKind::Generator(g) = &mut self.obj_mut(gen).kind {
                    g.frame = Some(f);
                    g.state = GenState::SuspendedYield;
                }
                Ok(Value::Object(self.iter_result(v, false)))
            }
            Ok(Exit::Return(v)) => {
                self.set_gen_state(gen, GenState::Done);
                Ok(done_result(self, v))
            }
            Ok(Exit::Await(_, _)) => {
                self.set_gen_state(gen, GenState::Done);
                self.throw_type("await in a generator")
            }
            Err(e) => {
                self.set_gen_state(gen, GenState::Done);
                Err(e)
            }
        }
    }

    fn set_gen_state(&mut self, gen: ObjId, s: GenState) {
        if let ObjKind::Generator(g) = &mut self.obj_mut(gen).kind {
            g.state = s;
        }
    }

    pub fn iter_result(&mut self, v: Value, done: bool) -> ObjId {
        let o = self.new_object();
        let ob = self.obj_mut(o);
        ob.props.insert(PropKey::Atom(a::VALUE), Prop::data(v, DEFAULT_FLAGS));
        ob.props.insert(PropKey::Atom(a::DONE), Prop::data(Value::Bool(done), DEFAULT_FLAGS));
        o
    }

    // ------------------------------------------------------------------ async functions

    fn start_async(&mut self, frame: Frame) -> JsResult<Value> {
        let promise = self.new_promise();
        let holder = GenData { state: GenState::Running, frame: None, promise: Some(promise), is_async: true, queue: Vec::new() };
        let h = self.alloc(Obj::new(ObjKind::Generator(Box::new(holder)), None));
        // the running frame does not hold them: pinned while a collection may come
        let mark = self.pins.len();
        self.pins.push(Value::Object(promise));
        self.pins.push(Value::Object(h));
        // (a collecting host call set `next_run_clean`; from script code the part is clean
        // when the code that called it is)
        if !self.next_run_clean {
            self.next_run_clean = self.nested_clean();
        }
        let r = self.resume_frame(Box::new(frame), Value::Undefined, 0, true);
        self.async_step(h, r);
        self.unpin_to(mark);
        Ok(Value::Object(promise))
    }

    /// Handles the result of running an async function frame until its next suspension.
    pub fn async_step(&mut self, holder: ObjId, r: JsResult<Exit>) {
        let promise = match &self.obj(holder).kind {
            ObjKind::Generator(g) => g.promise.unwrap(),
            _ => return,
        };
        match r {
            Ok(Exit::Return(v)) => {
                let _ = self.resolve_promise(promise, v);
            }
            Err(e) => {
                self.reject_promise(promise, e);
            }
            Ok(Exit::Await(v, f)) | Ok(Exit::Yield(v, f)) => {
                if let ObjKind::Generator(g) = &mut self.obj_mut(holder).kind {
                    g.frame = Some(f);
                }
                // await v: subscribe the continuation
                let p = match self.promise_resolve_value(v) {
                    Ok(p) => p,
                    Err(e) => {
                        // resume with the error (the holder pinned while the frame runs)
                        let mark = self.pins.len();
                        self.pins.push(Value::Object(holder));
                        let r = self.take_holder_frame(holder).map(|f| self.resume_frame(f, e.clone(), 1, false));
                        if let Some(r) = r {
                            self.async_step(holder, r);
                        }
                        self.unpin_to(mark);
                        return;
                    }
                };
                self.add_reaction(p, Reaction { on_ok: Value::Undefined, on_err: Value::Undefined, target: Value::Undefined, resume: Some(holder) });
            }
        }
    }

    pub fn take_holder_frame(&mut self, holder: ObjId) -> Option<Box<Frame>> {
        match &mut self.obj_mut(holder).kind {
            ObjKind::Generator(g) => g.frame.take(),
            _ => None,
        }
    }

    // ------------------------------------------------------------------ jobs

    pub fn enqueue(&mut self, j: Job) {
        self.jobs.push_back(j);
    }

    /// Runs all pending microtasks.
    pub fn run_jobs(&mut self) {
        let mut n = 0u32;
        while let Some(j) = self.jobs.pop_front() {
            n += 1;
            if n > 1_000_000 || self.terminated {
                self.jobs.clear();
                break;
            }
            // the job left the queue: what it still needs after its call (the promise it
            // settles, the async function it resumes) is pinned while a collection may come
            let mark = self.pins.len();
            if self.collect_jobs {
                match &j {
                    Job::Reaction { reaction, arg, .. } => {
                        let (a, b, c) = (reaction.on_ok.clone(), reaction.on_err.clone(), reaction.target.clone());
                        self.pin(&a);
                        self.pin(&b);
                        self.pin(&c);
                        if let Some(h) = reaction.resume {
                            self.pins.push(Value::Object(h));
                        }
                        let a = arg.clone();
                        self.pin(&a);
                    }
                    Job::Thenable { promise, thenable, then } => {
                        self.pins.push(Value::Object(*promise));
                        let (a, b) = (thenable.clone(), then.clone());
                        self.pin(&a);
                        self.pin(&b);
                    }
                    Job::Call(f, args) => {
                        let f = f.clone();
                        self.pin(&f);
                        for a in args.clone() {
                            self.pin(&a);
                        }
                    }
                }
            }
            let r = match j {
                Job::Reaction { reaction, arg, ok } => self.run_reaction(reaction, arg, ok),
                Job::Thenable { promise, thenable, then } => self.run_thenable_job(promise, thenable, then),
                Job::Call(f, args) => {
                    self.next_run_clean = self.collect_jobs;
                    let r = self.call(&f, Value::Undefined, &args).map(|_| ());
                    self.next_run_clean = false;
                    r
                }
            };
            self.unpin_to(mark);
            if let Err(e) = r {
                let msg = self.error_to_string(&e);
                self.report_error(&msg);
            }
        }
    }

    pub fn report_error(&mut self, msg: &str) {
        if let Some(c) = self.console {
            c(self, 3, msg);
        }
        if self.errors.len() < 200 {
            self.errors.push(String::from(msg));
        }
    }

    /// "Uncaught TypeError: x is not a function\n  at ..." for reporting.
    pub fn error_to_string(&mut self, e: &Value) -> String {
        if let Value::Object(o) = e {
            if let Ok(Value::String(s)) = self.get(*o, PropKey::Atom(a::STACK)) {
                if !s.is_empty() {
                    return format!("Uncaught {}", s);
                }
            }
            let name = self.get(*o, PropKey::Atom(a::NAME)).ok().map(|v| self.to_string_lossy(&v)).unwrap_or_default();
            let msg = self.get(*o, PropKey::Atom(a::MESSAGE)).ok().map(|v| self.to_string_lossy(&v)).unwrap_or_default();
            if !name.is_empty() || !msg.is_empty() {
                return format!("Uncaught {}: {}", name, msg);
            }
        }
        format!("Uncaught {}", self.to_string_lossy(e))
    }

    // ------------------------------------------------------------------ interpreter

    #[inline]
    fn top(&mut self) -> &mut Frame {
        self.frames.last_mut().unwrap()
    }

    #[inline]
    fn push(&mut self, v: Value) {
        self.stack.push(v);
    }

    #[inline]
    fn pop(&mut self) -> Value {
        self.stack.pop().unwrap_or(Value::Undefined)
    }

    #[inline]
    fn peek(&self) -> &Value {
        self.stack.last().unwrap()
    }

    fn pop_n(&mut self, n: usize) -> Vec<Value> {
        let mut out = self.args_pool.pop().unwrap_or_default();
        let at = self.stack.len() - n;
        out.extend(self.stack.drain(at..));
        out
    }

    fn env_at(&self, hops: u8) -> u32 {
        let mut e = self.frames.last().unwrap().env.expect("no environment");
        for _ in 0..hops {
            e = self.env(e).parent.expect("env chain too short");
        }
        e
    }

    /// Unwinds to the nearest handler at or above `base`. Ok(()) = handler found.
    fn throw_to_handler(&mut self, exc: Value, base: usize) -> JsResult<()> {
        if let Some(h) = self.throw_hook {
            h(self, &exc);
        }
        if self.terminated {
            self.drop_frames_to(base);
            return Err(exc);
        }
        loop {
            if self.frames.len() <= base {
                return Err(exc);
            }
            let f = self.frames.last_mut().unwrap();
            if let Some(h) = f.handlers.pop() {
                let at = f.base as usize + h.sp as usize;
                f.pc = h.pc as usize;
                f.env = h.env;
                self.stack.truncate(at);
                self.stack.push(exc);
                return Ok(());
            }
            self.pop_frame();
            if self.frames.len() <= base {
                return Err(exc);
            }
        }
    }

    /// Runs the frames above `base` until the one at `base` returns or suspends.
    pub fn run(&mut self, base: usize) -> JsResult<Exit> {
        let clean = core::mem::replace(&mut self.next_run_clean, false);
        let outer = core::mem::replace(&mut self.run_clean, clean);
        self.run_depth += 1;
        let r = self.run_loop(base);
        self.run_depth -= 1;
        self.run_clean = outer;
        r
    }

    #[inline(never)]
    fn run_loop(&mut self, base: usize) -> JsResult<Exit> {
        'outer: loop {
            // the running frame: its code, where it is, where its locals and arguments are
            let (code, mut pc, lb, aa, ac) = {
                let f = self.frames.last().unwrap();
                let code: &FuncCode = unsafe { &*Arc::as_ptr(&f.code) };
                (code, f.pc, f.base as usize, f.args_at as usize, f.argc as usize)
            };
            macro_rules! throw {
                ($e:expr) => {{
                    let e = $e;
                    self.frames.last_mut().unwrap().pc = pc;
                    self.throw_to_handler(e, base)?;
                    continue 'outer;
                }};
            }
            macro_rules! tri {
                ($e:expr) => {
                    match $e {
                        Ok(v) => v,
                        Err(e) => throw!(e),
                    }
                };
            }
            // leaves the running function with `v` (Return, ReturnUndef)
            macro_rules! ret {
                ($v:expr) => {{
                    let mut v = $v;
                    let top = self.frames.last().unwrap();
                    if top.kind == FrameKind::Construct && !v.is_object() {
                        if !v.is_undefined() && code.kind == CodeKind::DerivedConstructor {
                            let f = self.frames.pop().unwrap();
                            let e = self.type_error("Derived constructors may only return object or undefined");
                            self.frames.push(f);
                            throw!(e);
                        }
                        v = top.this.clone();
                        if let Value::Empty = v {
                            let f = self.frames.pop().unwrap();
                            let e = self.reference_error("Must call super constructor in derived class before accessing 'this' or returning from derived constructor");
                            self.frames.push(f);
                            throw!(e);
                        }
                    }
                    self.pop_frame();
                    if self.frames.len() <= base {
                        return Ok(Exit::Return(v));
                    }
                    self.push(v);
                    continue 'outer;
                }};
            }
            loop {
                let op = code.ops[pc];
                pc += 1;
                #[cfg(feature = "opstats")]
                self.prof.opstats.count(code as *const FuncCode as usize, pc - 1, &op);
                self.steps += 1;
                if self.steps >= self.check_at && self.step_check(pc, &op) {
                    self.terminated = true;
                    let why = if self.oom {
                        format!("Out of memory: script stopped ({} objects, {} KB object table, spare used {})", self.live_objs, self.objs.bytes() / 1024, self.objs.spare_used)
                    } else {
                        String::from("Script took too long and was stopped")
                    };
                    let why = why.as_str();
                    if self.stop_trace.is_none() {
                        self.frames.last_mut().unwrap().pc = pc;
                        self.stop_trace = Some(self.stack_trace(why));
                    }
                    let e = self.range_error(why);
                    self.frames.last_mut().unwrap().pc = pc;
                    // the host sees the stop where it happened (a run that is not nested in
                    // another one never passes it to `throw_to_handler`)
                    if let Some(h) = self.throw_hook {
                        h(self, &e);
                    }
                    self.drop_frames_to(base);
                    return Err(e);
                }
                match op {
                    Op::Undef => self.push(Value::Undefined),
                    Op::Null => self.push(Value::Null),
                    Op::True => self.push(Value::Bool(true)),
                    Op::False => self.push(Value::Bool(false)),
                    Op::Empty => self.push(Value::Empty),
                    Op::Num(i) => {
                        let n = match &code.consts[i as usize] {
                            Const::Num(n) => *n,
                            _ => f64::NAN,
                        };
                        self.push(Value::Number(n))
                    }
                    Op::Int(n) => self.push(Value::Number(n as f64)),
                    Op::Str(i) => {
                        let v = match &code.consts[i as usize] {
                            Const::Str(s) => Value::String(s.clone()),
                            Const::BigInt(b) => Value::BigInt(b.clone()),
                            _ => Value::Undefined,
                        };
                        self.push(v);
                    }
                    Op::Pop => {
                        self.stack.pop();
                    }
                    Op::Dup => {
                        let v = self.peek().clone();
                        self.push(v);
                    }
                    Op::Dup2 => {
                        let st = &mut self.stack;
                        let n = st.len();
                        let a = st[n - 2].clone();
                        let b = st[n - 1].clone();
                        st.push(a);
                        st.push(b);
                    }
                    Op::Swap => {
                        let st = &mut self.stack;
                        let n = st.len();
                        st.swap(n - 1, n - 2);
                    }
                    Op::Rot3 => {
                        let st = &mut self.stack;
                        let n = st.len();
                        let a = st.remove(n - 3);
                        st.push(a);
                    }
                    Op::GetLocal(r) => {
                        let st = &mut self.stack;
                        let v = st[lb + r as usize].clone();
                        st.push(v);
                    }
                    Op::GetLocalChecked(r, at) => {
                        let v = self.stack[lb + r as usize].clone();
                        if let Value::Empty = v {
                            let e = self.tdz_error(at);
                            throw!(e);
                        }
                        self.push(v);
                    }
                    Op::SetLocal(r) => {
                        let st = &mut self.stack;
                        let v = st.last().unwrap().clone();
                        st[lb + r as usize] = v;
                    }
                    Op::SetLocalChecked(r, at) => {
                        if let Value::Empty = self.stack[lb + r as usize] {
                            let e = self.tdz_error(at);
                            throw!(e);
                        }
                        let st = &mut self.stack;
                        let v = st.last().unwrap().clone();
                        st[lb + r as usize] = v;
                    }
                    Op::GetEnv(h, s) => {
                        let e = self.env_at(h);
                        let v = self.env(e).slots[s as usize].clone();
                        self.push(v);
                    }
                    Op::GetEnvChecked(h, s, at) => {
                        let e = self.env_at(h);
                        let v = self.env(e).slots[s as usize].clone();
                        if let Value::Empty = v {
                            let e = self.tdz_error(at);
                            throw!(e);
                        }
                        self.push(v);
                    }
                    Op::SetEnv(h, s) => {
                        let e = self.env_at(h);
                        let v = self.peek().clone();
                        self.env_mut(e).slots[s as usize] = v;
                    }
                    Op::SetEnvChecked(h, s, at) => {
                        let e = self.env_at(h);
                        if let Value::Empty = self.env(e).slots[s as usize] {
                            let e = self.tdz_error(at);
                            throw!(e);
                        }
                        let v = self.peek().clone();
                        self.env_mut(e).slots[s as usize] = v;
                    }
                    Op::PushEnv(size, prefix) => {
                        let mut slots = Vec::with_capacity(size as usize);
                        for i in 0..size {
                            slots.push(if i < prefix { Value::Undefined } else { Value::Empty });
                        }
                        let parent = self.top().env;
                        let e = self.alloc_env(slots, parent);
                        self.top().env = Some(e);
                    }
                    Op::PopEnv => {
                        let e = self.top().env.unwrap();
                        let p = self.env(e).parent;
                        self.top().env = p;
                    }
                    Op::CopyEnv => {
                        let e = self.top().env.unwrap();
                        let (slots, parent) = {
                            let en = self.env(e);
                            (en.slots.clone(), en.parent)
                        };
                        let n = self.alloc_env(slots, parent);
                        self.top().env = Some(n);
                    }
                    Op::GetGlobal(at) => {
                        let v = tri!(self.get_global(Atom(at), false));
                        self.push(v);
                    }
                    Op::GetGlobalOrUndef(at) => {
                        let v = tri!(self.get_global(Atom(at), true));
                        self.push(v);
                    }
                    Op::SetGlobal(at) => {
                        let v = self.peek().clone();
                        tri!(self.set_global(Atom(at), v, code.strict));
                    }
                    Op::DeclareGlobalVar(at) => {
                        let g = self.global;
                        let k = PropKey::Atom(Atom(at));
                        if self.obj(g).props.get(&k).is_none() {
                            self.obj_mut(g).props.insert(k, Prop::data(Value::Undefined, WRITABLE | ENUMERABLE));
                        }
                    }
                    Op::DeclareGlobalFunc(at) => {
                        let f = self.pop();
                        let g = self.global;
                        let k = PropKey::Atom(Atom(at));
                        let flags = match self.obj(g).props.get(&k) {
                            Some(p) if !p.configurable() => p.flags,
                            _ => WRITABLE | ENUMERABLE,
                        };
                        self.obj_mut(g).props.insert(k, Prop::data(f, flags));
                    }
                    Op::DeclareGlobalLex(at, c) => {
                        if let Some((v, _)) = self.global_lex.get(&at) {
                            if !matches!(v, Value::Empty) {
                                let name = self.atom_str(Atom(at));
                                let e = self.syntax_error(&format!("Identifier '{}' has already been declared", name));
                                throw!(e);
                            }
                        }
                        self.global_lex.insert(at, (Value::Empty, c));
                    }
                    Op::InitGlobalLex(at) => {
                        let v = self.peek().clone();
                        if let Some(e) = self.global_lex.get_mut(&at) {
                            e.0 = v;
                        } else {
                            self.global_lex.insert(at, (v, false));
                        }
                    }
                    Op::ThrowConstAssign(_) => {
                        let e = self.type_error("Assignment to constant variable.");
                        throw!(e);
                    }
                    Op::GetProp(at) => {
                        let o = self.pop();
                        let v = tri!(self.get_named(&o, Atom(at)));
                        self.push(v);
                    }
                    Op::SetProp(at) => {
                        let v = self.pop();
                        let o = self.pop();
                        tri!(self.set_value_prop(&o, PropKey::Atom(Atom(at)), v.clone(), code.strict));
                        self.push(v);
                    }
                    Op::GetElem => {
                        let k = self.pop();
                        let o = self.pop();
                        let v = tri!(self.get_elem(&o, &k));
                        self.push(v);
                    }
                    Op::SetElem => {
                        let v = self.pop();
                        let k = self.pop();
                        let o = self.pop();
                        tri!(self.set_elem(&o, &k, v.clone(), code.strict));
                        self.push(v);
                    }
                    Op::DeleteProp(at) => {
                        let o = self.pop();
                        let r = tri!(self.delete_value_prop(&o, PropKey::Atom(Atom(at)), code.strict));
                        self.push(Value::Bool(r));
                    }
                    Op::DeleteElem => {
                        let k = self.pop();
                        let o = self.pop();
                        let key = tri!(self.to_property_key(&k));
                        let r = tri!(self.delete_value_prop(&o, key, code.strict));
                        self.push(Value::Bool(r));
                    }
                    Op::DeleteGlobal(at) => {
                        let g = self.global;
                        let r = tri!(self.delete_prop(g, PropKey::Atom(Atom(at))));
                        self.push(Value::Bool(r));
                    }
                    Op::In => {
                        let o = self.pop();
                        let k = self.pop();
                        let Value::Object(oid) = o else {
                            let e = self.type_error("Cannot use 'in' operator to search for a key in a non-object");
                            throw!(e);
                        };
                        let key = tri!(self.to_property_key(&k));
                        let r = tri!(self.has_property(oid, key));
                        self.push(Value::Bool(r));
                    }
                    Op::InstanceOf => {
                        let c = self.pop();
                        let v = self.pop();
                        let r = tri!(self.instance_of(&v, &c));
                        self.push(Value::Bool(r));
                    }
                    Op::HasPrivate => {
                        let o = self.pop();
                        let k = self.pop();
                        let r = match (o, k) {
                            (Value::Object(o), Value::Symbol(s)) => {
                                let mut cur = Some(o);
                                let mut found = false;
                                while let Some(c) = cur {
                                    if self.obj(c).props.contains(&PropKey::Sym(s)) {
                                        found = true;
                                        break;
                                    }
                                    cur = self.obj(c).proto;
                                }
                                found
                            }
                            (Value::Object(_), _) => false,
                            _ => {
                                let e = self.type_error("Cannot use 'in' operator on a non-object");
                                throw!(e);
                            }
                        };
                        self.push(Value::Bool(r));
                    }
                    Op::GetSuper(at) => {
                        let this = self.pop();
                        let v = tri!(self.super_get(&this, PropKey::Atom(Atom(at))));
                        self.push(v);
                    }
                    Op::GetSuperElem => {
                        let k = self.pop();
                        let this = self.pop();
                        let key = tri!(self.to_property_key(&k));
                        let v = tri!(self.super_get(&this, key));
                        self.push(v);
                    }
                    Op::SetSuper(at) => {
                        let v = self.pop();
                        let this = self.pop();
                        tri!(self.super_set(&this, PropKey::Atom(Atom(at)), v.clone()));
                        self.push(v);
                    }
                    Op::SetSuperElem => {
                        let v = self.pop();
                        let k = self.pop();
                        let this = self.pop();
                        let key = tri!(self.to_property_key(&k));
                        tri!(self.super_set(&this, key, v.clone()));
                        self.push(v);
                    }
                    Op::Call(n) | Op::CallMethod(n) | Op::New(n) => {
                        self.frames.last_mut().unwrap().pc = pc;
                        match self.call_op(n as usize, matches!(op, Op::CallMethod(_)), matches!(op, Op::New(_))) {
                            Ok(Some(v)) => self.push(v),
                            Ok(None) => continue 'outer,
                            Err(e) => throw!(e),
                        }
                    }
                    Op::CallSpread | Op::CallMethodSpread | Op::NewSpread => {
                        // the array's items go on the stack in its place: then it is a plain call
                        let arr = self.pop();
                        let at = self.stack.len();
                        if let Value::Object(a) = arr {
                            if let ObjKind::Array(v) = &self.objs[a.0 as usize].as_ref().expect("dangling object").kind {
                                self.stack.extend(v.iter().map(|x| if let Value::Empty = x { Value::Undefined } else { x.clone() }));
                            }
                        }
                        let n = self.stack.len() - at;
                        self.frames.last_mut().unwrap().pc = pc;
                        match self.call_op(n, op == Op::CallMethodSpread, op == Op::NewSpread) {
                            Ok(Some(v)) => self.push(v),
                            Ok(None) => continue 'outer,
                            Err(e) => throw!(e),
                        }
                    }
                    Op::SuperCall(n) => {
                        let args = self.pop_n(n as usize);
                        self.frames.last_mut().unwrap().pc = pc;
                        let v = tri!(self.super_call(args));
                        self.push(v);
                    }
                    Op::SuperCallSpread => {
                        let arr = self.pop();
                        let args = match arr {
                            Value::Object(a) => match &self.obj(a).kind {
                                ObjKind::Array(v) => v.clone(),
                                _ => Vec::new(),
                            },
                            _ => Vec::new(),
                        };
                        self.frames.last_mut().unwrap().pc = pc;
                        let v = tri!(self.super_call(args));
                        self.push(v);
                    }
                    Op::Return => {
                        let v = self.pop();
                        ret!(v);
                    }
                    Op::Closure(i) => {
                        let mut fcode = match &code.consts[i as usize] {
                            Const::Func(c) => c.clone(),
                            _ => unreachable!(),
                        };
                        if fcode.lazy.is_some() {
                            if let Some(c) = self.lazy_lookup(&fcode) {
                                fcode = c;
                            }
                        }
                        let (env, home, nt) = {
                            let f = self.frames.last().unwrap();
                            (f.env, f.home, f.new_target.clone())
                        };
                        let is_arrow = fcode.kind == CodeKind::Arrow;
                        let o = self.make_closure(fcode, env, if is_arrow { home } else { None });
                        if is_arrow {
                            if let ObjKind::Function(Func::Closure(c)) = &mut self.obj_mut(o).kind {
                                c.captured_new_target = nt;
                            }
                        }
                        self.push(Value::Object(o));
                    }
                    Op::MakeClass => {
                        let ctor = self.pop();
                        let heritage = self.pop();
                        let r = tri!(self.make_class(ctor.clone(), heritage));
                        self.push(ctor);
                        self.push(Value::Object(r));
                    }
                    Op::DefineMethod(at, kind, is_static) => {
                        let f = self.pop();
                        self.define_method(PropKey::Atom(Atom(at)), f, kind, is_static);
                    }
                    Op::DefineMethodComputed(kind, is_static) => {
                        let f = self.pop();
                        let k = self.pop();
                        let key = tri!(self.to_property_key(&k));
                        self.define_method(key, f, kind, is_static);
                    }
                    Op::AddField(is_static) => {
                        let f = self.pop();
                        let k = self.pop();
                        let st = &self.stack;
                        let n = st.len();
                        let (ctor, proto) = (st[n - 2].clone(), st[n - 1].clone());
                        let (Value::Object(c), Value::Object(p)) = (ctor, proto) else { continue };
                        let fo = f.as_object();
                        if let Some(fo) = fo {
                            if let ObjKind::Function(Func::Closure(cl)) = &mut self.obj_mut(fo).kind {
                                cl.home = Some(if is_static { c } else { p });
                            }
                        }
                        if is_static {
                            let v = match fo {
                                Some(fo) => tri!(self.call(&Value::Object(fo), Value::Object(c), &[])),
                                None => Value::Undefined,
                            };
                            let key = tri!(self.to_property_key(&k));
                            self.define_data(c, key, v, DEFAULT_FLAGS);
                        } else if let ObjKind::Function(Func::Closure(cl)) = &mut self.obj_mut(c).kind {
                            cl.fields.push((k, fo));
                        }
                    }
                    Op::RunStatic => {
                        let f = self.pop();
                        let st = &self.stack;
                        let c = st[st.len() - 2].clone();
                        if let (Value::Object(fo), Value::Object(co)) = (&f, &c) {
                            if let ObjKind::Function(Func::Closure(cl)) = &mut self.obj_mut(*fo).kind {
                                cl.home = Some(*co);
                            }
                        }
                        tri!(self.call(&f, c, &[]));
                    }
                    Op::SetFnName(at) => {
                        let f = self.peek().clone();
                        if let Value::Object(fo) = f {
                            let s = self.atom_str(Atom(at));
                            self.set_function_name(fo, Value::String(s));
                        }
                    }
                    Op::SetFnNameComputed => {
                        let st = &self.stack;
                        let n = st.len();
                        let (k, f) = (st[n - 2].clone(), st[n - 1].clone());
                        if let Value::Object(fo) = f {
                            let name = match &k {
                                Value::Symbol(s) => {
                                    let d = self.symbols[s.0 as usize].desc.clone();
                                    Value::string(format!("[{}]", d.map(|d| String::from(d.as_str())).unwrap_or_default()))
                                }
                                other => Value::String(tri!(self.to_js_string(other))),
                            };
                            self.set_function_name(fo, name);
                        }
                    }
                    Op::NewObject(n) => {
                        let o = self.new_object_room(n as usize);
                        self.push(Value::Object(o));
                    }
                    Op::NewArray(cap) => {
                        let o = self.new_array(Vec::with_capacity(cap as usize));
                        self.push(Value::Object(o));
                    }
                    Op::ArrayPush => {
                        let v = self.pop();
                        if let Value::Object(a) = self.peek().clone() {
                            if let ObjKind::Array(arr) = &mut self.obj_mut(a).kind {
                                arr.push(v);
                            }
                        }
                    }
                    Op::ArrayHole => {
                        if let Value::Object(a) = self.peek().clone() {
                            if let ObjKind::Array(arr) = &mut self.obj_mut(a).kind {
                                arr.push(Value::Empty);
                            }
                        }
                    }
                    Op::ArraySpread => {
                        let src = self.pop();
                        let items = tri!(self.iterate_to_vec(&src));
                        if let Value::Object(a) = self.peek().clone() {
                            if let ObjKind::Array(arr) = &mut self.obj_mut(a).kind {
                                arr.extend(items);
                            }
                        }
                    }
                    Op::DefineField(at) => {
                        let v = self.pop();
                        if let Value::Object(o) = self.peek().clone() {
                            self.define_data(o, PropKey::Atom(Atom(at)), v, DEFAULT_FLAGS);
                        }
                    }
                    Op::DefineElem => {
                        let v = self.pop();
                        let k = self.pop();
                        let key = tri!(self.to_property_key(&k));
                        if let Value::Object(o) = self.peek().clone() {
                            self.define_data(o, key, v, DEFAULT_FLAGS);
                        }
                    }
                    Op::DefineLitMethod(at, kind) => {
                        let f = self.pop();
                        if let Value::Object(o) = self.peek().clone() {
                            self.define_lit_method(o, PropKey::Atom(Atom(at)), f, kind);
                        }
                    }
                    Op::DefineLitMethodComputed(kind) => {
                        let f = self.pop();
                        let k = self.pop();
                        let key = tri!(self.to_property_key(&k));
                        if let Value::Object(o) = self.peek().clone() {
                            self.define_lit_method(o, key, f, kind);
                        }
                    }
                    Op::CopyDataProps => {
                        let src = self.pop();
                        if let Value::Object(o) = self.peek().clone() {
                            tri!(self.copy_data_props(o, &src, &[]));
                        }
                    }
                    Op::SetProtoLit => {
                        let p = self.pop();
                        if let Value::Object(o) = self.peek().clone() {
                            match p {
                                Value::Object(po) => self.obj_mut(o).proto = Some(po),
                                Value::Null => self.obj_mut(o).proto = None,
                                _ => {}
                            }
                        }
                    }
                    Op::ObjectRest(n) => {
                        let keys = self.pop_n(n as usize);
                        let src = self.pop();
                        let mut ex = Vec::new();
                        for k in &keys {
                            ex.push(tri!(self.to_property_key(k)));
                        }
                        self.recycle_args(keys);
                        let o = self.new_object();
                        tri!(self.copy_data_props(o, &src, &ex));
                        self.push(Value::Object(o));
                    }
                    Op::Add => {
                        let b = self.pop();
                        let a = self.pop();
                        let r = match (&a, &b) {
                            (Value::Number(x), Value::Number(y)) => Value::Number(x + y),
                            (Value::String(x), Value::String(y)) => Value::String(JsStr::concat(x, y)),
                            _ => tri!(self.add_values(a, b)),
                        };
                        self.push(r);
                    }
                    Op::Sub | Op::Mul | Op::Div | Op::Mod | Op::Exp => {
                        let b = self.pop();
                        let a = self.pop();
                        let (x, y) = match (&a, &b) {
                            (Value::Number(x), Value::Number(y)) => (*x, *y),
                            _ => match tri!(self.bigint_binop(&a, &b, op)) {
                                Ok(v) => {
                                    self.push(v);
                                    continue;
                                }
                                Err(xy) => xy,
                            },
                        };
                        let r = match op {
                            Op::Sub => x - y,
                            Op::Mul => x * y,
                            Op::Div => x / y,
                            Op::Mod => js_mod(x, y),
                            _ => js_pow(x, y),
                        };
                        self.push(Value::Number(r));
                    }
                    Op::Shl | Op::Shr | Op::UShr | Op::BitAnd | Op::BitOr | Op::BitXor => {
                        let b = self.pop();
                        let a = self.pop();
                        let (x, y) = match (&a, &b) {
                            (Value::Number(x), Value::Number(y)) => (*x, *y),
                            _ => match tri!(self.bigint_binop(&a, &b, op)) {
                                Ok(v) => {
                                    self.push(v);
                                    continue;
                                }
                                Err(xy) => xy,
                            },
                        };
                        let (xi, yi) = (to_int32(x), to_int32(y));
                        let r = match op {
                            Op::Shl => xi.wrapping_shl((yi as u32) & 31) as f64,
                            Op::Shr => (xi >> ((yi as u32) & 31)) as f64,
                            Op::UShr => ((xi as u32) >> ((yi as u32) & 31)) as f64,
                            Op::BitAnd => (xi & yi) as f64,
                            Op::BitOr => (xi | yi) as f64,
                            _ => (xi ^ yi) as f64,
                        };
                        self.push(Value::Number(r));
                    }
                    Op::Eq | Op::Ne => {
                        let b = self.pop();
                        let a = self.pop();
                        let r = tri!(self.loose_equals(&a, &b));
                        self.push(Value::Bool(if op == Op::Eq { r } else { !r }));
                    }
                    Op::StrictEq | Op::StrictNe => {
                        let b = self.pop();
                        let a = self.pop();
                        let r = strict_equals(&a, &b);
                        self.push(Value::Bool(if op == Op::StrictEq { r } else { !r }));
                    }
                    Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                        let b = self.pop();
                        let a = self.pop();
                        let r = match (&a, &b) {
                            (Value::Number(x), Value::Number(y)) => match op {
                                Op::Lt => x < y,
                                Op::Le => x <= y,
                                Op::Gt => x > y,
                                _ => x >= y,
                            },
                            _ => tri!(self.compare_values(a, b, op)),
                        };
                        self.push(Value::Bool(r));
                    }
                    Op::Not => {
                        let v = self.pop();
                        self.push(Value::Bool(!v.truthy()));
                    }
                    Op::Neg => {
                        let v = self.pop();
                        let r = match tri!(self.to_numeric(&v)) {
                            Value::BigInt(b) => Value::BigInt(alloc::sync::Arc::new(b.neg())),
                            Value::Number(n) => Value::Number(-n),
                            _ => Value::Number(f64::NAN),
                        };
                        self.push(r);
                    }
                    Op::Plus => {
                        let v = self.pop();
                        let n = match v {
                            Value::Number(n) => n,
                            _ => tri!(self.to_number(&v)),
                        };
                        self.push(Value::Number(n));
                    }
                    Op::ToNumeric => {
                        let v = self.pop();
                        let r = match v {
                            Value::Number(_) => v,
                            _ => tri!(self.to_numeric(&v)),
                        };
                        self.push(r);
                    }
                    Op::BitNot => {
                        let v = self.pop();
                        let r = match tri!(self.to_numeric(&v)) {
                            Value::BigInt(b) => Value::BigInt(alloc::sync::Arc::new(b.not())),
                            Value::Number(n) => Value::Number(!to_int32(n) as f64),
                            _ => Value::Number(-1.0),
                        };
                        self.push(r);
                    }
                    Op::Typeof => {
                        let v = self.pop();
                        let t = self.type_of(&v);
                        self.push(Value::str(t));
                    }
                    Op::Void => {
                        self.pop();
                        self.push(Value::Undefined);
                    }
                    Op::Inc | Op::Dec => {
                        let v = self.pop();
                        let n = match v {
                            Value::Number(n) => n,
                            _ => match tri!(self.to_numeric(&v)) {
                                Value::BigInt(b) => {
                                    let one = crate::bigint::BigInt::from_u64(1);
                                    let r = if op == Op::Inc { b.add(&one) } else { b.sub(&one) };
                                    self.push(Value::BigInt(alloc::sync::Arc::new(r)));
                                    continue;
                                }
                                Value::Number(n) => n,
                                _ => f64::NAN,
                            },
                        };
                        self.push(Value::Number(if op == Op::Inc { n + 1.0 } else { n - 1.0 }));
                    }
                    Op::ToPropertyKey => {
                        let v = self.pop();
                        let r = match v {
                            Value::String(_) | Value::Number(_) | Value::Symbol(_) => v,
                            _ => {
                                let p = tri!(self.to_primitive(&v, Some("string")));
                                match p {
                                    Value::Symbol(_) => p,
                                    _ => Value::String(tri!(self.to_js_string(&p))),
                                }
                            }
                        };
                        self.push(r);
                    }
                    Op::ToStr => {
                        let v = self.pop();
                        let r = match v {
                            Value::String(_) => v,
                            _ => Value::String(tri!(self.to_js_string(&v))),
                        };
                        self.push(r);
                    }
                    Op::Jump(t) => pc = t as usize,
                    Op::JumpIfFalse(t) => {
                        if !self.pop().truthy() {
                            pc = t as usize;
                        }
                    }
                    Op::JumpIfTrue(t) => {
                        if self.pop().truthy() {
                            pc = t as usize;
                        }
                    }
                    Op::JumpIfFalseKeep(t) => {
                        if !self.peek().truthy() {
                            pc = t as usize;
                        } else {
                            self.stack.pop();
                        }
                    }
                    Op::JumpIfTrueKeep(t) => {
                        if self.peek().truthy() {
                            pc = t as usize;
                        } else {
                            self.stack.pop();
                        }
                    }
                    Op::JumpIfNotNullishKeep(t) => {
                        if !self.peek().is_nullish() {
                            pc = t as usize;
                        } else {
                            self.stack.pop();
                        }
                    }
                    Op::JumpIfNullish(t) => {
                        if self.peek().is_nullish() {
                            self.stack.pop();
                            self.push(Value::Undefined);
                            pc = t as usize;
                        }
                    }
                    Op::CaseJump(t) => {
                        let v = self.pop();
                        if strict_equals(self.peek(), &v) {
                            self.stack.pop();
                            pc = t as usize;
                        }
                    }
                    Op::Throw => {
                        let v = self.pop();
                        throw!(v);
                    }
                    Op::TryPush(t) => {
                        let sp = (self.stack.len() - lb) as u32;
                        let f = self.top();
                        let env = f.env;
                        f.handlers.push(Handler { pc: t, sp, env });
                    }
                    Op::TryPop => {
                        self.top().handlers.pop();
                    }
                    Op::ThrowError(kind, msg) => {
                        let m = match &code.consts[msg as usize] {
                            Const::Str(s) => String::from(s.as_str()),
                            _ => String::new(),
                        };
                        let e = if kind == 0 { self.type_error(&m) } else { self.reference_error(&m) };
                        throw!(e);
                    }
                    Op::GetIterator => {
                        let v = self.pop();
                        let r = tri!(self.get_iterator_record(&v, false));
                        self.push(Value::Object(r));
                    }
                    Op::GetAsyncIterator => {
                        let v = self.pop();
                        let r = tri!(self.get_iterator_record(&v, true));
                        self.push(Value::Object(r));
                    }
                    Op::IterNext(t) => {
                        let rec = self.peek().clone();
                        self.frames.last_mut().unwrap().pc = pc;
                        match tri!(self.iter_step(&rec)) {
                            Some(v) => self.push(v),
                            None => pc = t as usize,
                        }
                    }
                    Op::IterCallNext => {
                        let rec = self.peek().clone();
                        self.frames.last_mut().unwrap().pc = pc;
                        let r = tri!(self.iter_call_next(&rec));
                        self.push(r);
                    }
                    Op::IterResultDone(t) => {
                        let res = self.pop();
                        let Value::Object(ro) = res else {
                            let e = self.type_error("Iterator result is not an object");
                            throw!(e);
                        };
                        let d = tri!(self.get(ro, PropKey::Atom(a::DONE)));
                        if d.truthy() {
                            pc = t as usize;
                        } else {
                            let v = tri!(self.get(ro, PropKey::Atom(a::VALUE)));
                            self.push(v);
                        }
                    }
                    Op::IterValue => {
                        let rec = self.peek().clone();
                        let v = tri!(self.iter_step(&rec)).unwrap_or(Value::Undefined);
                        self.push(v);
                    }
                    Op::IterRest => {
                        let rec = self.peek().clone();
                        let mut out = Vec::new();
                        while let Some(v) = tri!(self.iter_step(&rec)) {
                            out.push(v);
                        }
                        let a = self.new_array(out);
                        self.push(Value::Object(a));
                    }
                    Op::IterClose => {
                        let rec = self.pop();
                        tri!(self.iter_close(&rec));
                    }
                    Op::ForInStart => {
                        let v = self.pop();
                        let r = tri!(self.for_in_start(&v));
                        self.push(Value::Object(r));
                    }
                    Op::ForInNext(t) => {
                        let rec = self.peek().clone();
                        match tri!(self.for_in_next(&rec)) {
                            Some(k) => self.push(k),
                            None => pc = t as usize,
                        }
                    }
                    Op::Yield => {
                        let v = self.pop();
                        self.frames.last_mut().unwrap().pc = pc;
                        if self.frames.len() != base + 1 {
                            // should not happen: yield from a non-base frame
                            let e = self.type_error("yield outside generator");
                            throw!(e);
                        }
                        let f = self.stash_top();
                        return Ok(Exit::Yield(v, Box::new(f)));
                    }
                    Op::Await => {
                        let v = self.pop();
                        self.frames.last_mut().unwrap().pc = pc;
                        if self.frames.len() != base + 1 || self.frames.last().unwrap().kind != FrameKind::Resumable {
                            // top-level await in a script: run jobs until settled (best effort)
                            let r = tri!(self.await_sync(v));
                            self.push(r);
                            continue;
                        }
                        let f = self.stash_top();
                        return Ok(Exit::Await(v, Box::new(f)));
                    }
                    Op::YieldStarStep(t) => {
                        let sent = self.pop();
                        let rec = self.peek().clone();
                        self.frames.last_mut().unwrap().pc = pc;
                        let (done, v) = tri!(self.yield_star_step(&rec, sent));
                        if done {
                            self.stack.pop();
                            self.push(v);
                            pc = t as usize;
                        } else {
                            self.push(v);
                        }
                    }
                    Op::This => {
                        let v = self.frames.last().unwrap().this.clone();
                        self.push(v);
                    }
                    Op::ThisChecked => {
                        let v = self.frames.last().unwrap().this.clone();
                        if let Value::Empty = v {
                            let e = self.reference_error("Must call super constructor in derived class before accessing 'this'");
                            throw!(e);
                        }
                        self.push(v);
                    }
                    Op::NewTarget => {
                        let v = self.frames.last().unwrap().new_target.clone();
                        self.push(v);
                    }
                    Op::ImportMeta => {
                        let m = match self.import_meta {
                            Some(m) => m,
                            None => {
                                let m = self.new_object();
                                self.import_meta = Some(m);
                                m
                            }
                        };
                        self.push(Value::Object(m));
                    }
                    Op::DynamicImport => {
                        let spec = self.pop();
                        let s = tri!(self.to_js_string(&spec));
                        let file = String::from(&*code.file);
                        let p = self.dynamic_import(&file, s.as_str());
                        self.push(p);
                    }
                    Op::Arguments => {
                        let args = self.stack[aa..aa + ac].to_vec();
                        let callee = self.frames.last().unwrap().callee;
                        let o = self.make_arguments(args, callee);
                        self.push(Value::Object(o));
                    }
                    Op::RestArgs(i) => {
                        let rest: Vec<Value> = if (i as usize) < ac { self.stack[aa + i as usize..aa + ac].to_vec() } else { Vec::new() };
                        let a = self.new_array(rest);
                        self.push(Value::Object(a));
                    }
                    Op::GetArg(i) => {
                        let v = if (i as usize) < ac { self.stack[aa + i as usize].clone() } else { Value::Undefined };
                        self.push(v);
                    }
                    Op::TemplateObject(i) => {
                        let key = (code as *const FuncCode as *const u8 as usize, i);
                        let o = if let Some(&o) = self.templates.get(&key) {
                            o
                        } else {
                            let (cooked, raw) = match &code.consts[i as usize] {
                                Const::Template(c, r) => (c.clone(), r.clone()),
                                _ => (Vec::new(), Vec::new()),
                            };
                            let rawv: Vec<Value> = raw.into_iter().map(Value::String).collect();
                            let ra = self.new_array(rawv);
                            self.obj_mut(ra).extensible = false;
                            let cv: Vec<Value> = cooked.into_iter().map(|c| c.map(Value::String).unwrap_or(Value::Undefined)).collect();
                            let ca = self.new_array(cv);
                            self.obj_mut(ca).props.insert(PropKey::Atom(a::RAW), Prop::data(Value::Object(ra), 0));
                            self.obj_mut(ca).extensible = false;
                            self.templates.insert(key, ca);
                            self.roots.push(Value::Object(ca));
                            ca
                        };
                        self.push(Value::Object(o));
                    }
                    Op::RegExp(ci) => {
                        let (ps, fs) = match &code.consts[ci as usize] {
                            Const::Regex(a, b) => (a.clone(), b.clone()),
                            _ => (JsStr::new(""), JsStr::new("")),
                        };
                        let r = tri!(self.new_regexp(ps.as_str(), fs.as_str()));
                        self.push(r);
                    }
                    Op::NewPrivateName(at) => {
                        let d = self.atom_str(Atom(at));
                        let s = self.new_symbol(Some(JsStr::from_string(format!("#{}", d))), true);
                        self.push(Value::Symbol(s));
                    }
                    Op::RequireObjectCoercible => {
                        if self.peek().is_nullish() {
                            let v = self.peek().clone();
                            let e = self.type_error(&format!("Cannot destructure '{}' as it is {}.", self.debug_value(&v), if v.is_undefined() { "undefined" } else { "null" }));
                            throw!(e);
                        }
                    }
                    Op::GetWith(ci) => {
                        let (at, t) = match &code.consts[ci as usize] {
                            Const::With(a, t) => (*a, *t),
                            _ => (0, pc as u32),
                        };
                        if let Value::Object(o) = self.pop() {
                            let k = PropKey::Atom(Atom(at));
                            if tri!(self.has_property(o, k)) {
                                let v = tri!(self.get(o, k));
                                self.push(v);
                                pc = t as usize;
                            }
                        }
                    }
                    Op::SetWith(ci) => {
                        let (at, t) = match &code.consts[ci as usize] {
                            Const::With(a, t) => (*a, *t),
                            _ => (0, pc as u32),
                        };
                        if let Value::Object(o) = self.pop() {
                            let k = PropKey::Atom(Atom(at));
                            if tri!(self.has_property(o, k)) {
                                let v = self.peek().clone();
                                tri!(self.set(o, k, v, &Value::Object(o)));
                                pc = t as usize;
                            }
                        }
                    }
                    Op::ModuleArg(i) => {
                        let v = self.module_args.get(i as usize).cloned().unwrap_or(Value::Undefined);
                        self.push(v);
                    }
                    Op::SetExport(at) => {
                        if let Value::Object(ns) = self.pop() {
                            let v = self.peek().clone();
                            self.define_data(ns, PropKey::Atom(Atom(at)), v, crate::object::WRITABLE | crate::object::ENUMERABLE);
                        }
                    }
                    Op::ExportStar => {
                        let me = self.pop();
                        let dep = self.pop();
                        if let (Value::Object(me), Value::Object(dep)) = (me, dep) {
                            let keys: Vec<(PropKey, Value)> = self
                                .obj(dep)
                                .props
                                .iter()
                                .filter(|(k, p)| p.flags & crate::object::ENUMERABLE != 0 && *k != PropKey::Atom(a::DEFAULT))
                                .filter_map(|(k, p)| match p.val {
                                    PropVal::Data(v) => Some((k, v.clone())),
                                    _ => None,
                                })
                                .collect();
                            for (k, v) in keys {
                                if self.obj(me).props.get(&k).is_none() {
                                    self.define_data(me, k, v, crate::object::WRITABLE | crate::object::ENUMERABLE);
                                }
                            }
                        }
                    }
                    Op::Debugger | Op::Nop => {}
                    // ---- joined steps (`bytecode::fuse`): `pc` already points at the second
                    // step of the run; a step that can throw moves `pc` on first, as the plain
                    // steps would have
                    Op::PutLocal(r) => {
                        let st = &mut self.stack;
                        if let Some(v) = st.pop() {
                            st[lb + r as usize] = v;
                        }
                        pc += 1;
                    }
                    Op::PutLocalJump(r, t) => {
                        let st = &mut self.stack;
                        if let Some(v) = st.pop() {
                            st[lb + r as usize] = v;
                        }
                        pc = t as usize;
                    }
                    Op::PutEnv(h, sl) => {
                        let v = self.pop();
                        let e = self.env_at(h);
                        self.env_mut(e).slots[sl as usize] = v;
                        pc += 1;
                    }
                    Op::PopJump(t) => {
                        self.stack.pop();
                        pc = t as usize;
                    }
                    Op::ArgToLocal(a, r) => {
                        let st = &mut self.stack;
                        let v = if (a as usize) < ac { st[aa + a as usize].clone() } else { Value::Undefined };
                        st[lb + r as usize] = v;
                        pc += 2;
                    }
                    Op::GetLocal2(a, b) => {
                        let st = &mut self.stack;
                        let x = st[lb + a as usize].clone();
                        let y = st[lb + b as usize].clone();
                        st.push(x);
                        st.push(y);
                        pc += 1;
                    }
                    Op::GetLocalProp(r, at) => {
                        let o = self.stack[lb + r as usize].clone();
                        pc += 1;
                        let v = tri!(self.get_named(&o, Atom(at)));
                        self.push(v);
                    }
                    Op::ThisProp(at) => {
                        let o = self.top().this.clone();
                        pc += 1;
                        let v = tri!(self.get_named(&o, Atom(at)));
                        self.push(v);
                    }
                    Op::DupGetProp(at) => {
                        let o = self.peek().clone();
                        pc += 1;
                        let v = tri!(self.get_named(&o, Atom(at)));
                        self.push(v);
                    }
                    Op::SetPropPop(at) => {
                        let v = self.pop();
                        let o = self.pop();
                        tri!(self.set_value_prop(&o, PropKey::Atom(Atom(at)), v, code.strict));
                        pc += 1;
                    }
                    Op::IncLocal(r) | Op::DecLocal(r) => {
                        let inc = matches!(op, Op::IncLocal(_));
                        let st = &mut self.stack;
                        let at = lb + r as usize;
                        if let Value::Number(n) = st[at] {
                            st[at] = Value::Number(if inc { n + 1.0 } else { n - 1.0 });
                            pc += 3;
                        } else {
                            let v = st[at].clone();
                            pc += 1;
                            let nv = match tri!(self.to_numeric(&v)) {
                                Value::BigInt(b) => {
                                    let one = crate::bigint::BigInt::from_u64(1);
                                    Value::BigInt(alloc::sync::Arc::new(if inc { b.add(&one) } else { b.sub(&one) }))
                                }
                                Value::Number(n) => Value::Number(if inc { n + 1.0 } else { n - 1.0 }),
                                _ => Value::Number(f64::NAN),
                            };
                            self.stack[lb + r as usize] = nv;
                            pc += 2;
                        }
                    }
                    Op::JumpIfNotStrictEq(t) | Op::JumpIfStrictEq(t) => {
                        let b = self.pop();
                        let a = self.pop();
                        if strict_equals(&a, &b) == matches!(op, Op::JumpIfStrictEq(_)) {
                            pc = t as usize;
                        } else {
                            pc += 1;
                        }
                    }
                    Op::JumpIfNotCmp(k, t) => {
                        let b = self.pop();
                        let a = self.pop();
                        let r = match (&a, &b) {
                            (Value::Number(x), Value::Number(y)) => match k {
                                0 => x < y,
                                1 => x <= y,
                                2 => x > y,
                                _ => x >= y,
                            },
                            _ => {
                                let cmp = match k {
                                    0 => Op::Lt,
                                    1 => Op::Le,
                                    2 => Op::Gt,
                                    _ => Op::Ge,
                                };
                                tri!(self.compare_values(a, b, cmp))
                            }
                        };
                        if r {
                            pc += 1;
                        } else {
                            pc = t as usize;
                        }
                    }
                    Op::JumpIfNull(t) | Op::JumpIfNotNull(t) => {
                        let null = matches!(self.pop(), Value::Null);
                        if null == matches!(op, Op::JumpIfNull(_)) {
                            pc = t as usize;
                        } else {
                            pc += 2;
                        }
                    }
                    Op::ReturnUndef => {
                        pc += 1;
                        ret!(Value::Undefined);
                    }
                }
            }
        }
    }

    /// Runs at `check_at`: every `SAMPLE_MASK + 1` steps (slice hook, profiler sample) and
    /// when the budget is used up. true = stop the script.
    #[cold]
    #[inline(never)]
    fn step_check(&mut self, pc: usize, op: &Op) -> bool {
        if self.gc_wanted {
            self.gc_at_safe_point();
        }
        if self.budget == 0 {
            // no budget: nothing to look at until the next `begin_task` (or the safe point
            // of a collection that could not run at this depth)
            self.check_at = if self.gc_wanted { self.steps + 4096 } else { u64::MAX };
            return false;
        }
        if self.steps & crate::prof::SAMPLE_MASK == 0 {
            if let Some(h) = self.on_slice {
                if h(self) {
                    self.budget = self.steps;
                }
            }
            if self.prof.on {
                self.prof.steps += crate::prof::SAMPLE_MASK + 1;
                let running = self.frames.last().unwrap().code.clone();
                self.prof.sample(&running, pc, op);
            }
        }
        if self.steps >= self.budget {
            return true;
        }
        self.check_at = core::cmp::min(self.budget, (self.steps | crate::prof::SAMPLE_MASK) + 1);
        false
    }

    /// A collection between two steps of a running script (from `step_check`): only in a
    /// clean run - the outermost run of a host call that holds nothing the collector cannot
    /// see (`call_collecting`, `run_jobs_collecting`, `eval_script_collecting`) - and never
    /// while a native function runs. Natives and operations that call back into JS (getters,
    /// `toString`, callbacks, `.call`) keep object ids on the Rust stack; the runs they start
    /// are not clean. Everything of a clean run is on the value stack and in its frames
    /// (marked); what its callers hold is in `pins`.
    #[inline(never)]
    fn gc_at_safe_point(&mut self) {
        if !self.run_clean || self.native_depth != self.safe_natives {
            return;
        }
        self.gc_wanted = false;
        if let Some(p) = self.on_pause {
            p();
        }
        self.in_task_gc = true;
        let t0 = self.clock_us();
        self.gc();
        self.in_task_gc = false;
        self.gc_in_task = self.gc_in_task.wrapping_add(1);
        self.task_gcs += 1;
        self.task_gc_us += self.clock_us().saturating_sub(t0);
        if let Some(p) = self.on_pause {
            p();
        }
    }

    /// The host's clock in us (0 without one): set with the profiler's `clock_us`, read even
    /// while the profiler is off.
    #[inline]
    pub fn clock_us(&self) -> u64 {
        match self.prof.clock_us {
            Some(f) => f(),
            None => 0,
        }
    }

    /// Where the script is right now: `name (file:line)` of the innermost frame.
    pub fn where_now(&self) -> String {
        match self.frames.last() {
            Some(fr) => {
                let file = fr.code.file.as_ref();
                let short = file.rsplit('/').next().unwrap_or(file);
                let short: String = short.chars().take(40).collect();
                let fname = if fr.code.name.is_empty() { "<anon>" } else { fr.code.name.as_str() };
                format!("{} ({}:{})", fname, short, fr.code.line_at(fr.pc.saturating_sub(1)))
            }
            None => String::from("(no frame)"),
        }
    }

    /// One line on the running task for a log (TASKDIAG, from the slice hook of a job that
    /// runs for seconds): steps, objects, the collections inside it, where it is.
    pub fn task_report(&self) -> String {
        let kinds: Vec<String> = self.kind_counts().iter().take(5).map(|(k, n)| format!("{} {}", k, n)).collect();
        format!(
            "steps {} of {}, {} objects of {} ({} alive after the last collection; {}), {} collections in this task ({} ms), {} frames, run depth {}{}, natives {} ({} safe: {}), at {}",
            self.steps,
            self.budget,
            self.live_objs,
            self.max_objs,
            self.live_at_gc,
            kinds.join(", "),
            self.task_gcs,
            self.task_gc_us / 1000,
            self.frames.len(),
            self.run_depth,
            if self.run_clean { " (clean)" } else { "" },
            self.native_depth,
            self.safe_natives,
            self.native_names(),
            self.where_now()
        )
    }

    fn end_collecting(&mut self) {
        self.next_run_clean = false;
        self.collecting -= 1;
        if self.collecting == 0 {
            self.gc_wanted = false;
        }
    }

    /// `call` from the host, whose script may be collected at its safe points: the host must
    /// hold no object of its own across it except in `pins` (`f`, `this` and `args` are
    /// pinned here).
    pub fn call_collecting(&mut self, f: &Value, this: Value, args: &[Value]) -> JsResult<Value> {
        let mark = self.pins.len();
        self.pin(f);
        self.pin(&this);
        for a in args {
            self.pin(a);
        }
        self.collecting += 1;
        self.next_run_clean = true;
        let r = self.call(f, this, args);
        self.end_collecting();
        self.unpin_to(mark);
        r
    }

    /// Whether a run entered from here may be collected at its safe points: the run this
    /// code was called from is clean and every native on the stack is a safe one.
    #[inline]
    fn nested_clean(&self) -> bool {
        self.run_clean && self.native_depth == self.safe_natives
    }

    /// A native's call back into script code (a `forEach` callback, a `sort` comparator, a
    /// reviver) whose run may be collected at its safe points, like the run that called the
    /// native. The native must hold no object across this call except what it passes here:
    /// `f`, `this`, `args` and `held` (its own arguments it still needs, results so far -
    /// `pin` them as they come) are pinned, anything else may be freed under it.
    pub fn call_back(&mut self, f: &Value, this: Value, args: &[Value], held: &[Value]) -> JsResult<Value> {
        if !self.native_from_code {
            return self.call(f, this, args);
        }
        let mark = self.pins.len();
        self.pin(f);
        self.pin(&this);
        for a in args {
            self.pin(a);
        }
        for h in held {
            self.pin(h);
        }
        self.safe_natives += 1;
        let clean = self.nested_clean();
        let r = self.call_clean(f, this, args, clean);
        self.safe_natives -= 1;
        self.unpin_to(mark);
        r
    }

    /// `call` whose run (if `f` is a closure, or a bound one) is clean when `clean`.
    fn call_clean(&mut self, f: &Value, this: Value, args: &[Value], clean: bool) -> JsResult<Value> {
        self.next_run_clean = clean;
        let r = self.call(f, this, args);
        self.next_run_clean = false;
        r
    }

    /// `run_jobs` from the host, the jobs' scripts collected at their safe points (the job
    /// being run is pinned).
    /// Also from a native that script code called (the prelude's `__runJobs`): that native
    /// counts as safe, and the jobs are clean when the run that called it is.
    pub fn run_jobs_collecting(&mut self) {
        let safe = self.native_from_code && self.native_depth > self.safe_natives;
        if safe {
            self.safe_natives += 1;
        }
        let clean = self.frames.is_empty() || self.nested_clean();
        let outer = core::mem::replace(&mut self.collect_jobs, clean);
        self.collecting += 1;
        self.run_jobs();
        self.end_collecting();
        self.collect_jobs = outer;
        if safe {
            self.safe_natives -= 1;
        }
    }

    /// `eval_script` from the host, the script collected at its safe points.
    pub fn eval_script_collecting(&mut self, src: &str, file: &str) -> JsResult<Value> {
        let code = self.compile(src, file, false, false)?;
        let g = Value::Object(self.global);
        self.collecting += 1;
        self.next_run_clean = true;
        let r = self.run_code(code, g);
        self.end_collecting();
        r
    }

    /// Keeps `v` alive until `unpin_to(mark)` (mark = `pins.len()` before).
    #[inline]
    pub fn pin(&mut self, v: &Value) {
        if let Value::Object(_) = v {
            self.pins.push(v.clone());
        }
    }

    #[inline]
    pub fn unpin_to(&mut self, mark: usize) {
        self.pins.truncate(mark);
    }

    /// The natives running now, outermost first, by name (diag).
    pub fn native_names(&self) -> String {
        let mut out = String::new();
        for &o in &self.native_stack {
            let name = match self.obj(o).props.get(&PropKey::Atom(a::NAME)) {
                Some(p) => match p.val {
                    PropVal::Data(Value::String(s)) => String::from(s.as_str()),
                    _ => String::from("?"),
                },
                None => String::from("?"),
            };
            if !out.is_empty() {
                out.push_str(" > ");
            }
            out.push_str(if name.is_empty() { "<anon>" } else { &name });
        }
        out
    }

    /// One line on the object table for a log (diag, after "Out of memory"): how full it is,
    /// the collections, where the script was (run depth, clean run, natives) and the kinds
    /// that fill it.
    pub fn table_report(&self) -> String {
        let kinds: Vec<String> = self.kind_counts().iter().take(10).map(|(k, n)| format!("{} {}", k, n)).collect();
        format!(
            "{} objects of {} (table {} KB), {} collections ({} inside running scripts), {} alive after the last; run depth {}{}, natives {} ({} safe: {}) | {}",
            self.live_objs,
            self.max_objs,
            self.objs.bytes() / 1024,
            self.gc_runs,
            self.gc_in_task,
            self.live_at_gc,
            self.run_depth,
            if self.run_clean { " (clean)" } else { "" },
            self.native_depth,
            self.safe_natives,
            self.native_names(),
            kinds.join(", ")
        )
    }

    /// WeakMap / WeakSet tables alive and the entries they hold (diag: what fills the table).
    pub fn weak_counts(&self) -> (u32, u32) {
        let (mut tables, mut entries) = (0u32, 0u32);
        for o in self.objs.iter_live() {
            if let ObjKind::WeakMap(d) | ObjKind::WeakSet(d) = &o.kind {
                tables += 1;
                entries += d.live;
            }
        }
        (tables, entries)
    }

    /// Objects in the table by kind, most first (diag: what fills the table).
    pub fn kind_counts(&self) -> Vec<(&'static str, u32)> {
        let mut out: Vec<(&'static str, u32)> = Vec::new();
        for o in self.objs.iter_live() {
            let k = o.kind_name();
            match out.iter_mut().find(|(n, _)| *n == k) {
                Some(e) => e.1 += 1,
                None => out.push((k, 1)),
            }
        }
        out.sort_by(|a, b| b.1.cmp(&a.1));
        out
    }

    /// A new task starts inside the running one (the prelude's timer loop runs each callback
    /// as a task of its own): the step count starts again, the budget stays.
    pub fn restart_steps(&mut self) {
        self.steps = 0;
        self.check_at = 0;
    }

    /// Puts the step count back after a nested run (its steps do not count for the task).
    pub fn restore_steps(&mut self, steps: u64) {
        self.steps = steps;
        self.check_at = 0;
    }

    fn tdz_error(&mut self, at: u32) -> Value {
        let n = self.atom_str(Atom(at));
        self.reference_error(&format!("Cannot access '{}' before initialization", n))
    }

    /// Call / method call / `new` from the interpreter: the `n` arguments are the top of the
    /// stack, the callee under them and, for a method call, `this` under that; all of them leave
    /// the stack. A plain closure is entered right there, its arguments staying where they are:
    /// Ok(None) = that frame is now the running one.
    #[inline(never)]
    fn call_op(&mut self, n: usize, method: bool, is_new: bool) -> JsResult<Option<Value>> {
        // R4.3b: the common case - a plain closure that is compiled, no intrinsic, room to go
        // deeper - is entered on the shortest way (kept out of `run`: inlined there it made
        // the 32-bit loop slower)
        if !is_new {
            let fpos = self.stack.len() - n - 1;
            if let Value::Object(fo) = self.stack[fpos] {
                if let ObjKind::Function(Func::Closure(c)) = &self.obj(fo).kind {
                    let code = &c.code;
                    if !c.class_ctor && !code.is_generator && !code.is_async && code.lazy.is_none() && code.intrinsic == 0 && (self.frames.len() as u32) <= MAX_CALL_DEPTH * 4 && self.call_depth <= MAX_CALL_DEPTH {
                        let (code, env, home, arrow_nt) = (code.clone(), c.env, c.home, arrow_target(c));
                        let ret_at = fpos - method as usize;
                        let this = if method { self.stack[fpos - 1].clone() } else { Value::Undefined };
                        self.enter_frame(fo, code, env, home, arrow_nt, this, n, ret_at, Value::Undefined, FrameKind::Normal);
                        return Ok(None);
                    }
                }
            }
        }
        self.call_op_slow(n, method, is_new)
    }

    /// A call through `f.call(t, ..)`, `f.apply(t, list)` or a bound function, with a closure
    /// (or another such call) behind it: the stack is rewritten into the plain method call
    /// `t.f(..)` it stands for, so it is entered in this run like any call - no native in
    /// between, no run of its own (faster, and a collection may come inside it). Returns the
    /// new argument count, None = left as it was (the native does it: other callees, an
    /// array-like with getters, a very long list).
    fn call_through(&mut self, n: usize, method: bool) -> Option<usize> {
        const MAX_SPREAD: usize = 65_536;
        enum Via {
            Call,
            Apply,
            Bound(Value, Value, Vec<Value>),
        }
        let fpos = self.stack.len() - n - 1;
        let Value::Object(fo) = self.stack[fpos] else { return None };
        // what is called in the end must be a closure or a bound function (natives gain nothing)
        let plain = |vm: &Vm, v: &Value| matches!(v, Value::Object(o) if matches!(vm.obj(*o).kind, ObjKind::Function(Func::Closure(_)) | ObjKind::Function(Func::Bound(_))));
        let via = match &self.obj(fo).kind {
            ObjKind::Function(Func::Native { .. }) if method && fo.0 == self.intr.fn_call => Via::Call,
            ObjKind::Function(Func::Native { .. }) if method && fo.0 == self.intr.fn_apply => Via::Apply,
            ObjKind::Function(Func::Bound(b)) => Via::Bound(Value::Object(b.target), b.this.clone(), b.args.clone()),
            _ => return None,
        };
        match via {
            Via::Call => {
                let f = self.stack[fpos - 1].clone();
                if !plain(self, &f) {
                    return None;
                }
                // [f, call, t, a, b] -> [t, f, a, b]
                let t = if n >= 1 { self.stack.remove(fpos + 1) } else { Value::Undefined };
                self.stack[fpos - 1] = t;
                self.stack[fpos] = f;
                Some(n.saturating_sub(1))
            }
            Via::Apply => {
                let f = self.stack[fpos - 1].clone();
                if !plain(self, &f) {
                    return None;
                }
                // [f, apply, t, list] -> [t, f, ...list]
                let t = if n >= 1 { self.stack[fpos + 1].clone() } else { Value::Undefined };
                let list = if n >= 2 { self.stack[fpos + 2].clone() } else { Value::Undefined };
                let items: Vec<Value> = match &list {
                    Value::Undefined | Value::Null => Vec::new(),
                    Value::Object(l) => match &self.obj(*l).kind {
                        ObjKind::Array(v) if v.len() <= MAX_SPREAD => v.iter().map(|x| if let Value::Empty = x { Value::Undefined } else { x.clone() }).collect(),
                        ObjKind::Arguments => self.plain_arguments(*l, MAX_SPREAD)?,
                        _ => return None,
                    },
                    _ => return None,
                };
                self.stack.truncate(fpos + 1);
                self.stack[fpos - 1] = t;
                self.stack[fpos] = f;
                let m = items.len();
                self.stack.extend(items);
                Some(m)
            }
            Via::Bound(target, bthis, bargs) => {
                if !plain(self, &target) {
                    return None;
                }
                let at = if method {
                    // [x, bound, a] -> [bthis, target, ...bargs, a]
                    self.stack[fpos - 1] = bthis;
                    self.stack[fpos] = target;
                    fpos + 1
                } else {
                    // [bound, a] -> [bthis, target, ...bargs, a] (now a method call)
                    self.stack[fpos] = target;
                    self.stack.insert(fpos, bthis);
                    fpos + 2
                };
                let m = bargs.len();
                if m > 0 {
                    let tail: Vec<Value> = self.stack.drain(at..).collect();
                    self.stack.extend(bargs);
                    self.stack.extend(tail);
                }
                Some(n + m)
            }
        }
    }

    /// The elements of an `arguments` object when they are all plain own data properties
    /// and its `length` is a plain number (else None: the native reads it with getters).
    fn plain_arguments(&self, o: ObjId, max: usize) -> Option<Vec<Value>> {
        let obj = self.obj(o);
        let len = match obj.props.get(&PropKey::Atom(a::LENGTH)).map(|p| p.val) {
            Some(PropVal::Data(Value::Number(n))) if *n >= 0.0 && *n <= max as f64 && (*n as usize) as f64 == *n => *n as usize,
            _ => return None,
        };
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            match obj.props.get(&PropKey::Index(i as u32)).map(|p| p.val) {
                Some(PropVal::Data(v)) => out.push(v.clone()),
                _ => return None,
            }
        }
        Some(out)
    }

    /// The rest of `call_op`: lazy stubs, intrinsics, the depth limit, natives, `new`, ...
    #[inline(never)]
    fn call_op_slow(&mut self, n: usize, method: bool, is_new: bool) -> JsResult<Option<Value>> {
        if !is_new {
            // `f.call(..)` / `f.apply(..)` / a bound function: entered as the plain call
            // behind it (a bound function behind `.call` too: up to 4 layers)
            let (mut n2, mut method2, mut done) = (n, method, false);
            for _ in 0..4 {
                match self.call_through(n2, method2) {
                    Some(m) => {
                        n2 = m;
                        method2 = true;
                        done = true;
                    }
                    None => break,
                }
            }
            if done {
                return self.call_op(n2, method2, false);
            }
        }
        let fpos = self.stack.len() - n - 1;
        if !is_new {
            if let Value::Object(fo) = self.stack[fpos] {
                let clo = match &self.obj(fo).kind {
                    ObjKind::Function(Func::Closure(c)) if !c.class_ctor && !c.code.is_generator && !c.code.is_async => Some((c.code.clone(), c.env, c.home, arrow_target(c))),
                    _ => None,
                };
                if let Some((code, env, home, arrow_nt)) = clo {
                    let code = self.ready_code(fo, code)?;
                    let ret_at = fpos - method as usize;
                    if code.intrinsic != 0 {
                        let mut args = self.args_pool.pop().unwrap_or_default();
                        args.extend_from_slice(&self.stack[fpos + 1..]);
                        let r = self.run_intrinsic(code.intrinsic, &args);
                        self.recycle_args(args);
                        if let Some(v) = r {
                            self.stack.truncate(ret_at);
                            return Ok(Some(v));
                        }
                    }
                    if self.frames.len() as u32 > MAX_CALL_DEPTH * 4 || self.call_depth > MAX_CALL_DEPTH {
                        return self.throw_range("Maximum call stack size exceeded");
                    }
                    let this = if method { self.stack[fpos - 1].clone() } else { Value::Undefined };
                    self.enter_frame(fo, code, env, home, arrow_nt, this, n, ret_at, Value::Undefined, FrameKind::Normal);
                    return Ok(None);
                }
            }
        }
        let args = self.pop_n(n);
        let f = self.pop();
        let this = if method { self.pop() } else { Value::Undefined };
        let r = if is_new {
            self.call_from_code = true;
            self.construct(&f, &args, &f).map(Some)
        } else if let Value::Object(_) = f {
            self.call_from_code = true;
            self.call(&f, this, &args).map(Some)
        } else {
            let desc = self.debug_value(&f);
            self.throw_type(&format!("{} is not a function", desc))
        };
        self.recycle_args(args);
        r
    }

    /// A recognised library function run natively (None = run the JS after all).
    fn run_intrinsic(&mut self, which: u8, args: &[Value]) -> Option<Value> {
        match which {
            crate::intrinsic::EMOTION_HASH => match args.first() {
                Some(Value::String(s)) => {
                    self.intrinsic_calls += 1;
                    Some(Value::String(JsStr::new(&crate::intrinsic::emotion_hash(s.as_str()))))
                }
                _ => None,
            },
            crate::intrinsic::NACL_GF_MUL => {
                // three Float64Array(16): anything else runs the JS
                let limbs = |vm: &Vm, v: Option<&Value>| -> Option<(ObjId, [f64; 16])> {
                    let Some(Value::Object(o)) = v else { return None };
                    match &vm.obj(*o).kind {
                        ObjKind::TypedArray { kind: crate::object::TypedKind::Float64, length, .. } if *length >= 16 => {}
                        _ => return None,
                    }
                    let mut out = [0f64; 16];
                    for (i, x) in out.iter_mut().enumerate() {
                        match vm.typed_get(*o, i) {
                            Some(Value::Number(n)) => *x = n,
                            _ => return None,
                        }
                    }
                    Some((*o, out))
                };
                let (o, _) = limbs(self, args.first())?;
                let (_, a) = limbs(self, args.get(1))?;
                let (_, b) = limbs(self, args.get(2))?;
                let r = crate::intrinsic::nacl_gf_mul(&a, &b);
                for (i, x) in r.iter().enumerate() {
                    self.typed_set(o, i, *x);
                }
                self.intrinsic_calls += 1;
                Some(Value::Undefined)
            }
            crate::intrinsic::SC_HASH => match (args.first(), args.get(1)) {
                (Some(Value::Number(h)), Some(Value::String(x))) => {
                    self.intrinsic_calls += 1;
                    Some(Value::Number(crate::intrinsic::sc_hash(*h, x.as_str())))
                }
                _ => None,
            },
            crate::intrinsic::SC_FLATTEN => {
                let mut out = Vec::new();
                if !self.sc_flatten(args.first().unwrap_or(&Value::Undefined), &mut out, 0) {
                    return None;
                }
                self.intrinsic_calls += 1;
                Some(Value::Object(self.new_array(out)))
            }
            crate::intrinsic::SC_JOIN => {
                // `r = a[0]; r += t ? t + a[n] : a[n]`: only strings, and no separator or a string one
                let sep = match args.get(1) {
                    None | Some(Value::Undefined) | Some(Value::Null) | Some(Value::Bool(false)) => "",
                    Some(Value::Number(n)) if *n == 0.0 || n.is_nan() => "",
                    Some(Value::String(s)) => s.as_str(),
                    _ => return None,
                };
                let Some(Value::Object(o)) = args.first() else { return None };
                let items = self.sc_items(*o)?;
                let v = match items.len() {
                    0 => Value::str(""),
                    1 => match &items[0] {
                        Value::String(_) => items[0].clone(),
                        _ => return None,
                    },
                    n => {
                        let mut bytes = sep.len() * (n - 1);
                        for x in items.iter() {
                            match x {
                                Value::String(s) => bytes += s.as_str().len(),
                                _ => return None,
                            }
                        }
                        let mut out = String::with_capacity(bytes);
                        for (k, x) in items.iter().enumerate() {
                            if k > 0 {
                                out.push_str(sep);
                            }
                            if let Value::String(s) = x {
                                out.push_str(s.as_str());
                            }
                        }
                        Value::string(out)
                    }
                };
                self.intrinsic_calls += 1;
                Some(v)
            }
            crate::intrinsic::SC_INTERLEAVE => {
                // [e[0], t[0], e[1], t[1], ...]; a part past the end of `e` is undefined
                let (Some(Value::Object(e)), Some(Value::Object(t))) = (args.first(), args.get(1)) else { return None };
                let out = {
                    let strings = self.sc_items(*e)?;
                    let values = self.sc_items(*t)?;
                    let part = |i: usize| strings.get(i).cloned().unwrap_or(Value::Undefined);
                    let mut out = Vec::with_capacity(values.len() * 2 + 1);
                    out.push(part(0));
                    for (n, x) in values.iter().enumerate() {
                        out.push(x.clone());
                        out.push(part(n + 1));
                    }
                    out
                };
                self.intrinsic_calls += 1;
                Some(Value::Object(self.new_array(out)))
            }
            _ => None,
        }
    }

    /// The elements of a plain array as its indexes read them (its own other properties, like
    /// a template's `raw`, do not matter): None for anything else, an array with holes or an
    /// index property of its own (getters).
    fn sc_items(&self, o: ObjId) -> Option<&Vec<Value>> {
        let obj = self.obj(o);
        let ObjKind::Array(items) = &obj.kind else { return None };
        if obj.proto != Some(ObjId(self.intr.array_proto)) || obj.props.keys().any(|k| matches!(k, PropKey::Index(_))) {
            return None;
        }
        if items.iter().any(|x| matches!(x, Value::Empty)) {
            return None;
        }
        Some(items)
    }

    /// styled-components v6 `flatten` of strings, numbers, booleans, null / undefined and
    /// plain arrays of them (nested), as the JavaScript gives it: falsish (null, undefined,
    /// false, "") -> nothing, a string -> itself, a number or `true` -> its `toString()`, an
    /// array -> its parts flattened one after the other. false = something else is in there
    /// (a function, an object, a hole, an array with own properties other than `isCss`):
    /// the JavaScript runs.
    fn sc_flatten(&self, v: &Value, out: &mut Vec<Value>, depth: u32) -> bool {
        match v {
            Value::Undefined | Value::Null | Value::Bool(false) => true,
            Value::String(s) => {
                if !s.is_empty() {
                    out.push(v.clone());
                }
                true
            }
            Value::Bool(true) => {
                out.push(Value::str("true"));
                true
            }
            Value::Number(n) => {
                out.push(Value::string(crate::numconv::num_to_str(*n)));
                true
            }
            Value::Object(o) => {
                if depth >= 32 {
                    return false;
                }
                let obj = self.obj(*o);
                let ObjKind::Array(items) = &obj.kind else { return false };
                if obj.proto != Some(ObjId(self.intr.array_proto)) {
                    return false;
                }
                // `"styledComponentId" in e`, an own `map` or `constructor`...: only the
                // `isCss` mark of the `css` helper is expected
                if obj.props.len() != 0 && !obj.props.keys().all(|k| matches!(k, PropKey::Atom(a) if self.atoms.get(a).as_str() == "isCss")) {
                    return false;
                }
                // a hole becomes an `undefined` part in the JavaScript (map keeps it,
                // concat.apply reads it as undefined): rare, leave it to the JavaScript
                if items.iter().any(|x| matches!(x, Value::Empty)) {
                    return false;
                }
                let mark = out.len();
                for x in items.iter() {
                    if !self.sc_flatten(x, out, depth + 1) {
                        out.truncate(mark);
                        return false;
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn super_call(&mut self, args: Vec<Value>) -> JsResult<Value> {
        let (callee, nt) = {
            let f = self.frames.last().unwrap();
            (f.callee, f.new_target.clone())
        };
        let Some(callee) = callee else { return self.throw_type("super() outside constructor") };
        let parent = self.obj(callee).proto;
        let Some(parent) = parent else { return self.throw_type("Super constructor null of anonymous class is not a constructor") };
        let pv = Value::Object(parent);
        if !self.is_constructor(&pv) {
            return self.throw_type("Super constructor is not a constructor");
        }
        let r = self.construct(&pv, &args, &nt);
        self.recycle_args(args);
        let r = r?;
        if !matches!(self.frames.last().unwrap().this, Value::Empty) {
            return Err(self.reference_error("Super constructor may only be called once"));
        }
        self.frames.last_mut().unwrap().this = r.clone();
        if let Value::Object(o) = r {
            self.init_fields(callee, o)?;
        }
        Ok(r)
    }

    fn make_class(&mut self, ctor: Value, heritage: Value) -> JsResult<ObjId> {
        let Value::Object(c) = ctor else { return self.throw_type("bad class") };
        let (proto_parent, ctor_parent) = match &heritage {
            Value::Empty => (Some(ObjId(self.intr.object_proto)), ObjId(self.intr.function_proto)),
            Value::Null => (None, ObjId(self.intr.function_proto)),
            Value::Object(h) => {
                if !self.is_constructor(&heritage) {
                    return self.throw_type("Class extends value is not a constructor or null");
                }
                let pp = self.get(*h, PropKey::Atom(a::PROTOTYPE))?;
                let pp = match pp {
                    Value::Object(p) => Some(p),
                    Value::Null => None,
                    _ => return self.throw_type("Class extends value does not have valid prototype property"),
                };
                (pp, *h)
            }
            _ => return self.throw_type("Class extends value is not a constructor or null"),
        };
        let proto = self.alloc(Obj::new(ObjKind::Ordinary, proto_parent));
        self.obj_mut(proto).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(ctor.clone(), HIDDEN));
        let co = self.obj_mut(c);
        co.proto = Some(ctor_parent);
        co.props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(proto), 0));
        if let ObjKind::Function(Func::Closure(cl)) = &mut co.kind {
            cl.home = Some(proto);
            cl.class_ctor = true;
            cl.derived = !matches!(heritage, Value::Empty);
        }
        Ok(proto)
    }

    fn define_method(&mut self, key: PropKey, f: Value, kind: u8, is_static: bool) {
        let st = &self.stack;
        let n = st.len();
        let (ctor, proto) = (st[n - 2].clone(), st[n - 1].clone());
        let target = if is_static { ctor } else { proto };
        let Value::Object(t) = target else { return };
        if let Value::Object(fo) = &f {
            if let ObjKind::Function(Func::Closure(c)) = &mut self.obj_mut(*fo).kind {
                c.home = Some(t);
            }
        }
        self.define_accessor_or_data(t, key, f, kind, false);
    }

    fn define_lit_method(&mut self, o: ObjId, key: PropKey, f: Value, kind: u8) {
        if let Value::Object(fo) = &f {
            if let ObjKind::Function(Func::Closure(c)) = &mut self.obj_mut(*fo).kind {
                c.home = Some(o);
            }
        }
        self.define_accessor_or_data(o, key, f, kind, true);
    }

    fn define_accessor_or_data(&mut self, t: ObjId, key: PropKey, f: Value, kind: u8, enumerable: bool) {
        let en = if enumerable { ENUMERABLE } else { 0 };
        match kind {
            0 => {
                self.obj_mut(t).props.insert(key, Prop::data(f, WRITABLE | CONFIGURABLE | en));
            }
            _ => {
                let fo = f.as_object();
                let (mut g, mut s) = (None, None);
                if let Some(p) = self.obj(t).props.get(&key) {
                    if let PropVal::Accessor(acc) = p.val {
                        g = acc.getter();
                        s = acc.setter();
                    }
                }
                if kind == 1 {
                    g = fo;
                } else {
                    s = fo;
                }
                self.obj_mut(t).props.insert(key, Prop::accessor(g, s, CONFIGURABLE | en));
            }
        }
    }

    pub fn set_function_name(&mut self, fo: ObjId, name: Value) {
        let k = PropKey::Atom(a::NAME);
        let cur = self.obj(fo).props.get(&k).map(|p| p.val.clone());
        match cur {
            Some(PropVal::Data(Value::String(s))) if s.is_empty() => {
                self.obj_mut(fo).props.insert(k, Prop::data(name, CONFIGURABLE));
            }
            None => {
                self.obj_mut(fo).props.insert(k, Prop::data(name, CONFIGURABLE));
            }
            _ => {}
        }
    }

    pub fn make_arguments(&mut self, args: Vec<Value>, callee: Option<ObjId>) -> ObjId {
        let p = ObjId(self.intr.object_proto);
        let mut o = Obj::new(ObjKind::Arguments, Some(p));
        for (i, v) in args.iter().enumerate() {
            o.props.insert(PropKey::Index(i as u32), Prop::data(v.clone(), DEFAULT_FLAGS));
        }
        o.props.insert(PropKey::Atom(a::LENGTH), Prop::data(Value::Number(args.len() as f64), HIDDEN));
        if let Some(c) = callee {
            o.props.insert(PropKey::Atom(a::CALLEE), Prop::data(Value::Object(c), HIDDEN));
        }
        let values = self.intr.array_values;
        o.props.insert(PropKey::Sym(sym::ITERATOR), Prop::data(Value::Object(ObjId(values)), HIDDEN));
        self.alloc(o)
    }

    fn get_global(&mut self, at: Atom, or_undef: bool) -> JsResult<Value> {
        if let Some((v, _)) = self.global_lex.get(&at.0) {
            if let Value::Empty = v {
                let n = self.atom_str(at);
                return Err(self.reference_error(&format!("Cannot access '{}' before initialization", n)));
            }
            return Ok(v.clone());
        }
        let g = self.global;
        let k = PropKey::Atom(at);
        // fast own lookup
        if let Some(p) = self.obj(g).props.get(&k) {
            if let PropVal::Data(v) = &p.val {
                return Ok(v.clone());
            }
        }
        if self.has_property(g, k)? {
            return self.get(g, k);
        }
        if or_undef {
            return Ok(Value::Undefined);
        }
        let n = self.atom_str(at);
        Err(self.reference_error(&format!("{} is not defined", n)))
    }

    fn set_global(&mut self, at: Atom, v: Value, strict: bool) -> JsResult<()> {
        if let Some((cur, is_const)) = self.global_lex.get_mut(&at.0) {
            if let Value::Empty = cur {
                let n = self.atom_str(at);
                return Err(self.reference_error(&format!("Cannot access '{}' before initialization", n)));
            }
            if *is_const {
                return self.throw_type("Assignment to constant variable.");
            }
            *cur = v;
            return Ok(());
        }
        let g = self.global;
        let k = PropKey::Atom(at);
        if let Some(p) = self.obj_mut(g).props.get_mut(&k) {
            let writable = p.writable();
            if let PropVal::Data(slot) = p.val {
                if writable {
                    *slot = v;
                    return Ok(());
                }
            }
        }
        if strict && !self.has_property(g, k)? {
            let n = self.atom_str(at);
            return Err(self.reference_error(&format!("{} is not defined", n)));
        }
        self.set(g, k, v, &Value::Object(g))?;
        Ok(())
    }

    /// Blocking await for top-level scripts (runs microtasks until the promise settles).
    fn await_sync(&mut self, v: Value) -> JsResult<Value> {
        let p = self.promise_resolve_value(v)?;
        for _ in 0..10000 {
            if let ObjKind::Promise(pd) = &self.obj(p).kind {
                match pd.state {
                    PromiseState::Fulfilled => return Ok(pd.value.clone()),
                    PromiseState::Rejected => return Err(pd.value.clone()),
                    PromiseState::Pending => {}
                }
            }
            if self.jobs.is_empty() {
                break;
            }
            self.run_jobs();
        }
        Ok(Value::Undefined)
    }

    fn dynamic_import(&mut self, referrer: &str, spec: &str) -> Value {
        let p = self.new_promise();
        let r = match self.module_loader {
            Some(l) => l(self, referrer, spec),
            None => Err(self.type_error("Modules are not supported")),
        };
        match r {
            Ok(ns) => {
                let _ = self.resolve_promise(p, ns);
            }
            Err(e) => self.reject_promise(p, e),
        }
        Value::Object(p)
    }

    // ------------------------------------------------------------------ public API

    /// Compiles and runs a classic script. Returns the completion value (eval) or undefined.
    pub fn eval_script(&mut self, src: &str, file: &str) -> JsResult<Value> {
        self.eval_script_opts(src, file, false)
    }

    pub fn eval_script_opts(&mut self, src: &str, file: &str, completion: bool) -> JsResult<Value> {
        let code = self.compile(src, file, false, completion)?;
        self.run_code(code, Value::Object(self.global))
    }

    pub fn compile(&mut self, src: &str, file: &str, module: bool, completion: bool) -> JsResult<Arc<FuncCode>> {
        let cacheable = self.code_cache && src.len() >= CODE_CACHE_MIN;
        let key = if cacheable { crate::util::content_hash(src.as_bytes()) } else { 0 };
        if cacheable {
            let my_epoch = self.cache_epoch;
            let life = &self.cache_life;
            let hit = CODE_CACHE
                .with(|c| {
                    c.clock += 1;
                    let clock = c.clock;
                    c.entries.iter_mut().find(|e| e.epoch <= my_epoch && e.len == src.len() && e.hash == key && e.module == module && e.completion == completion && *e.file == *file).map(|e| {
                        e.used = clock;
                        e.add_user(life);
                        e.code.clone()
                    })
                })
                .flatten();
            if let Some(code) = hit {
                self.prof.cache_hits += 1;
                count(&CC_HITS, 1);
                count(&CC_HIT_KB, src.len() / 1024);
                return Ok(code);
            }
        }
        let r = self.compile_uncached(src, file, module, completion);
        if cacheable {
            if let Ok(code) = &r {
                count(&CC_MISSES, 1);
                count(&CC_MISS_KB, src.len() / 1024);
                self.cache_publish(file, src.len(), key, module, completion, code.clone());
            }
        }
        r
    }

    /// Hands the functions this VM compiled on their first call to the code cache now, while
    /// the VM lives on (its page was left but is kept for Back, or its scripts are done):
    /// later pages of the site run them instead of compiling them again (`Drop` does the same
    /// when the VM goes away). Only while this VM's atom table extends the newest snapshot.
    /// Returns how many functions were handed over.
    pub fn share_code(&mut self) -> usize {
        if !self.code_cache || self.lazy_owned.is_empty() {
            return 0;
        }
        let (my_epoch, code_atoms) = (self.cache_epoch, self.code_atoms);
        let atoms = &self.atoms;
        let epoch = CODE_CACHE
            .with(|c| {
                if !c.on || c.epoch != my_epoch {
                    return None;
                }
                // the snapshot this table extends stays a prefix of the new one, and the new
                // one has every atom compiled code uses (not the ones made at run time)
                let keep = code_atoms.max(c.atoms.as_ref().map(|a| a.len()).unwrap_or(0));
                if keep > ATOM_SNAPSHOT_MAX {
                    return None;
                }
                let mut snap = atoms.clone();
                snap.truncate(keep);
                c.atoms = Some(snap);
                c.epoch += 1;
                Some(c.epoch)
            })
            .flatten();
        let Some(e) = epoch else { return 0 };
        self.cache_epoch = e;
        let mut n = 0;
        for stub in self.lazy_owned.drain(..) {
            if let Some(l) = &stub.lazy {
                if l.slot.share(self.serial, e) {
                    n += 1;
                }
            }
        }
        n
    }

    /// Stores freshly compiled code in the shared cache. Only a VM whose atom table
    /// extends the newest snapshot may publish, so snapshots stay one linear chain.
    fn cache_publish(&mut self, file: &str, len: usize, hash: u64, module: bool, completion: bool, code: Arc<FuncCode>) {
        let atoms = &self.atoms;
        let life = &self.cache_life;
        let my_epoch = self.cache_epoch;
        let published = CODE_CACHE
            .with(|c| {
                if !c.on || c.epoch != my_epoch {
                    return None;
                }
                c.epoch += 1;
                c.clock += 1;
                c.atoms = Some(atoms.clone());
                let (epoch, clock) = (c.epoch, c.clock);
                c.entries.push(CacheEntry { file: String::from(file), len, hash, module, completion, epoch, used: clock, code, users: alloc::vec![Arc::downgrade(life)] });
                c.evict(CODE_BUDGET.load(core::sync::atomic::Ordering::Relaxed));
                Some(epoch)
            })
            .flatten();
        if let Some(e) = published {
            self.cache_epoch = e;
            // the snapshot has every atom the lazy functions compiled so far use: later
            // pages may run them
            for stub in self.lazy_owned.drain(..) {
                if let Some(l) = &stub.lazy {
                    l.slot.share(self.serial, e);
                }
            }
        }
    }

    fn compile_uncached(&mut self, src: &str, file: &str, module: bool, completion: bool) -> JsResult<Arc<FuncCode>> {
        let c0 = self.prof.clock();
        let t0 = self.prof.now();
        let prog = match crate::parser::parse_program_opts(src, module, crate::lazy::lazy_compile()) {
            Ok(p) => p,
            Err(e) => {
                return Err(self.syntax_error(&format!("{} ({}:{})", e.msg, file, e.line)));
            }
        };
        let t1 = self.prof.now();
        let opts = crate::compiler::CompileOpts { is_module: module, completion, file: Arc::from(file) };
        let r = match crate::compiler::compile_program(&prog, Arc::from(src), &mut self.atoms, &opts) {
            Ok(c) => Ok(c),
            Err(e) => Err(self.syntax_error(&format!("{} ({}:{})", e.msg, file, e.line))),
        };
        self.code_atoms = self.atoms.len();
        if self.prof.on {
            let t2 = self.prof.now();
            drop(prog);
            let t3 = self.prof.now();
            self.prof.scripts += 1;
            self.prof.src_bytes += src.len() as u64;
            self.prof.parse_us += t1.saturating_sub(t0);
            self.prof.compile_us += t2.saturating_sub(t1);
            self.prof.drop_us += t3.saturating_sub(t2);
            // samples only measure running code, not parse/compile/drop
            self.prof.last_sample_us = t3;
        } else {
            drop(prog);
        }
        crate::prof::add_load_us(self.prof.clock().saturating_sub(c0));
        r
    }

    fn prof_native(&mut self, fo: ObjId, t0: u64) {
        let dt = self.prof.now().saturating_sub(t0);
        self.prof.native_calls += 1;
        self.prof.native_us += dt;
        let e = self.prof.natives.entry(fo.0).or_insert((0, 0));
        e.0 += 1;
        e.1 += dt;
    }

    /// Host (DOM) property access timing, see ops.rs.
    pub fn prof_host(&mut self, t0: u64) {
        if t0 != 0 {
            self.prof.host_calls += 1;
            self.prof.host_us += self.prof.now().saturating_sub(t0);
        }
    }

    /// Profiler summary lines since the last reset (then resets).
    pub fn prof_report(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let p = &self.prof;
        out.push(format!(
            "parse {} ms, compile {} ms, drop AST {} ms ({} scripts, {} KB, {} from code cache) | natives {} calls {} ms | DOM props {} calls {} ms | alloc {} objs, {} envs | gc {} x {} ms | ~{}K steps",
            p.parse_us / 1000,
            p.compile_us / 1000,
            p.drop_us / 1000,
            p.scripts,
            p.src_bytes / 1024,
            p.cache_hits,
            p.native_calls,
            p.native_us / 1000,
            p.host_calls,
            p.host_us / 1000,
            p.objs,
            p.envs,
            p.gcs,
            p.gc_us / 1000,
            p.steps / 1000
        ));
        let mut nat: Vec<(u32, u32, u64)> = p.natives.iter().map(|(k, v)| (*k, v.0, v.1)).collect();
        nat.sort_by(|a, b| b.2.cmp(&a.2));
        let key = self.key_str("name");
        let mut line = String::from("top natives:");
        for (id, calls, us) in nat.iter().take(10) {
            let mut name = String::from("?");
            if let Some(Some(o)) = self.objs.get(*id as usize) {
                if let Some(pr) = o.props.get(&key) {
                    if let PropVal::Data(Value::String(s)) = &pr.val {
                        name = String::from(s.as_str());
                    }
                }
            }
            line.push_str(&format!(" {} x{} {}ms,", name, calls, us / 1000));
        }
        out.push(line);
        out.push(format!("native intrinsics (emotion hash, nacl field multiply, styled-components helpers): {} calls so far", self.intrinsic_calls));
        out.push(format!("top ops (sampled): {}", self.prof.top_ops(10)));
        for f in self.prof.top_funcs(12) {
            out.push(format!("hot fn: {}", f));
        }
        #[cfg(feature = "opstats")]
        out.extend(self.prof.opstats.report(40));
        #[cfg(feature = "opstats")]
        out.extend(crate::object::propstats::report());
        self.prof.reset();
        out
    }

    pub fn run_code(&mut self, code: Arc<FuncCode>, this: Value) -> JsResult<Value> {
        let saved = alloc::vec![Value::Undefined; code.nlocals as usize];
        let kind = if code.is_async { FrameKind::Resumable } else { FrameKind::Normal };
        let frame = Frame { code, pc: 0, args_at: 0, argc: 0, base: 0, ret_at: 0, env: None, this, callee: None, new_target: Value::Undefined, home: None, handlers: Vec::new(), kind, saved };
        if kind == FrameKind::Resumable {
            return self.start_async(frame);
        }
        let base = self.frames.len();
        self.unstash(frame);
        let r = self.run(base);
        match r {
            Ok(Exit::Return(v)) => Ok(v),
            Ok(_) => Ok(Value::Undefined),
            Err(e) => Err(e),
        }
    }

    /// Compiles an ES module; `code.deps` lists its import sources.
    pub fn compile_module(&mut self, src: &str, url: &str) -> JsResult<Arc<FuncCode>> {
        self.compile(src, url, true, false)
    }

    /// Runs a compiled module with its namespace object, import.meta and the
    /// namespaces of `code.deps` (same order). Returns the evaluation promise.
    pub fn eval_module(&mut self, code: Arc<FuncCode>, ns: ObjId, meta: ObjId, deps: Vec<Value>) -> JsResult<Value> {
        let mut args = alloc::vec![Value::Object(ns), Value::Object(meta)];
        args.extend(deps);
        self.module_args = args;
        let r = self.run_code(code, Value::Undefined);
        self.module_args.clear();
        r
    }

    /// Starts a new task (resets the step budget).
    pub fn begin_task(&mut self, budget: u64) {
        if self.prof.on {
            self.prof.last_sample_us = self.prof.now();
        }
        self.budget = budget;
        self.steps = 0;
        self.check_at = 0;
        self.terminated = false;
        self.oom = false;
        self.task_gcs = 0;
        self.task_gc_us = 0;
        self.task_t0_us = self.clock_us();
    }

    pub fn debug_value(&self, v: &Value) -> String {
        match v {
            Value::Undefined | Value::Empty => String::from("undefined"),
            Value::Null => String::from("null"),
            Value::Bool(b) => String::from(if *b { "true" } else { "false" }),
            Value::Number(n) => crate::numconv::num_to_str(*n),
            Value::String(s) => {
                let t: String = s.as_str().chars().take(40).collect();
                format!("\"{}\"", t)
            }
            Value::Symbol(_) => String::from("Symbol()"),
            Value::BigInt(b) => format!("{}n", b.to_string_radix(10)),
            Value::Object(o) => match &self.obj(*o).kind {
                ObjKind::Function(_) => {
                    let n = match self.obj(*o).props.get(&PropKey::Atom(a::NAME)) {
                        Some(PropRef { val: PropVal::Data(Value::String(s)), .. }) => String::from(s.as_str()),
                        _ => String::new(),
                    };
                    format!("function {}", n)
                }
                ObjKind::Array(_) => String::from("[object Array]"),
                _ => String::from("[object Object]"),
            },
        }
    }
}

pub fn js_mod(x: f64, y: f64) -> f64 {
    if y == 0.0 || x.is_infinite() || x.is_nan() || y.is_nan() {
        return f64::NAN;
    }
    if y.is_infinite() {
        return x;
    }
    if x == 0.0 {
        return x;
    }
    // integer fast path
    if x == (x as i32) as f64 && y == (y as i32) as f64 && y != 0.0 {
        let r = (x as i32).wrapping_rem(y as i32) as f64;
        if r == 0.0 && x < 0.0 {
            return -0.0;
        }
        return r;
    }
    libm::fmod(x, y)
}

pub fn js_pow(x: f64, y: f64) -> f64 {
    if y.is_nan() {
        return f64::NAN;
    }
    if y == 0.0 {
        return 1.0;
    }
    if (x == 1.0 || x == -1.0) && y.is_infinite() {
        return f64::NAN;
    }
    libm::pow(x, y)
}

#[allow(dead_code)]
fn _vec_unused() -> Vec<u8> {
    vec![]
}

// ---------------------------------------------------------------- compiled-code cache

/// Scripts smaller than this are cheap to parse and are not cached.
const CODE_CACHE_MIN: usize = 4 * 1024;
/// Source bytes the cache keeps (its compiled code takes about as much again); the host
/// sizes it by its free memory (`set_code_cache_budget`), 3 MB until it does.
static CODE_BUDGET: core::sync::atomic::AtomicUsize = core::sync::atomic::AtomicUsize::new(3 * 1024 * 1024);
/// A snapshot with more atoms than this starts the cache over (every site adds its own
/// names; a new VM copies the snapshot).
const ATOM_SNAPSHOT_MAX: usize = 200_000;

struct CacheEntry {
    file: String,
    len: usize,
    hash: u64,
    module: bool,
    completion: bool,
    /// atom snapshot epoch the code's atom ids belong to
    epoch: u32,
    used: u32,
    code: Arc<FuncCode>,
    /// the VMs that run this script (`Vm::cache_life`): while one lives the entry costs
    /// nothing extra (that page holds the code anyway) and is never dropped
    users: Vec<alloc::sync::Weak<()>>,
}

impl CacheEntry {
    fn in_use(&self) -> bool {
        self.users.iter().any(|w| w.strong_count() > 0)
    }

    fn add_user(&mut self, life: &Arc<()>) {
        self.users.retain(|w| w.strong_count() > 0);
        if !self.users.iter().any(|w| core::ptr::eq(w.as_ptr(), Arc::as_ptr(life))) {
            self.users.push(Arc::downgrade(life));
        }
    }
}

struct CodeCache {
    on: bool,
    epoch: u32,
    clock: u32,
    atoms: Option<Interner>,
    entries: Vec<CacheEntry>,
}

impl CodeCache {
    /// Least recently used scripts that no live VM runs go until those keep at most `budget`
    /// source bytes (the ones a page runs cost nothing extra and stay). Returns the source
    /// bytes dropped.
    fn evict(&mut self, budget: usize) -> usize {
        let mut idle: usize = self.entries.iter().filter(|e| !e.in_use()).map(|e| e.len).sum();
        let mut dropped = 0;
        while idle > budget {
            let Some(i) = self.entries.iter().enumerate().filter(|(_, e)| !e.in_use()).min_by_key(|(_, e)| e.used).map(|(i, _)| i) else { break };
            let e = self.entries.remove(i);
            idle -= e.len;
            dropped += e.len;
        }
        dropped
    }

    /// Everything goes; VMs made before keep their own code (new epoch).
    fn reset(&mut self) {
        self.entries.clear();
        self.atoms = None;
        self.epoch += 1;
    }
}

/// Tiny try-lock (never spins): a busy cache is simply skipped.
struct CacheCell {
    busy: core::sync::atomic::AtomicBool,
    v: core::cell::UnsafeCell<CodeCache>,
}

unsafe impl Sync for CacheCell {}

impl CacheCell {
    fn with<R>(&self, f: impl FnOnce(&mut CodeCache) -> R) -> Option<R> {
        use core::sync::atomic::Ordering;
        if self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            return None;
        }
        let r = f(unsafe { &mut *self.v.get() });
        self.busy.store(false, Ordering::Release);
        Some(r)
    }
}

static CODE_CACHE: CacheCell = CacheCell {
    busy: core::sync::atomic::AtomicBool::new(false),
    v: core::cell::UnsafeCell::new(CodeCache { on: false, epoch: 0, clock: 0, atoms: None, entries: Vec::new() }),
};

/// Host switch for the compiled-code cache shared by VMs made with `Vm::new_cached`
/// (a browser re-running the same site scripts on every page). Off clears it.
pub fn set_code_cache(on: bool) {
    CODE_CACHE.with(|c| {
        c.on = on;
        if !on {
            c.reset();
        }
    });
}

/// How many source bytes of scripts the cache may keep (the host: from its free memory).
/// A smaller budget drops the least recently used scripts at once.
pub fn set_code_cache_budget(src_bytes: usize) {
    CODE_BUDGET.store(src_bytes, core::sync::atomic::Ordering::Relaxed);
    CODE_CACHE.with(|c| c.evict(src_bytes));
}

/// Memory is short: drops the least recently used scripts until at most `src_bytes` of
/// source are kept. Returns the source bytes dropped (their code goes when no page runs it).
pub fn code_cache_trim(src_bytes: usize) -> usize {
    CODE_CACHE.with(|c| c.evict(src_bytes)).unwrap_or(0)
}

/// (entries, cached source KB, atom snapshot size) for diagnostics.
pub fn code_cache_stats() -> (usize, usize, usize) {
    CODE_CACHE.with(|c| (c.entries.len(), c.entries.iter().map(|e| e.len).sum::<usize>() / 1024, c.atoms.as_ref().map(|a| a.len()).unwrap_or(0))).unwrap_or((0, 0, 0))
}

/// Source KB of the cached scripts no live VM runs: what only the cache holds (the budget
/// counts these). None = the cache is busy.
pub fn code_cache_idle_kb() -> Option<usize> {
    CODE_CACHE.with(|c| c.entries.iter().filter(|e| !e.in_use()).map(|e| e.len).sum::<usize>() / 1024)
}

static CC_HITS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static CC_HIT_KB: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static CC_MISSES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
static CC_MISS_KB: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

fn count(c: &core::sync::atomic::AtomicU32, n: usize) {
    c.store(c.load(core::sync::atomic::Ordering::Relaxed).wrapping_add(n as u32), core::sync::atomic::Ordering::Relaxed);
}

/// Scripts taken from the code cache and compiled because it did not have them, since the
/// start: (hits, their source KB, misses, their source KB). The host logs the change per page.
pub fn code_cache_counts() -> (u32, u32, u32, u32) {
    use core::sync::atomic::Ordering::Relaxed;
    (CC_HITS.load(Relaxed), CC_HIT_KB.load(Relaxed), CC_MISSES.load(Relaxed), CC_MISS_KB.load(Relaxed))
}

