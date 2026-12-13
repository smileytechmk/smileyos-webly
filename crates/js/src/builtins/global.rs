//! Global functions, console, eval.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::*;
use crate::vm::Job;

pub fn init(vm: &mut Vm) {
    let g = vm.global;
    let gt = vm.key_str("globalThis");
    vm.obj_mut(g).props.insert(gt, Prop::data(Value::Object(g), HIDDEN));
    constant(vm, g, "undefined", Value::Undefined);
    constant(vm, g, "NaN", Value::Number(f64::NAN));
    constant(vm, g, "Infinity", Value::Number(f64::INFINITY));
    method(vm, g, "isNaN", 1, is_nan);
    method(vm, g, "isFinite", 1, is_finite);
    method_data(vm, g, "encodeURIComponent", 1, encode, 0);
    method_data(vm, g, "encodeURI", 1, encode, 1);
    method_data(vm, g, "decodeURIComponent", 1, decode, 0);
    method_data(vm, g, "decodeURI", 1, decode, 1);
    method(vm, g, "escape", 1, escape);
    method(vm, g, "unescape", 1, unescape);
    let ev = method(vm, g, "eval", 1, eval);
    vm.intr.eval_fn = ev.0;
    method(vm, g, "queueMicrotask", 1, queue_microtask);
    method(vm, g, "structuredClone", 1, structured_clone);
    // console
    let c = vm.new_object();
    let k = vm.key_str("console");
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(c), HIDDEN));
    for (n, lvl) in [("log", 1u32), ("info", 1), ("debug", 0), ("trace", 0), ("dir", 1), ("dirxml", 1), ("table", 1), ("warn", 2), ("error", 3), ("group", 1), ("groupCollapsed", 1), ("timeLog", 1)] {
        method_data(vm, c, n, 0, console_log, lvl);
    }
    for n in ["groupEnd", "time", "timeEnd", "count", "countReset", "clear", "profile", "profileEnd", "timeStamp"] {
        method(vm, c, n, 0, noop);
    }
    method(vm, c, "assert", 0, console_assert);
}

fn noop(_vm: &mut Vm, _i: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Undefined)
}

fn is_nan(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(vm.to_number(&arg(args, 0))?.is_nan()))
}

fn is_finite(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(vm.to_number(&arg(args, 0))?.is_finite()))
}

fn encode(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    let keep: &[u8] = if info.data == 0 { b"-_.!~*'()" } else { b"-_.!~*'();/?:@&=+$,#" };
    let mut out = String::new();
    for &b in s.as_str().as_bytes() {
        if b.is_ascii_alphanumeric() || keep.contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    Ok(Value::string(out))
}

fn decode(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    let b = s.as_str().as_bytes();
    let reserved: &[u8] = b";/?:@&=+$,#";
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = core::str::from_utf8(b.get(i + 1..i + 3).unwrap_or(b"")).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            match h {
                Some(v) => {
                    if info.data == 1 && reserved.contains(&v) {
                        out.extend_from_slice(&b[i..i + 3]);
                    } else {
                        out.push(v);
                    }
                    i += 3;
                }
                None => return Err(uri_error(vm)),
            }
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    match String::from_utf8(out) {
        Ok(s) => Ok(Value::string(s)),
        Err(_) => Err(uri_error(vm)),
    }
}

fn uri_error(vm: &mut Vm) -> Value {
    let p = vm.intr.uri_error_proto;
    vm.make_error(p, "URI malformed")
}

fn escape(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    let mut out = String::new();
    for u in s.to_utf16() {
        let c = u as u32;
        if c < 128 && ((c as u8).is_ascii_alphanumeric() || b"@*_+-./".contains(&(c as u8))) {
            out.push(c as u8 as char);
        } else if c < 256 {
            out.push_str(&format!("%{:02X}", c));
        } else {
            out.push_str(&format!("%u{:04X}", c));
        }
    }
    Ok(Value::string(out))
}

fn unescape(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    let u = s.to_utf16();
    let mut out: Vec<u16> = Vec::new();
    let mut i = 0;
    let hex = |v: &[u16]| -> Option<u16> {
        let st: String = v.iter().map(|&c| c as u8 as char).collect();
        u16::from_str_radix(&st, 16).ok()
    };
    while i < u.len() {
        if u[i] == b'%' as u16 {
            if i + 5 < u.len() + 0 || i + 6 <= u.len() {
                if u[i + 1] == b'u' as u16 {
                    if let Some(v) = u.get(i + 2..i + 6).and_then(hex) {
                        out.push(v);
                        i += 6;
                        continue;
                    }
                }
            }
            if let Some(v) = u.get(i + 1..i + 3).and_then(hex) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(u[i]);
        i += 1;
    }
    Ok(Value::String(JsStr::from_utf16(&out)))
}

/// Indirect eval: runs in the global scope and returns the completion value.
fn eval(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let v = arg(args, 0);
    let Value::String(src) = v else { return Ok(v) };
    let s = String::from(src.as_str());
    let code = vm.compile(&s, "eval", false, true)?;
    let g = vm.global;
    vm.run_code(code, Value::Object(g))
}

fn queue_microtask(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let f = arg(args, 0);
    if !vm.is_callable(&f) {
        return vm.throw_type("The callback provided as parameter 1 is not a function.");
    }
    vm.enqueue(Job::Call(f, Vec::new()));
    Ok(Value::Undefined)
}

fn structured_clone(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let v = arg(args, 0);
    clone_value(vm, &v, 0)
}

fn clone_value(vm: &mut Vm, v: &Value, depth: u32) -> JsResult<Value> {
    if depth > 200 {
        return vm.throw_range("structuredClone: too deep");
    }
    let Value::Object(o) = v else { return Ok(v.clone()) };
    let o = *o;
    match &vm.obj(o).kind {
        ObjKind::Array(items) => {
            let items = items.clone();
            let mut out = Vec::with_capacity(items.len());
            for it in items {
                out.push(clone_value(vm, &it, depth + 1)?);
            }
            Ok(Value::Object(vm.new_array(out)))
        }
        ObjKind::Date(t) => {
            let t = *t;
            let p = ObjId(vm.intr.date_proto);
            Ok(Value::Object(vm.alloc(Obj::new(ObjKind::Date(t), Some(p)))))
        }
        ObjKind::Function(_) => {
            let p = vm.intr.error_proto;
            Err(vm.make_error(p, "DataCloneError: function could not be cloned"))
        }
        ObjKind::Map(d) => {
            let d = (**d).clone();
            let p = ObjId(vm.intr.map_proto);
            Ok(Value::Object(vm.alloc(Obj::new(ObjKind::Map(alloc::boxed::Box::new(d)), Some(p)))))
        }
        ObjKind::Set(d) => {
            let d = (**d).clone();
            let p = ObjId(vm.intr.set_proto);
            Ok(Value::Object(vm.alloc(Obj::new(ObjKind::Set(alloc::boxed::Box::new(d)), Some(p)))))
        }
        _ => {
            let n = vm.new_object();
            let keys = vm.own_enum_string_keys(o)?;
            for k in keys {
                let x = vm.get(o, k)?;
                let c = clone_value(vm, &x, depth + 1)?;
                vm.define_data(n, k, c, DEFAULT_FLAGS);
            }
            Ok(Value::Object(n))
        }
    }
}

/// Formats a value for the console (strings raw, objects summarized).
pub fn inspect(vm: &mut Vm, v: &Value, depth: u32) -> String {
    match v {
        Value::String(s) => {
            if depth == 0 {
                String::from(s.as_str())
            } else {
                format!("'{}'", s.as_str())
            }
        }
        Value::Object(o) => {
            let o = *o;
            if depth > 2 {
                return String::from("[Object]");
            }
            match &vm.obj(o).kind {
                ObjKind::Function(_) => {
                    let n = fn_name_of(vm, o);
                    if n.is_empty() {
                        String::from("[Function (anonymous)]")
                    } else {
                        format!("[Function: {}]", n)
                    }
                }
                ObjKind::Error(_) => {
                    let st = vm.get(o, PropKey::Atom(a::STACK)).ok().map(|s| vm.to_string_lossy(&s)).unwrap_or_default();
                    st
                }
                ObjKind::Array(items) => {
                    let items: Vec<Value> = items.iter().take(30).cloned().collect();
                    let n = match &vm.obj(o).kind {
                        ObjKind::Array(a) => a.len(),
                        _ => 0,
                    };
                    let mut parts = Vec::new();
                    for it in items {
                        parts.push(inspect(vm, &it, depth + 1));
                    }
                    if n > 30 {
                        parts.push(format!("... {} more items", n - 30));
                    }
                    format!("[ {} ]", parts.join(", "))
                }
                ObjKind::Promise(p) => format!("Promise {{ <{}> }}", match p.state {
                    PromiseState::Pending => "pending",
                    PromiseState::Fulfilled => "fulfilled",
                    PromiseState::Rejected => "rejected",
                }),
                ObjKind::Date(t) => super::date::iso_string(*t),
                ObjKind::RegExp(r) => format!("/{}/{}", r.source, r.flags.to_string()),
                ObjKind::Host { .. } => {
                    let t = vm.to_string_lossy(v);
                    t
                }
                _ => {
                    let keys = vm.own_enum_string_keys(o).unwrap_or_default();
                    let mut parts = Vec::new();
                    for k in keys.into_iter().take(20) {
                        let val = vm.get(o, k).unwrap_or(Value::Undefined);
                        let ks = vm.key_to_string(&k);
                        let vs = inspect(vm, &val, depth + 1);
                        parts.push(format!("{}: {}", ks, vs));
                    }
                    if parts.is_empty() {
                        String::from("{}")
                    } else {
                        format!("{{ {} }}", parts.join(", "))
                    }
                }
            }
        }
        Value::Number(n) if *n == 0.0 && n.is_sign_negative() => String::from("-0"),
        other => vm.to_string_lossy(other),
    }
}

fn console_log(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut parts = Vec::new();
    // printf-style %s/%d/%o in the first argument
    let mut rest_start = 0;
    if let Some(Value::String(f)) = args.first() {
        if f.as_str().contains('%') && args.len() > 1 {
            let mut out = String::new();
            let mut ai = 1;
            let mut chars = f.as_str().chars().peekable();
            while let Some(c) = chars.next() {
                if c == '%' {
                    match chars.peek() {
                        Some('s') | Some('d') | Some('i') | Some('f') | Some('o') | Some('O') | Some('c') => {
                            let k = chars.next().unwrap();
                            if ai < args.len() {
                                if k != 'c' {
                                    out.push_str(&inspect(vm, &args[ai], 0));
                                }
                                ai += 1;
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                out.push(c);
            }
            parts.push(out);
            rest_start = ai;
        }
    }
    let start = if parts.is_empty() { 0 } else { rest_start };
    for a in args.iter().skip(start) {
        parts.push(inspect(vm, a, 0));
    }
    let msg = parts.join(" ");
    if let Some(c) = vm.console {
        c(vm, info.data as u8, &msg);
    }
    Ok(Value::Undefined)
}

fn console_assert(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if !arg(args, 0).truthy() {
        let mut parts = alloc::vec![String::from("Assertion failed")];
        for a in args.iter().skip(1) {
            parts.push(inspect(vm, a, 0));
        }
        let msg = parts.join(" ");
        if let Some(c) = vm.console {
            c(vm, 3, &msg);
        }
    }
    Ok(Value::Undefined)
}
