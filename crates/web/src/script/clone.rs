//! Structured clone between script realms (`postMessage` from one frame's JS world to
//! another's): a value of one VM becomes a tree of plain Rust data (`Cloned`), which is built
//! again as new objects in the other VM. As in browsers: functions, symbols, DOM nodes and
//! other host objects cannot be sent (`DataCloneError`); getters run; prototypes are not kept
//! (a class instance arrives as a plain object); shared and cyclic references stay shared.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use smiley_js::object::{ObjKind, PropKey, TypedKind};
use smiley_js::value::{ObjId, Value};
use smiley_js::vm::{JsResult, Vm};

/// A cloned value, VM-independent.
#[derive(Clone, Debug)]
pub enum Cloned {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    /// decimal text
    BigInt(String),
    BoolObj(bool),
    NumObj(f64),
    StrObj(String),
    Date(f64),
    RegExp(String, String),
    Arr { len: u32, items: Vec<(u32, Cloned)>, props: Vec<(String, Cloned)> },
    Obj(Vec<(String, Cloned)>),
    Map(Vec<(Cloned, Cloned)>),
    Set(Vec<Cloned>),
    Buf(Vec<u8>),
    /// a typed array (`kind` = constructor name) or a DataView (`kind` = "DataView")
    View { kind: &'static str, buf: Box<Cloned>, off: u32, len: u32 },
    Err { name: String, msg: String },
    /// the n-th object of this message again (shared or cyclic reference)
    Ref(u32),
    /// a transferred `MessagePort` (its global id)
    Port(u32),
}

/// Objects deeper than this are refused (a message is data, not a whole object graph).
const MAX_DEPTH: u32 = 200;
/// At most this many objects in one message.
const MAX_OBJECTS: usize = 200_000;

fn typed_name(k: TypedKind) -> &'static str {
    match k {
        TypedKind::Int8 => "Int8Array",
        TypedKind::Uint8 => "Uint8Array",
        TypedKind::Uint8Clamped => "Uint8ClampedArray",
        TypedKind::Int16 => "Int16Array",
        TypedKind::Uint16 => "Uint16Array",
        TypedKind::Int32 => "Int32Array",
        TypedKind::Uint32 => "Uint32Array",
        TypedKind::Float32 => "Float32Array",
        TypedKind::Float64 => "Float64Array",
    }
}

fn clone_error(vm: &mut Vm, what: &str) -> Value {
    let p = vm.intr.error_proto;
    vm.make_error(p, &alloc::format!("DataCloneError: Failed to execute 'postMessage': {} could not be cloned.", what))
}

/// Clones `v` out of `vm`. `ports`: the MessagePort objects being transferred with their ids
/// (they become `Cloned::Port`). Errors are JS values to throw (`DataCloneError`).
pub fn clone_out(vm: &mut Vm, v: &Value, ports: &[(ObjId, u32)]) -> JsResult<Cloned> {
    let mut seen: Vec<ObjId> = Vec::new();
    out_val(vm, v, ports, &mut seen, 0)
}

fn out_val(vm: &mut Vm, v: &Value, ports: &[(ObjId, u32)], seen: &mut Vec<ObjId>, depth: u32) -> JsResult<Cloned> {
    Ok(match v {
        Value::Undefined | Value::Empty => Cloned::Undef,
        Value::Null => Cloned::Null,
        Value::Bool(b) => Cloned::Bool(*b),
        Value::Number(n) => Cloned::Num(*n),
        Value::String(s) => Cloned::Str(String::from(s.as_str())),
        Value::BigInt(b) => Cloned::BigInt(b.to_string_radix(10)),
        Value::Symbol(_) => return Err(clone_error(vm, "Symbol()")),
        Value::Object(o) => return out_obj(vm, *o, ports, seen, depth),
    })
}

fn out_obj(vm: &mut Vm, o: ObjId, ports: &[(ObjId, u32)], seen: &mut Vec<ObjId>, depth: u32) -> JsResult<Cloned> {
    if let Some(i) = seen.iter().position(|&x| x == o) {
        return Ok(Cloned::Ref(i as u32));
    }
    if let Some(&(_, id)) = ports.iter().find(|(p, _)| *p == o) {
        seen.push(o);
        return Ok(Cloned::Port(id));
    }
    if depth > MAX_DEPTH || seen.len() >= MAX_OBJECTS {
        return Err(clone_error(vm, "A very deep or very big object"));
    }
    // what kind of object: read it first (the borrow of the object table ends here)
    enum K {
        Plain,
        Array,
        Bool(bool),
        Num(f64),
        Str(String),
        Date(f64),
        RegExp,
        Map(Vec<(Value, Value)>),
        Set(Vec<Value>),
        Buf(Vec<u8>),
        Typed(&'static str, ObjId, u32, u32),
        View(ObjId, u32, u32),
        Error,
        Refuse(&'static str),
    }
    let k = match &vm.obj(o).kind {
        ObjKind::Ordinary | ObjKind::Arguments => K::Plain,
        ObjKind::Array(_) => K::Array,
        ObjKind::Boolean(b) => K::Bool(*b),
        ObjKind::Number(n) => K::Num(*n),
        ObjKind::String(s) => K::Str(String::from(s.as_str())),
        ObjKind::Date(t) => K::Date(*t),
        ObjKind::RegExp(_) => K::RegExp,
        ObjKind::Map(m) => K::Map(m.keys.iter().zip(m.vals.iter()).filter(|(k, _)| !matches!(k, Value::Empty)).map(|(k, v)| (k.clone(), v.clone())).collect()),
        ObjKind::Set(m) => K::Set(m.keys.iter().filter(|k| !matches!(k, Value::Empty)).cloned().collect()),
        ObjKind::ArrayBuffer(b) => K::Buf(b.clone()),
        ObjKind::TypedArray { kind, buffer, offset, length } => K::Typed(typed_name(*kind), *buffer, *offset, *length),
        ObjKind::DataView { buffer, offset, length } => K::View(*buffer, *offset, *length),
        ObjKind::Error(_) => K::Error,
        ObjKind::Function(_) => K::Refuse("A function"),
        ObjKind::Host { .. } => K::Refuse("A DOM object"),
        ObjKind::Symbol(_) => K::Refuse("A Symbol"),
        ObjKind::Promise(_) => K::Refuse("A Promise"),
        ObjKind::WeakMap(_) | ObjKind::WeakSet(_) => K::Refuse("A WeakMap / WeakSet"),
        ObjKind::Proxy { .. } => K::Refuse("A Proxy"),
        // (a boxed BigInt arrives as the plain value: not numbered, like primitives)
        ObjKind::BigInt(b) => return Ok(Cloned::BigInt(b.to_string_radix(10))),
        _ => K::Refuse("This object"),
    };
    seen.push(o);
    let d = depth + 1;
    Ok(match k {
        K::Refuse(what) => return Err(clone_error(vm, what)),
        K::Bool(b) => Cloned::BoolObj(b),
        K::Num(n) => Cloned::NumObj(n),
        K::Str(s) => Cloned::StrObj(s),
        K::Date(t) => Cloned::Date(t),
        K::RegExp => {
            let src = vm.key_str("source");
            let src = vm.get(o, src)?;
            let src = vm.to_rust_string(&src)?;
            let fl = vm.key_str("flags");
            let fl = vm.get(o, fl)?;
            let fl = vm.to_rust_string(&fl)?;
            Cloned::RegExp(src, fl)
        }
        K::Buf(b) => Cloned::Buf(b),
        K::Typed(name, buf, off, len) => {
            let b = out_obj(vm, buf, ports, seen, d)?;
            Cloned::View { kind: name, buf: Box::new(b), off, len }
        }
        K::View(buf, off, len) => {
            let b = out_obj(vm, buf, ports, seen, d)?;
            Cloned::View { kind: "DataView", buf: Box::new(b), off, len }
        }
        K::Error => {
            let nk = vm.key_str("name");
            let name = vm.get(o, nk)?;
            let name = if name.is_undefined() { String::from("Error") } else { vm.to_rust_string(&name)? };
            let mk = vm.key_str("message");
            let msg = vm.get(o, mk)?;
            let msg = if msg.is_undefined() { String::new() } else { vm.to_rust_string(&msg)? };
            Cloned::Err { name, msg }
        }
        K::Map(entries) => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let kc = out_val(vm, &k, ports, seen, d)?;
                let vc = out_val(vm, &v, ports, seen, d)?;
                out.push((kc, vc));
            }
            Cloned::Map(out)
        }
        K::Set(items) => {
            let mut out = Vec::with_capacity(items.len());
            for v in items {
                out.push(out_val(vm, &v, ports, seen, d)?);
            }
            Cloned::Set(out)
        }
        K::Array => {
            let lk = vm.key_str("length");
            let len = vm.get(o, lk)?;
            let len = vm.to_number(&len)? as u32;
            let mut items = Vec::new();
            let mut props = Vec::new();
            for key in vm.own_enum_string_keys(o)? {
                let v = vm.get(o, key)?;
                let c = out_val(vm, &v, ports, seen, d)?;
                match key {
                    PropKey::Index(i) => items.push((i, c)),
                    _ => props.push((vm.key_to_string(&key), c)),
                }
            }
            Cloned::Arr { len, items, props }
        }
        K::Plain => {
            let mut props = Vec::new();
            for key in vm.own_enum_string_keys(o)? {
                let v = vm.get(o, key)?;
                let c = out_val(vm, &v, ports, seen, d)?;
                props.push((vm.key_to_string(&key), c));
            }
            Cloned::Obj(props)
        }
    })
}

/// Builds `c` as new values in `vm`. `port`: makes the MessagePort object for a transferred
/// port id in this realm.
pub fn clone_in(vm: &mut Vm, c: &Cloned, port: &mut dyn FnMut(&mut Vm, u32) -> Value) -> Value {
    let mut made: Vec<Value> = Vec::new();
    in_val(vm, c, &mut made, port)
}

fn ctor(vm: &mut Vm, name: &str) -> Value {
    let k = vm.key_str(name);
    let g = vm.global;
    vm.get(g, k).unwrap_or(Value::Undefined)
}

fn construct(vm: &mut Vm, name: &str, args: &[Value]) -> Value {
    let f = ctor(vm, name);
    if !vm.is_callable(&f) {
        return Value::Undefined;
    }
    vm.construct(&f, args, &f).unwrap_or(Value::Undefined)
}

fn set_prop(vm: &mut Vm, o: &Value, key: &str, v: Value) {
    if let Value::Object(id) = o {
        let k = vm.key_str(key);
        vm.define_data(*id, k, v, smiley_js::object::DEFAULT_FLAGS);
    }
}

fn call_method(vm: &mut Vm, o: &Value, name: &str, args: &[Value]) {
    if let Value::Object(id) = o {
        let k = vm.key_str(name);
        if let Ok(f) = vm.get(*id, k) {
            let _ = vm.call(&f, o.clone(), args);
        }
    }
}

fn in_val(vm: &mut Vm, c: &Cloned, made: &mut Vec<Value>, port: &mut dyn FnMut(&mut Vm, u32) -> Value) -> Value {
    match c {
        Cloned::Undef => Value::Undefined,
        Cloned::Null => Value::Null,
        Cloned::Bool(b) => Value::Bool(*b),
        Cloned::Num(n) => Value::Number(*n),
        Cloned::Str(s) => Value::str(s),
        Cloned::BigInt(t) => {
            let f = ctor(vm, "BigInt");
            vm.call(&f, Value::Undefined, &[Value::str(t)]).unwrap_or(Value::Undefined)
        }
        Cloned::Ref(i) => made.get(*i as usize).cloned().unwrap_or(Value::Undefined),
        Cloned::Port(id) => {
            let p = port(vm, *id);
            made.push(p.clone());
            p
        }
        Cloned::BoolObj(b) => {
            let v = construct(vm, "Boolean", &[Value::Bool(*b)]);
            made.push(v.clone());
            v
        }
        Cloned::NumObj(n) => {
            let v = construct(vm, "Number", &[Value::Number(*n)]);
            made.push(v.clone());
            v
        }
        Cloned::StrObj(s) => {
            let v = construct(vm, "String", &[Value::str(s)]);
            made.push(v.clone());
            v
        }
        Cloned::Date(t) => {
            let v = construct(vm, "Date", &[Value::Number(*t)]);
            made.push(v.clone());
            v
        }
        Cloned::RegExp(src, fl) => {
            let v = construct(vm, "RegExp", &[Value::str(src), Value::str(fl)]);
            made.push(v.clone());
            v
        }
        Cloned::Err { name, msg } => {
            let ctor_name = match name.as_str() {
                "EvalError" | "RangeError" | "ReferenceError" | "SyntaxError" | "TypeError" | "URIError" => name.as_str(),
                _ => "Error",
            };
            let v = construct(vm, ctor_name, &[Value::str(msg)]);
            if ctor_name == "Error" && name != "Error" {
                set_prop(vm, &v, "name", Value::str(name));
            }
            made.push(v.clone());
            v
        }
        Cloned::Buf(b) => {
            let o = vm.new_array_buffer(b.clone());
            made.push(Value::Object(o));
            Value::Object(o)
        }
        Cloned::View { kind, buf, off, len } => {
            // the object comes before its buffer in the numbering (as in `clone_out`)
            let at = made.len();
            made.push(Value::Undefined);
            let b = in_val(vm, buf, made, port);
            let v = construct(vm, kind, &[b, Value::Number(*off as f64), Value::Number(*len as f64)]);
            made[at] = v.clone();
            v
        }
        Cloned::Map(entries) => {
            let m = construct(vm, "Map", &[]);
            made.push(m.clone());
            for (k, v) in entries {
                let kv = in_val(vm, k, made, port);
                let vv = in_val(vm, v, made, port);
                call_method(vm, &m, "set", &[kv, vv]);
            }
            m
        }
        Cloned::Set(items) => {
            let s = construct(vm, "Set", &[]);
            made.push(s.clone());
            for v in items {
                let vv = in_val(vm, v, made, port);
                call_method(vm, &s, "add", &[vv]);
            }
            s
        }
        Cloned::Arr { len, items, props } => {
            let a = vm.new_array(Vec::new());
            let av = Value::Object(a);
            made.push(av.clone());
            let mut elems: Vec<Value> = alloc::vec![Value::Empty; (*len as usize).min(1 << 24)];
            for (i, c) in items {
                let v = in_val(vm, c, made, port);
                if let Some(slot) = elems.get_mut(*i as usize) {
                    *slot = v;
                }
            }
            if let ObjKind::Array(v) = &mut vm.obj_mut(a).kind {
                *v = elems;
            }
            for (k, c) in props {
                let v = in_val(vm, c, made, port);
                set_prop(vm, &av, k, v);
            }
            av
        }
        Cloned::Obj(props) => {
            let o = vm.new_object_room(props.len());
            let ov = Value::Object(o);
            made.push(ov.clone());
            for (k, c) in props {
                let v = in_val(vm, c, made, port);
                set_prop(vm, &ov, k, v);
            }
            ov
        }
    }
}
