//! Syntax tree produced by the parser and consumed by the compiler.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use hashbrown::HashSet;

pub use crate::name::Name;
use crate::util::FxBuild;

pub type NameSet = HashSet<Name, FxBuild>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum VarKind {
    Var,
    Let,
    Const,
}

#[derive(Debug)]
pub enum Stmt {
    Expr(Expr),
    Var(VarKind, Vec<VarDecl>),
    Function(Box<Function>),
    Class(Box<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    Block(Vec<Stmt>),
    For { init: Option<Box<ForInit>>, test: Option<Box<Expr>>, update: Option<Box<Expr>>, body: Box<Stmt> },
    ForIn { left: ForHead, right: Box<Expr>, body: Box<Stmt> },
    ForOf { left: ForHead, right: Box<Expr>, body: Box<Stmt>, is_await: bool },
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Break(Option<Name>),
    Continue(Option<Name>),
    Throw(Expr),
    Try { block: Vec<Stmt>, param: Option<Box<Pat>>, handler: Option<Box<Vec<Stmt>>>, finalizer: Option<Box<Vec<Stmt>>> },
    Switch(Box<Expr>, Vec<Case>),
    Labeled(Name, Box<Stmt>),
    Empty,
    Debugger,
    With(Expr, Box<Stmt>),
    Import(Box<ImportDecl>),
    Export(Box<ExportDecl>),
    /// Source line marker (for error messages).
    /// (line, byte offset of the statement in the source)
    Line(u32, u32),
}

#[derive(Debug)]
pub struct ImportDecl {
    pub source: Name,
    /// (imported name or "default" / "*", local name)
    pub specifiers: Vec<(Name, Name)>,
}

#[derive(Debug)]
pub enum ExportDecl {
    /// `export <declaration>`; names exported = declared names.
    Decl(Stmt),
    /// `export default <expr>` (function/class declarations too, as expressions).
    Default(Expr),
    /// `export { a as b, c }` optionally `from "src"`.
    Named(Vec<(Name, Name)>, Option<Name>),
    /// `export * from "src"` / `export * as ns from "src"`
    All(Option<Name>, Name),
}

#[derive(Debug)]
pub enum ForInit {
    Var(VarKind, Vec<VarDecl>),
    Expr(Expr),
}

#[derive(Debug)]
pub enum ForHead {
    Var(VarKind, Pat),
    Pat(Pat),
}

#[derive(Debug)]
pub struct Case {
    pub test: Option<Expr>,
    pub body: Vec<Stmt>,
}

#[derive(Debug)]
pub struct VarDecl {
    pub target: Pat,
    pub init: Option<Expr>,
}

#[derive(Debug)]
pub enum Pat {
    Ident(Name),
    /// Assignment target that is a member expression (only in assignment patterns).
    Expr(Box<Expr>),
    Array(Vec<Option<Pat>>, Option<Box<Pat>>),
    Object(Vec<(PropKey, Pat)>, Option<Box<Pat>>),
    Default(Box<Pat>, Box<Expr>),
}

#[derive(Debug)]
pub enum PropKey {
    Name(Name),
    Computed(Box<Expr>),
    Private(Name),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum UnOp {
    Neg,
    Plus,
    Not,
    BitNot,
    Typeof,
    Void,
    Delete,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum BinOp {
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
    In,
    InstanceOf,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LogOp {
    And,
    Or,
    Nullish,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AssignOp {
    Assign,
    Bin(BinOp),
    Log(LogOp),
}

#[derive(Debug)]
pub enum MemberProp {
    Name(Name),
    Computed(Box<Expr>),
    Private(Name),
}

#[derive(Debug)]
pub enum ExprOrSpread {
    Expr(Expr),
    Spread(Expr),
}

#[derive(Debug)]
pub enum PropDef {
    /// key: value
    Init(PropKey, Expr),
    /// shorthand `a` or `a = default` (the latter only valid as a pattern)
    Shorthand(Name, Option<Box<Expr>>),
    Method(PropKey, Box<Function>),
    Getter(PropKey, Box<Function>),
    Setter(PropKey, Box<Function>),
    Spread(Expr),
    /// `__proto__: value`
    Proto(Expr),
}

#[derive(Debug)]
pub enum Expr {
    Num(f64),
    Str(Name),
    BigInt(String),
    /// (strings, expressions); boxed like the other rare big ones: every `Expr` is as big
    /// as its biggest kind
    Template(Box<(Vec<String>, Vec<Expr>)>),
    /// (tag, cooked strings, raw strings, expressions)
    Tagged(Box<(Expr, Vec<Option<String>>, Vec<String>, Vec<Expr>)>),
    /// (pattern, flags)
    Regex(Box<(String, String)>),
    Ident(Name),
    This,
    Null,
    Bool(bool),
    Array(Vec<Option<ExprOrSpread>>),
    Object(Vec<PropDef>),
    Function(Box<Function>),
    Arrow(Box<Function>),
    Class(Box<Class>),
    Unary(UnOp, Box<Expr>),
    Update { inc: bool, prefix: bool, target: Box<Expr> },
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Logical(LogOp, Box<Expr>, Box<Expr>),
    Assign(AssignOp, Box<Pat>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Call { callee: Box<Expr>, args: Vec<ExprOrSpread>, optional: bool },
    New(Box<Expr>, Vec<ExprOrSpread>),
    Member { obj: Box<Expr>, prop: MemberProp, optional: bool },
    SuperMember(MemberProp),
    SuperCall(Vec<ExprOrSpread>),
    /// Marks the end of an optional chain (`a?.b.c`): short-circuit target.
    OptChain(Box<Expr>),
    Seq(Vec<Expr>),
    Yield(Option<Box<Expr>>, bool),
    Await(Box<Expr>),
    NewTarget,
    ImportMeta,
    /// dynamic `import(x)`
    Import(Box<Expr>),
    /// `#x in obj`
    PrivateIn(Name, Box<Expr>),
    /// Only inside parenthesized arrow parameter lists before conversion.
    Spread(Box<Expr>),
}

#[derive(Debug, Default)]
pub struct Function {
    pub name: Option<Name>,
    pub params: Vec<Pat>,
    /// last param is `...rest`
    pub rest: Option<Pat>,
    pub body: Vec<Stmt>,
    /// Arrow function with an expression body: body is `[Return(expr)]`.
    pub is_arrow: bool,
    pub is_async: bool,
    pub is_generator: bool,
    pub is_method: bool,
    pub strict: bool,
    /// Uses `arguments` (directly, or in a nested arrow).
    pub uses_arguments: bool,
    /// Uses `this` / `super` / `new.target` inside nested arrow functions.
    pub arrow_uses_this: bool,
    /// Contains a direct call to `eval` (everything is then captured).
    pub has_eval: bool,
    /// Names referenced inside nested functions (any depth): bindings of this function
    /// with these names must live in a heap environment.
    pub inner_refs: NameSet,
    /// Simple parameter list (no defaults / destructuring / rest).
    pub simple_params: bool,
    /// Source text range (for Function.prototype.toString).
    pub src_start: usize,
    pub src_end: usize,
    pub kind: FnKind,
    /// Lazy function: the tree (params, body) was dropped after the first parse; the
    /// compiler makes a stub that is compiled on its first call (see `lazy.rs`).
    pub lazy: Option<alloc::sync::Arc<crate::lazy::Skel>>,
}

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum FnKind {
    #[default]
    Normal,
    Getter,
    Setter,
    ClassConstructor,
    DerivedConstructor,
    ClassField,
}

#[derive(Debug)]
pub struct Class {
    pub name: Option<Name>,
    pub extends: Option<Expr>,
    pub constructor: Option<Box<Function>>,
    pub members: Vec<ClassMember>,
    pub src_start: usize,
    pub src_end: usize,
}

#[derive(Debug)]
pub enum ClassMember {
    Method { key: PropKey, func: Box<Function>, is_static: bool, kind: MethodKind },
    Field { key: PropKey, value: Option<Box<Function>>, is_static: bool },
    StaticBlock(Box<Function>),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MethodKind {
    Method,
    Get,
    Set,
}

#[derive(Debug)]
pub struct Program {
    /// Top-level code as a function (body, strictness, inner_refs...).
    pub func: Function,
    pub is_module: bool,
    /// names used by the skels of lazy functions (None when nothing is lazy)
    pub names: Option<alloc::sync::Arc<crate::lazy::Names>>,
}
