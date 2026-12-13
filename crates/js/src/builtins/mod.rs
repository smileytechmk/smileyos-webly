//! Standard library.

use alloc::string::String;
use alloc::vec::Vec;

use crate::atoms::a;
use crate::object::*;
use crate::value::*;
use crate::vm::{JsResult, Vm};

pub mod array;
pub mod bigint;
pub mod collections;
pub mod date;
pub mod error;
pub mod function;
pub mod global;
pub mod iterator;
pub mod json;
pub mod number;
pub mod object;
pub mod promise;
pub mod reflect;
pub mod regexp;
pub mod string;
pub mod symbol;
pub mod typed;

#[inline]
pub fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Undefined)
}

pub fn method(vm: &mut Vm, target: ObjId, name: &str, len: u32, f: NativeFn) -> ObjId {
    method_data(vm, target, name, len, f, 0)
}

pub fn method_data(vm: &mut Vm, target: ObjId, name: &str, len: u32, f: NativeFn, data: u32) -> ObjId {
    let fo = vm.new_native(name, len, f, data, false);
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::data(Value::Object(fo), HIDDEN));
    fo
}

pub fn method_sym(vm: &mut Vm, target: ObjId, s: SymId, name: &str, len: u32, f: NativeFn) -> ObjId {
    let fo = vm.new_native(name, len, f, 0, false);
    vm.obj_mut(target).props.insert(PropKey::Sym(s), Prop::data(Value::Object(fo), HIDDEN));
    fo
}

pub fn getter(vm: &mut Vm, target: ObjId, name: &str, f: NativeFn) {
    let gname = alloc::format!("get {}", name);
    let g = vm.new_native(&gname, 0, f, 0, false);
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::accessor(Some(g), None, CONFIGURABLE));
}

pub fn getter_data(vm: &mut Vm, target: ObjId, name: &str, f: NativeFn, data: u32) {
    let g = vm.new_native(name, 0, f, data, false);
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::accessor(Some(g), None, CONFIGURABLE));
}

pub fn accessor(vm: &mut Vm, target: ObjId, name: &str, g: NativeFn, s: NativeFn, data: u32) {
    let go = vm.new_native(name, 0, g, data, false);
    let so = vm.new_native(name, 1, s, data, false);
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::accessor(Some(go), Some(so), CONFIGURABLE | ENUMERABLE));
}

pub fn constant(vm: &mut Vm, target: ObjId, name: &str, v: Value) {
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::data(v, 0));
}

pub fn value_prop(vm: &mut Vm, target: ObjId, name: &str, v: Value) {
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::data(v, HIDDEN));
}

/// Creates a native constructor with the given prototype object and installs it globally.
pub fn ctor(vm: &mut Vm, name: &str, len: u32, f: NativeFn, proto: ObjId) -> ObjId {
    let c = vm.new_native(name, len, f, 0, true);
    vm.obj_mut(c).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(proto), 0));
    vm.obj_mut(proto).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(c), HIDDEN));
    let g = vm.global;
    let k = vm.key_str(name);
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(c), HIDDEN));
    c
}

pub fn this_obj(vm: &mut Vm, info: &CallInfo) -> JsResult<ObjId> {
    match &info.this {
        Value::Object(o) => Ok(*o),
        v => vm.to_object(v),
    }
}

pub fn to_str_arg(vm: &mut Vm, args: &[Value], i: usize) -> JsResult<JsStr> {
    let v = arg(args, i);
    vm.to_js_string(&v)
}

pub fn fn_name_of(vm: &mut Vm, f: ObjId) -> String {
    match vm.obj(f).props.get(&PropKey::Atom(a::NAME)) {
        Some(PropRef { val: PropVal::Data(Value::String(s)), .. }) => String::from(s.as_str()),
        _ => String::new(),
    }
}

fn empty_fn(_vm: &mut Vm, _info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Undefined)
}

pub fn init(vm: &mut Vm) {
    // the two root objects
    let op = vm.alloc(Obj::new(ObjKind::Ordinary, None));
    vm.intr.object_proto = op.0;
    let fp = vm.alloc(Obj::new(ObjKind::Function(Func::Native { f: empty_fn, data: 0, ctor: false }), Some(op)));
    vm.intr.function_proto = fp.0;
    vm.obj_mut(fp).props.insert(PropKey::Atom(a::LENGTH), Prop::data(Value::Number(0.0), CONFIGURABLE));
    vm.obj_mut(fp).props.insert(PropKey::Atom(a::NAME), Prop::data(Value::str(""), CONFIGURABLE));
    let g = vm.alloc(Obj::new(ObjKind::Ordinary, Some(op)));
    vm.global = g;
    vm.roots.push(Value::Object(g));
    object::init(vm);
    function::init(vm);
    symbol::init(vm);
    error::init(vm);
    iterator::init(vm);
    array::init(vm);
    string::init(vm);
    number::init(vm);
    bigint::init(vm);
    json::init(vm);
    regexp::init(vm);
    date::init(vm);
    collections::init(vm);
    promise::init(vm);
    reflect::init(vm);
    typed::init(vm);
    global::init(vm);
    // keep every intrinsic alive
    let ids: Vec<u32> = {
        let i = &vm.intr;
        let mut v = alloc::vec![
            i.object_proto,
            i.function_proto,
            i.array_proto,
            i.string_proto,
            i.number_proto,
            i.boolean_proto,
            i.symbol_proto,
            i.bigint_proto,
            i.error_proto,
            i.type_error_proto,
            i.range_error_proto,
            i.syntax_error_proto,
            i.reference_error_proto,
            i.eval_error_proto,
            i.uri_error_proto,
            i.aggregate_error_proto,
            i.iterator_proto,
            i.async_iterator_proto,
            i.array_iter_proto,
            i.string_iter_proto,
            i.map_iter_proto,
            i.set_iter_proto,
            i.regexp_string_iter_proto,
            i.generator_proto,
            i.async_generator_proto,
            i.generator_function_proto,
            i.async_function_proto,
            i.async_generator_function_proto,
            i.promise_proto,
            i.promise_ctor,
            i.regexp_proto,
            i.date_proto,
            i.map_proto,
            i.set_proto,
            i.weakmap_proto,
            i.weakset_proto,
            i.arraybuffer_proto,
            i.dataview_proto,
            i.typed_array_proto,
            i.array_ctor,
            i.object_ctor,
            i.function_ctor,
            i.array_values,
            i.eval_fn,
            i.throw_type_error,
            i.error_stack_get,
            i.error_stack_set,
        ];
        v.extend_from_slice(&i.typed_protos);
        v
    };
    for id in ids {
        if id != 0 || true {
            vm.roots.push(Value::Object(ObjId(id)));
        }
    }
}
