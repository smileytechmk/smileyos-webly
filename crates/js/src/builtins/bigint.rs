//! BigInt constructor and prototype.

use alloc::sync::Arc;

use super::*;
use crate::bigint::BigInt;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let bp = vm.new_object_with_proto(Some(op));
    vm.intr.bigint_proto = bp.0;
    let c = ctor(vm, "BigInt", 1, bigint_ctor, bp);
    method(vm, c, "asUintN", 2, as_uint_n);
    method(vm, c, "asIntN", 2, as_int_n);
    method(vm, bp, "toString", 0, to_string);
    method(vm, bp, "toLocaleString", 0, to_string);
    method(vm, bp, "valueOf", 0, value_of);
    vm.obj_mut(bp).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("BigInt"), CONFIGURABLE));
}

/// ToBigInt (spec 7.1.13) for BigInt(), asIntN and typed-array stores.
pub fn to_bigint(vm: &mut Vm, v: &Value) -> JsResult<Arc<BigInt>> {
    let p = vm.to_primitive(v, Some("number"))?;
    match &p {
        Value::BigInt(b) => Ok(b.clone()),
        Value::Bool(b) => Ok(Arc::new(BigInt::from_u64(*b as u64))),
        Value::String(s) => match BigInt::from_js_string(s.as_str()) {
            Some(b) => Ok(Arc::new(b)),
            None => {
                let m = alloc::format!("Cannot convert {} to a BigInt", s.as_str());
                Err(vm.syntax_error(&m))
            }
        },
        Value::Number(_) => vm.throw_type("Cannot convert a Number to a BigInt (use BigInt(n))"),
        _ => {
            let m = alloc::format!("Cannot convert {} to a BigInt", vm.to_string_lossy(&p));
            vm.throw_type(&m)
        }
    }
}

fn bigint_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if !info.new_target.is_undefined() {
        return vm.throw_type("BigInt is not a constructor");
    }
    let v = arg(args, 0);
    let p = vm.to_primitive(&v, Some("number"))?;
    if let Value::Number(n) = p {
        return match BigInt::from_f64(n) {
            Some(b) => Ok(Value::BigInt(Arc::new(b))),
            None => {
                let m = alloc::format!("The number {} cannot be converted to a BigInt because it is not an integer", crate::numconv::num_to_str(n));
                vm.throw_range(&m)
            }
        };
    }
    Ok(Value::BigInt(to_bigint(vm, &p)?))
}

fn this_big(vm: &mut Vm, v: &Value) -> JsResult<Arc<BigInt>> {
    match v {
        Value::BigInt(b) => Ok(b.clone()),
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::BigInt(b) => Ok(b.clone()),
            _ => vm.throw_type("BigInt.prototype method called on incompatible receiver"),
        },
        _ => vm.throw_type("BigInt.prototype method called on incompatible receiver"),
    }
}

fn to_string(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let b = this_big(vm, &info.this)?;
    let r = arg(args, 0);
    let radix = if r.is_undefined() { 10.0 } else { vm.to_int(&r)? };
    if !(2.0..=36.0).contains(&radix) {
        return vm.throw_range("toString() radix must be between 2 and 36");
    }
    Ok(Value::string(b.to_string_radix(radix as u32)))
}

fn value_of(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::BigInt(this_big(vm, &info.this)?))
}

fn bits_arg(vm: &mut Vm, args: &[Value]) -> JsResult<usize> {
    let n = vm.to_int(&arg(args, 0))?;
    if !(0.0..=9007199254740991.0).contains(&n) {
        return vm.throw_range("Invalid value: not (convertible to) a safe integer");
    }
    if n > (1u64 << 24) as f64 {
        return vm.throw_range("Maximum BigInt size exceeded");
    }
    Ok(n as usize)
}

fn as_uint_n(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let bits = bits_arg(vm, args)?;
    let b = to_bigint(vm, &arg(args, 1))?;
    Ok(Value::BigInt(Arc::new(b.as_uint_n(bits))))
}

fn as_int_n(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let bits = bits_arg(vm, args)?;
    let b = to_bigint(vm, &arg(args, 1))?;
    Ok(Value::BigInt(Arc::new(b.as_int_n(bits))))
}
