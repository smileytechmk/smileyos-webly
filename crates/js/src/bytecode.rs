//! Bytecode: a stack machine. Every function compiles to one `FuncCode`.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::value::{Atom, JsStr};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    // ---- constants
    Undef,
    Null,
    True,
    False,
    Empty,
    /// const index of a `Const::Num` (keeps `Op` at 8 bytes)
    Num(u32),
    Int(i32),
    Str(u32),
    // ---- stack
    Pop,
    Dup,
    /// a b -> a b a b
    Dup2,
    Swap,
    /// a b c -> b c a
    Rot3,
    // ---- variables
    GetLocal(u16),
    /// throws ReferenceError if the slot is Empty (TDZ); u32 = atom for the message
    GetLocalChecked(u16, u32),
    /// store top (keeps it on the stack)
    SetLocal(u16),
    SetLocalChecked(u16, u32),
    GetEnv(u8, u16),
    GetEnvChecked(u8, u16, u32),
    SetEnv(u8, u16),
    SetEnvChecked(u8, u16, u32),
    /// new environment: size, number of leading slots initialized to undefined (rest Empty)
    PushEnv(u16, u16),
    PopEnv,
    /// replace the current environment by a copy (per-iteration let bindings)
    CopyEnv,
    GetGlobal(u32),
    /// typeof-safe global read (undefined instead of ReferenceError)
    GetGlobalOrUndef(u32),
    SetGlobal(u32),
    /// top-level `var x` / function: define on the global object if missing
    DeclareGlobalVar(u32),
    /// top-level function declaration: pops the function, defines it on the global object
    DeclareGlobalFunc(u32),
    /// top-level let/const/class: (atom, is_const) - creates the TDZ binding
    DeclareGlobalLex(u32, bool),
    /// initialize a global lexical binding (pops nothing: keeps the value)
    InitGlobalLex(u32),
    ThrowConstAssign(u32),
    // ---- properties
    GetProp(u32),
    SetProp(u32),
    GetElem,
    SetElem,
    DeleteProp(u32),
    DeleteElem,
    DeleteGlobal(u32),
    /// a b -> (a in b)
    In,
    InstanceOf,
    /// [obj key] -> [bool]: private brand check
    HasPrivate,
    // ---- super: this is on the stack
    GetSuper(u32),
    GetSuperElem,
    SetSuper(u32),
    SetSuperElem,
    // ---- calls
    Call(u8),
    CallMethod(u8),
    New(u8),
    /// argument array on the stack
    CallSpread,
    CallMethodSpread,
    NewSpread,
    SuperCall(u8),
    SuperCallSpread,
    Return,
    // ---- functions / classes
    Closure(u32),
    /// [heritage-or-Empty ctor] -> [ctor proto]
    MakeClass,
    /// [ctor proto key fn] -> [ctor proto]  (kind: 0 method, 1 getter, 2 setter; static flag)
    DefineMethodComputed(u8, bool),
    DefineMethod(u32, u8, bool),
    /// [ctor proto key fn-or-undef] -> [ctor proto]
    AddField(bool),
    /// [ctor proto fn] -> [ctor proto]: run static block/initializer with this=ctor
    RunStatic,
    /// [fn] -> [fn]: set the function's `name` (for anonymous functions)
    SetFnName(u32),
    /// [key fn] -> [key fn]
    SetFnNameComputed,
    // ---- object / array literals
    /// room for this many properties up front (the literal's own; R4.2c)
    NewObject(u16),
    NewArray(u32),
    /// [arr v] -> [arr]
    ArrayPush,
    ArrayHole,
    /// [arr iterable] -> [arr]
    ArraySpread,
    /// [obj v] -> [obj]
    DefineField(u32),
    /// [obj key v] -> [obj]
    DefineElem,
    /// [obj fn] -> [obj] (method with home object; kind 0 method,1 get,2 set)
    DefineLitMethod(u32, u8),
    /// [obj key fn] -> [obj]
    DefineLitMethodComputed(u8),
    /// [obj src] -> [obj]
    CopyDataProps,
    /// [obj proto] -> [obj]
    SetProtoLit,
    /// [src k1..kn] -> [rest]
    ObjectRest(u16),
    // ---- operators
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Exp,
    Shl,
    Shr,
    UShr,
    BitAnd,
    BitOr,
    BitXor,
    Eq,
    Ne,
    StrictEq,
    StrictNe,
    Lt,
    Le,
    Gt,
    Ge,
    Not,
    Neg,
    Plus,
    BitNot,
    Typeof,
    Void,
    Inc,
    Dec,
    ToNumeric,
    ToPropertyKey,
    ToStr,
    // ---- control flow
    Jump(u32),
    JumpIfFalse(u32),
    JumpIfTrue(u32),
    /// && : if falsy keep and jump, else pop
    JumpIfFalseKeep(u32),
    /// || : if truthy keep and jump, else pop
    JumpIfTrueKeep(u32),
    /// ?? : if not nullish keep and jump, else pop
    JumpIfNotNullishKeep(u32),
    /// ?. : if nullish pop, push undefined, jump
    JumpIfNullish(u32),
    /// switch: [d v] -> if d === v pop both and jump, else pop v
    CaseJump(u32),
    Throw,
    /// push a handler: catch target, stack depth is recorded
    TryPush(u32),
    TryPop,
    /// [v] -> [] : throws a TypeError/ReferenceError with a message const
    ThrowError(u8, u32),
    // ---- iteration
    GetIterator,
    GetAsyncIterator,
    /// [rec] -> [rec value] or jump (leaving [rec]) when done
    IterNext(u32),
    /// [rec] -> [rec value-or-undefined]
    IterValue,
    /// for await: [rec] -> [rec result] (raw next() result, to be awaited)
    IterCallNext,
    /// for await: [rec result] -> done: [rec] + jump; else [rec value]
    IterResultDone(u32),
    /// [rec] -> [rec array-of-rest]
    IterRest,
    /// [rec] -> [] (calls return() if not exhausted)
    IterClose,
    /// [obj] -> [rec]
    ForInStart,
    /// [rec] -> [rec key] or jump
    ForInNext(u32),
    // ---- generators / async
    Yield,
    /// yield* step: [rec sent] -> calls next(sent); done: [result] + jump; else [rec value]
    YieldStarStep(u32),
    Await,
    // ---- misc
    This,
    /// derived constructors after super(): TDZ-checked this
    ThisChecked,
    NewTarget,
    ImportMeta,
    DynamicImport,
    Arguments,
    /// rest parameter array from argument index
    RestArgs(u16),
    /// push argument i (undefined if missing)
    GetArg(u16),
    TemplateObject(u32),
    /// new private name symbol (atom = description)
    NewPrivateName(u32),
    /// const index of a `Const::Regex` (pattern, flags)
    RegExp(u32),
    RequireObjectCoercible,
    /// with statement: [obj] pops obj; if it has `atom`, push its value and jump
    /// (u32 = const index of a `Const::With(atom, target)`)
    GetWith(u32),
    /// with statement: [v obj] pops obj; if it has `atom`, set it (keep v) and jump
    SetWith(u32),
    /// module prologue: push the host-provided module argument #i (self ns, import.meta, deps)
    ModuleArg(u16),
    /// [v ns] pops ns, sets ns[atom] = v (keeps v)
    SetExport(u32),
    /// [dep self] pops both, copies dep's exports (except default) onto self
    ExportStar,
    Debugger,
    Nop,
    // ---- joined steps: written by `fuse` over the first step of a run of plain steps,
    // which stay behind it (a jump into the run finds them); the joined step moves `pc`
    // past its run. Picked by counting step pairs on Facebook (web-speed-2 R4.1).
    /// SetLocal + Pop: moves the top into the local
    PutLocal(u16),
    /// SetLocal + Pop + Jump
    PutLocalJump(u16, u32),
    /// SetEnv + Pop
    PutEnv(u8, u16),
    /// Pop + Jump
    PopJump(u32),
    /// GetArg(a) + SetLocal(r) + Pop: (a, r)
    ArgToLocal(u16, u16),
    /// GetLocal + GetLocal
    GetLocal2(u16, u16),
    /// GetLocal + GetProp
    GetLocalProp(u16, u32),
    /// This + GetProp
    ThisProp(u32),
    /// Dup + GetProp: [o] -> [o o.p]
    DupGetProp(u32),
    /// SetProp + Pop
    SetPropPop(u32),
    /// GetLocal(r) + Inc + SetLocal(r) + Pop
    IncLocal(u16),
    /// GetLocal(r) + Dec + SetLocal(r) + Pop
    DecLocal(u16),
    /// StrictEq + JumpIfFalse
    JumpIfNotStrictEq(u32),
    /// StrictNe + JumpIfFalse
    JumpIfStrictEq(u32),
    /// Lt / Le / Gt / Ge (0..3) + JumpIfFalse
    JumpIfNotCmp(u8, u32),
    /// Null + StrictNe + JumpIfFalse: pops, jumps when it was null
    JumpIfNull(u32),
    /// Null + StrictEq + JumpIfFalse: pops, jumps when it was not null
    JumpIfNotNull(u32),
    /// Undef + Return
    ReturnUndef,
}

// an `Op` is 8 bytes: functions keep a lot of them
const _: () = assert!(core::mem::size_of::<Op>() == 8);

/// Joins the most frequent runs of steps into one step each (see the joined steps of
/// `Op`). Every position is tried, also inside a run that was joined at an earlier
/// position, so a jump into the middle of a run still gets a joined step; a joined step
/// never reads the steps it covers.
pub fn fuse(ops: &mut [Op]) {
    let n = ops.len();
    for i in 0..n {
        // most steps start no run
        if !matches!(
            ops[i],
            Op::GetArg(_) | Op::GetLocal(_) | Op::SetLocal(_) | Op::SetEnv(..) | Op::Pop | Op::This | Op::Dup | Op::SetProp(_) | Op::StrictEq | Op::StrictNe | Op::Lt | Op::Le | Op::Gt | Op::Ge | Op::Null | Op::Undef
        ) {
            continue;
        }
        let at = |k: usize| if i + k < n { ops[i + k] } else { Op::Nop };
        let joined = match (at(0), at(1), at(2), at(3)) {
            (Op::GetArg(a), Op::SetLocal(r), Op::Pop, _) => Op::ArgToLocal(a, r),
            (Op::GetLocal(r), Op::Inc, Op::SetLocal(w), Op::Pop) if r == w => Op::IncLocal(r),
            (Op::GetLocal(r), Op::Dec, Op::SetLocal(w), Op::Pop) if r == w => Op::DecLocal(r),
            (Op::SetLocal(r), Op::Pop, Op::Jump(t), _) => Op::PutLocalJump(r, t),
            (Op::SetLocal(r), Op::Pop, ..) => Op::PutLocal(r),
            (Op::SetEnv(h, sl), Op::Pop, ..) => Op::PutEnv(h, sl),
            (Op::Pop, Op::Jump(t), ..) => Op::PopJump(t),
            (Op::GetLocal(r), Op::GetProp(a), ..) => Op::GetLocalProp(r, a),
            (Op::GetLocal(a), Op::GetLocal(b), ..) => Op::GetLocal2(a, b),
            (Op::This, Op::GetProp(a), ..) => Op::ThisProp(a),
            (Op::Dup, Op::GetProp(a), ..) => Op::DupGetProp(a),
            (Op::SetProp(a), Op::Pop, ..) => Op::SetPropPop(a),
            (Op::StrictEq, Op::JumpIfFalse(t), ..) => Op::JumpIfNotStrictEq(t),
            (Op::StrictNe, Op::JumpIfFalse(t), ..) => Op::JumpIfStrictEq(t),
            (Op::Lt, Op::JumpIfFalse(t), ..) => Op::JumpIfNotCmp(0, t),
            (Op::Le, Op::JumpIfFalse(t), ..) => Op::JumpIfNotCmp(1, t),
            (Op::Gt, Op::JumpIfFalse(t), ..) => Op::JumpIfNotCmp(2, t),
            (Op::Ge, Op::JumpIfFalse(t), ..) => Op::JumpIfNotCmp(3, t),
            (Op::Null, Op::StrictNe, Op::JumpIfFalse(t), _) => Op::JumpIfNull(t),
            (Op::Null, Op::StrictEq, Op::JumpIfFalse(t), _) => Op::JumpIfNotNull(t),
            (Op::Undef, Op::Return, ..) => Op::ReturnUndef,
            _ => continue,
        };
        ops[i] = joined;
    }
}

pub enum Const {
    Str(JsStr),
    Num(f64),
    /// regular expression literal: (pattern, flags)
    Regex(JsStr, JsStr),
    /// `with` lookup: (atom, jump target)
    With(u32, u32),
    BigInt(Arc<crate::bigint::BigInt>),
    Func(Arc<FuncCode>),
    /// template: (cooked strings (None=undefined), raw strings)
    Template(Vec<Option<JsStr>>, Vec<JsStr>),
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum CodeKind {
    #[default]
    Normal,
    Arrow,
    Method,
    Getter,
    Setter,
    ClassConstructor,
    DerivedConstructor,
    Script,
    Module,
}

pub struct FuncCode {
    pub name: JsStr,
    pub ops: Vec<Op>,
    pub consts: Vec<Const>,
    /// (op index, source line)
    /// (op index, line, source offset)
    pub lines: Vec<(u32, u32, u32)>,
    pub nlocals: u16,
    /// `length` property
    pub nparams: u16,
    pub kind: CodeKind,
    pub is_async: bool,
    pub is_generator: bool,
    pub strict: bool,
    /// source text of the whole script + range (Function.prototype.toString)
    pub source: Option<Arc<str>>,
    pub src_range: (u32, u32),
    pub file: Arc<str>,
    /// modules: import sources in dependency order (ModuleArg 2.. are their namespaces)
    pub deps: Vec<String>,
    /// a well-known library function run natively instead (see `intrinsic.rs`); 0 = none
    pub intrinsic: u8,
    /// Stub of a function compiled on its first call (`ops` is empty), see `lazy.rs`.
    pub lazy: Option<alloc::boxed::Box<crate::lazy::LazyCode>>,
}

impl FuncCode {
    pub fn line_at(&self, pc: usize) -> u32 {
        self.pos_at(pc).0
    }

    /// (line, source offset) of the statement at `pc`.
    pub fn pos_at(&self, pc: usize) -> (u32, u32) {
        let i = self.lines.partition_point(|&(p, _, _)| p as usize <= pc);
        if i == 0 {
            (0, 0)
        } else {
            let (_, l, o) = self.lines[i - 1];
            (l, o)
        }
    }

    pub fn source_text(&self) -> String {
        match &self.source {
            Some(s) => {
                let (a, b) = (self.src_range.0 as usize, self.src_range.1 as usize);
                if b <= s.len() && a < b && s.is_char_boundary(a) && s.is_char_boundary(b) {
                    String::from(&s[a..b])
                } else {
                    alloc::format!("function {}() {{ [native code] }}", self.name)
                }
            }
            None => alloc::format!("function {}() {{ [native code] }}", self.name),
        }
    }
}

pub fn line_starts(src: &str) -> Vec<u32> {
    let mut starts = alloc::vec![0u32];
    for (i, &b) in src.as_bytes().iter().enumerate() {
        if b == b'\n' {
            starts.push(i as u32 + 1);
        }
    }
    starts
}

pub fn line_col(starts: &[u32], off: u32) -> (u32, u32) {
    let line = starts.partition_point(|&s| s <= off).max(1);
    (line as u32, off - starts[line - 1] + 1)
}

pub fn atom_op(a: Atom) -> u32 {
    a.0
}
