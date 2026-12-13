//! Symbol.

use alloc::format;
use alloc::string::String;

use super::*;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let sp = vm.new_object_with_proto(Some(op));
    vm.intr.symbol_proto = sp.0;
    let c = ctor(vm, "Symbol", 0, symbol_ctor, sp);
    let names = ["iterator", "asyncIterator", "hasInstance", "toPrimitive", "toStringTag", "species", "isConcatSpreadable", "unscopables", "match", "matchAll", "replace", "search", "split"];
    for (i, n) in names.iter().enumerate() {
        constant(vm, c, n, Value::Symbol(SymId(i as u32)));
    }
    method(vm, c, "for", 1, symbol_for);
    method(vm, c, "keyFor", 1, key_for);
    method(vm, sp, "toString", 0, to_string);
    method(vm, sp, "valueOf", 0, value_of);
    getter(vm, sp, "description", description);
    vm.obj_mut(sp).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("Symbol"), CONFIGURABLE));
    let tp = vm.new_native("[Symbol.toPrimitive]", 1, value_of, 0, false);
    vm.obj_mut(sp).props.insert(PropKey::Sym(sym::TO_PRIMITIVE), Prop::data(Value::Object(tp), CONFIGURABLE));
}

fn symbol_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if !info.new_target.is_undefined() {
        return vm.throw_type("Symbol is not a constructor");
    }
    let d = arg(args, 0);
    let desc = if d.is_undefined() { None } else { Some(vm.to_js_string(&d)?) };
    Ok(Value::Symbol(vm.new_symbol(desc, false)))
}

fn this_sym(vm: &mut Vm, v: &Value) -> JsResult<SymId> {
    match v {
        Value::Symbol(s) => Ok(*s),
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::Symbol(s) => Ok(*s),
            _ => vm.throw_type("not a symbol"),
        },
        _ => vm.throw_type("not a symbol"),
    }
}

fn symbol_for(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = to_str_arg(vm, args, 0)?;
    if let Some(s) = vm.sym_registry.get(&k) {
        return Ok(Value::Symbol(*s));
    }
    let s = vm.new_symbol(Some(k.clone()), false);
    vm.symbols[s.0 as usize].registered = true;
    vm.sym_registry.insert(k, s);
    Ok(Value::Symbol(s))
}

fn key_for(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Symbol(s) = arg(args, 0) else { return vm.throw_type("not a symbol") };
    let d = &vm.symbols[s.0 as usize];
    if d.registered {
        return Ok(d.desc.clone().map(Value::String).unwrap_or(Value::Undefined));
    }
    Ok(Value::Undefined)
}

fn to_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_sym(vm, &info.this)?;
    let d = vm.symbols[s.0 as usize].desc.clone();
    Ok(Value::string(format!("Symbol({})", d.map(|d| String::from(d.as_str())).unwrap_or_default())))
}

fn value_of(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Symbol(this_sym(vm, &info.this)?))
}

fn description(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_sym(vm, &info.this)?;
    Ok(vm.symbols[s.0 as usize].desc.clone().map(Value::String).unwrap_or(Value::Undefined))
}
