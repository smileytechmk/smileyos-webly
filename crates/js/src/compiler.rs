//! AST -> bytecode.
//!
//! Scopes: every binding lives either in a frame register (`Local`) or, when a nested
//! function may reference it (parser's `inner_refs`), in a heap environment slot
//! (`Env`). Script top-level bindings are `Global`.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;

use crate::ast::*;
use crate::atoms::Interner;
use crate::lazy::{LazyCode, LazySlot, Names, SnapNode};
use crate::bytecode::{CodeKind, Const, FuncCode, Op};
use crate::util::{fx_map, FxMap};
use crate::value::JsStr;
use crate::visit;

#[derive(Debug, Clone)]
pub struct CompileError {
    pub msg: String,
    pub line: u32,
}

type CResult<T> = Result<T, CompileError>;

#[derive(Clone, Copy, PartialEq, Debug)]
enum BKind {
    Var,
    Let,
    Const,
    Func,
    Param,
    ClassInner,
    This,
    Arguments,
    Private,
}

impl BKind {
    fn to_u8(self) -> u8 {
        match self {
            BKind::Var => 0,
            BKind::Let => 1,
            BKind::Const => 2,
            BKind::Func => 3,
            BKind::Param => 4,
            BKind::ClassInner => 5,
            BKind::This => 6,
            BKind::Arguments => 7,
            BKind::Private => 8,
        }
    }

    fn from_u8(b: u8) -> BKind {
        match b {
            1 => BKind::Let,
            2 => BKind::Const,
            3 => BKind::Func,
            4 => BKind::Param,
            5 => BKind::ClassInner,
            6 => BKind::This,
            7 => BKind::Arguments,
            8 => BKind::Private,
            _ => BKind::Var,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Loc {
    Local(u16),
    Env(u16),
    Global,
}

struct Binding {
    name: Name,
    kind: BKind,
    loc: Loc,
}

struct Scope {
    bindings: Vec<Binding>,
    /// name -> index of its (last) binding in `bindings`; minified bundles have scopes with
    /// thousands of names and a linear scan per lookup made compile O(n^2) (YouTube: 206M
    /// name compares, ~2 s). Small scopes still scan linearly.
    index: FxMap<Name, u32>,
    has_env: bool,
    env_size: u16,
    fn_depth: usize,
    is_fn: bool,
    local_base: u16,
    /// this scope as seen by lazy functions defined in it (made on first need)
    snap: Option<Arc<SnapNode>>,
}

/// Scopes with up to this many bindings are searched one by one; `index` is built when a
/// scope grows past it (most scopes never do).
const SCOPE_SCAN_MAX: usize = 8;

impl Scope {
    fn find(&self, name: &str) -> Option<&Binding> {
        if self.index.is_empty() {
            return self.bindings.iter().rev().find(|b| b.name == name);
        }
        self.index.get(name).map(|&i| &self.bindings[i as usize])
    }

    fn find_mut(&mut self, name: &str) -> Option<&mut Binding> {
        if self.index.is_empty() {
            return self.bindings.iter_mut().rev().find(|b| b.name == name);
        }
        match self.index.get(name) {
            Some(&i) => self.bindings.get_mut(i as usize),
            None => None,
        }
    }

    fn push(&mut self, b: Binding) {
        if !self.index.is_empty() {
            self.index.insert(b.name.clone(), self.bindings.len() as u32);
        } else if self.bindings.len() >= SCOPE_SCAN_MAX {
            // the index points at the last binding of a name, like the scan from the end
            for (i, x) in self.bindings.iter().enumerate() {
                self.index.insert(x.name.clone(), i as u32);
            }
            self.index.insert(b.name.clone(), self.bindings.len() as u32);
        }
        self.bindings.push(b);
    }
}

enum Res {
    Local(u16, BKind),
    Env(u8, u16, BKind),
    Global,
}

enum Ctl<'a> {
    Jump(JumpCtx),
    TryCatch,
    TryFinally(&'a [Stmt]),
    Env,
}

struct JumpCtx {
    labels: Vec<String>,
    is_loop: bool,
    is_switch: bool,
    breaks: Vec<usize>,
    continues: Vec<usize>,
    /// 0 none, 1 for-of (IterClose), 2 for-in (Pop)
    iter: u8,
}

struct FnState<'a> {
    ops: Vec<Op>,
    consts: Vec<Const>,
    str_map: FxMap<String, u32>,
    lines: Vec<(u32, u32, u32)>,
    next_local: u16,
    max_locals: u16,
    kind: CodeKind,
    is_async: bool,
    is_generator: bool,
    strict: bool,
    captured: &'a NameSet,
    all_captured: bool,
    ctl: Vec<Ctl<'a>>,
    /// optional-chain patch lists: (op index, extra values to drop)
    opt: Vec<Vec<(usize, u8)>>,
    completion: Option<u16>,
    scope_base: usize,
    temps: u16,
}

pub struct Compiler<'a, 'i> {
    atoms: &'i mut Interner,
    src: Arc<str>,
    file: Arc<str>,
    fs: Vec<FnState<'a>>,
    scopes: Vec<Scope>,
    is_module: bool,
    line: u32,
    pending_labels: Vec<String>,
    /// enclosing `with` statements: (hidden binding name, scope index), innermost last.
    /// Kept across function boundaries so closures inside `with` see the object.
    withs: Vec<(String, usize)>,
    module: Option<ModInfo>,
    /// lazy compile: the scopes around the function being compiled (heap envs only)
    outer: Option<Arc<SnapNode>>,
    /// the script's skel names (stubs carry them)
    names: Option<Arc<Names>>,
}

/// Module compilation state: imports read through dependency namespaces, writes to
/// exported bindings mirrored onto this module's namespace object.
struct ModInfo {
    deps: Vec<String>,
    /// local name -> (dep index, imported name; None = the namespace itself)
    imports: FxMap<String, (usize, Option<String>)>,
    /// local name -> exported names
    exports: FxMap<String, Vec<String>>,
    /// (dep, imported, exported) for `export { a as b } from`
    reexports: Vec<(usize, String, String)>,
    /// `export * from` deps / `export * as ns from`
    star: Vec<usize>,
    star_ns: Vec<(usize, String)>,
    scope: usize,
    /// prologue done (exports can be mirrored)
    ready: bool,
}

pub struct CompileOpts {
    pub is_module: bool,
    /// eval code: the script returns the completion value of its last expression statement
    pub completion: bool,
    pub file: Arc<str>,
}

pub fn compile_program(prog: &Program, src: Arc<str>, atoms: &mut Interner, opts: &CompileOpts) -> CResult<Arc<FuncCode>> {
    let mut c = Compiler {
        atoms,
        src,
        file: opts.file.clone(),
        fs: Vec::new(),
        scopes: Vec::new(),
        is_module: opts.is_module,
        line: 1,
        pending_labels: Vec::new(),
        withs: Vec::new(),
        module: None,
        outer: None,
        names: prog.names.clone(),
    };
    c.compile_script(&prog.func, opts)
}

/// Compiles a lazy function after its re-parse (`parser::parse_lazy`): `chain` = the scopes
/// it was defined in, `name` = the name the stub was given.
pub fn compile_lazy(func: &Function, src: Arc<str>, file: Arc<str>, atoms: &mut Interner, chain: Option<Arc<SnapNode>>, names: Arc<Names>, name: &str) -> CResult<Arc<FuncCode>> {
    let empty = crate::util::fx_set();
    let mut c = Compiler {
        atoms,
        src,
        file,
        fs: Vec::new(),
        scopes: Vec::new(),
        is_module: false,
        line: 1,
        pending_labels: Vec::new(),
        withs: Vec::new(),
        module: None,
        outer: chain,
        names: Some(names),
    };
    // wrapper state so compile_function has a parent (no scope: the outer chain follows)
    c.fs.push(FnState::new(&empty, CodeKind::Script, false, false, func.strict, 0));
    let idx = c.compile_function(func, Some(name))?;
    let st = c.fs.pop().unwrap();
    match st.consts.into_iter().nth(idx as usize) {
        Some(Const::Func(code)) => Ok(code),
        _ => Err(CompileError { msg: String::from("lazy compile failed"), line: 0 }),
    }
}

/// Compiles a function parsed by `new Function(...)` as a top-level (global-scoped) function.
pub fn compile_function_ctor(f: &Function, src: Arc<str>, atoms: &mut Interner) -> CResult<Arc<FuncCode>> {
    let empty = crate::util::fx_set();
    let mut c = Compiler {
        atoms,
        src,
        file: Arc::from("Function"),
        fs: Vec::new(),
        scopes: Vec::new(),
        is_module: false,
        line: 1,
        pending_labels: Vec::new(),
        withs: Vec::new(),
        module: None,
        outer: None,
        names: None,
    };
    // wrapper state so compile_function has a parent
    c.fs.push(FnState::new(&empty, CodeKind::Script, false, false, false, 0));
    c.scopes.push(Scope { bindings: Vec::new(), index: fx_map(), has_env: false, env_size: 0, fn_depth: 0, is_fn: true, local_base: 0, snap: None });
    let idx = c.compile_function(f, None)?;
    let st = c.fs.pop().unwrap();
    match st.consts.into_iter().nth(idx as usize) {
        Some(Const::Func(code)) => Ok(code),
        _ => Err(CompileError { msg: String::from("compile failed"), line: 0 }),
    }
}

impl<'a> FnState<'a> {
    fn new(captured: &'a NameSet, kind: CodeKind, is_async: bool, is_gen: bool, strict: bool, scope_base: usize) -> FnState<'a> {
        FnState {
            ops: Vec::new(),
            consts: Vec::new(),
            str_map: fx_map(),
            lines: Vec::new(),
            next_local: 0,
            max_locals: 0,
            kind,
            is_async,
            is_generator: is_gen,
            strict,
            captured,
            all_captured: false,
            ctl: Vec::new(),
            opt: Vec::new(),
            completion: None,
            scope_base,
            temps: 0,
        }
    }
}

fn is_anon_fn(e: &Expr) -> bool {
    match e {
        Expr::Function(f) => f.name.is_none(),
        Expr::Arrow(_) => true,
        Expr::Class(c) => c.name.is_none(),
        _ => false,
    }
}

impl<'a, 'i> Compiler<'a, 'i> {
    // ------------------------------------------------------------ emit helpers

    fn f(&mut self) -> &mut FnState<'a> {
        self.fs.last_mut().unwrap()
    }

    fn emit(&mut self, op: Op) -> usize {
        let f = self.fs.last_mut().unwrap();
        f.ops.push(op);
        f.ops.len() - 1
    }

    fn here(&self) -> u32 {
        self.fs.last().unwrap().ops.len() as u32
    }

    fn patch(&mut self, at: usize, target: u32) {
        let f = self.fs.last_mut().unwrap();
        let op = &mut f.ops[at];
        *op = match *op {
            Op::Jump(_) => Op::Jump(target),
            Op::JumpIfFalse(_) => Op::JumpIfFalse(target),
            Op::JumpIfTrue(_) => Op::JumpIfTrue(target),
            Op::JumpIfFalseKeep(_) => Op::JumpIfFalseKeep(target),
            Op::JumpIfTrueKeep(_) => Op::JumpIfTrueKeep(target),
            Op::JumpIfNotNullishKeep(_) => Op::JumpIfNotNullishKeep(target),
            Op::JumpIfNullish(_) => Op::JumpIfNullish(target),
            Op::CaseJump(_) => Op::CaseJump(target),
            Op::TryPush(_) => Op::TryPush(target),
            Op::IterNext(_) => Op::IterNext(target),
            Op::ForInNext(_) => Op::ForInNext(target),
            Op::YieldStarStep(_) => Op::YieldStarStep(target),
            Op::IterResultDone(_) => Op::IterResultDone(target),
            o @ (Op::GetWith(ci) | Op::SetWith(ci)) => {
                if let Some(Const::With(_, t)) = f.consts.get_mut(ci as usize) {
                    *t = target;
                }
                o
            }
            o => o,
        };
    }

    /// `with` lookups keep (atom, jump target) in the const pool (`Op` stays 8 bytes).
    fn with_const(&mut self, atom: u32) -> u32 {
        let f = self.fs.last_mut().unwrap();
        let i = f.consts.len() as u32;
        f.consts.push(Const::With(atom, 0));
        i
    }

    fn patch_here(&mut self, at: usize) {
        let h = self.here();
        self.patch(at, h);
    }

    fn err<T>(&self, msg: &str) -> CResult<T> {
        Err(CompileError { msg: String::from(msg), line: self.line })
    }

    fn atom(&mut self, s: &str) -> u32 {
        self.atoms.intern(s).0
    }

    fn str_const(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.f().str_map.get(s) {
            return i;
        }
        let f = self.fs.last_mut().unwrap();
        let i = f.consts.len() as u32;
        f.consts.push(Const::Str(JsStr::new(s)));
        f.str_map.insert(String::from(s), i);
        i
    }

    fn push_str(&mut self, s: &str) {
        let i = self.str_const(s);
        self.emit(Op::Str(i));
    }

    fn alloc_local(&mut self) -> u16 {
        let f = self.f();
        let r = f.next_local;
        f.next_local += 1;
        if f.next_local > f.max_locals {
            f.max_locals = f.next_local;
        }
        r
    }

    fn alloc_temp(&mut self) -> u16 {
        let r = self.alloc_local();
        self.f().temps += 1;
        r
    }

    fn free_temp(&mut self) {
        let f = self.f();
        f.temps -= 1;
        f.next_local -= 1;
    }

    fn fn_depth(&self) -> usize {
        self.fs.len() - 1
    }

    fn is_captured(&self, name: &str) -> bool {
        let f = self.fs.last().unwrap();
        f.all_captured || f.captured.contains(name)
    }

    // ------------------------------------------------------------ scopes

    fn push_scope(&mut self, is_fn: bool) {
        let base = self.fs.last().unwrap().next_local;
        let depth = self.fn_depth();
        self.scopes.push(Scope { bindings: Vec::new(), index: fx_map(), has_env: false, env_size: 0, fn_depth: depth, is_fn, local_base: base, snap: None });
    }

    /// Declares a binding in the innermost scope. Env bindings only get a slot here; the
    /// caller must emit PushEnv after all declarations (see `open_env`).
    fn declare(&mut self, name: &str, kind: BKind, force_env: bool) -> Loc {
        if let Some(b) = self.scopes.last().unwrap().find(name) {
            // redeclaration (var + function etc.): keep the existing slot
            let loc = b.loc;
            if kind == BKind::Func || kind == BKind::Let || kind == BKind::Const || kind == BKind::ClassInner {
                let sc = self.scopes.last_mut().unwrap();
                if let Some(b) = sc.find_mut(name) {
                    if b.kind != BKind::Param || kind != BKind::Func {
                        b.kind = kind;
                    }
                }
            }
            return loc;
        }
        let loc = if force_env || self.is_captured(name) {
            let sc = self.scopes.last_mut().unwrap();
            let slot = sc.env_size;
            sc.env_size += 1;
            sc.has_env = true;
            Loc::Env(slot)
        } else {
            Loc::Local(self.alloc_local())
        };
        self.scopes.last_mut().unwrap().push(Binding { name: Name::new(name), kind, loc });
        loc
    }

    fn declare_global(&mut self, name: &str, kind: BKind) {
        if self.scopes.last().unwrap().find(name).is_some() {
            return;
        }
        self.scopes.last_mut().unwrap().push(Binding { name: Name::new(name), kind, loc: Loc::Global });
    }

    /// Emits PushEnv for the innermost scope if it needs one. `undef_slots`: number of
    /// leading env slots that start as undefined (others are TDZ).
    fn open_env(&mut self) {
        let sc = self.scopes.last().unwrap();
        if !sc.has_env {
            return;
        }
        let size = sc.env_size as usize;
        let mut var_like = vec![false; size];
        for b in &sc.bindings {
            if let Loc::Env(s) = b.loc {
                var_like[s as usize] = matches!(b.kind, BKind::Var | BKind::Param | BKind::Func | BKind::This | BKind::Arguments);
            }
        }
        let prefix = var_like.iter().take_while(|v| **v).count();
        self.emit(Op::PushEnv(size as u16, prefix as u16));
        for s in prefix..size {
            if var_like[s] {
                self.emit(Op::Undef);
                self.emit(Op::SetEnv(0, s as u16));
                self.emit(Op::Pop);
            }
        }
        self.f().ctl.push(Ctl::Env);
    }

    fn close_scope(&mut self) {
        let sc = self.scopes.pop().unwrap();
        if sc.has_env {
            self.emit(Op::PopEnv);
            // remove the Env ctl entry
            if let Some(pos) = self.f().ctl.iter().rposition(|c| matches!(c, Ctl::Env)) {
                self.f().ctl.remove(pos);
            }
        }
        let f = self.f();
        f.next_local = sc.local_base + f.temps;
        if f.temps > 0 {
            // temps are LIFO above scope locals; should be zero here
            f.next_local = sc.local_base;
        }
    }

    /// Closes a scope without emitting PopEnv (the frame is going away).
    fn drop_scope(&mut self) {
        let sc = self.scopes.pop().unwrap();
        if sc.has_env {
            if let Some(pos) = self.f().ctl.iter().rposition(|c| matches!(c, Ctl::Env)) {
                self.f().ctl.remove(pos);
            }
        }
        self.f().next_local = sc.local_base;
    }

    fn resolve(&self, name: &str) -> Res {
        let mut hops: u32 = 0;
        let depth = self.fn_depth();
        for sc in self.scopes.iter().rev() {
            if let Some(b) = sc.find(name) {
                return match b.loc {
                    Loc::Local(r) => {
                        if sc.fn_depth == depth {
                            Res::Local(r, b.kind)
                        } else {
                            // not captured by analysis (shouldn't happen): fall back to global
                            Res::Global
                        }
                    }
                    Loc::Env(s) => Res::Env(hops.min(255) as u8, s, b.kind),
                    Loc::Global => Res::Global,
                };
            }
            if sc.has_env {
                hops += 1;
            }
        }
        // lazy compile: the scopes the function was defined in (every node is one env)
        let mut node = self.outer.as_deref();
        while let Some(n) = node {
            if let Some((k, s)) = n.find(name) {
                return Res::Env(hops.min(255) as u8, s, BKind::from_u8(k));
            }
            hops += 1;
            node = n.parent.as_deref();
        }
        Res::Global
    }

    /// The scopes visible here, as a lazy function defined here will see them.
    fn snapshot_chain(&mut self) -> Option<Arc<SnapNode>> {
        let mut parent = self.outer.clone();
        for i in 0..self.scopes.len() {
            if !self.scopes[i].has_env {
                continue;
            }
            if let Some(n) = &self.scopes[i].snap {
                parent = Some(n.clone());
                continue;
            }
            let mut binds: Vec<(alloc::boxed::Box<str>, u8, u16)> = Vec::new();
            for b in &self.scopes[i].bindings {
                if let Loc::Env(slot) = b.loc {
                    // a later binding of the same name in this scope wins (redeclaration
                    // keeps the slot, see `declare`)
                    if let Some(e) = binds.iter_mut().find(|e| *e.0 == *b.name) {
                        e.1 = b.kind.to_u8();
                        e.2 = slot;
                    } else {
                        binds.push((alloc::boxed::Box::from(b.name.as_str()), b.kind.to_u8(), slot));
                    }
                }
            }
            binds.sort_by(|a, b| a.0.cmp(&b.0));
            let node = Arc::new(SnapNode { parent: parent.clone(), binds: binds.into_boxed_slice() });
            self.scopes[i].snap = Some(node.clone());
            parent = Some(node);
        }
        parent
    }

    /// May a function defined here be compiled later? (no `with` around, not in a module)
    fn lazy_allowed(&self) -> bool {
        self.withs.is_empty() && self.module.is_none() && self.names.is_some()
    }

    fn needs_tdz(kind: BKind) -> bool {
        matches!(kind, BKind::Let | BKind::Const | BKind::ClassInner | BKind::This)
    }

    /// Scope index where `name` is bound (None = global).
    fn binding_scope(&self, name: &str) -> Option<usize> {
        self.scopes.iter().rposition(|sc| sc.find(name).is_some())
    }

    /// Hidden with-object bindings that can shadow `name` (innermost first).
    fn withs_for(&self, name: &str) -> Vec<String> {
        if self.withs.is_empty() {
            return Vec::new();
        }
        let bound = self.binding_scope(name);
        self.withs.iter().rev().filter(|(_, si)| bound.map(|b| b < *si).unwrap_or(true)).map(|(n, _)| n.clone()).collect()
    }

    fn emit_get_name(&mut self, name: &str) {
        let a = self.atom(name);
        let withs = self.withs_for(name);
        let mut patches = Vec::new();
        for w in withs.iter() {
            let wa = self.atom(w);
            self.emit_get_name_inner(w, wa);
            let ci = self.with_const(a);
            patches.push(self.emit(Op::GetWith(ci)));
        }
        self.emit_get_name_inner(name, a);
        for p in patches {
            self.patch_here(p);
        }
    }

    /// Like emit_get_name, but an unresolvable global gives undefined (typeof).
    fn emit_get_name_typeof(&mut self, name: &str) {
        let a = self.atom(name);
        let withs = self.withs_for(name);
        let mut patches = Vec::new();
        for w in withs.iter() {
            let wa = self.atom(w);
            self.emit_get_name_inner(w, wa);
            let ci = self.with_const(a);
            patches.push(self.emit(Op::GetWith(ci)));
        }
        if let Res::Global = self.resolve(name) {
            self.emit(Op::GetGlobalOrUndef(a));
        } else {
            self.emit_get_name_inner(name, a);
        }
        for p in patches {
            self.patch_here(p);
        }
    }

    /// An imported binding visible here: (hidden dep binding, imported name).
    fn import_of(&self, name: &str) -> Option<(String, Option<String>)> {
        let m = self.module.as_ref()?;
        let (dep, imp) = m.imports.get(name)?;
        if self.binding_scope(name) != Some(m.scope) {
            return None;
        }
        Some((format!("%dep{}", dep), imp.clone()))
    }

    /// After a store to `name` (value on the stack): mirror it onto the module namespace.
    fn export_hook(&mut self, name: &str) {
        let names = match self.module.as_ref() {
            Some(m) if (m.ready || self.fs.len() > 1) && self.binding_scope(name) == Some(m.scope) => match m.exports.get(name) {
                Some(v) => v.clone(),
                None => return,
            },
            _ => return,
        };
        for n in names {
            let sa = self.atom("%self");
            self.emit_get_name_inner("%self", sa);
            let a = self.atom(&n);
            self.emit(Op::SetExport(a));
        }
    }

    fn emit_get_name_inner(&mut self, name: &str, a: u32) {
        if let Some((dep, imp)) = self.import_of(name) {
            let da = self.atom(&dep);
            self.emit_get_name_inner(&dep, da);
            if let Some(i) = imp {
                let ia = self.atom(&i);
                self.emit(Op::GetProp(ia));
            }
            return;
        }
        match self.resolve(name) {
            Res::Local(r, k) => {
                if Self::needs_tdz(k) {
                    self.emit(Op::GetLocalChecked(r, a));
                } else {
                    self.emit(Op::GetLocal(r));
                }
            }
            Res::Env(h, s, k) => {
                if Self::needs_tdz(k) {
                    self.emit(Op::GetEnvChecked(h, s, a));
                } else {
                    self.emit(Op::GetEnv(h, s));
                }
            }
            Res::Global => {
                if name == "undefined" {
                    self.emit(Op::Undef);
                } else {
                    self.emit(Op::GetGlobal(a));
                }
            }
        }
    }

    /// Assignment to an existing binding (value on the stack, kept).
    fn emit_set_name(&mut self, name: &str) {
        let a = self.atom(name);
        let withs = self.withs_for(name);
        let mut patches = Vec::new();
        for w in withs.iter() {
            let wa = self.atom(w);
            self.emit_get_name_inner(w, wa);
            let ci = self.with_const(a);
            patches.push(self.emit(Op::SetWith(ci)));
        }
        self.emit_set_name_inner(name, a);
        for p in patches {
            self.patch_here(p);
        }
    }

    fn emit_set_name_inner(&mut self, name: &str, a: u32) {
        if self.import_of(name).is_some() {
            self.emit(Op::ThrowConstAssign(a));
            return;
        }
        self.emit_set_name_inner2(name, a);
        self.export_hook(name);
    }

    fn emit_set_name_inner2(&mut self, name: &str, a: u32) {
        match self.resolve(name) {
            Res::Local(r, k) => match k {
                BKind::Const | BKind::ClassInner => {
                    self.emit(Op::ThrowConstAssign(a));
                }
                BKind::Let => {
                    self.emit(Op::SetLocalChecked(r, a));
                }
                _ => {
                    self.emit(Op::SetLocal(r));
                }
            },
            Res::Env(h, s, k) => match k {
                BKind::Const | BKind::ClassInner => {
                    self.emit(Op::ThrowConstAssign(a));
                }
                BKind::Let => {
                    self.emit(Op::SetEnvChecked(h, s, a));
                }
                _ => {
                    self.emit(Op::SetEnv(h, s));
                }
            },
            Res::Global => {
                self.emit(Op::SetGlobal(a));
            }
        }
    }

    /// Initialization of a declared binding (let/const/var/function), value kept.
    fn emit_init_name(&mut self, name: &str) {
        self.emit_init_name2(name);
        self.export_hook(name);
    }

    fn emit_init_name2(&mut self, name: &str) {
        let a = self.atom(name);
        // look only in the innermost scope that declares it
        match self.resolve(name) {
            Res::Local(r, _) => {
                self.emit(Op::SetLocal(r));
            }
            Res::Env(h, s, _) => {
                self.emit(Op::SetEnv(h, s));
            }
            Res::Global => {
                let lex = self.scopes.iter().rev().find_map(|sc| sc.find(name)).map(|b| matches!(b.kind, BKind::Let | BKind::Const | BKind::ClassInner)).unwrap_or(false);
                if lex {
                    self.emit(Op::InitGlobalLex(a));
                } else {
                    self.emit(Op::SetGlobal(a));
                }
            }
        }
    }

    // ------------------------------------------------------------ top level

    fn compile_script(&mut self, func: &'a Function, opts: &CompileOpts) -> CResult<Arc<FuncCode>> {
        let kind = if opts.is_module { CodeKind::Module } else { CodeKind::Script };
        let mut st = FnState::new(&func.inner_refs, kind, opts.is_module, false, func.strict, 0);
        st.all_captured = func.has_eval || opts.is_module;
        self.fs.push(st);
        self.push_scope(true);
        let body = &func.body;
        if opts.completion {
            let r = self.alloc_local();
            self.f().completion = Some(r);
        }
        // "this" for arrows at top level
        if func.inner_refs.contains("this") {
            self.declare("this", BKind::This, false);
        }
        if opts.is_module {
            self.module_prologue(body)?;
        } else {
            // global declarations
            let mut vars = Vec::new();
            visit::var_names(body, &mut vars);
            if !func.strict {
                visit::block_function_names(body, &mut vars, true);
            }
            let mut lex = Vec::new();
            visit::lexical_names(body, &mut lex);
            for (n, k) in &lex {
                if *k == 3 {
                    vars.push(n.clone());
                }
            }
            for v in &vars {
                self.declare_global(v, BKind::Var);
                let a = self.atom(v);
                self.emit(Op::DeclareGlobalVar(a));
            }
            for (n, k) in &lex {
                if *k == 3 {
                    continue;
                }
                let bk = match k {
                    0 => BKind::Let,
                    1 => BKind::Const,
                    _ => BKind::Let,
                };
                self.declare_global(n, bk);
                let a = self.atom(n);
                self.emit(Op::DeclareGlobalLex(a, *k == 1));
            }
            self.open_env();
            if func.inner_refs.contains("this") {
                self.emit(Op::This);
                self.emit_init_name("this");
                self.emit(Op::Pop);
            }
            // top-level function declarations
            for s in body.iter() {
                if let Stmt::Function(f) = s {
                    self.hoisted_function(f, true)?;
                }
            }
        }
        if let Some(r) = self.f().completion {
            self.emit(Op::Undef);
            self.emit(Op::SetLocal(r));
            self.emit(Op::Pop);
        }
        self.stmts(body, true)?;
        if let Some(r) = self.f().completion {
            self.emit(Op::GetLocal(r));
        } else {
            self.emit(Op::Undef);
        }
        self.emit(Op::Return);
        self.drop_scope();
        let st = self.fs.pop().unwrap();
        let mut code = self.finish_code(st, JsStr::new(""), 0, (0, self.src.len() as u32));
        if let Some(m) = self.module.as_ref() {
            code.deps = m.deps.clone();
        }
        Ok(Arc::new(code))
    }

    fn module_prologue(&mut self, body: &'a [Stmt]) -> CResult<()> {
        let scope = self.scopes.len() - 1;
        let mut m = ModInfo { deps: Vec::new(), imports: fx_map(), exports: fx_map(), reexports: Vec::new(), star: Vec::new(), star_ns: Vec::new(), scope, ready: false };
        fn dep_of(m: &mut ModInfo, src: &str) -> usize {
            match m.deps.iter().position(|d| d == src) {
                Some(i) => i,
                None => {
                    m.deps.push(String::from(src));
                    m.deps.len() - 1
                }
            }
        }
        let mut default_fns: Vec<&'a Function> = Vec::new();
        let mut default_classes: Vec<String> = Vec::new();
        for st in body.iter() {
            match st {
                Stmt::Import(d) => {
                    let dep = dep_of(&mut m, &d.source);
                    for (imp, local) in &d.specifiers {
                        m.imports.insert(String::from(local.as_str()), (dep, if imp == "*" { None } else { Some(String::from(imp.as_str())) }));
                    }
                }
                Stmt::Export(e) => match &**e {
                    ExportDecl::Decl(d) => {
                        let mut names = Vec::new();
                        visit::var_names(core::slice::from_ref(d), &mut names);
                        let mut lex = Vec::new();
                        visit::lexical_names(core::slice::from_ref(d), &mut lex);
                        names.extend(lex.into_iter().map(|x| x.0));
                        for n in names {
                            m.exports.entry(String::from(n.as_str())).or_default().push(n.into_string());
                        }
                    }
                    ExportDecl::Named(list, None) => {
                        for (local, exported) in list {
                            m.exports.entry(String::from(local.as_str())).or_default().push(String::from(exported.as_str()));
                        }
                    }
                    ExportDecl::Named(list, Some(src)) => {
                        let dep = dep_of(&mut m, src);
                        for (imp, exported) in list {
                            m.reexports.push((dep, String::from(imp.as_str()), String::from(exported.as_str())));
                        }
                    }
                    ExportDecl::All(None, src) => {
                        let dep = dep_of(&mut m, src);
                        m.star.push(dep);
                    }
                    ExportDecl::All(Some(ns), src) => {
                        let dep = dep_of(&mut m, src);
                        m.star_ns.push((dep, String::from(ns.as_str())));
                    }
                    ExportDecl::Default(Expr::Function(f)) if f.name.is_some() => {
                        let n = f.name.clone().unwrap().into_string();
                        m.exports.entry(n).or_default().push(String::from("default"));
                        default_fns.push(f);
                    }
                    ExportDecl::Default(Expr::Class(c)) if c.name.is_some() => {
                        let n = c.name.clone().unwrap().into_string();
                        m.exports.entry(n.clone()).or_default().push(String::from("default"));
                        default_classes.push(n);
                    }
                    ExportDecl::Default(_) => {}
                },
                _ => {}
            }
        }
        // hidden bindings: own namespace, import.meta, dependency namespaces
        self.declare("%self", BKind::Var, true);
        self.declare("%meta", BKind::Var, true);
        for i in 0..m.deps.len() {
            self.declare(&format!("%dep{}", i), BKind::Var, true);
        }
        let import_names: Vec<String> = m.imports.keys().cloned().collect();
        for n in &import_names {
            self.declare(n, BKind::Var, true);
        }
        for f in &default_fns {
            self.declare(f.name.as_deref().unwrap(), BKind::Func, true);
        }
        for n in &default_classes {
            self.declare(n, BKind::Let, true);
        }
        let ndeps = m.deps.len();
        self.module = Some(m);
        // declares the body's bindings, opens the env, creates hoisted functions
        self.hoist_function_scope(body, true)?;
        for f in &default_fns {
            self.hoisted_function(f, false)?;
        }
        self.emit(Op::ModuleArg(0));
        self.emit_init_name2("%self");
        self.emit(Op::Pop);
        self.emit(Op::ModuleArg(1));
        self.emit_init_name2("%meta");
        self.emit(Op::Pop);
        for i in 0..ndeps {
            self.emit(Op::ModuleArg(2 + i as u16));
            self.emit_init_name2(&format!("%dep{}", i));
            self.emit(Op::Pop);
        }
        self.module.as_mut().unwrap().ready = true;
        // hoisted values (functions, vars = undefined) are visible to importers right away
        let m = self.module.as_ref().unwrap();
        let mut early: Vec<String> = Vec::new();
        for (local, _) in m.exports.iter() {
            let hoisted = self.scopes[m.scope].find(local).map(|b| matches!(b.kind, BKind::Var | BKind::Func)).unwrap_or(false);
            if hoisted {
                early.push(local.clone());
            }
        }
        let reexports = m.reexports.clone();
        let star = m.star.clone();
        let star_ns = m.star_ns.clone();
        for local in early {
            let a = self.atom(&local);
            self.emit_get_name_inner(&local, a);
            self.export_hook(&local);
            self.emit(Op::Pop);
        }
        for d in star {
            let dn = format!("%dep{}", d);
            let da = self.atom(&dn);
            self.emit_get_name_inner(&dn, da);
            let sa = self.atom("%self");
            self.emit_get_name_inner("%self", sa);
            self.emit(Op::ExportStar);
        }
        for (d, ns) in star_ns {
            let dn = format!("%dep{}", d);
            let da = self.atom(&dn);
            self.emit_get_name_inner(&dn, da);
            let sa = self.atom("%self");
            self.emit_get_name_inner("%self", sa);
            let a = self.atom(&ns);
            self.emit(Op::SetExport(a));
            self.emit(Op::Pop);
        }
        for (d, imp, exp) in reexports {
            let dn = format!("%dep{}", d);
            let da = self.atom(&dn);
            self.emit_get_name_inner(&dn, da);
            let ia = self.atom(&imp);
            self.emit(Op::GetProp(ia));
            let sa = self.atom("%self");
            self.emit_get_name_inner("%self", sa);
            let a = self.atom(&exp);
            self.emit(Op::SetExport(a));
            self.emit(Op::Pop);
        }
        Ok(())
    }

    fn finish_code(&mut self, st: FnState<'a>, name: JsStr, nparams: u16, range: (u32, u32)) -> FuncCode {
        // code lives as long as the page: give back the spare room of the growing vectors
        let (mut ops, mut consts, mut lines) = (st.ops, st.consts, st.lines);
        crate::bytecode::fuse(&mut ops);
        ops.shrink_to_fit();
        consts.shrink_to_fit();
        lines.shrink_to_fit();
        FuncCode {
            name,
            ops,
            consts,
            lines,
            nlocals: st.max_locals,
            nparams,
            kind: st.kind,
            is_async: st.is_async,
            is_generator: st.is_generator,
            strict: st.strict,
            source: Some(self.src.clone()),
            src_range: range,
            file: self.file.clone(),
            deps: Vec::new(),
            intrinsic: crate::intrinsic::detect(&self.src, range, nparams),
            lazy: None,
        }
    }

    /// Declares var/function/lexical bindings of a function body (or module) in the
    /// current (function) scope. Emits nothing except the env open + function creation.
    fn hoist_function_scope(&mut self, body: &'a [Stmt], module: bool) -> CResult<()> {
        let mut vars = Vec::new();
        visit::var_names(body, &mut vars);
        let strict = self.f().strict;
        if !strict {
            visit::block_function_names(body, &mut vars, true);
        }
        for v in &vars {
            self.declare(v, BKind::Var, module);
        }
        let mut lex = Vec::new();
        visit::lexical_names(body, &mut lex);
        for (n, k) in &lex {
            let bk = match k {
                0 => BKind::Let,
                1 => BKind::Const,
                2 => BKind::Let,
                _ => BKind::Func,
            };
            self.declare(n, bk, module);
        }
        self.open_env();
        // TDZ for let/const locals
        self.init_tdz_locals();
        for s in body.iter() {
            match s {
                Stmt::Function(f) => self.hoisted_function(f, false)?,
                Stmt::Export(e) => {
                    if let ExportDecl::Decl(Stmt::Function(f)) = &**e {
                        self.hoisted_function(f, false)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn init_tdz_locals(&mut self) {
        let sc = self.scopes.last().unwrap();
        let regs: Vec<u16> = sc
            .bindings
            .iter()
            .filter_map(|b| match (b.loc, b.kind) {
                (Loc::Local(r), BKind::Let | BKind::Const | BKind::ClassInner) => Some(r),
                _ => None,
            })
            .collect();
        for r in regs {
            self.emit(Op::Empty);
            self.emit(Op::SetLocal(r));
            self.emit(Op::Pop);
        }
    }

    fn hoisted_function(&mut self, f: &'a Function, global: bool) -> CResult<()> {
        let name = f.name.as_deref().unwrap_or("");
        let idx = self.compile_function(f, None)?;
        self.emit(Op::Closure(idx));
        if global {
            let a = self.atom(name);
            self.emit(Op::DeclareGlobalFunc(a));
        } else {
            self.emit_init_name(name);
            self.emit(Op::Pop);
        }
        Ok(())
    }

    /// Compiles a nested function; returns its const index in the current function.
    fn compile_function(&mut self, func: &'a Function, name_override: Option<&str>) -> CResult<u32> {
        crate::vm::compile_hook();
        if let Some(sk) = &func.lazy {
            if self.lazy_allowed() {
                return Ok(self.lazy_stub(func, sk, name_override));
            }
            return self.err("internal: lazy function where it cannot be compiled later");
        }
        let kind = if func.is_arrow {
            CodeKind::Arrow
        } else {
            match func.kind {
                FnKind::Getter => CodeKind::Getter,
                FnKind::Setter => CodeKind::Setter,
                FnKind::ClassConstructor => CodeKind::ClassConstructor,
                FnKind::DerivedConstructor => CodeKind::DerivedConstructor,
                FnKind::ClassField => CodeKind::Method,
                FnKind::Normal => {
                    if func.is_method {
                        CodeKind::Method
                    } else {
                        CodeKind::Normal
                    }
                }
            }
        };
        let scope_base = self.scopes.len();
        let mut st = FnState::new(&func.inner_refs, kind, func.is_async, func.is_generator, func.strict, scope_base);
        st.all_captured = func.has_eval;
        let saved_line = self.line;
        self.fs.push(st);
        self.push_scope(true);
        let r = self.function_body(func);
        if let Err(e) = r {
            self.scopes.truncate(scope_base);
            self.fs.pop();
            return Err(e);
        }
        self.drop_scope();
        let st = self.fs.pop().unwrap();
        self.line = saved_line;
        let name = name_override.map(String::from).or_else(|| func.name.as_ref().map(|n| String::from(n.as_str()))).unwrap_or_default();
        let nparams = func.params.iter().take_while(|p| !matches!(p, Pat::Default(..))).count() as u16;
        let code = self.finish_code(st, JsStr::from_string(name), nparams, (func.src_start as u32, func.src_end as u32));
        let f = self.f();
        let idx = f.consts.len() as u32;
        f.consts.push(Const::Func(Arc::new(code)));
        Ok(idx)
    }

    fn code_kind(func: &Function) -> CodeKind {
        if func.is_arrow {
            CodeKind::Arrow
        } else {
            match func.kind {
                FnKind::Getter => CodeKind::Getter,
                FnKind::Setter => CodeKind::Setter,
                FnKind::ClassConstructor => CodeKind::ClassConstructor,
                FnKind::DerivedConstructor => CodeKind::DerivedConstructor,
                FnKind::ClassField => CodeKind::Method,
                FnKind::Normal => {
                    if func.is_method {
                        CodeKind::Method
                    } else {
                        CodeKind::Normal
                    }
                }
            }
        }
    }

    /// A stub for a lazy function: everything `make_closure` needs, no code yet.
    fn lazy_stub(&mut self, func: &Function, sk: &Arc<crate::lazy::Skel>, name_override: Option<&str>) -> u32 {
        let name = name_override.map(String::from).or_else(|| func.name.as_ref().map(|n| String::from(n.as_str()))).unwrap_or_default();
        let chain = self.snapshot_chain();
        let code = FuncCode {
            name: JsStr::from_string(name),
            ops: Vec::new(),
            consts: Vec::new(),
            lines: Vec::new(),
            nlocals: 0,
            nparams: sk.nparams,
            kind: Self::code_kind(func),
            is_async: func.is_async,
            is_generator: func.is_generator,
            strict: func.strict,
            source: Some(self.src.clone()),
            src_range: (func.src_start as u32, func.src_end as u32),
            file: self.file.clone(),
            deps: Vec::new(),
            intrinsic: 0,
            lazy: Some(alloc::boxed::Box::new(LazyCode { skel: sk.clone(), names: self.names.clone().unwrap_or_default(), chain, slot: LazySlot::new() })),
        };
        let f = self.f();
        let idx = f.consts.len() as u32;
        f.consts.push(Const::Func(Arc::new(code)));
        idx
    }

    fn function_body(&mut self, func: &'a Function) -> CResult<()> {
        // parameter names
        let mut pnames = Vec::new();
        for p in &func.params {
            visit::bound_names(p, &mut pnames);
        }
        if let Some(r) = &func.rest {
            visit::bound_names(r, &mut pnames);
        }
        for n in &pnames {
            self.declare(n, BKind::Param, false);
        }
        let is_arrow = func.is_arrow;
        let needs_this_binding = !is_arrow && func.inner_refs.contains("this");
        if needs_this_binding {
            self.declare("this", BKind::This, false);
        }
        let needs_args = !is_arrow && func.uses_arguments && !pnames.iter().any(|n| n == "arguments");
        if needs_args {
            self.declare("arguments", BKind::Arguments, false);
        }
        // body declarations
        let body: &'a [Stmt] = &func.body;
        let mut vars = Vec::new();
        visit::var_names(body, &mut vars);
        if !func.strict {
            visit::block_function_names(body, &mut vars, true);
        }
        for v in &vars {
            if !pnames.contains(v) {
                self.declare(v, BKind::Var, false);
            }
        }
        let mut lex = Vec::new();
        visit::lexical_names(body, &mut lex);
        for (n, k) in &lex {
            let bk = match k {
                0 => BKind::Let,
                1 => BKind::Const,
                2 => BKind::Let,
                _ => BKind::Func,
            };
            self.declare(n, bk, false);
        }
        self.open_env();
        self.init_tdz_locals();
        if needs_this_binding {
            if func.kind == FnKind::DerivedConstructor {
                self.emit(Op::Empty);
            } else {
                self.emit(Op::This);
            }
            self.emit_init_name("this");
            self.emit(Op::Pop);
        }
        if needs_args {
            self.emit(Op::Arguments);
            self.emit_init_name("arguments");
            self.emit(Op::Pop);
        }
        // parameters
        for (i, p) in func.params.iter().enumerate() {
            self.emit(Op::GetArg(i as u16));
            match p {
                Pat::Ident(n) => {
                    self.emit_init_name(n);
                    self.emit(Op::Pop);
                }
                _ => self.bind_pattern(p, true)?,
            }
        }
        if let Some(r) = &func.rest {
            self.emit(Op::RestArgs(func.params.len() as u16));
            self.bind_pattern(r, true)?;
        }
        // hoisted function declarations
        for s in body.iter() {
            if let Stmt::Function(f) = s {
                self.hoisted_function(f, false)?;
            }
        }
        self.stmts(body, true)?;
        // implicit return
        self.emit(Op::Undef);
        self.emit(Op::Return);
        Ok(())
    }

    // ------------------------------------------------------------ statements

    fn stmts(&mut self, stmts: &'a [Stmt], hoisted_done: bool) -> CResult<()> {
        let _ = hoisted_done;
        for s in stmts {
            self.stmt(s)?;
        }
        Ok(())
    }

    /// A block with its own lexical scope.
    fn block(&mut self, stmts: &'a [Stmt]) -> CResult<()> {
        let mut lex = Vec::new();
        visit::lexical_names(stmts, &mut lex);
        if lex.is_empty() {
            return self.stmts(stmts, false);
        }
        self.push_scope(false);
        for (n, k) in &lex {
            let bk = match k {
                0 => BKind::Let,
                1 => BKind::Const,
                2 => BKind::Let,
                _ => BKind::Func,
            };
            self.declare(n, bk, false);
        }
        self.open_env();
        self.init_tdz_locals();
        let strict = self.f().strict;
        for s in stmts {
            if let Stmt::Function(f) = s {
                self.hoisted_function(f, false)?;
                if !strict {
                    // sloppy: also assign the function-level var
                    if let Some(n) = &f.name {
                        self.emit_get_name(n);
                        self.assign_fn_scope_var(n);
                        self.emit(Op::Pop);
                    }
                }
            }
        }
        self.stmts(stmts, true)?;
        self.close_scope();
        Ok(())
    }

    /// Sloppy-mode block functions: store into the enclosing function's var binding.
    fn assign_fn_scope_var(&mut self, name: &str) {
        let depth = self.fn_depth();
        let base = self.fs.last().unwrap().scope_base;
        let mut hops: u32 = 0;
        for (i, sc) in self.scopes.iter().enumerate().rev() {
            if i < base {
                break;
            }
            if sc.is_fn && sc.fn_depth == depth {
                if let Some(b) = sc.find(name) {
                    match b.loc {
                        Loc::Local(r) => {
                            self.emit(Op::SetLocal(r));
                        }
                        Loc::Env(s) => {
                            self.emit(Op::SetEnv(hops as u8, s));
                        }
                        Loc::Global => {
                            let a = self.atom(name);
                            self.emit(Op::SetGlobal(a));
                        }
                    }
                }
                return;
            }
            if sc.has_env {
                hops += 1;
            }
        }
    }

    fn stmt(&mut self, s: &'a Stmt) -> CResult<()> {
        match s {
            Stmt::Line(l, off) => {
                self.line = *l;
                let at = self.here();
                let f = self.f();
                if f.lines.last().map(|x| (x.1, x.2)) != Some((*l, *off)) {
                    // same op index: the later statement wins
                    if f.lines.last().map(|x| x.0) == Some(at) {
                        f.lines.pop();
                    }
                    f.lines.push((at, *l, *off));
                }
            }
            Stmt::Expr(e) => {
                if self.f().completion.is_some() && self.fs.len() == 1 {
                    self.expr(e)?;
                } else {
                    self.expr_discard(e)?;
                }
                if let Some(r) = self.f().completion {
                    if self.fs.len() == 1 {
                        self.emit(Op::SetLocal(r));
                    }
                }
                self.emit(Op::Pop);
            }
            Stmt::Var(kind, decls) => {
                for d in decls {
                    match &d.init {
                        Some(init) => {
                            if let Pat::Ident(n) = &d.target {
                                self.expr_named(init, n)?;
                                if *kind == VarKind::Var {
                                    self.emit_set_var(n);
                                } else {
                                    self.emit_init_name(n);
                                }
                                self.emit(Op::Pop);
                            } else {
                                self.expr(init)?;
                                self.bind_pattern(&d.target, *kind != VarKind::Var)?;
                            }
                        }
                        None => {
                            if *kind != VarKind::Var {
                                if let Pat::Ident(n) = &d.target {
                                    self.emit(Op::Undef);
                                    self.emit_init_name(n);
                                    self.emit(Op::Pop);
                                }
                            }
                        }
                    }
                }
            }
            Stmt::Function(_) => {
                // hoisted at scope entry
            }
            Stmt::Class(c) => {
                self.class(c, None)?;
                let n = c.name.as_deref().unwrap_or("");
                self.emit_init_name(n);
                self.emit(Op::Pop);
            }
            Stmt::Return(e) => {
                match e {
                    Some(e) => self.expr(e)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                self.emit_return()?;
            }
            Stmt::If(t, c, a) => {
                self.expr(t)?;
                let j = self.emit(Op::JumpIfFalse(0));
                self.sub_stmt(c)?;
                if let Some(a) = a {
                    let j2 = self.emit(Op::Jump(0));
                    self.patch_here(j);
                    self.sub_stmt(a)?;
                    self.patch_here(j2);
                } else {
                    self.patch_here(j);
                }
            }
            Stmt::Block(b) => self.block(b)?,
            Stmt::Empty | Stmt::Debugger => {}
            Stmt::Throw(e) => {
                self.expr(e)?;
                self.emit(Op::Throw);
            }
            Stmt::While(t, body) => {
                let labels = self.take_labels();
                let start = self.here();
                self.expr(t)?;
                let j = self.emit(Op::JumpIfFalse(0));
                self.push_loop(labels, 0);
                self.sub_stmt(body)?;
                let jc = self.pop_jump();
                for c in jc.continues {
                    self.patch(c, start);
                }
                self.emit(Op::Jump(start));
                self.patch_here(j);
                for b in jc.breaks {
                    self.patch_here(b);
                }
            }
            Stmt::DoWhile(body, t) => {
                let labels = self.take_labels();
                let start = self.here();
                self.push_loop(labels, 0);
                self.sub_stmt(body)?;
                let jc = self.pop_jump();
                let cont = self.here();
                for c in jc.continues {
                    self.patch(c, cont);
                }
                self.expr(t)?;
                self.emit(Op::JumpIfTrue(start));
                for b in jc.breaks {
                    self.patch_here(b);
                }
            }
            Stmt::For { init, test, update, body } => self.for_stmt(init.as_deref(), test.as_deref(), update.as_deref(), body)?,
            Stmt::ForIn { left, right, body } => self.for_in_of(left, right, body, false, false)?,
            Stmt::ForOf { left, right, body, is_await } => self.for_in_of(left, right, body, true, *is_await)?,
            Stmt::Break(label) => self.emit_break(label.as_deref(), false)?,
            Stmt::Continue(label) => self.emit_break(label.as_deref(), true)?,
            Stmt::Labeled(l, body) => {
                self.pending_labels.push(String::from(l.as_str()));
                match &**body {
                    Stmt::For { .. } | Stmt::ForIn { .. } | Stmt::ForOf { .. } | Stmt::While(..) | Stmt::DoWhile(..) | Stmt::Labeled(..) => {
                        self.stmt(body)?;
                    }
                    _ => {
                        let labels = self.take_labels();
                        self.f().ctl.push(Ctl::Jump(JumpCtx { labels, is_loop: false, is_switch: false, breaks: Vec::new(), continues: Vec::new(), iter: 0 }));
                        self.sub_stmt(body)?;
                        let jc = self.pop_jump();
                        for b in jc.breaks {
                            self.patch_here(b);
                        }
                    }
                }
            }
            Stmt::Try { block, param, handler, finalizer } => self.try_stmt(block, param.as_deref(), handler.as_deref().map(|v| v.as_slice()), finalizer.as_deref().map(|v| v.as_slice()))?,
            Stmt::Switch(d, cases) => self.switch_stmt(d, cases)?,
            Stmt::With(obj, body) => {
                self.expr(obj)?;
                self.emit(Op::RequireObjectCoercible);
                let hidden = format!("%with{}", self.withs.len());
                self.push_scope(false);
                self.declare(&hidden, BKind::Var, true);
                self.open_env();
                let ha = self.atom(&hidden);
                self.emit_set_name_inner(&hidden, ha);
                self.emit(Op::Pop);
                let si = self.scopes.len() - 1;
                self.withs.push((hidden, si));
                let res = self.sub_stmt(body);
                self.withs.pop();
                self.close_scope();
                res?;
            }
            Stmt::Import(_) => {}
            Stmt::Export(e) => self.export_stmt(e)?,
        }
        Ok(())
    }

    fn sub_stmt(&mut self, s: &'a Stmt) -> CResult<()> {
        match s {
            // a function declaration as a lone if-body etc.: scope it like a block
            Stmt::Function(_) | Stmt::Class(_) | Stmt::Var(VarKind::Let | VarKind::Const, _) => self.block(core::slice::from_ref(s)),
            _ => self.stmt(s),
        }
    }

    /// `var x = ...` assignment (binding exists; for globals use SetGlobal).
    fn emit_set_var(&mut self, name: &str) {
        let a = self.atom(name);
        match self.resolve(name) {
            Res::Local(r, _) => {
                self.emit(Op::SetLocal(r));
            }
            Res::Env(h, s, _) => {
                self.emit(Op::SetEnv(h, s));
            }
            Res::Global => {
                self.emit(Op::SetGlobal(a));
            }
        }
        self.export_hook(name);
    }

    fn export_stmt(&mut self, e: &'a ExportDecl) -> CResult<()> {
        match e {
            ExportDecl::Decl(d) => self.stmt(d),
            ExportDecl::Default(Expr::Function(f)) if f.name.is_some() => Ok(()), // hoisted
            ExportDecl::Default(Expr::Class(c)) if c.name.is_some() => {
                self.class(c, None)?;
                self.emit_init_name(c.name.as_deref().unwrap());
                self.emit(Op::Pop);
                Ok(())
            }
            ExportDecl::Default(x) => {
                self.expr_named(x, "default")?;
                let sa = self.atom("%self");
                self.emit_get_name_inner("%self", sa);
                let a = self.atom("default");
                self.emit(Op::SetExport(a));
                self.emit(Op::Pop);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    // ---- control flow helpers

    fn take_labels(&mut self) -> Vec<String> {
        core::mem::take(&mut self.pending_labels)
    }

    fn push_loop(&mut self, labels: Vec<String>, iter: u8) {
        self.f().ctl.push(Ctl::Jump(JumpCtx { labels, is_loop: true, is_switch: false, breaks: Vec::new(), continues: Vec::new(), iter }));
    }

    fn pop_jump(&mut self) -> JumpCtx {
        match self.f().ctl.pop() {
            Some(Ctl::Jump(j)) => j,
            _ => panic!("control stack mismatch"),
        }
    }

    fn emit_break(&mut self, label: Option<&str>, is_continue: bool) -> CResult<()> {
        // find target
        let ctl_len = self.f().ctl.len();
        let mut target = None;
        for i in (0..ctl_len).rev() {
            if let Ctl::Jump(j) = &self.f().ctl[i] {
                let ok = match label {
                    Some(l) => j.labels.iter().any(|x| x == l) && (!is_continue || j.is_loop),
                    None => {
                        if is_continue {
                            j.is_loop
                        } else {
                            j.is_loop || j.is_switch
                        }
                    }
                };
                if ok {
                    target = Some(i);
                    break;
                }
            }
        }
        let Some(t) = target else { return self.err(if is_continue { "illegal continue" } else { "illegal break" }) };
        self.unwind_to(t + 1)?;
        let at = self.emit(Op::Jump(0));
        if let Ctl::Jump(j) = &mut self.f().ctl[t] {
            if is_continue {
                j.continues.push(at);
            } else {
                j.breaks.push(at);
            }
        }
        Ok(())
    }

    /// Emits the cleanup for leaving every control entry at index >= `to`.
    fn unwind_to(&mut self, to: usize) -> CResult<()> {
        let mut i = self.f().ctl.len();
        while i > to {
            i -= 1;
            match &self.f().ctl[i] {
                Ctl::Env => {
                    self.emit(Op::PopEnv);
                }
                Ctl::TryCatch => {
                    self.emit(Op::TryPop);
                }
                Ctl::TryFinally(body) => {
                    let body: &'a [Stmt] = body;
                    self.emit(Op::TryPop);
                    // run the finally block with the control stack cut at this entry
                    let saved: Vec<Ctl<'a>> = self.f().ctl.drain(i..).collect();
                    self.block(body)?;
                    self.f().ctl.extend(saved);
                }
                Ctl::Jump(j) => {
                    if j.iter == 1 {
                        self.emit(Op::IterClose);
                    } else if j.iter == 2 {
                        self.emit(Op::Pop);
                    }
                }
            }
        }
        Ok(())
    }

    fn emit_return(&mut self) -> CResult<()> {
        let needs = self.f().ctl.iter().any(|c| matches!(c, Ctl::TryFinally(_) | Ctl::TryCatch) || matches!(c, Ctl::Jump(j) if j.iter != 0));
        if needs {
            let t = self.alloc_temp();
            self.emit(Op::SetLocal(t));
            self.emit(Op::Pop);
            // keep Env entries (no PopEnv needed on return) but run finally / close iterators
            let len = self.f().ctl.len();
            let mut i = len;
            while i > 0 {
                i -= 1;
                match &self.f().ctl[i] {
                    Ctl::TryCatch => {
                        self.emit(Op::TryPop);
                    }
                    Ctl::TryFinally(body) => {
                        let body: &'a [Stmt] = body;
                        self.emit(Op::TryPop);
                        let saved: Vec<Ctl<'a>> = self.f().ctl.drain(i..).collect();
                        self.block(body)?;
                        self.f().ctl.extend(saved);
                    }
                    Ctl::Jump(j) => {
                        if j.iter == 1 {
                            // the iterator record sits under our saved value? No: value is in a temp.
                            self.emit(Op::IterClose);
                        } else if j.iter == 2 {
                            self.emit(Op::Pop);
                        }
                    }
                    Ctl::Env => {}
                }
            }
            self.emit(Op::GetLocal(t));
            self.free_temp();
        }
        self.emit(Op::Return);
        Ok(())
    }

    fn for_stmt(&mut self, init: Option<&'a ForInit>, test: Option<&'a Expr>, update: Option<&'a Expr>, body: &'a Stmt) -> CResult<()> {
        let labels = self.take_labels();
        let mut scoped = false;
        let mut per_iter_env = false;
        if let Some(ForInit::Var(k, decls)) = init {
            if *k != VarKind::Var {
                scoped = true;
                self.push_scope(false);
                let mut names = Vec::new();
                for d in decls {
                    visit::bound_names(&d.target, &mut names);
                }
                for n in &names {
                    self.declare(n, if *k == VarKind::Let { BKind::Let } else { BKind::Const }, false);
                }
                per_iter_env = self.scopes.last().unwrap().has_env && *k == VarKind::Let;
                self.open_env();
                self.init_tdz_locals();
            }
        }
        match init {
            Some(ForInit::Var(k, decls)) => {
                let st = Stmt::Var(*k, Vec::new());
                let _ = st;
                for d in decls {
                    match &d.init {
                        Some(e) => {
                            if let Pat::Ident(n) = &d.target {
                                self.expr_named(e, n)?;
                                if *k == VarKind::Var {
                                    self.emit_set_var(n);
                                } else {
                                    self.emit_init_name(n);
                                }
                                self.emit(Op::Pop);
                            } else {
                                self.expr(e)?;
                                self.bind_pattern(&d.target, *k != VarKind::Var)?;
                            }
                        }
                        None => {
                            if *k != VarKind::Var {
                                let mut names = Vec::new();
                                visit::bound_names(&d.target, &mut names);
                                for n in names {
                                    self.emit(Op::Undef);
                                    self.emit_init_name(&n);
                                    self.emit(Op::Pop);
                                }
                            }
                        }
                    }
                }
            }
            Some(ForInit::Expr(e)) => {
                self.expr(e)?;
                self.emit(Op::Pop);
            }
            None => {}
        }
        let start = self.here();
        let mut exit = None;
        if let Some(t) = test {
            self.expr(t)?;
            exit = Some(self.emit(Op::JumpIfFalse(0)));
        }
        self.push_loop(labels, 0);
        self.sub_stmt(body)?;
        let jc = self.pop_jump();
        let cont = self.here();
        for c in jc.continues {
            self.patch(c, cont);
        }
        if per_iter_env {
            self.emit(Op::CopyEnv);
        }
        if let Some(u) = update {
            self.expr_discard(u)?;
            self.emit(Op::Pop);
        }
        self.emit(Op::Jump(start));
        if let Some(x) = exit {
            self.patch_here(x);
        }
        for b in jc.breaks {
            self.patch_here(b);
        }
        if scoped {
            self.close_scope();
        }
        Ok(())
    }

    fn for_in_of(&mut self, left: &'a ForHead, right: &'a Expr, body: &'a Stmt, is_of: bool, is_await: bool) -> CResult<()> {
        let labels = self.take_labels();
        // the right side is evaluated with the head's let bindings in TDZ; we simply
        // evaluate it in the outer scope.
        self.expr(right)?;
        if is_of {
            self.emit(if is_await { Op::GetAsyncIterator } else { Op::GetIterator });
        } else {
            self.emit(Op::ForInStart);
        }
        let start = self.here();
        let next = if is_await {
            self.emit(Op::IterCallNext);
            self.emit(Op::Await);
            let j = self.emit(Op::IterResultDone(0));
            self.emit(Op::Await);
            j
        } else if is_of {
            self.emit(Op::IterNext(0))
        } else {
            self.emit(Op::ForInNext(0))
        };
        // bind the head
        let mut scoped = false;
        match left {
            ForHead::Var(VarKind::Var, p) => {
                if let Pat::Ident(n) = p {
                    self.emit_set_var(n);
                    self.emit(Op::Pop);
                } else {
                    self.bind_pattern(p, false)?;
                }
            }
            ForHead::Var(k, p) => {
                scoped = true;
                self.push_scope(false);
                let mut names = Vec::new();
                visit::bound_names(p, &mut names);
                for n in &names {
                    self.declare(n, if *k == VarKind::Let { BKind::Let } else { BKind::Const }, false);
                }
                // the value is on the stack: open env below it is fine (PushEnv doesn't touch the stack)
                self.open_env();
                self.bind_pattern(p, true)?;
            }
            ForHead::Pat(p) => {
                self.bind_pattern(p, false)?;
            }
        }
        self.push_loop(labels, if is_of { 1 } else { 2 });
        // continue must not pop the per-iteration env: it is popped at the continue target
        let env_entry = scoped && self.scopes.last().unwrap().has_env;
        if env_entry {
            // move the Env ctl entry above the loop entry so break pops it but continue doesn't
            let f = self.f();
            let n = f.ctl.len();
            // ctl: [... Env, Jump] -> keep; continue unwinds to Jump+1 (no PopEnv), break
            // unwinds to Jump+1 too, then jumps to the break target which pops... we handle
            // it by emitting the PopEnv at both targets.
            let _ = n;
        }
        self.sub_stmt(body)?;
        let jc = self.pop_jump();
        let cont = self.here();
        for c in jc.continues {
            self.patch(c, cont);
        }
        if scoped {
            self.close_scope();
        }
        self.emit(Op::Jump(start));
        // break target: close iterator (for-of) / pop record (for-in)
        let brk = self.here();
        if !jc.breaks.is_empty() {
            if env_entry {
                self.emit(Op::PopEnv);
            }
            if is_of {
                self.emit(Op::IterClose);
            } else {
                self.emit(Op::Pop);
            }
            let j = self.emit(Op::Jump(0));
            for b in jc.breaks {
                self.patch(b, brk);
            }
            self.patch_here(next);
            self.emit(Op::Pop);
            self.patch_here(j);
        } else {
            self.patch_here(next);
            self.emit(Op::Pop);
        }
        Ok(())
    }

    fn try_stmt(&mut self, block: &'a [Stmt], param: Option<&'a Pat>, handler: Option<&'a [Stmt]>, finalizer: Option<&'a [Stmt]>) -> CResult<()> {
        match (handler, finalizer) {
            (Some(h), None) => {
                let tp = self.emit(Op::TryPush(0));
                self.f().ctl.push(Ctl::TryCatch);
                self.block(block)?;
                self.f().ctl.pop();
                self.emit(Op::TryPop);
                let j = self.emit(Op::Jump(0));
                self.patch_here(tp);
                self.catch_clause(param, h)?;
                self.patch_here(j);
            }
            (h, Some(fin)) => {
                let tp = self.emit(Op::TryPush(0));
                self.f().ctl.push(Ctl::TryFinally(fin));
                if let Some(h) = h {
                    // inner try/catch inside the finally region
                    let tp2 = self.emit(Op::TryPush(0));
                    self.f().ctl.push(Ctl::TryCatch);
                    self.block(block)?;
                    self.f().ctl.pop();
                    self.emit(Op::TryPop);
                    let j = self.emit(Op::Jump(0));
                    self.patch_here(tp2);
                    self.catch_clause(param, h)?;
                    self.patch_here(j);
                } else {
                    self.block(block)?;
                }
                self.f().ctl.pop();
                self.emit(Op::TryPop);
                self.block(fin)?;
                let j = self.emit(Op::Jump(0));
                // exception path: [exc] -> finally -> rethrow
                self.patch_here(tp);
                let t = self.alloc_temp();
                self.emit(Op::SetLocal(t));
                self.emit(Op::Pop);
                self.block(fin)?;
                self.emit(Op::GetLocal(t));
                self.free_temp();
                self.emit(Op::Throw);
                self.patch_here(j);
            }
            (None, None) => {}
        }
        Ok(())
    }

    fn catch_clause(&mut self, param: Option<&'a Pat>, body: &'a [Stmt]) -> CResult<()> {
        // exception value is on the stack
        match param {
            None => {
                self.emit(Op::Pop);
                self.block(body)
            }
            Some(p) => {
                self.push_scope(false);
                let mut names = Vec::new();
                visit::bound_names(p, &mut names);
                for n in &names {
                    self.declare(n, BKind::Let, false);
                }
                self.open_env();
                self.bind_pattern(p, true)?;
                self.block(body)?;
                self.close_scope();
                Ok(())
            }
        }
    }

    fn switch_stmt(&mut self, d: &'a Expr, cases: &'a [Case]) -> CResult<()> {
        let labels = self.take_labels();
        self.expr(d)?;
        // one scope for all case bodies
        let mut lex = Vec::new();
        for c in cases {
            visit::lexical_names(&c.body, &mut lex);
        }
        let scoped = !lex.is_empty();
        if scoped {
            self.push_scope(false);
            for (n, k) in &lex {
                let bk = match k {
                    0 => BKind::Let,
                    1 => BKind::Const,
                    2 => BKind::Let,
                    _ => BKind::Func,
                };
                self.declare(n, bk, false);
            }
            self.open_env();
            self.init_tdz_locals();
            for c in cases {
                for s in &c.body {
                    if let Stmt::Function(f) = s {
                        self.hoisted_function(f, false)?;
                    }
                }
            }
        }
        let mut jumps = Vec::new();
        for c in cases {
            if let Some(t) = &c.test {
                self.expr(t)?;
                jumps.push(Some(self.emit(Op::CaseJump(0))));
            } else {
                jumps.push(None);
            }
        }
        self.emit(Op::Pop);
        let to_default = self.emit(Op::Jump(0));
        self.f().ctl.push(Ctl::Jump(JumpCtx { labels, is_loop: false, is_switch: true, breaks: Vec::new(), continues: Vec::new(), iter: 0 }));
        let mut default_at = None;
        for (i, c) in cases.iter().enumerate() {
            let at = self.here();
            match jumps[i] {
                Some(j) => self.patch(j, at),
                None => default_at = Some(at),
            }
            self.stmts(&c.body, true)?;
        }
        let jc = self.pop_jump();
        let end = self.here();
        self.patch(to_default, default_at.unwrap_or(end));
        for b in jc.breaks {
            self.patch(b, end);
        }
        if scoped {
            self.close_scope();
        }
        Ok(())
    }

    // ------------------------------------------------------------ patterns

    /// Binds the value on top of the stack to a pattern (consumes it).
    /// `init`: declaration initialization (let/const/param) vs assignment.
    fn bind_pattern(&mut self, p: &'a Pat, init: bool) -> CResult<()> {
        match p {
            Pat::Ident(n) => {
                if init {
                    self.emit_init_name(n);
                } else {
                    self.emit_set_name(n);
                }
                self.emit(Op::Pop);
            }
            Pat::Expr(e) => {
                // [v] -> assign to member
                match &**e {
                    Expr::Member { obj, prop, .. } => {
                        self.expr(obj)?;
                        match prop {
                            MemberProp::Name(n) => {
                                self.emit(Op::Swap);
                                let a = self.atom(n);
                                self.emit(Op::SetProp(a));
                            }
                            MemberProp::Computed(k) => {
                                self.expr(k)?;
                                self.emit(Op::Rot3);
                                self.emit(Op::SetElem);
                            }
                            MemberProp::Private(n) => {
                                self.emit_get_name(&format!("#{}", n));
                                self.emit(Op::Rot3);
                                self.emit(Op::SetElem);
                            }
                        }
                        self.emit(Op::Pop);
                    }
                    Expr::Ident(n) => {
                        self.emit_set_name(n);
                        self.emit(Op::Pop);
                    }
                    Expr::SuperMember(prop) => {
                        self.this_value()?;
                        match prop {
                            MemberProp::Name(n) => {
                                self.emit(Op::Swap);
                                let a = self.atom(n);
                                self.emit(Op::SetSuper(a));
                            }
                            MemberProp::Computed(k) => {
                                self.expr(k)?;
                                self.emit(Op::Rot3);
                                self.emit(Op::SetSuperElem);
                            }
                            _ => return self.err("bad super"),
                        }
                        self.emit(Op::Pop);
                    }
                    _ => return self.err("invalid assignment target"),
                }
            }
            Pat::Default(t, d) => {
                self.emit(Op::Dup);
                self.emit(Op::Undef);
                self.emit(Op::StrictEq);
                let j = self.emit(Op::JumpIfFalse(0));
                self.emit(Op::Pop);
                if let Pat::Ident(n) = &**t {
                    self.expr_named(d, n)?;
                } else {
                    self.expr(d)?;
                }
                self.patch_here(j);
                self.bind_pattern(t, init)?;
            }
            Pat::Array(elems, rest) => {
                self.emit(Op::GetIterator);
                for e in elems {
                    self.emit(Op::IterValue);
                    match e {
                        None => {
                            self.emit(Op::Pop);
                        }
                        Some(p) => self.bind_pattern(p, init)?,
                    }
                }
                if let Some(r) = rest {
                    self.emit(Op::IterRest);
                    self.bind_pattern(r, init)?;
                }
                self.emit(Op::IterClose);
            }
            Pat::Object(props, rest) => {
                self.emit(Op::RequireObjectCoercible);
                let mut key_temps: Vec<Option<u16>> = Vec::new();
                for (k, v) in props {
                    self.emit(Op::Dup);
                    match k {
                        PropKey::Name(n) if is_index_name(n) => {
                            self.push_str(n);
                            self.emit(Op::ToPropertyKey);
                            self.emit(Op::GetElem);
                            key_temps.push(None);
                        }
                        PropKey::Name(n) => {
                            let a = self.atom(n);
                            self.emit(Op::GetProp(a));
                            key_temps.push(None);
                        }
                        PropKey::Computed(e) => {
                            self.expr(e)?;
                            self.emit(Op::ToPropertyKey);
                            if rest.is_some() {
                                let t = self.alloc_temp();
                                self.emit(Op::SetLocal(t));
                                key_temps.push(Some(t));
                            } else {
                                key_temps.push(None);
                            }
                            self.emit(Op::GetElem);
                        }
                        PropKey::Private(_) => return self.err("private name in pattern"),
                    }
                    if let (Pat::Default(t, d), PropKey::Name(_)) = (v, k) {
                        // name inference for `{a = function(){}}`
                        self.emit(Op::Dup);
                        self.emit(Op::Undef);
                        self.emit(Op::StrictEq);
                        let j = self.emit(Op::JumpIfFalse(0));
                        self.emit(Op::Pop);
                        if let Pat::Ident(n) = &**t {
                            self.expr_named(d, n)?;
                        } else {
                            self.expr(d)?;
                        }
                        self.patch_here(j);
                        self.bind_pattern(t, init)?;
                    } else {
                        self.bind_pattern(v, init)?;
                    }
                }
                if let Some(r) = rest {
                    let mut n = 0u16;
                    for (i, (k, _)) in props.iter().enumerate() {
                        match k {
                            PropKey::Name(s) => {
                                self.push_str(s);
                            }
                            _ => {
                                if let Some(t) = key_temps[i] {
                                    self.emit(Op::GetLocal(t));
                                }
                            }
                        }
                        n += 1;
                    }
                    self.emit(Op::ObjectRest(n));
                    for t in key_temps.iter().rev() {
                        if t.is_some() {
                            self.free_temp();
                        }
                    }
                    self.bind_pattern(r, init)?;
                } else {
                    self.emit(Op::Pop);
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ expressions

    fn expr_named(&mut self, e: &'a Expr, name: &str) -> CResult<()> {
        match e {
            Expr::Function(f) if f.name.is_none() => {
                let idx = self.compile_function(f, Some(name))?;
                self.emit(Op::Closure(idx));
            }
            Expr::Arrow(f) => {
                let idx = self.compile_function(f, Some(name))?;
                self.emit(Op::Closure(idx));
            }
            Expr::Class(c) if c.name.is_none() => {
                self.class(c, Some(name))?;
            }
            _ => self.expr(e)?,
        }
        Ok(())
    }

    fn this_value(&mut self) -> CResult<()> {
        let kind = self.f().kind;
        match kind {
            CodeKind::Arrow => {
                // lexical this
                match self.resolve("this") {
                    Res::Global => {
                        self.emit(Op::This);
                    }
                    _ => self.emit_get_name("this"),
                }
            }
            CodeKind::DerivedConstructor => {
                self.emit(Op::ThisChecked);
            }
            _ => {
                self.emit(Op::This);
            }
        }
        Ok(())
    }

    fn args(&mut self, args: &'a [ExprOrSpread]) -> CResult<Option<u8>> {
        let spread = args.iter().any(|a| matches!(a, ExprOrSpread::Spread(_))) || args.len() > 250;
        if spread {
            self.emit(Op::NewArray(args.len() as u32));
            for a in args {
                match a {
                    ExprOrSpread::Expr(e) => {
                        self.expr(e)?;
                        self.emit(Op::ArrayPush);
                    }
                    ExprOrSpread::Spread(e) => {
                        self.expr(e)?;
                        self.emit(Op::ArraySpread);
                    }
                }
            }
            Ok(None)
        } else {
            for a in args {
                if let ExprOrSpread::Expr(e) = a {
                    self.expr(e)?;
                }
            }
            Ok(Some(args.len() as u8))
        }
    }

    fn opt_jump(&mut self, extra: u8) {
        let at = self.emit(Op::JumpIfNullish(0));
        if let Some(list) = self.f().opt.last_mut() {
            list.push((at, extra));
        }
    }

    pub fn expr(&mut self, e: &'a Expr) -> CResult<()> {
        match e {
            Expr::Num(n) => {
                let n = *n;
                if n == (n as i32) as f64 && !(n == 0.0 && n.is_sign_negative()) {
                    self.emit(Op::Int(n as i32));
                } else {
                    let f = self.fs.last_mut().unwrap();
                    let i = f.consts.len() as u32;
                    f.consts.push(Const::Num(n));
                    self.emit(Op::Num(i));
                }
            }
            Expr::BigInt(s) => {
                let v = crate::bigint::BigInt::parse_literal(s).unwrap_or_else(crate::bigint::BigInt::zero);
                let f = self.fs.last_mut().unwrap();
                let i = f.consts.len() as u32;
                f.consts.push(Const::BigInt(Arc::new(v)));
                self.emit(Op::Str(i));
            }
            Expr::Str(s) => self.push_str(s),
            Expr::Template(t) => {
                let (strs, exprs) = &**t;
                self.push_str(&strs[0]);
                for (i, x) in exprs.iter().enumerate() {
                    self.expr(x)?;
                    self.emit(Op::ToStr);
                    self.emit(Op::Add);
                    if !strs[i + 1].is_empty() {
                        self.push_str(&strs[i + 1]);
                        self.emit(Op::Add);
                    }
                }
            }
            Expr::Tagged(t) => {
                let (tag, cooked, raw, exprs) = &**t;
                // callee + this
                let method = matches!(tag, Expr::Member { .. });
                if let Expr::Member { obj, prop, .. } = tag {
                    self.expr(obj)?;
                    self.emit(Op::Dup);
                    self.member_get(prop)?;
                } else {
                    self.expr(tag)?;
                }
                let f = self.fs.last_mut().unwrap();
                let idx = f.consts.len() as u32;
                f.consts.push(Const::Template(cooked.iter().map(|c| c.as_ref().map(|s| JsStr::new(s))).collect(), raw.iter().map(|s| JsStr::new(s)).collect()));
                self.emit(Op::TemplateObject(idx));
                for x in exprs {
                    self.expr(x)?;
                }
                let n = (exprs.len() + 1) as u8;
                self.emit(if method { Op::CallMethod(n) } else { Op::Call(n) });
            }
            Expr::Regex(r) => {
                let (p, fl) = &**r;
                let f = self.fs.last_mut().unwrap();
                let i = f.consts.len() as u32;
                f.consts.push(Const::Regex(JsStr::new(p), JsStr::new(fl)));
                self.emit(Op::RegExp(i));
            }
            Expr::Ident(n) => self.emit_get_name(n),
            Expr::This => self.this_value()?,
            Expr::Null => {
                self.emit(Op::Null);
            }
            Expr::Bool(b) => {
                self.emit(if *b { Op::True } else { Op::False });
            }
            Expr::Array(items) => {
                self.emit(Op::NewArray(items.len() as u32));
                for it in items {
                    match it {
                        None => {
                            self.emit(Op::ArrayHole);
                        }
                        Some(ExprOrSpread::Expr(x)) => {
                            self.expr(x)?;
                            self.emit(Op::ArrayPush);
                        }
                        Some(ExprOrSpread::Spread(x)) => {
                            self.expr(x)?;
                            self.emit(Op::ArraySpread);
                        }
                    }
                }
            }
            Expr::Object(props) => self.object_literal(props)?,
            Expr::Function(f) => {
                if let Some(name) = &f.name {
                    // named function expression: its name is visible inside
                    if f.inner_refs.contains(name.as_str()) || self.function_refs_own_name(f) {
                        self.push_scope(false);
                        self.declare(name, BKind::ClassInner, true);
                        self.open_env();
                        let idx = self.compile_function(f, None)?;
                        self.emit(Op::Closure(idx));
                        self.emit(Op::Dup);
                        self.emit(Op::SetEnv(0, 0));
                        self.emit(Op::Pop);
                        self.close_scope();
                        return Ok(());
                    }
                }
                let idx = self.compile_function(f, None)?;
                self.emit(Op::Closure(idx));
            }
            Expr::Arrow(f) => {
                let idx = self.compile_function(f, None)?;
                self.emit(Op::Closure(idx));
            }
            Expr::Class(c) => self.class(c, None)?,
            Expr::Unary(op, x) => self.unary(*op, x)?,
            Expr::Update { inc, prefix, target } => self.update(*inc, *prefix, target)?,
            Expr::Binary(op, a, b) => {
                self.expr(a)?;
                self.expr(b)?;
                self.emit(bin_op(*op));
            }
            Expr::Logical(op, a, b) => {
                self.expr(a)?;
                let j = match op {
                    LogOp::And => self.emit(Op::JumpIfFalseKeep(0)),
                    LogOp::Or => self.emit(Op::JumpIfTrueKeep(0)),
                    LogOp::Nullish => self.emit(Op::JumpIfNotNullishKeep(0)),
                };
                self.expr(b)?;
                self.patch_here(j);
            }
            Expr::Assign(op, target, value) => self.assign(*op, target, value)?,
            Expr::Cond(t, a, b) => {
                self.expr(t)?;
                let j = self.emit(Op::JumpIfFalse(0));
                self.expr(a)?;
                let j2 = self.emit(Op::Jump(0));
                self.patch_here(j);
                self.expr(b)?;
                self.patch_here(j2);
            }
            Expr::Call { callee, args, optional } => self.call(callee, args, *optional)?,
            Expr::New(callee, args) => {
                self.expr(callee)?;
                match self.args(args)? {
                    Some(n) => {
                        self.emit(Op::New(n));
                    }
                    None => {
                        self.emit(Op::NewSpread);
                    }
                }
            }
            Expr::Member { obj, prop, optional } => {
                self.expr(obj)?;
                if *optional {
                    self.opt_jump(0);
                }
                self.member_get(prop)?;
            }
            Expr::SuperMember(prop) => {
                self.this_value()?;
                match prop {
                    MemberProp::Name(n) => {
                        let a = self.atom(n);
                        self.emit(Op::GetSuper(a));
                    }
                    MemberProp::Computed(k) => {
                        self.expr(k)?;
                        self.emit(Op::GetSuperElem);
                    }
                    _ => return self.err("bad super"),
                }
            }
            Expr::SuperCall(args) => {
                match self.args(args)? {
                    Some(n) => {
                        self.emit(Op::SuperCall(n));
                    }
                    None => {
                        self.emit(Op::SuperCallSpread);
                    }
                }
                // update a captured `this` binding
                if !matches!(self.resolve("this"), Res::Global) {
                    self.emit_init_name("this");
                }
            }
            Expr::OptChain(inner) => {
                self.f().opt.push(Vec::new());
                self.expr(inner)?;
                let list = self.f().opt.pop().unwrap();
                let end_jump = self.emit(Op::Jump(0));
                let mut direct = Vec::new();
                for (at, extra) in list {
                    if extra == 0 {
                        direct.push(at);
                    } else {
                        self.patch_here(at);
                        for _ in 0..extra {
                            self.emit(Op::Swap);
                            self.emit(Op::Pop);
                        }
                        let j = self.emit(Op::Jump(0));
                        direct.push(j);
                    }
                }
                self.patch_here(end_jump);
                for at in direct {
                    self.patch_here(at);
                }
            }
            Expr::Seq(xs) => {
                for (i, x) in xs.iter().enumerate() {
                    self.expr(x)?;
                    if i + 1 < xs.len() {
                        self.emit(Op::Pop);
                    }
                }
            }
            Expr::Yield(arg, delegate) => {
                match arg {
                    Some(x) => self.expr(x)?,
                    None => {
                        self.emit(Op::Undef);
                    }
                }
                if *delegate {
                    self.emit(Op::GetIterator);
                    self.emit(Op::Undef);
                    let top = self.here();
                    let step = self.emit(Op::YieldStarStep(0));
                    self.emit(Op::Yield);
                    self.emit(Op::Jump(top));
                    self.patch_here(step);
                } else {
                    self.emit(Op::Yield);
                }
            }
            Expr::Await(x) => {
                self.expr(x)?;
                self.emit(Op::Await);
            }
            Expr::NewTarget => {
                if self.f().kind == CodeKind::Arrow {
                    self.emit(Op::Undef);
                } else {
                    self.emit(Op::NewTarget);
                }
            }
            Expr::ImportMeta if self.module.is_some() => {
                let a = self.atom("%meta");
                self.emit_get_name_inner("%meta", a);
            }
            Expr::ImportMeta => {
                self.emit(Op::ImportMeta);
            }
            Expr::Import(x) => {
                self.expr(x)?;
                self.emit(Op::DynamicImport);
            }
            Expr::PrivateIn(n, obj) => {
                self.emit_get_name(&format!("#{}", n));
                self.expr(obj)?;
                self.emit(Op::HasPrivate);
            }
            Expr::Spread(_) => return self.err("unexpected spread"),
        }
        Ok(())
    }

    fn function_refs_own_name(&self, f: &Function) -> bool {
        // conservative: the parser noted the name as a reference of the function body only
        // if it appeared; we cannot tell here without the refs set, so check the body text.
        let (a, b) = (f.src_start, f.src_end);
        if let Some(name) = &f.name {
            if b <= self.src.len() && a < b {
                let body = &self.src[a..b];
                // skip the header "function name("
                let after = body.find('(').map(|i| &body[i..]).unwrap_or(body);
                return after.contains(name.as_str());
            }
        }
        false
    }

    fn member_get(&mut self, prop: &'a MemberProp) -> CResult<()> {
        match prop {
            MemberProp::Name(n) => {
                let a = self.atom(n);
                self.emit(Op::GetProp(a));
            }
            MemberProp::Computed(k) => {
                self.expr(k)?;
                self.emit(Op::GetElem);
            }
            MemberProp::Private(n) => {
                self.emit_get_name(&format!("#{}", n));
                self.emit(Op::GetElem);
            }
        }
        Ok(())
    }

    fn call(&mut self, callee: &'a Expr, args: &'a [ExprOrSpread], optional: bool) -> CResult<()> {
        let method = match callee {
            Expr::Member { obj, prop, optional: mopt } => {
                self.expr(obj)?;
                if *mopt {
                    self.opt_jump(0);
                }
                self.emit(Op::Dup);
                self.member_get(prop)?;
                true
            }
            Expr::SuperMember(prop) => {
                self.this_value()?;
                self.emit(Op::Dup);
                match prop {
                    MemberProp::Name(n) => {
                        let a = self.atom(n);
                        self.emit(Op::GetSuper(a));
                    }
                    MemberProp::Computed(k) => {
                        self.expr(k)?;
                        self.emit(Op::GetSuperElem);
                    }
                    _ => return self.err("bad super"),
                }
                true
            }
            _ => {
                self.expr(callee)?;
                false
            }
        };
        if optional {
            self.opt_jump(if method { 1 } else { 0 });
        }
        let n = self.args(args)?;
        match (method, n) {
            (true, Some(n)) => {
                self.emit(Op::CallMethod(n));
            }
            (false, Some(n)) => {
                self.emit(Op::Call(n));
            }
            (true, None) => {
                self.emit(Op::CallMethodSpread);
            }
            (false, None) => {
                self.emit(Op::CallSpread);
            }
        }
        Ok(())
    }

    fn unary(&mut self, op: UnOp, x: &'a Expr) -> CResult<()> {
        match op {
            UnOp::Typeof => {
                if let Expr::Ident(n) = x {
                    if !self.withs_for(n).is_empty() {
                        self.emit_get_name_typeof(n);
                        self.emit(Op::Typeof);
                        return Ok(());
                    }
                    if let Res::Global = self.resolve(n) {
                        let a = self.atom(n);
                        self.emit(Op::GetGlobalOrUndef(a));
                        self.emit(Op::Typeof);
                        return Ok(());
                    }
                }
                self.expr(x)?;
                self.emit(Op::Typeof);
            }
            UnOp::Delete => match x {
                Expr::Member { obj, prop, .. } => {
                    self.expr(obj)?;
                    match prop {
                        MemberProp::Name(n) => {
                            let a = self.atom(n);
                            self.emit(Op::DeleteProp(a));
                        }
                        MemberProp::Computed(k) => {
                            self.expr(k)?;
                            self.emit(Op::DeleteElem);
                        }
                        MemberProp::Private(_) => return self.err("cannot delete private field"),
                    }
                }
                Expr::OptChain(inner) => {
                    // delete a?.b
                    self.f().opt.push(Vec::new());
                    if let Expr::Member { obj, prop, optional } = &**inner {
                        self.expr(obj)?;
                        if *optional {
                            self.opt_jump(0);
                        }
                        match prop {
                            MemberProp::Name(n) => {
                                let a = self.atom(n);
                                self.emit(Op::DeleteProp(a));
                            }
                            MemberProp::Computed(k) => {
                                self.expr(k)?;
                                self.emit(Op::DeleteElem);
                            }
                            _ => {}
                        }
                    } else {
                        self.expr(inner)?;
                        self.emit(Op::Pop);
                        self.emit(Op::True);
                    }
                    let list = self.f().opt.pop().unwrap();
                    let end = self.emit(Op::Jump(0));
                    for (at, _) in list {
                        self.patch_here(at);
                    }
                    // nullish: result true
                    self.emit(Op::Pop);
                    self.emit(Op::True);
                    self.patch_here(end);
                }
                Expr::Ident(n) => {
                    if let Res::Global = self.resolve(n) {
                        let a = self.atom(n);
                        self.emit(Op::DeleteGlobal(a));
                    } else {
                        self.emit(Op::False);
                    }
                }
                _ => {
                    self.expr(x)?;
                    self.emit(Op::Pop);
                    self.emit(Op::True);
                }
            },
            _ => {
                self.expr(x)?;
                self.emit(match op {
                    UnOp::Neg => Op::Neg,
                    UnOp::Plus => Op::Plus,
                    UnOp::Not => Op::Not,
                    UnOp::BitNot => Op::BitNot,
                    UnOp::Void => Op::Void,
                    _ => unreachable!(),
                });
            }
        }
        Ok(())
    }

    /// An expression whose value nobody reads (statement, `for` update): `i++` then runs as
    /// `++i` (4 ops instead of 6 in the hottest spot of counting loops). Leaves one value
    /// on the stack like `expr`.
    fn expr_discard(&mut self, e: &'a Expr) -> CResult<()> {
        match e {
            Expr::Update { inc, prefix: false, target } if matches!(**target, Expr::Ident(_)) => self.update(*inc, true, target),
            Expr::Seq(xs) if !xs.is_empty() => {
                for (i, x) in xs.iter().enumerate() {
                    if i > 0 {
                        self.emit(Op::Pop);
                    }
                    self.expr_discard(x)?;
                }
                Ok(())
            }
            _ => self.expr(e),
        }
    }

    fn update(&mut self, inc: bool, prefix: bool, target: &'a Expr) -> CResult<()> {
        let op = if inc { Op::Inc } else { Op::Dec };
        match target {
            Expr::Ident(n) => {
                self.emit_get_name(n);
                // Inc / Dec convert by themselves; only `i++` needs the old value as a number
                if !prefix {
                    self.emit(Op::ToNumeric);
                }
                if prefix {
                    self.emit(op);
                    self.emit_set_name(n);
                } else {
                    self.emit(Op::Dup);
                    self.emit(op);
                    self.emit_set_name(n);
                    self.emit(Op::Pop);
                }
            }
            Expr::Member { obj, prop, .. } => {
                self.expr(obj)?;
                match prop {
                    MemberProp::Name(nm) => {
                        let a = self.atom(nm);
                        self.emit(Op::Dup);
                        self.emit(Op::GetProp(a));
                        self.emit(Op::ToNumeric);
                        if prefix {
                            self.emit(op);
                            self.emit(Op::SetProp(a));
                        } else {
                            let t = self.alloc_temp();
                            self.emit(Op::SetLocal(t));
                            self.emit(op);
                            self.emit(Op::SetProp(a));
                            self.emit(Op::Pop);
                            self.emit(Op::GetLocal(t));
                            self.free_temp();
                        }
                    }
                    MemberProp::Computed(_) | MemberProp::Private(_) => {
                        match prop {
                            MemberProp::Computed(k) => {
                                self.expr(k)?;
                                self.emit(Op::ToPropertyKey);
                            }
                            MemberProp::Private(n) => self.emit_get_name(&format!("#{}", n)),
                            _ => {}
                        }
                        self.emit(Op::Dup2);
                        self.emit(Op::GetElem);
                        self.emit(Op::ToNumeric);
                        if prefix {
                            self.emit(op);
                            self.emit(Op::SetElem);
                        } else {
                            let t = self.alloc_temp();
                            self.emit(Op::SetLocal(t));
                            self.emit(op);
                            self.emit(Op::SetElem);
                            self.emit(Op::Pop);
                            self.emit(Op::GetLocal(t));
                            self.free_temp();
                        }
                    }
                }
            }
            Expr::SuperMember(prop) => {
                self.this_value()?;
                match prop {
                    MemberProp::Name(nm) => {
                        let a = self.atom(nm);
                        self.emit(Op::Dup);
                        self.emit(Op::GetSuper(a));
                        self.emit(Op::ToNumeric);
                        let t = self.alloc_temp();
                        self.emit(Op::SetLocal(t));
                        self.emit(op);
                        self.emit(Op::SetSuper(a));
                        if !prefix {
                            self.emit(Op::Pop);
                            self.emit(Op::GetLocal(t));
                        }
                        self.free_temp();
                    }
                    _ => return self.err("unsupported super update"),
                }
            }
            _ => return self.err("invalid update target"),
        }
        Ok(())
    }

    fn assign(&mut self, op: AssignOp, target: &'a Pat, value: &'a Expr) -> CResult<()> {
        match op {
            AssignOp::Assign => match target {
                Pat::Ident(n) => {
                    self.expr_named(value, n)?;
                    self.emit_set_name(n);
                }
                Pat::Expr(e) => match &**e {
                    Expr::Ident(n) => {
                        self.expr_named(value, n)?;
                        self.emit_set_name(n);
                    }
                    Expr::Member { obj, prop, .. } => {
                        self.expr(obj)?;
                        match prop {
                            MemberProp::Name(n) => {
                                self.expr(value)?;
                                let a = self.atom(n);
                                self.emit(Op::SetProp(a));
                            }
                            MemberProp::Computed(k) => {
                                self.expr(k)?;
                                self.expr(value)?;
                                self.emit(Op::SetElem);
                            }
                            MemberProp::Private(n) => {
                                self.emit_get_name(&format!("#{}", n));
                                self.expr(value)?;
                                self.emit(Op::SetElem);
                            }
                        }
                    }
                    Expr::SuperMember(prop) => {
                        self.this_value()?;
                        match prop {
                            MemberProp::Name(n) => {
                                self.expr(value)?;
                                let a = self.atom(n);
                                self.emit(Op::SetSuper(a));
                            }
                            MemberProp::Computed(k) => {
                                self.expr(k)?;
                                self.expr(value)?;
                                self.emit(Op::SetSuperElem);
                            }
                            _ => return self.err("bad super"),
                        }
                    }
                    _ => return self.err("invalid assignment target"),
                },
                _ => {
                    // destructuring assignment: result is the right-hand value
                    self.expr(value)?;
                    self.emit(Op::Dup);
                    self.bind_pattern(target, false)?;
                }
            },
            AssignOp::Bin(b) => {
                let bop = bin_op(b);
                let e: &'a Expr = match target {
                    Pat::Expr(e) => e,
                    Pat::Ident(_) => {
                        // shouldn't happen (parser wraps in Pat::Expr)
                        return self.err("invalid compound assignment");
                    }
                    _ => return self.err("invalid compound assignment"),
                };
                match e {
                    Expr::Ident(n) => {
                        self.emit_get_name(n);
                        self.expr(value)?;
                        self.emit(bop);
                        self.emit_set_name(n);
                    }
                    Expr::Member { obj, prop, .. } => {
                        self.expr(obj)?;
                        match prop {
                            MemberProp::Name(n) => {
                                let a = self.atom(n);
                                self.emit(Op::Dup);
                                self.emit(Op::GetProp(a));
                                self.expr(value)?;
                                self.emit(bop);
                                self.emit(Op::SetProp(a));
                            }
                            MemberProp::Computed(_) | MemberProp::Private(_) => {
                                match prop {
                                    MemberProp::Computed(k) => {
                                        self.expr(k)?;
                                        self.emit(Op::ToPropertyKey);
                                    }
                                    MemberProp::Private(n) => self.emit_get_name(&format!("#{}", n)),
                                    _ => {}
                                }
                                self.emit(Op::Dup2);
                                self.emit(Op::GetElem);
                                self.expr(value)?;
                                self.emit(bop);
                                self.emit(Op::SetElem);
                            }
                        }
                    }
                    Expr::SuperMember(MemberProp::Name(n)) => {
                        let a = self.atom(n);
                        self.this_value()?;
                        self.emit(Op::Dup);
                        self.emit(Op::GetSuper(a));
                        self.expr(value)?;
                        self.emit(bop);
                        self.emit(Op::SetSuper(a));
                    }
                    _ => return self.err("invalid compound assignment"),
                }
            }
            AssignOp::Log(l) => {
                let e: &'a Expr = match target {
                    Pat::Expr(e) => e,
                    _ => return self.err("invalid logical assignment"),
                };
                let jop = |l: LogOp| match l {
                    LogOp::And => Op::JumpIfFalseKeep(0),
                    LogOp::Or => Op::JumpIfTrueKeep(0),
                    LogOp::Nullish => Op::JumpIfNotNullishKeep(0),
                };
                match e {
                    Expr::Ident(n) => {
                        self.emit_get_name(n);
                        let j = self.emit(jop(l));
                        self.expr_named(value, n)?;
                        self.emit_set_name(n);
                        self.patch_here(j);
                    }
                    Expr::Member { obj, prop, .. } => {
                        self.expr(obj)?;
                        match prop {
                            MemberProp::Name(n) => {
                                let a = self.atom(n);
                                self.emit(Op::Dup);
                                self.emit(Op::GetProp(a));
                                let j = self.emit(jop(l));
                                self.expr(value)?;
                                self.emit(Op::SetProp(a));
                                let j2 = self.emit(Op::Jump(0));
                                self.patch_here(j);
                                self.emit(Op::Swap);
                                self.emit(Op::Pop);
                                self.patch_here(j2);
                            }
                            MemberProp::Computed(_) | MemberProp::Private(_) => {
                                match prop {
                                    MemberProp::Computed(k) => {
                                        self.expr(k)?;
                                        self.emit(Op::ToPropertyKey);
                                    }
                                    MemberProp::Private(n) => self.emit_get_name(&format!("#{}", n)),
                                    _ => {}
                                }
                                self.emit(Op::Dup2);
                                self.emit(Op::GetElem);
                                let j = self.emit(jop(l));
                                self.expr(value)?;
                                self.emit(Op::SetElem);
                                let j2 = self.emit(Op::Jump(0));
                                self.patch_here(j);
                                // [obj key val] -> [val]
                                self.emit(Op::Swap);
                                self.emit(Op::Pop);
                                self.emit(Op::Swap);
                                self.emit(Op::Pop);
                                self.patch_here(j2);
                            }
                        }
                    }
                    _ => return self.err("invalid logical assignment"),
                }
            }
        }
        Ok(())
    }

    fn object_literal(&mut self, props: &'a [PropDef]) -> CResult<()> {
        // the properties it makes for sure (spreads copy an unknown number)
        let own = props.iter().filter(|p| !matches!(p, PropDef::Spread(_) | PropDef::Proto(_))).count();
        self.emit(Op::NewObject(own.min(u16::MAX as usize) as u16));
        for p in props {
            match p {
                PropDef::Init(k, v) => match k {
                    // `{8925: f}`: integer keys are array indices, not named properties
                    PropKey::Name(n) if is_index_name(n) => {
                        self.push_str(n);
                        self.emit(Op::ToPropertyKey);
                        self.expr_named(v, n)?;
                        self.emit(Op::DefineElem);
                    }
                    PropKey::Name(n) => {
                        self.expr_named(v, n)?;
                        let a = self.atom(n);
                        self.emit(Op::DefineField(a));
                    }
                    PropKey::Computed(ke) => {
                        self.expr(ke)?;
                        self.emit(Op::ToPropertyKey);
                        if is_anon_fn(v) {
                            self.expr(v)?;
                            self.emit(Op::SetFnNameComputed);
                        } else {
                            self.expr(v)?;
                        }
                        self.emit(Op::DefineElem);
                    }
                    PropKey::Private(_) => return self.err("private name in object literal"),
                },
                PropDef::Shorthand(n, d) => {
                    if d.is_some() {
                        return self.err("invalid shorthand property initializer");
                    }
                    self.emit_get_name(n);
                    let a = self.atom(n);
                    self.emit(Op::DefineField(a));
                }
                PropDef::Method(k, f) | PropDef::Getter(k, f) | PropDef::Setter(k, f) => {
                    let kind = match p {
                        PropDef::Getter(..) => 1,
                        PropDef::Setter(..) => 2,
                        _ => 0,
                    };
                    match k {
                        PropKey::Name(n) if is_index_name(n) => {
                            self.push_str(n);
                            self.emit(Op::ToPropertyKey);
                            let idx = self.compile_function(f, Some(n))?;
                            self.emit(Op::Closure(idx));
                            self.emit(Op::DefineLitMethodComputed(kind));
                        }
                        PropKey::Name(n) => {
                            let idx = self.compile_function(f, Some(n))?;
                            self.emit(Op::Closure(idx));
                            let a = self.atom(n);
                            self.emit(Op::DefineLitMethod(a, kind));
                        }
                        PropKey::Computed(ke) => {
                            self.expr(ke)?;
                            self.emit(Op::ToPropertyKey);
                            let idx = self.compile_function(f, None)?;
                            self.emit(Op::Closure(idx));
                            self.emit(Op::SetFnNameComputed);
                            self.emit(Op::DefineLitMethodComputed(kind));
                        }
                        PropKey::Private(_) => return self.err("private name in object literal"),
                    }
                }
                PropDef::Spread(x) => {
                    self.expr(x)?;
                    self.emit(Op::CopyDataProps);
                }
                PropDef::Proto(x) => {
                    self.expr(x)?;
                    self.emit(Op::SetProtoLit);
                }
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ classes

    fn class(&mut self, c: &'a Class, name_override: Option<&str>) -> CResult<()> {
        let cname: String = c.name.as_ref().map(|n| String::from(n.as_str())).or_else(|| name_override.map(String::from)).unwrap_or_default();
        // class scope: inner name binding + private names (always in the env)
        self.push_scope(false);
        if let Some(n) = &c.name {
            self.declare(n, BKind::ClassInner, true);
        }
        let mut privs: Vec<&str> = Vec::new();
        for m in &c.members {
            let k = match m {
                ClassMember::Method { key, .. } | ClassMember::Field { key, .. } => key,
                _ => continue,
            };
            if let PropKey::Private(p) = k {
                if !privs.contains(&p.as_str()) {
                    privs.push(p);
                }
            }
        }
        for p in &privs {
            self.declare(&format!("#{}", p), BKind::Private, true);
        }
        self.open_env();
        for p in &privs {
            let a = self.atom(p);
            self.emit(Op::NewPrivateName(a));
            self.emit_init_name(&format!("#{}", p));
            self.emit(Op::Pop);
        }
        // heritage
        match &c.extends {
            Some(h) => self.expr(h)?,
            None => {
                self.emit(Op::Empty);
            }
        }
        // constructor
        match &c.constructor {
            Some(f) => {
                let idx = self.compile_function(f, Some(&cname))?;
                self.emit(Op::Closure(idx));
            }
            None => {
                let idx = self.default_ctor(c.extends.is_some(), &cname, (c.src_start as u32, c.src_end as u32));
                self.emit(Op::Closure(idx));
            }
        }
        self.emit(Op::MakeClass);
        // methods first
        for m in &c.members {
            if let ClassMember::Method { key, func, is_static, kind } = m {
                let k = match kind {
                    MethodKind::Method => 0,
                    MethodKind::Get => 1,
                    MethodKind::Set => 2,
                };
                match key {
                    PropKey::Name(n) if is_index_name(n) => {
                        self.push_str(n);
                        self.emit(Op::ToPropertyKey);
                        let idx = self.compile_function(func, Some(n))?;
                        self.emit(Op::Closure(idx));
                        self.emit(Op::DefineMethodComputed(k, *is_static));
                    }
                    PropKey::Name(n) => {
                        let idx = self.compile_function(func, Some(n))?;
                        self.emit(Op::Closure(idx));
                        let a = self.atom(n);
                        self.emit(Op::DefineMethod(a, k, *is_static));
                    }
                    PropKey::Computed(e) => {
                        self.expr(e)?;
                        self.emit(Op::ToPropertyKey);
                        let idx = self.compile_function(func, None)?;
                        self.emit(Op::Closure(idx));
                        self.emit(Op::SetFnNameComputed);
                        self.emit(Op::DefineMethodComputed(k, *is_static));
                    }
                    PropKey::Private(p) => {
                        self.emit_get_name(&format!("#{}", p));
                        let idx = self.compile_function(func, Some(&format!("#{}", p)))?;
                        self.emit(Op::Closure(idx));
                        self.emit(Op::DefineMethodComputed(k, *is_static));
                    }
                }
            }
        }
        // the inner name binding is visible to field initializers and static blocks
        if let Some(n) = &c.name {
            // [ctor proto] -> [proto ctor ctor] -> init -> [ctor proto]
            self.emit(Op::Swap);
            self.emit(Op::Dup);
            self.emit_init_name(n);
            self.emit(Op::Pop);
            self.emit(Op::Swap);
        }
        // fields and static blocks in order
        for m in &c.members {
            match m {
                ClassMember::Field { key, value, is_static } => {
                    match key {
                        PropKey::Name(n) => self.push_str(n),
                        PropKey::Computed(e) => {
                            self.expr(e)?;
                            self.emit(Op::ToPropertyKey);
                        }
                        PropKey::Private(p) => self.emit_get_name(&format!("#{}", p)),
                    }
                    match value {
                        Some(f) => {
                            let fname = match key {
                                PropKey::Name(n) => String::from(n.as_str()),
                                PropKey::Private(p) => format!("#{}", p),
                                _ => String::new(),
                            };
                            let idx = self.compile_function(f, Some(&fname))?;
                            self.emit(Op::Closure(idx));
                        }
                        None => {
                            self.emit(Op::Undef);
                        }
                    }
                    self.emit(Op::AddField(*is_static));
                }
                ClassMember::StaticBlock(f) => {
                    let idx = self.compile_function(f, None)?;
                    self.emit(Op::Closure(idx));
                    self.emit(Op::RunStatic);
                }
                _ => {}
            }
        }
        self.emit(Op::Pop); // proto
        self.close_scope();
        Ok(())
    }

    /// Synthesizes `constructor(...args) { super(...args) }` or an empty constructor.
    fn default_ctor(&mut self, derived: bool, name: &str, range: (u32, u32)) -> u32 {
        let ops = if derived {
            vec![Op::RestArgs(0), Op::SuperCallSpread, Op::Pop, Op::Undef, Op::Return]
        } else {
            vec![Op::Undef, Op::Return]
        };
        let code = FuncCode {
            name: JsStr::new(name),
            ops,
            consts: Vec::new(),
            lines: Vec::new(),
            nlocals: 0,
            nparams: 0,
            kind: if derived { CodeKind::DerivedConstructor } else { CodeKind::ClassConstructor },
            is_async: false,
            is_generator: false,
            strict: true,
            source: Some(self.src.clone()),
            src_range: range,
            file: self.file.clone(),
            deps: Vec::new(),
            intrinsic: 0,
            lazy: None,
        };
        let f = self.f();
        let idx = f.consts.len() as u32;
        f.consts.push(Const::Func(Arc::new(code)));
        idx
    }
}

fn bin_op(op: BinOp) -> Op {
    match op {
        BinOp::Add => Op::Add,
        BinOp::Sub => Op::Sub,
        BinOp::Mul => Op::Mul,
        BinOp::Div => Op::Div,
        BinOp::Mod => Op::Mod,
        BinOp::Exp => Op::Exp,
        BinOp::Shl => Op::Shl,
        BinOp::Shr => Op::Shr,
        BinOp::UShr => Op::UShr,
        BinOp::BitAnd => Op::BitAnd,
        BinOp::BitOr => Op::BitOr,
        BinOp::BitXor => Op::BitXor,
        BinOp::Eq => Op::Eq,
        BinOp::Ne => Op::Ne,
        BinOp::StrictEq => Op::StrictEq,
        BinOp::StrictNe => Op::StrictNe,
        BinOp::Lt => Op::Lt,
        BinOp::Le => Op::Le,
        BinOp::Gt => Op::Gt,
        BinOp::Ge => Op::Ge,
        BinOp::In => Op::In,
        BinOp::InstanceOf => Op::InstanceOf,
    }
}

#[allow(dead_code)]
fn _unused(_: Box<()>) {}

/// `0`, `42`, `8925` (canonical array index): such keys live in the indexed storage.
fn is_index_name(n: &str) -> bool {
    crate::numconv::array_index(n).is_some()
}
