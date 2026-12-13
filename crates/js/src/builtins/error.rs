//! Error types.

use alloc::format;
use alloc::string::String;

use super::*;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let ep = vm.new_object_with_proto(Some(op));
    vm.intr.error_proto = ep.0;
    let ec = ctor(vm, "Error", 1, error_ctor, ep);
    method(vm, ec, "captureStackTrace", 1, capture_stack_trace);
    vm.intr.error_stack_get = vm.new_native("stack", 0, stack_get, 0, false).0;
    vm.intr.error_stack_set = vm.new_native("stack", 1, stack_set, 0, false).0;
    value_prop(vm, ec, "stackTraceLimit", Value::Number(10.0));
    value_prop(vm, ep, "name", Value::str("Error"));
    value_prop(vm, ep, "message", Value::str(""));
    method(vm, ep, "toString", 0, to_string);
    let kinds: [(&str, u32); 7] = [("TypeError", 1), ("RangeError", 2), ("SyntaxError", 3), ("ReferenceError", 4), ("EvalError", 5), ("URIError", 6), ("AggregateError", 7)];
    for (name, id) in kinds {
        let p = vm.new_object_with_proto(Some(ep));
        let c = vm.new_native(name, 1, error_ctor, id, true);
        vm.obj_mut(c).proto = Some(ec);
        vm.obj_mut(c).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(p), 0));
        vm.obj_mut(p).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(c), HIDDEN));
        value_prop(vm, p, "name", Value::str(name));
        value_prop(vm, p, "message", Value::str(""));
        let g = vm.global;
        let k = vm.key_str(name);
        vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(c), HIDDEN));
        match id {
            1 => vm.intr.type_error_proto = p.0,
            2 => vm.intr.range_error_proto = p.0,
            3 => vm.intr.syntax_error_proto = p.0,
            4 => vm.intr.reference_error_proto = p.0,
            5 => vm.intr.eval_error_proto = p.0,
            6 => vm.intr.uri_error_proto = p.0,
            _ => vm.intr.aggregate_error_proto = p.0,
        }
    }
}

fn error_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let fallback = match info.data {
        1 => vm.intr.type_error_proto,
        2 => vm.intr.range_error_proto,
        3 => vm.intr.syntax_error_proto,
        4 => vm.intr.reference_error_proto,
        5 => vm.intr.eval_error_proto,
        6 => vm.intr.uri_error_proto,
        7 => vm.intr.aggregate_error_proto,
        _ => vm.intr.error_proto,
    };
    let nt = if info.new_target.is_undefined() { Value::Object(info.callee) } else { info.new_target.clone() };
    let proto = vm.proto_from_ctor(&nt, fallback)?;
    let o = vm.alloc(Obj::new(ObjKind::Error(None), Some(proto)));
    let (msg_i, opt_i) = if info.data == 7 { (1, 2) } else { (0, 1) };
    let m = arg(args, msg_i);
    if !m.is_undefined() {
        let s = vm.to_js_string(&m)?;
        vm.obj_mut(o).props.insert(PropKey::Atom(a::MESSAGE), Prop::data(Value::String(s), HIDDEN));
    }
    if let Value::Object(opts) = arg(args, opt_i) {
        if vm.has_property(opts, PropKey::Atom(a::CAUSE))? {
            let c = vm.get(opts, PropKey::Atom(a::CAUSE))?;
            vm.obj_mut(o).props.insert(PropKey::Atom(a::CAUSE), Prop::data(c, HIDDEN));
        }
    }
    if info.data == 7 {
        let errs = vm.iterate_to_vec(&arg(args, 0))?;
        let arr = vm.new_array(errs);
        vm.obj_mut(o).props.insert(PropKey::Atom(a::ERRORS), Prop::data(Value::Object(arr), HIDDEN));
    }
    // stack
    let name = vm.get(o, PropKey::Atom(a::NAME))?;
    let name = vm.to_string_lossy(&name);
    let msg = vm.get(o, PropKey::Atom(a::MESSAGE))?;
    let msg = vm.to_string_lossy(&msg);
    let head = if msg.is_empty() { name } else { format!("{}: {}", name, msg) };
    if let Some(h) = vm.error_hook {
        h(vm, &head);
    }
    vm.pend_stack(o, head);
    Ok(Value::Object(o))
}

fn capture_stack_trace(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if let Value::Object(o) = arg(args, 0) {
        vm.pend_stack(o, String::from("Error"));
    }
    Ok(Value::Undefined)
}

fn stack_get(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let mut cur = info.this.as_object();
    for _ in 0..64 {
        let Some(o) = cur else { break };
        if matches!(vm.obj(o).kind, ObjKind::Error(Some(_))) {
            return Ok(vm.settle_stack(o));
        }
        cur = vm.obj(o).proto;
    }
    Ok(Value::Undefined)
}

fn stack_set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Some(o) = info.this.as_object() else { return Ok(Value::Undefined) };
    let key = PropKey::Atom(a::STACK);
    let getter = Some(ObjId(vm.intr.error_stack_get));
    let own = match vm.obj(o).props.get(&key) {
        Some(PropRef { val: PropVal::Accessor(acc), flags }) if acc.getter() == getter => Some(flags),
        Some(_) => return Ok(Value::Undefined),
        None => None,
    };
    let v = arg(args, 0);
    let obj = vm.obj_mut(o);
    match own {
        Some(flags) if flags & CONFIGURABLE != 0 => {
            if let ObjKind::Error(slot) = &mut obj.kind {
                *slot = None;
            }
            obj.props.insert(key, Prop::data(v, HIDDEN));
        }
        Some(_) => {}
        None if obj.extensible => obj.props.insert(key, Prop::data(v, DEFAULT_FLAGS)),
        None => {}
    }
    Ok(Value::Undefined)
}

fn to_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let Value::Object(o) = &info.this else { return vm.throw_type("Error.prototype.toString called on non-object") };
    let o = *o;
    let n = vm.get(o, PropKey::Atom(a::NAME))?;
    let name = if n.is_undefined() { String::from("Error") } else { vm.to_rust_string(&n)? };
    let m = vm.get(o, PropKey::Atom(a::MESSAGE))?;
    let msg = if m.is_undefined() { String::new() } else { vm.to_rust_string(&m)? };
    Ok(Value::string(if name.is_empty() {
        msg
    } else if msg.is_empty() {
        name
    } else {
        format!("{}: {}", name, msg)
    }))
}
