//! Interned property names.

use alloc::vec::Vec;

use crate::util::{fx_map, FxMap};
use crate::value::{Atom, JsStr};

macro_rules! atoms {
    ($($id:ident = $s:expr),* $(,)?) => {
        pub mod a {
            use crate::value::Atom;
            atoms!(@consts 0u32, $($id),*);
        }
        pub const PREDEFINED: &[&str] = &[$($s),*];
    };
    (@consts $n:expr, $id:ident $(, $rest:ident)*) => {
        pub const $id: Atom = Atom($n);
        atoms!(@consts $n + 1u32 $(, $rest)*);
    };
    (@consts $n:expr) => {};
}

atoms! {
    EMPTY = "",
    LENGTH = "length",
    PROTOTYPE = "prototype",
    CONSTRUCTOR = "constructor",
    NAME = "name",
    MESSAGE = "message",
    STACK = "stack",
    CAUSE = "cause",
    TO_STRING = "toString",
    VALUE_OF = "valueOf",
    NEXT = "next",
    DONE = "done",
    VALUE = "value",
    RETURN = "return",
    THROW = "throw",
    THEN = "then",
    GET = "get",
    SET = "set",
    WRITABLE = "writable",
    ENUMERABLE = "enumerable",
    CONFIGURABLE = "configurable",
    CALLEE = "callee",
    UNDEFINED = "undefined",
    PROTO = "__proto__",
    INDEX = "index",
    INPUT = "input",
    GROUPS = "groups",
    LAST_INDEX = "lastIndex",
    RAW = "raw",
    TO_JSON = "toJSON",
    DEFAULT = "default",
    ERRORS = "errors",
    REASON = "reason",
    STATUS = "status",
    FULFILLED = "fulfilled",
    REJECTED = "rejected",
    JOIN = "join",
    SOURCE = "source",
    FLAGS = "flags",
    GLOBAL = "global",
    EXEC = "exec",
    HAS = "has",
    DELETE_PROPERTY = "deleteProperty",
    OWN_KEYS = "ownKeys",
    APPLY = "apply",
    CONSTRUCT = "construct",
    DEFINE_PROPERTY = "defineProperty",
    GET_OWN_PROPERTY_DESCRIPTOR = "getOwnPropertyDescriptor",
    GET_PROTOTYPE_OF = "getPrototypeOf",
    SET_PROTOTYPE_OF = "setPrototypeOf",
    IS_EXTENSIBLE = "isExtensible",
    PREVENT_EXTENSIONS = "preventExtensions",
    THIS = "this",
    ARGUMENTS = "arguments",
    ANONYMOUS = "anonymous",
    ADD = "add",
    URL = "url",
    GLOBAL_THIS = "globalThis",
    UNICODE = "unicode",
    STICKY = "sticky",
    IGNORE_CASE = "ignoreCase",
    MULTILINE = "multiline",
    DOT_ALL = "dotAll",
    HAS_INDICES = "hasIndices",
    RESOLVE = "resolve",
    REJECT = "reject",
    PROMISE = "promise",
    EVAL = "eval",
}

#[derive(Clone)]
pub struct Interner {
    pub(crate) strs: Vec<JsStr>,
    pub(crate) map: FxMap<JsStr, u32>,
}

impl Interner {
    pub fn new() -> Interner {
        let mut i = Interner { strs: Vec::new(), map: fx_map() };
        for s in PREDEFINED {
            i.intern(s);
        }
        i
    }

    pub fn intern(&mut self, s: &str) -> Atom {
        if let Some(&n) = self.map.get(s) {
            return Atom(n);
        }
        let js = JsStr::new(s);
        let n = self.strs.len() as u32;
        self.strs.push(js.clone());
        self.map.insert(js, n);
        Atom(n)
    }

    pub fn intern_js(&mut self, s: &JsStr) -> Atom {
        if let Some(&n) = self.map.get(s.as_str()) {
            return Atom(n);
        }
        let n = self.strs.len() as u32;
        self.strs.push(s.clone());
        self.map.insert(s.clone(), n);
        Atom(n)
    }

    pub fn lookup(&self, s: &str) -> Option<Atom> {
        self.map.get(s).map(|&n| Atom(n))
    }

    #[inline]
    pub fn get(&self, a: Atom) -> &JsStr {
        &self.strs[a.0 as usize]
    }

    pub fn len(&self) -> usize {
        self.strs.len()
    }

    /// Drops the atoms from `n` on (the code cache keeps the part that compiled code uses).
    pub fn truncate(&mut self, n: usize) {
        if n >= self.strs.len() {
            return;
        }
        for s in &self.strs[n..] {
            self.map.remove(s.as_str());
        }
        self.strs.truncate(n);
    }
}

/// An empty table (not even the predefined atoms): only for moving a table out of a VM.
impl Default for Interner {
    fn default() -> Interner {
        Interner { strs: Vec::new(), map: fx_map() }
    }
}
