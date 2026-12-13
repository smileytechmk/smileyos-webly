//! Webly JavaScript engine (no_std + alloc).
//!
//! Pipeline: `lexer` -> `parser` (AST) -> `compiler` (bytecode) -> `vm` (stack machine).
//! The standard library lives in `builtins`; `regexp` is a backtracking engine.
#![no_std]
#![allow(clippy::new_without_default, clippy::type_complexity)]

extern crate alloc;
#[cfg(test)]
extern crate std;

pub mod ast;
pub mod bigint;
pub mod atoms;
pub mod builtins;
pub mod bytecode;
pub mod census;
pub mod compiler;
pub mod gc;
pub mod intrinsic;
pub mod lazy;
pub mod lexer;
pub mod name;
pub mod numconv;
pub mod object;
pub mod objtable;
pub mod ops;
pub mod parser;
pub mod prof;
pub mod regexp;
pub mod util;
pub mod value;
pub mod visit;
pub mod vm;

pub use name::Name;
pub use object::{CallInfo, NativeFn, Obj, ObjKind, Prop, PropKey, PropVal};
pub use value::{Atom, JsStr, ObjId, Value};
pub use vm::{JsResult, Vm};

#[cfg(test)]
mod tests;
