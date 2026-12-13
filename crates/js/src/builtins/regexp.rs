//! RegExp objects.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use super::*;
use crate::regexp::{RegExp, Text};
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let rp = vm.new_object_with_proto(Some(op));
    vm.intr.regexp_proto = rp.0;
    let c = ctor(vm, "RegExp", 2, regexp_ctor, rp);
    let sg = vm.new_native("get [Symbol.species]", 0, super::iterator::return_this, 0, false);
    vm.obj_mut(c).props.insert(PropKey::Sym(sym::SPECIES), Prop::accessor(Some(sg), None, CONFIGURABLE));
    method(vm, rp, "exec", 1, exec);
    method(vm, rp, "test", 1, test);
    method(vm, rp, "toString", 0, to_string);
    method(vm, rp, "compile", 2, compile);
    getter(vm, rp, "source", source);
    getter(vm, rp, "flags", flags);
    for (n, d) in [("global", 0u32), ("ignoreCase", 1), ("multiline", 2), ("dotAll", 3), ("unicode", 4), ("sticky", 5), ("hasIndices", 6), ("unicodeSets", 7)] {
        getter_data(vm, rp, n, flag_getter, d);
    }
    method_sym(vm, rp, sym::MATCH, "[Symbol.match]", 1, sym_match);
    method_sym(vm, rp, sym::MATCH_ALL, "[Symbol.matchAll]", 1, sym_match_all);
    method_sym(vm, rp, sym::REPLACE, "[Symbol.replace]", 2, sym_replace);
    method_sym(vm, rp, sym::SEARCH, "[Symbol.search]", 1, sym_search);
    method_sym(vm, rp, sym::SPLIT, "[Symbol.split]", 2, sym_split);
}

impl Vm {
    pub fn new_regexp(&mut self, src: &str, flags: &str) -> JsResult<Value> {
        let proto = ObjId(self.intr.regexp_proto);
        self.new_regexp_with_proto(src, flags, proto)
    }

    fn new_regexp_with_proto(&mut self, src: &str, flags: &str, proto: ObjId) -> JsResult<Value> {
        let re = match RegExp::new(src, flags) {
            Ok(r) => r,
            Err(e) => return Err(self.syntax_error(&alloc::format!("Invalid regular expression: /{}/{}: {}", src, flags, e))),
        };
        let o = self.alloc(Obj::new(ObjKind::RegExp(Box::new(re)), Some(proto)));
        self.obj_mut(o).props.insert(PropKey::Atom(a::LAST_INDEX), Prop::data(Value::Number(0.0), WRITABLE));
        Ok(Value::Object(o))
    }
}

fn regexp_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let p = arg(args, 0);
    let f = arg(args, 1);
    let (src, mut fl) = match &p {
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::RegExp(r) => {
                if info.new_target.is_undefined() && f.is_undefined() {
                    return Ok(p.clone());
                }
                (r.source.clone(), r.flags.to_string())
            }
            _ => (String::from(vm.to_js_string(&p)?.as_str()), String::new()),
        },
        Value::Undefined => (String::from("(?:)"), String::new()),
        _ => (String::from(vm.to_js_string(&p)?.as_str()), String::new()),
    };
    if !f.is_undefined() {
        fl = String::from(vm.to_js_string(&f)?.as_str());
    }
    let nt = if info.new_target.is_undefined() { Value::Object(info.callee) } else { info.new_target.clone() };
    let proto = vm.proto_from_ctor(&nt, vm.intr.regexp_proto)?;
    let src = if src.is_empty() { String::from("(?:)") } else { src };
    vm.new_regexp_with_proto(&src, &fl, proto)
}

fn this_re(vm: &mut Vm, info: &CallInfo) -> JsResult<ObjId> {
    match &info.this {
        Value::Object(o) if matches!(vm.obj(*o).kind, ObjKind::RegExp(_)) => Ok(*o),
        _ => vm.throw_type("RegExp method called on incompatible receiver"),
    }
}

/// RegExpBuiltinExec: returns the match array or null; updates lastIndex.
pub fn regexp_exec(vm: &mut Vm, re: ObjId, s: &JsStr) -> JsResult<Value> {
    let (global, sticky, has_indices) = match &vm.obj(re).kind {
        ObjKind::RegExp(r) => (r.flags.global, r.flags.sticky, r.flags.has_indices),
        _ => return vm.throw_type("not a RegExp"),
    };
    let li = vm.get(re, PropKey::Atom(a::LAST_INDEX))?;
    let mut last = if global || sticky { vm.to_length(&li)? } else { 0 };
    if last > s.len() {
        if global || sticky {
            vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number(0.0), &Value::Object(re))?;
        }
        return Ok(Value::Null);
    }
    let text = Text::new(s);
    let m = match &vm.obj(re).kind {
        ObjKind::RegExp(r) => r.exec_at(&text, last, sticky),
        _ => None,
    };
    let Some(m) = m else {
        if global || sticky {
            vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number(0.0), &Value::Object(re))?;
        }
        return Ok(Value::Null);
    };
    let (ms, me) = m.caps[0].unwrap();
    last = me;
    if global || sticky {
        vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number(last as f64), &Value::Object(re))?;
    }
    build_match(vm, re, s, &m, ms, has_indices)
}

fn build_match(vm: &mut Vm, re: ObjId, s: &JsStr, m: &crate::regexp::Match, ms: usize, has_indices: bool) -> JsResult<Value> {
    let mut items = Vec::with_capacity(m.caps.len());
    for c in &m.caps {
        items.push(match c {
            Some((a, b)) => Value::String(s.substring(*a, *b)),
            None => Value::Undefined,
        });
    }
    let arr = vm.new_array(items);
    vm.define_data(arr, PropKey::Atom(a::INDEX), Value::Number(ms as f64), DEFAULT_FLAGS);
    vm.define_data(arr, PropKey::Atom(a::INPUT), Value::String(s.clone()), DEFAULT_FLAGS);
    let names: Vec<(String, usize)> = match &vm.obj(re).kind {
        ObjKind::RegExp(r) => r.names.clone(),
        _ => Vec::new(),
    };
    let groups = if names.is_empty() {
        Value::Undefined
    } else {
        let g = vm.new_object_with_proto(None);
        for (n, i) in &names {
            let v = match m.caps.get(*i).copied().flatten() {
                Some((a, b)) => Value::String(s.substring(a, b)),
                None => Value::Undefined,
            };
            let k = vm.key_str(n);
            vm.define_data(g, k, v, DEFAULT_FLAGS);
        }
        Value::Object(g)
    };
    vm.define_data(arr, PropKey::Atom(a::GROUPS), groups, DEFAULT_FLAGS);
    if has_indices {
        let mut ind = Vec::new();
        for c in &m.caps {
            ind.push(match c {
                Some((a, b)) => Value::Object(vm.new_array(alloc::vec![Value::Number(*a as f64), Value::Number(*b as f64)])),
                None => Value::Undefined,
            });
        }
        let ia = vm.new_array(ind);
        let k = vm.key_str("indices");
        vm.define_data(arr, k, Value::Object(ia), DEFAULT_FLAGS);
    }
    Ok(Value::Object(arr))
}

/// Calls a user-overridden `exec` if present (RegExpExec).
fn re_exec(vm: &mut Vm, re: ObjId, s: &JsStr) -> JsResult<Value> {
    let e = vm.get(re, PropKey::Atom(a::EXEC))?;
    if let Value::Object(eo) = &e {
        if let ObjKind::Function(Func::Native { f, .. }) = &vm.obj(*eo).kind {
            if *f as usize == exec as usize {
                return regexp_exec(vm, re, s);
            }
        }
        if vm.is_callable(&e) {
            let r = vm.call(&e, Value::Object(re), &[Value::String(s.clone())])?;
            return Ok(r);
        }
    }
    regexp_exec(vm, re, s)
}

fn exec(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let re = this_re(vm, info)?;
    let s = to_str_arg(vm, args, 0)?;
    regexp_exec(vm, re, &s)
}

fn test(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(re) = info.this.clone() else { return vm.throw_type("RegExp.prototype.test called on incompatible receiver") };
    let s = to_str_arg(vm, args, 0)?;
    // fast path: non-global, no lastIndex juggling, no match array
    if let ObjKind::RegExp(r) = &vm.obj(re).kind {
        if !r.flags.global && !r.flags.sticky {
            let text = Text::new(&s);
            let found = r.exec_at(&text, 0, false).is_some();
            return Ok(Value::Bool(found));
        }
    }
    let r = re_exec(vm, re, &s)?;
    Ok(Value::Bool(!matches!(r, Value::Null)))
}

fn to_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let Value::Object(re) = info.this.clone() else { return vm.throw_type("not an object") };
    let s = vm.get(re, PropKey::Atom(a::SOURCE))?;
    let s = vm.to_js_string(&s)?;
    let f = vm.get(re, PropKey::Atom(a::FLAGS))?;
    let f = vm.to_js_string(&f)?;
    Ok(Value::string(alloc::format!("/{}/{}", s, f)))
}

fn compile(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let re = this_re(vm, info)?;
    let src = String::from(to_str_arg(vm, args, 0)?.as_str());
    let fl = if arg(args, 1).is_undefined() { String::new() } else { String::from(to_str_arg(vm, args, 1)?.as_str()) };
    match RegExp::new(&src, &fl) {
        Ok(r) => {
            vm.obj_mut(re).kind = ObjKind::RegExp(Box::new(r));
            vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number(0.0), &Value::Object(re))?;
            Ok(Value::Object(re))
        }
        Err(e) => Err(vm.syntax_error(&e)),
    }
}

fn source(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    match &info.this {
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::RegExp(r) => {
                let s = r.source.replace('/', "\\/").replace('\n', "\\n");
                Ok(Value::string(s))
            }
            _ => Ok(Value::str("(?:)")),
        },
        _ => vm.throw_type("RegExp.prototype.source getter called on non-object"),
    }
}

fn flags(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    match &info.this {
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::RegExp(r) => Ok(Value::string(r.flags.to_string())),
            _ => Ok(Value::str("")),
        },
        _ => vm.throw_type("RegExp.prototype.flags getter called on non-object"),
    }
}

fn flag_getter(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    match &info.this {
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::RegExp(r) => {
                let f = &r.flags;
                Ok(Value::Bool(match info.data {
                    0 => f.global,
                    1 => f.ignore_case,
                    2 => f.multiline,
                    3 => f.dot_all,
                    4 => f.unicode,
                    5 => f.sticky,
                    6 => f.has_indices,
                    _ => f.unicode_sets,
                }))
            }
            _ => Ok(Value::Undefined),
        },
        _ => vm.throw_type("RegExp flag getter called on non-object"),
    }
}

fn is_global(vm: &Vm, re: ObjId) -> bool {
    matches!(&vm.obj(re).kind, ObjKind::RegExp(r) if r.flags.global)
}

pub fn regexp_match(vm: &mut Vm, re: ObjId, s: &JsStr) -> JsResult<Value> {
    if !is_global(vm, re) {
        return re_exec(vm, re, s);
    }
    vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number(0.0), &Value::Object(re))?;
    let mut out = Vec::new();
    loop {
        let m = re_exec(vm, re, s)?;
        if let Value::Null = m {
            break;
        }
        let m0 = vm.get_elem(&m, &Value::Number(0.0))?;
        let ms = vm.to_js_string(&m0)?;
        if ms.is_empty() {
            let li = vm.get(re, PropKey::Atom(a::LAST_INDEX))?;
            let li = vm.to_length(&li)?;
            vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number((li + 1) as f64), &Value::Object(re))?;
        }
        out.push(Value::String(ms));
        if out.len() > 10_000_000 {
            break;
        }
    }
    if out.is_empty() {
        return Ok(Value::Null);
    }
    Ok(Value::Object(vm.new_array(out)))
}

pub fn regexp_search(vm: &mut Vm, re: ObjId, s: &JsStr) -> JsResult<Value> {
    let prev = vm.get(re, PropKey::Atom(a::LAST_INDEX))?;
    vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number(0.0), &Value::Object(re))?;
    let m = re_exec(vm, re, s)?;
    vm.set(re, PropKey::Atom(a::LAST_INDEX), prev, &Value::Object(re))?;
    match m {
        Value::Null => Ok(Value::Number(-1.0)),
        m => vm.get_value_prop(&m, PropKey::Atom(a::INDEX)),
    }
}

pub fn regexp_replace(vm: &mut Vm, re: ObjId, s: &JsStr, repl: &Value) -> JsResult<Value> {
    let global = is_global(vm, re);
    if global {
        vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number(0.0), &Value::Object(re))?;
    }
    let func = vm.is_callable(repl);
    let rs = if func { JsStr::new("") } else { vm.to_js_string(repl)? };
    let mut results = Vec::new();
    loop {
        let m = re_exec(vm, re, s)?;
        if let Value::Null = m {
            break;
        }
        results.push(m.clone());
        if !global {
            break;
        }
        let m0 = vm.get_elem(&m, &Value::Number(0.0))?;
        let ms = vm.to_js_string(&m0)?;
        if ms.is_empty() {
            let li = vm.get(re, PropKey::Atom(a::LAST_INDEX))?;
            let li = vm.to_length(&li)?;
            vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number((li + 1) as f64), &Value::Object(re))?;
        }
        if results.len() > 10_000_000 {
            break;
        }
    }
    let mut out = String::new();
    let mut next = 0usize;
    // (the match records live only here while the replacer runs: pinned)
    let mark = vm.pins.len();
    if func {
        for m in &results {
            vm.pin(m);
        }
    }
    let r = regexp_replace_loop(vm, results, s, &rs, repl, func, &mut out, &mut next);
    vm.unpin_to(mark);
    r?;
    if next < s.len() {
        out.push_str(s.substring(next, s.len()).as_str());
    }
    Ok(Value::string(out))
}

fn regexp_replace_loop(vm: &mut Vm, results: Vec<Value>, s: &JsStr, rs: &JsStr, repl: &Value, func: bool, out: &mut String, next: &mut usize) -> JsResult<()> {
    for m in results {
        let caps_all = vm.array_like_to_vec(&m)?;
        let matched = vm.to_js_string(&caps_all.first().cloned().unwrap_or(Value::Undefined))?;
        let pos_v = vm.get_value_prop(&m, PropKey::Atom(a::INDEX))?;
        let pos = vm.to_int(&pos_v)?;
        let pos = if pos < 0.0 { 0 } else { (pos as usize).min(s.len()) };
        let caps: Vec<Value> = caps_all.iter().skip(1).cloned().collect();
        let groups = vm.get_value_prop(&m, PropKey::Atom(a::GROUPS))?;
        let r = if func {
            let mut args = Vec::with_capacity(caps.len() + 3);
            args.push(Value::String(matched.clone()));
            args.extend(caps.iter().cloned());
            args.push(Value::Number(pos as f64));
            args.push(Value::String(s.clone()));
            if !groups.is_undefined() {
                args.push(groups.clone());
            }
            let v = vm.call_back(repl, Value::Undefined, &args, &[])?;
            String::from(vm.to_js_string(&v)?.as_str())
        } else {
            super::string::expand_replacement(rs.as_str(), matched.as_str(), s, pos, &caps, &groups, vm)?
        };
        if pos >= *next {
            out.push_str(s.substring(*next, pos).as_str());
            out.push_str(&r);
            *next = pos + matched.len();
        }
    }
    Ok(())
}

pub fn regexp_split(vm: &mut Vm, re: ObjId, s: &JsStr, limit: usize) -> JsResult<Value> {
    let r = match &vm.obj(re).kind {
        ObjKind::RegExp(r) => RegExp::new(&r.source, &r.flags.to_string().replace('g', "").replace('y', "")).ok(),
        _ => None,
    };
    let Some(r) = r else { return Ok(Value::Object(vm.new_array(Vec::new()))) };
    let mut out = Vec::new();
    if limit == 0 {
        return Ok(Value::Object(vm.new_array(out)));
    }
    let text = Text::new(s);
    if s.is_empty() {
        if r.exec_at(&text, 0, true).is_none() {
            out.push(Value::String(s.clone()));
        }
        return Ok(Value::Object(vm.new_array(out)));
    }
    let mut p = 0usize;
    let mut q = 0usize;
    while q < s.len() {
        match r.exec_at(&text, q, true) {
            None => q += 1,
            Some(m) => {
                let (_, e) = m.caps[0].unwrap();
                let e = e.min(s.len());
                if e == p {
                    q += 1;
                    continue;
                }
                out.push(Value::String(s.substring(p, q)));
                if out.len() >= limit {
                    return Ok(Value::Object(vm.new_array(out)));
                }
                for c in m.caps.iter().skip(1) {
                    out.push(match c {
                        Some((a, b)) => Value::String(s.substring(*a, *b)),
                        None => Value::Undefined,
                    });
                    if out.len() >= limit {
                        return Ok(Value::Object(vm.new_array(out)));
                    }
                }
                p = e;
                q = p;
            }
        }
    }
    out.push(Value::String(s.substring(p, s.len())));
    Ok(Value::Object(vm.new_array(out)))
}

fn sym_match(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let re = this_re(vm, info)?;
    let s = to_str_arg(vm, args, 0)?;
    regexp_match(vm, re, &s)
}

fn sym_match_all(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let re = this_re(vm, info)?;
    let s = to_str_arg(vm, args, 0)?;
    let p = ObjId(vm.intr.regexp_string_iter_proto);
    let global = is_global(vm, re);
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::RegExpStringIter { re, s, global, unicode: false, done: false }, Some(p)))))
}

fn sym_replace(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let re = this_re(vm, info)?;
    let s = to_str_arg(vm, args, 0)?;
    regexp_replace(vm, re, &s, &arg(args, 1))
}

fn sym_search(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let re = this_re(vm, info)?;
    let s = to_str_arg(vm, args, 0)?;
    regexp_search(vm, re, &s)
}

fn sym_split(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let re = this_re(vm, info)?;
    let s = to_str_arg(vm, args, 0)?;
    let lim = arg(args, 1);
    let limit = if lim.is_undefined() { u32::MAX as usize } else { to_uint32(vm.to_number(&lim)?) as usize };
    regexp_split(vm, re, &s, limit)
}
