//! Array.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use super::iterator::make_array_iter;
use super::*;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let ap = vm.alloc(Obj::new(ObjKind::Array(Vec::new()), Some(op)));
    vm.intr.array_proto = ap.0;
    let c = ctor(vm, "Array", 1, array_ctor, ap);
    vm.intr.array_ctor = c.0;
    method(vm, c, "isArray", 1, is_array);
    method(vm, c, "from", 1, from);
    method(vm, c, "of", 0, of);
    let sg = vm.new_native("get [Symbol.species]", 0, super::iterator::return_this, 0, false);
    vm.obj_mut(c).props.insert(PropKey::Sym(sym::SPECIES), Prop::accessor(Some(sg), None, CONFIGURABLE));

    let m: &[(&str, u32, NativeFn)] = &[
        ("at", 1, at),
        ("concat", 1, concat),
        ("copyWithin", 2, copy_within),
        ("every", 1, every),
        ("fill", 1, fill),
        ("filter", 1, filter),
        ("find", 1, find),
        ("findIndex", 1, find_index),
        ("findLast", 1, find_last),
        ("findLastIndex", 1, find_last_index),
        ("flat", 0, flat),
        ("flatMap", 1, flat_map),
        ("forEach", 1, for_each),
        ("includes", 1, includes),
        ("indexOf", 1, index_of),
        ("join", 1, join),
        ("lastIndexOf", 1, last_index_of),
        ("map", 1, map),
        ("pop", 0, pop),
        ("push", 1, push),
        ("reduce", 1, reduce),
        ("reduceRight", 1, reduce_right),
        ("reverse", 0, reverse),
        ("shift", 0, shift),
        ("slice", 2, slice),
        ("some", 1, some),
        ("sort", 1, sort),
        ("splice", 2, splice),
        ("toLocaleString", 0, to_locale_string),
        ("toString", 0, to_string),
        ("unshift", 1, unshift),
        ("toReversed", 0, to_reversed),
        ("toSorted", 1, to_sorted),
        ("toSpliced", 2, to_spliced),
        ("with", 2, with),
    ];
    for (n, l, f) in m {
        method(vm, ap, n, *l, *f);
    }
    method_data(vm, ap, "keys", 0, iter_fn, 0);
    method_data(vm, ap, "entries", 0, iter_fn, 2);
    let values = method_data(vm, ap, "values", 0, iter_fn, 1);
    vm.intr.array_values = values.0;
    vm.obj_mut(ap).props.insert(PropKey::Sym(sym::ITERATOR), Prop::data(Value::Object(values), HIDDEN));
}

fn array_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let nt = if info.new_target.is_undefined() { Value::Object(info.callee) } else { info.new_target.clone() };
    let proto = vm.proto_from_ctor(&nt, vm.intr.array_proto)?;
    let v = if args.len() == 1 {
        if let Value::Number(n) = args[0] {
            if n < 0.0 || n != (n as u32) as f64 {
                return vm.throw_range("Invalid array length");
            }
            if n > 50_000_000.0 {
                return vm.throw_range("Array too large");
            }
            vec![Value::Empty; n as usize]
        } else {
            args.to_vec()
        }
    } else {
        args.to_vec()
    };
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::Array(v), Some(proto)))))
}

pub fn is_array_value(vm: &Vm, v: &Value) -> bool {
    match v {
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::Array(_) => true,
            ObjKind::Proxy { target, .. } => is_array_value(vm, &Value::Object(*target)),
            _ => false,
        },
        _ => false,
    }
}

fn is_array(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(is_array_value(vm, &arg(args, 0))))
}

fn from(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let src = arg(args, 0);
    let f = arg(args, 1);
    let this_arg = arg(args, 2);
    if src.is_nullish() {
        return vm.throw_type("Array.from requires an array-like object");
    }
    let it = vm.get_value_prop(&src, PropKey::Sym(sym::ITERATOR))?;
    let items = if !it.is_nullish() { vm.iterate_to_vec(&src)? } else if src.is_object() { vm.array_like_to_vec(&src)? } else { Vec::new() };
    let items = if f.is_undefined() {
        items
    } else {
        // (the items and the results so far live only here: pinned while the callbacks run)
        let mark = vm.pins.len();
        for x in &items {
            vm.pin(x);
        }
        let mut out = Vec::with_capacity(items.len());
        for (i, x) in items.into_iter().enumerate() {
            let r = vm.call_back(&f, this_arg.clone(), &[x, Value::Number(i as f64)], &[])?;
            vm.pin(&r);
            out.push(r);
        }
        vm.unpin_to(mark);
        out
    };
    Ok(Value::Object(vm.new_array(items)))
}

fn of(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Object(vm.new_array(args.to_vec())))
}

/// (object, length) for array methods.
fn this_len(vm: &mut Vm, info: &CallInfo) -> JsResult<(ObjId, usize)> {
    let o = this_obj(vm, info)?;
    if let ObjKind::Array(v) = &vm.obj(o).kind {
        return Ok((o, v.len()));
    }
    let l = vm.get(o, PropKey::Atom(a::LENGTH))?;
    Ok((o, vm.to_length(&l)?))
}

#[inline]
fn get_i(vm: &mut Vm, o: ObjId, i: usize) -> JsResult<Value> {
    if let ObjKind::Array(v) = &vm.obj(o).kind {
        if let Some(x) = v.get(i) {
            if !matches!(x, Value::Empty) {
                return Ok(x.clone());
            }
        }
    }
    vm.get(o, PropKey::Index(i as u32))
}

fn has_i(vm: &mut Vm, o: ObjId, i: usize) -> JsResult<bool> {
    if let ObjKind::Array(v) = &vm.obj(o).kind {
        if let Some(x) = v.get(i) {
            if !matches!(x, Value::Empty) {
                return Ok(true);
            }
        }
    }
    vm.has_property(o, PropKey::Index(i as u32))
}

fn set_i(vm: &mut Vm, o: ObjId, i: usize, v: Value) -> JsResult<()> {
    if !vm.set(o, PropKey::Index(i as u32), v, &Value::Object(o))? {
        return vm.throw_type("Cannot assign to read only property");
    }
    Ok(())
}

fn set_len(vm: &mut Vm, o: ObjId, n: usize) -> JsResult<()> {
    vm.set(o, PropKey::Atom(a::LENGTH), Value::Number(n as f64), &Value::Object(o))?;
    Ok(())
}

/// Snapshot of a real array's elements (holes as Empty) - fast paths.
fn dense(vm: &Vm, o: ObjId) -> Option<Vec<Value>> {
    match &vm.obj(o).kind {
        ObjKind::Array(v) if vm.obj(o).props.len() == 0 => Some(v.clone()),
        _ => None,
    }
}

fn at(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let n = vm.to_int(&arg(args, 0))?;
    let i = if n < 0.0 { len as f64 + n } else { n };
    if i < 0.0 || i >= len as f64 {
        return Ok(Value::Undefined);
    }
    get_i(vm, o, i as usize)
}

fn concat(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let mut out: Vec<Value> = Vec::new();
    let mut items = vec![Value::Object(o)];
    items.extend_from_slice(args);
    for it in items {
        let spreadable = match &it {
            Value::Object(io) => {
                let s = vm.get(*io, PropKey::Sym(sym::IS_CONCAT_SPREADABLE))?;
                if s.is_undefined() {
                    is_array_value(vm, &it)
                } else {
                    s.truthy()
                }
            }
            _ => false,
        };
        if spreadable {
            let io = it.as_object().unwrap();
            if let Some(d) = dense(vm, io) {
                out.extend(d);
            } else {
                let l = vm.get(io, PropKey::Atom(a::LENGTH))?;
                let n = vm.to_length(&l)?;
                for i in 0..n {
                    if has_i(vm, io, i)? {
                        out.push(get_i(vm, io, i)?);
                    } else {
                        out.push(Value::Empty);
                    }
                }
            }
        } else {
            out.push(it);
        }
    }
    Ok(Value::Object(vm.new_array(out)))
}

fn copy_within(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let t = rel_index(vm.to_number(&arg(args, 0))?, len);
    let s = rel_index(vm.to_number(&arg(args, 1))?, len);
    let e = if arg(args, 2).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 2))?, len) };
    let count = e.saturating_sub(s).min(len - t);
    let mut vals = Vec::with_capacity(count);
    for i in 0..count {
        vals.push(get_i(vm, o, s + i)?);
    }
    for (i, v) in vals.into_iter().enumerate() {
        set_i(vm, o, t + i, v)?;
    }
    Ok(Value::Object(o))
}

macro_rules! iter_cb {
    ($vm:ident, $info:ident, $args:ident, |$i:ident, $v:ident, $r:ident| $body:block) => {{
        let (o, len) = this_len($vm, $info)?;
        let f = arg($args, 0);
        if !$vm.is_callable(&f) {
            let d = $vm.debug_value(&f);
            return $vm.throw_type(&alloc::format!("{} is not a function", d));
        }
        let this_arg = arg($args, 1);
        for $i in 0..len {
            if !has_i($vm, o, $i)? {
                continue;
            }
            let $v = get_i($vm, o, $i)?;
            let $r = $vm.call_back(&f, this_arg.clone(), &[$v.clone(), Value::Number($i as f64), Value::Object(o)], &[])?;
            $body
        }
    }};
}

fn every(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    iter_cb!(vm, info, args, |i, v, r| {
        let _ = (i, &v);
        if !r.truthy() {
            return Ok(Value::Bool(false));
        }
    });
    Ok(Value::Bool(true))
}

fn some(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    iter_cb!(vm, info, args, |i, v, r| {
        let _ = (i, &v);
        if r.truthy() {
            return Ok(Value::Bool(true));
        }
    });
    Ok(Value::Bool(false))
}

fn for_each(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    iter_cb!(vm, info, args, |i, v, r| {
        let _ = (i, &v, r);
    });
    Ok(Value::Undefined)
}

fn filter(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut out = Vec::new();
    let mark = vm.pins.len();
    iter_cb!(vm, info, args, |i, v, r| {
        let _ = i;
        if r.truthy() {
            vm.pin(&v);
            out.push(v);
        }
    });
    vm.unpin_to(mark);
    Ok(Value::Object(vm.new_array(out)))
}

fn map(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let f = arg(args, 0);
    if !vm.is_callable(&f) {
        let d = vm.debug_value(&f);
        return vm.throw_type(&alloc::format!("{} is not a function", d));
    }
    let this_arg = arg(args, 1);
    let mut out = vec![Value::Empty; len];
    let mark = vm.pins.len();
    for i in 0..len {
        if !has_i(vm, o, i)? {
            continue;
        }
        let v = get_i(vm, o, i)?;
        let r = vm.call_back(&f, this_arg.clone(), &[v, Value::Number(i as f64), Value::Object(o)], &[])?;
        vm.pin(&r);
        out[i] = r;
    }
    vm.unpin_to(mark);
    Ok(Value::Object(vm.new_array(out)))
}

fn find_generic(vm: &mut Vm, info: &CallInfo, args: &[Value], reverse: bool, want_index: bool) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let f = arg(args, 0);
    if !vm.is_callable(&f) {
        return vm.throw_type("predicate is not a function");
    }
    let this_arg = arg(args, 1);
    for k in 0..len {
        let i = if reverse { len - 1 - k } else { k };
        let v = get_i(vm, o, i)?;
        let r = vm.call_back(&f, this_arg.clone(), &[v.clone(), Value::Number(i as f64), Value::Object(o)], &[])?;
        if r.truthy() {
            return Ok(if want_index { Value::Number(i as f64) } else { v });
        }
    }
    Ok(if want_index { Value::Number(-1.0) } else { Value::Undefined })
}

fn find(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    find_generic(vm, info, args, false, false)
}
fn find_index(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    find_generic(vm, info, args, false, true)
}
fn find_last(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    find_generic(vm, info, args, true, false)
}
fn find_last_index(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    find_generic(vm, info, args, true, true)
}

fn fill(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let v = arg(args, 0);
    let s = if arg(args, 1).is_undefined() { 0 } else { rel_index(vm.to_number(&arg(args, 1))?, len) };
    let e = if arg(args, 2).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 2))?, len) };
    for i in s..e {
        set_i(vm, o, i, v.clone())?;
    }
    Ok(Value::Object(o))
}

fn flatten_into(vm: &mut Vm, out: &mut Vec<Value>, src: ObjId, depth: f64) -> JsResult<()> {
    let l = vm.get(src, PropKey::Atom(a::LENGTH))?;
    let n = vm.to_length(&l)?;
    for i in 0..n {
        if !has_i(vm, src, i)? {
            continue;
        }
        let v = get_i(vm, src, i)?;
        if depth > 0.0 && is_array_value(vm, &v) {
            flatten_into(vm, out, v.as_object().unwrap(), depth - 1.0)?;
        } else {
            out.push(v);
        }
    }
    Ok(())
}

fn flat(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let d = if arg(args, 0).is_undefined() { 1.0 } else { vm.to_int(&arg(args, 0))? };
    let mut out = Vec::new();
    flatten_into(vm, &mut out, o, d)?;
    Ok(Value::Object(vm.new_array(out)))
}

fn flat_map(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut out = Vec::new();
    iter_cb!(vm, info, args, |i, v, r| {
        let _ = (i, v);
        if is_array_value(vm, &r) {
            flatten_into(vm, &mut out, r.as_object().unwrap(), 0.0)?;
        } else {
            out.push(r);
        }
    });
    Ok(Value::Object(vm.new_array(out)))
}

fn includes(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let target = arg(args, 0);
    let start = if args.len() > 1 { rel_index(vm.to_number(&args[1])?, len) } else { 0 };
    if let Some(d) = dense(vm, o) {
        return Ok(Value::Bool(d.iter().skip(start).any(|v| {
            let v = if let Value::Empty = v { &Value::Undefined } else { v };
            same_value_zero(v, &target)
        })));
    }
    for i in start..len {
        let v = get_i(vm, o, i)?;
        if same_value_zero(&v, &target) {
            return Ok(Value::Bool(true));
        }
    }
    Ok(Value::Bool(false))
}

fn index_of(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let target = arg(args, 0);
    let start = if args.len() > 1 { rel_index(vm.to_number(&args[1])?, len) } else { 0 };
    if let Some(d) = dense(vm, o) {
        for (i, v) in d.iter().enumerate().skip(start) {
            if strict_equals(v, &target) && !matches!(v, Value::Empty) {
                return Ok(Value::Number(i as f64));
            }
        }
        return Ok(Value::Number(-1.0));
    }
    for i in start..len {
        if !has_i(vm, o, i)? {
            continue;
        }
        let v = get_i(vm, o, i)?;
        if strict_equals(&v, &target) {
            return Ok(Value::Number(i as f64));
        }
    }
    Ok(Value::Number(-1.0))
}

fn last_index_of(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    if len == 0 {
        return Ok(Value::Number(-1.0));
    }
    let target = arg(args, 0);
    let start = if args.len() > 1 {
        let n = vm.to_int(&args[1])?;
        if n < 0.0 {
            let x = len as f64 + n;
            if x < 0.0 {
                return Ok(Value::Number(-1.0));
            }
            x as usize
        } else if n >= len as f64 {
            len - 1
        } else {
            n as usize
        }
    } else {
        len - 1
    };
    let mut i = start as isize;
    while i >= 0 {
        if has_i(vm, o, i as usize)? {
            let v = get_i(vm, o, i as usize)?;
            if strict_equals(&v, &target) {
                return Ok(Value::Number(i as f64));
            }
        }
        i -= 1;
    }
    Ok(Value::Number(-1.0))
}

pub fn join_values(vm: &mut Vm, o: ObjId, sep: &str) -> JsResult<String> {
    let l = vm.get(o, PropKey::Atom(a::LENGTH))?;
    let len = vm.to_length(&l)?;
    let mut out = String::new();
    for i in 0..len {
        if i > 0 {
            out.push_str(sep);
        }
        let v = get_i(vm, o, i)?;
        match v {
            Value::Undefined | Value::Null | Value::Empty => {}
            Value::String(s) => out.push_str(s.as_str()),
            other => {
                let s = vm.to_js_string(&other)?;
                out.push_str(s.as_str());
            }
        }
        if out.len() > 256 * 1024 * 1024 {
            return vm.throw_range("Invalid string length");
        }
    }
    Ok(out)
}

fn join(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let sep = match arg(args, 0) {
        Value::Undefined => JsStr::new(","),
        v => vm.to_js_string(&v)?,
    };
    // cycle protection
    if vm.roots.iter().any(|r| matches!(r, Value::Object(x) if *x == o)) && false {
        return Ok(Value::str(""));
    }
    Ok(Value::string(join_values(vm, o, sep.as_str())?))
}

fn to_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let j = vm.get(o, PropKey::Atom(a::JOIN))?;
    if vm.is_callable(&j) {
        return vm.call(&j, Value::Object(o), &[]);
    }
    let t = super::object::class_tag(vm, &Value::Object(o))?;
    Ok(Value::string(alloc::format!("[object {}]", t)))
}

fn to_locale_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    Ok(Value::string(join_values(vm, o, ",")?))
}

fn pop(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    if let ObjKind::Array(v) = &mut vm.obj_mut(o).kind {
        let x = v.pop();
        return Ok(match x {
            Some(Value::Empty) | None => Value::Undefined,
            Some(x) => x,
        });
    }
    let (o, len) = this_len(vm, info)?;
    if len == 0 {
        set_len(vm, o, 0)?;
        return Ok(Value::Undefined);
    }
    let v = get_i(vm, o, len - 1)?;
    vm.delete_prop(o, PropKey::Index((len - 1) as u32))?;
    set_len(vm, o, len - 1)?;
    Ok(v)
}

fn push(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let ext = vm.obj(o).extensible;
    if let ObjKind::Array(v) = &mut vm.obj_mut(o).kind {
        if ext {
            v.extend_from_slice(args);
            return Ok(Value::Number(v.len() as f64));
        }
        return vm.throw_type("Cannot add property, object is not extensible");
    }
    let (o, len) = this_len(vm, info)?;
    for (i, a) in args.iter().enumerate() {
        set_i(vm, o, len + i, a.clone())?;
    }
    set_len(vm, o, len + args.len())?;
    Ok(Value::Number((len + args.len()) as f64))
}

fn reduce_generic(vm: &mut Vm, info: &CallInfo, args: &[Value], right: bool) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let f = arg(args, 0);
    if !vm.is_callable(&f) {
        return vm.throw_type("reducer is not a function");
    }
    let mut k = 0usize;
    let idx = |k: usize| if right { len - 1 - k } else { k };
    let mut acc = if args.len() >= 2 {
        args[1].clone()
    } else {
        loop {
            if k >= len {
                return vm.throw_type("Reduce of empty array with no initial value");
            }
            let i = idx(k);
            k += 1;
            if has_i(vm, o, i)? {
                break get_i(vm, o, i)?;
            }
        }
    };
    while k < len {
        let i = idx(k);
        k += 1;
        if !has_i(vm, o, i)? {
            continue;
        }
        let v = get_i(vm, o, i)?;
        acc = vm.call_back(&f, Value::Undefined, &[acc, v, Value::Number(i as f64), Value::Object(o)], &[])?;
    }
    Ok(acc)
}

fn reduce(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    reduce_generic(vm, info, args, false)
}

fn reduce_right(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    reduce_generic(vm, info, args, true)
}

fn reverse(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    if let ObjKind::Array(v) = &mut vm.obj_mut(o).kind {
        v.reverse();
        return Ok(Value::Object(o));
    }
    let (o, len) = this_len(vm, info)?;
    let mut vals = Vec::with_capacity(len);
    for i in 0..len {
        vals.push(get_i(vm, o, i)?);
    }
    for (i, v) in vals.into_iter().rev().enumerate() {
        set_i(vm, o, i, v)?;
    }
    Ok(Value::Object(o))
}

fn to_reversed(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let mut vals = Vec::with_capacity(len);
    for i in 0..len {
        vals.push(get_i(vm, o, i)?);
    }
    vals.reverse();
    Ok(Value::Object(vm.new_array(vals)))
}

fn shift(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    if let ObjKind::Array(v) = &mut vm.obj_mut(o).kind {
        if v.is_empty() {
            return Ok(Value::Undefined);
        }
        let x = v.remove(0);
        return Ok(if let Value::Empty = x { Value::Undefined } else { x });
    }
    let (o, len) = this_len(vm, info)?;
    if len == 0 {
        set_len(vm, o, 0)?;
        return Ok(Value::Undefined);
    }
    let first = get_i(vm, o, 0)?;
    for i in 1..len {
        let v = get_i(vm, o, i)?;
        set_i(vm, o, i - 1, v)?;
    }
    vm.delete_prop(o, PropKey::Index((len - 1) as u32))?;
    set_len(vm, o, len - 1)?;
    Ok(first)
}

fn unshift(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    if let ObjKind::Array(v) = &mut vm.obj_mut(o).kind {
        let mut n = args.to_vec();
        n.extend(v.drain(..));
        *v = n;
        return Ok(Value::Number(v.len() as f64));
    }
    let (o, len) = this_len(vm, info)?;
    let mut vals = args.to_vec();
    for i in 0..len {
        vals.push(get_i(vm, o, i)?);
    }
    let n = vals.len();
    for (i, v) in vals.into_iter().enumerate() {
        set_i(vm, o, i, v)?;
    }
    set_len(vm, o, n)?;
    Ok(Value::Number(n as f64))
}

fn slice(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let s = if arg(args, 0).is_undefined() { 0 } else { rel_index(vm.to_number(&arg(args, 0))?, len) };
    let e = if arg(args, 1).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 1))?, len) };
    if let Some(d) = dense(vm, o) {
        let out = if s < e { d[s..e.min(d.len())].to_vec() } else { Vec::new() };
        return Ok(Value::Object(vm.new_array(out)));
    }
    let mut out = Vec::new();
    for i in s..e {
        if has_i(vm, o, i)? {
            out.push(get_i(vm, o, i)?);
        } else {
            out.push(Value::Empty);
        }
    }
    Ok(Value::Object(vm.new_array(out)))
}

fn splice(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let s = rel_index(vm.to_number(&arg(args, 0))?, len);
    let dc = if args.is_empty() {
        0
    } else if args.len() == 1 {
        len - s
    } else {
        let d = vm.to_int(&args[1])?;
        (if d < 0.0 { 0.0 } else { d } as usize).min(len - s)
    };
    let items: Vec<Value> = if args.len() > 2 { args[2..].to_vec() } else { Vec::new() };
    if let ObjKind::Array(v) = &mut vm.obj_mut(o).kind {
        let removed: Vec<Value> = v.splice(s..s + dc, items).collect();
        return Ok(Value::Object(vm.new_array(removed)));
    }
    let mut vals = Vec::with_capacity(len);
    for i in 0..len {
        vals.push(get_i(vm, o, i)?);
    }
    let removed: Vec<Value> = vals.splice(s..s + dc, items).collect();
    let n = vals.len();
    for (i, v) in vals.into_iter().enumerate() {
        set_i(vm, o, i, v)?;
    }
    for i in n..len {
        vm.delete_prop(o, PropKey::Index(i as u32))?;
    }
    set_len(vm, o, n)?;
    Ok(Value::Object(vm.new_array(removed)))
}

fn to_spliced(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let mut vals = Vec::with_capacity(len);
    for i in 0..len {
        vals.push(get_i(vm, o, i)?);
    }
    let s = rel_index(vm.to_number(&arg(args, 0))?, len);
    let dc = if args.len() < 2 { if args.is_empty() { 0 } else { len - s } } else {
        let d = vm.to_int(&args[1])?;
        (if d < 0.0 { 0.0 } else { d } as usize).min(len - s)
    };
    let items: Vec<Value> = if args.len() > 2 { args[2..].to_vec() } else { Vec::new() };
    vals.splice(s..s + dc, items);
    Ok(Value::Object(vm.new_array(vals)))
}

fn with(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, len) = this_len(vm, info)?;
    let mut vals = Vec::with_capacity(len);
    for i in 0..len {
        vals.push(get_i(vm, o, i)?);
    }
    let n = vm.to_int(&arg(args, 0))?;
    let i = if n < 0.0 { len as f64 + n } else { n };
    if i < 0.0 || i >= len as f64 {
        return vm.throw_range("Invalid index");
    }
    vals[i as usize] = arg(args, 1);
    Ok(Value::Object(vm.new_array(vals)))
}

/// Stable merge sort with a fallible comparator.
/// (With a comparator the values are pinned while it runs: they live only in `vals`. The
/// caller pins the array they go back into.)
pub fn sort_values(vm: &mut Vm, vals: &mut Vec<Value>, cmp: &Value) -> JsResult<()> {
    let mark = vm.pins.len();
    if !cmp.is_undefined() {
        for v in vals.iter() {
            vm.pin(v);
        }
    }
    let r = sort_values_inner(vm, vals, cmp);
    vm.unpin_to(mark);
    r
}

fn sort_values_inner(vm: &mut Vm, vals: &mut Vec<Value>, cmp: &Value) -> JsResult<()> {
    fn compare(vm: &mut Vm, a: &Value, b: &Value, cmp: &Value) -> JsResult<core::cmp::Ordering> {
        use core::cmp::Ordering;
        match (a, b) {
            (Value::Undefined, Value::Undefined) => return Ok(Ordering::Equal),
            (Value::Undefined, _) => return Ok(Ordering::Greater),
            (_, Value::Undefined) => return Ok(Ordering::Less),
            _ => {}
        }
        if cmp.is_undefined() {
            if let (Value::Number(x), Value::Number(y)) = (a, b) {
                if x == y {
                    return Ok(Ordering::Equal);
                }
            }
            let sa = vm.to_js_string(a)?;
            let sb = vm.to_js_string(b)?;
            return Ok(sa.cmp(&sb));
        }
        let r = vm.call_back(cmp, Value::Undefined, &[a.clone(), b.clone()], &[])?;
        let n = vm.to_number(&r)?;
        Ok(if n < 0.0 {
            Ordering::Less
        } else if n > 0.0 {
            Ordering::Greater
        } else {
            Ordering::Equal
        })
    }
    let n = vals.len();
    if n < 2 {
        return Ok(());
    }
    // insertion sort for small runs, then bottom-up merge
    let run = 16;
    let mut i = 0;
    while i < n {
        let end = (i + run).min(n);
        for j in i + 1..end {
            let mut k = j;
            while k > i {
                if compare(vm, &vals[k - 1], &vals[k], cmp)? == core::cmp::Ordering::Greater {
                    vals.swap(k - 1, k);
                    k -= 1;
                } else {
                    break;
                }
            }
        }
        i = end;
    }
    let mut width = run;
    let mut buf: Vec<Value> = Vec::with_capacity(n);
    while width < n {
        let mut lo = 0;
        buf.clear();
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut a, mut b) = (lo, mid);
            while a < mid && b < hi {
                if compare(vm, &vals[b], &vals[a], cmp)? == core::cmp::Ordering::Less {
                    buf.push(vals[b].clone());
                    b += 1;
                } else {
                    buf.push(vals[a].clone());
                    a += 1;
                }
            }
            buf.extend_from_slice(&vals[a..mid]);
            buf.extend_from_slice(&vals[b..hi]);
            lo = hi;
        }
        core::mem::swap(vals, &mut buf);
        width *= 2;
    }
    Ok(())
}

fn sort(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let cmp = arg(args, 0);
    if !cmp.is_undefined() && !vm.is_callable(&cmp) {
        return vm.throw_type("The comparison function must be either a function or undefined");
    }
    let (o, len) = this_len(vm, info)?;
    let mut vals = Vec::with_capacity(len);
    let mut holes = 0;
    for i in 0..len {
        if has_i(vm, o, i)? {
            vals.push(get_i(vm, o, i)?);
        } else {
            holes += 1;
        }
    }
    let mark = vm.pins.len();
    vm.pins.push(Value::Object(o));
    let r = sort_values(vm, &mut vals, &cmp);
    vm.unpin_to(mark);
    r?;
    let n = vals.len();
    if let ObjKind::Array(v) = &mut vm.obj_mut(o).kind {
        *v = vals;
        v.resize(n + holes, Value::Empty);
        return Ok(Value::Object(o));
    }
    for (i, v) in vals.into_iter().enumerate() {
        set_i(vm, o, i, v)?;
    }
    for i in n..len {
        vm.delete_prop(o, PropKey::Index(i as u32))?;
    }
    Ok(Value::Object(o))
}

fn to_sorted(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let cmp = arg(args, 0);
    let (o, len) = this_len(vm, info)?;
    let mut vals = Vec::with_capacity(len);
    for i in 0..len {
        vals.push(get_i(vm, o, i)?);
    }
    sort_values(vm, &mut vals, &cmp)?;
    Ok(Value::Object(vm.new_array(vals)))
}

fn iter_fn(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let kind = match info.data {
        0 => IterKind::Keys,
        1 => IterKind::Values,
        _ => IterKind::Entries,
    };
    Ok(make_array_iter(vm, o, kind))
}
