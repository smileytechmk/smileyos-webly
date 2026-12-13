//! Number, Boolean, Math.

use super::*;
use crate::numconv::*;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let np = vm.alloc(Obj::new(ObjKind::Number(0.0), Some(op)));
    vm.intr.number_proto = np.0;
    let c = ctor(vm, "Number", 1, number_ctor, np);
    constant(vm, c, "MAX_SAFE_INTEGER", Value::Number(9007199254740991.0));
    constant(vm, c, "MIN_SAFE_INTEGER", Value::Number(-9007199254740991.0));
    constant(vm, c, "MAX_VALUE", Value::Number(f64::MAX));
    constant(vm, c, "MIN_VALUE", Value::Number(5e-324));
    constant(vm, c, "EPSILON", Value::Number(f64::EPSILON));
    constant(vm, c, "POSITIVE_INFINITY", Value::Number(f64::INFINITY));
    constant(vm, c, "NEGATIVE_INFINITY", Value::Number(f64::NEG_INFINITY));
    constant(vm, c, "NaN", Value::Number(f64::NAN));
    method(vm, c, "isNaN", 1, is_nan);
    method(vm, c, "isFinite", 1, is_finite);
    method(vm, c, "isInteger", 1, is_integer);
    method(vm, c, "isSafeInteger", 1, is_safe_integer);
    let pf = method(vm, c, "parseFloat", 1, parse_float_fn);
    let pi = method(vm, c, "parseInt", 2, parse_int_fn);
    let g = vm.global;
    let kpf = vm.key_str("parseFloat");
    let kpi = vm.key_str("parseInt");
    vm.obj_mut(g).props.insert(kpf, Prop::data(Value::Object(pf), HIDDEN));
    vm.obj_mut(g).props.insert(kpi, Prop::data(Value::Object(pi), HIDDEN));
    method(vm, np, "toString", 1, to_string);
    method(vm, np, "toLocaleString", 0, to_locale_string);
    method(vm, np, "valueOf", 0, value_of);
    method(vm, np, "toFixed", 1, to_fixed_fn);
    method(vm, np, "toPrecision", 1, to_precision_fn);
    method(vm, np, "toExponential", 1, to_exponential_fn);

    let bp = vm.alloc(Obj::new(ObjKind::Boolean(false), Some(op)));
    vm.intr.boolean_proto = bp.0;
    ctor(vm, "Boolean", 1, boolean_ctor, bp);
    method(vm, bp, "toString", 0, bool_to_string);
    method(vm, bp, "valueOf", 0, bool_value_of);

    // Math
    let m = vm.new_object();
    let k = vm.key_str("Math");
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(m), HIDDEN));
    vm.obj_mut(m).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("Math"), CONFIGURABLE));
    for (n, v) in [
        ("PI", core::f64::consts::PI),
        ("E", core::f64::consts::E),
        ("LN2", core::f64::consts::LN_2),
        ("LN10", core::f64::consts::LN_10),
        ("LOG2E", core::f64::consts::LOG2_E),
        ("LOG10E", core::f64::consts::LOG10_E),
        ("SQRT2", core::f64::consts::SQRT_2),
        ("SQRT1_2", core::f64::consts::FRAC_1_SQRT_2),
    ] {
        constant(vm, m, n, Value::Number(v));
    }
    let fns: &[(&str, u32)] = &[
        ("abs", 0),
        ("floor", 1),
        ("ceil", 2),
        ("round", 3),
        ("trunc", 4),
        ("sign", 5),
        ("sqrt", 6),
        ("cbrt", 7),
        ("exp", 8),
        ("expm1", 9),
        ("log", 10),
        ("log2", 11),
        ("log10", 12),
        ("log1p", 13),
        ("sin", 14),
        ("cos", 15),
        ("tan", 16),
        ("asin", 17),
        ("acos", 18),
        ("atan", 19),
        ("sinh", 20),
        ("cosh", 21),
        ("tanh", 22),
        ("asinh", 23),
        ("acosh", 24),
        ("atanh", 25),
        ("fround", 26),
        ("clz32", 27),
    ];
    for (n, d) in fns {
        method_data(vm, m, n, 1, math1, *d);
    }
    method(vm, m, "max", 2, math_max);
    method(vm, m, "min", 2, math_min);
    method(vm, m, "pow", 2, math_pow);
    method(vm, m, "atan2", 2, math_atan2);
    method(vm, m, "hypot", 2, math_hypot);
    method(vm, m, "random", 0, math_random);
    method(vm, m, "imul", 2, math_imul);
}

fn number_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = if args.is_empty() {
        0.0
    } else {
        match vm.to_numeric(&args[0])? {
            Value::BigInt(b) => b.to_f64(),
            Value::Number(n) => n,
            _ => f64::NAN,
        }
    };
    if info.new_target.is_undefined() {
        return Ok(Value::Number(n));
    }
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.number_proto)?;
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::Number(n), Some(proto)))))
}

fn this_num(vm: &mut Vm, v: &Value) -> JsResult<f64> {
    match v {
        Value::Number(n) => Ok(*n),
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::Number(n) => Ok(*n),
            _ => vm.throw_type("Number.prototype method called on incompatible receiver"),
        },
        _ => vm.throw_type("Number.prototype method called on incompatible receiver"),
    }
}

fn is_nan(_vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(matches!(arg(args, 0), Value::Number(n) if n.is_nan())))
}

fn is_finite(_vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(matches!(arg(args, 0), Value::Number(n) if n.is_finite())))
}

fn is_integer(_vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(matches!(arg(args, 0), Value::Number(n) if n.is_finite() && libm::trunc(n) == n)))
}

fn is_safe_integer(_vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(matches!(arg(args, 0), Value::Number(n) if n.is_finite() && libm::trunc(n) == n && n <= 9007199254740991.0 && n >= -9007199254740991.0)))
}

fn parse_float_fn(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    Ok(Value::Number(parse_float(s.as_str())))
}

fn parse_int_fn(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    let r = to_int32(vm.to_number(&arg(args, 1))?);
    Ok(Value::Number(parse_int(s.as_str(), r)))
}

fn to_string(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = this_num(vm, &info.this)?;
    let r = if arg(args, 0).is_undefined() { 10.0 } else { vm.to_int(&arg(args, 0))? };
    if !(2.0..=36.0).contains(&r) {
        return vm.throw_range("toString() radix must be between 2 and 36");
    }
    if r == 10.0 {
        return Ok(Value::string(num_to_str(n)));
    }
    Ok(Value::string(num_to_radix(n, r as u32)))
}

fn to_locale_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let n = this_num(vm, &info.this)?;
    if !n.is_finite() {
        return Ok(Value::string(num_to_str(n)));
    }
    // en-US grouping with up to 3 decimals
    let neg = n < 0.0;
    let v = if neg { -n } else { n };
    let rounded = libm::round(v * 1000.0) / 1000.0;
    let s = num_to_str(rounded);
    let (int, frac) = match s.split_once('.') {
        Some((a, b)) => (alloc::string::String::from(a), Some(alloc::string::String::from(b))),
        None => (s, None),
    };
    let mut out = alloc::string::String::new();
    if neg {
        out.push('-');
    }
    let b = int.as_bytes();
    for (i, c) in b.iter().enumerate() {
        if i > 0 && (b.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*c as char);
    }
    if let Some(f) = frac {
        out.push('.');
        out.push_str(&f);
    }
    Ok(Value::string(out))
}

fn value_of(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(this_num(vm, &info.this)?))
}

fn to_fixed_fn(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = this_num(vm, &info.this)?;
    let d = vm.to_int(&arg(args, 0))?;
    if !(0.0..=100.0).contains(&d) {
        return vm.throw_range("toFixed() digits argument must be between 0 and 100");
    }
    Ok(Value::string(to_fixed(n, d as usize)))
}

fn to_precision_fn(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = this_num(vm, &info.this)?;
    if arg(args, 0).is_undefined() {
        return Ok(Value::string(num_to_str(n)));
    }
    let p = vm.to_int(&arg(args, 0))?;
    if !(1.0..=100.0).contains(&p) {
        return vm.throw_range("toPrecision() argument must be between 1 and 100");
    }
    Ok(Value::string(to_precision(n, p as usize)))
}

fn to_exponential_fn(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = this_num(vm, &info.this)?;
    let d = if arg(args, 0).is_undefined() { None } else { Some(vm.to_int(&arg(args, 0))? as usize) };
    Ok(Value::string(to_exponential(n, d)))
}

fn boolean_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let b = arg(args, 0).truthy();
    if info.new_target.is_undefined() {
        return Ok(Value::Bool(b));
    }
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.boolean_proto)?;
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::Boolean(b), Some(proto)))))
}

fn this_bool(vm: &mut Vm, v: &Value) -> JsResult<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::Boolean(b) => Ok(*b),
            _ => vm.throw_type("not a boolean"),
        },
        _ => vm.throw_type("not a boolean"),
    }
}

fn bool_to_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let b = this_bool(vm, &info.this)?;
    Ok(Value::str(if b { "true" } else { "false" }))
}

fn bool_value_of(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(this_bool(vm, &info.this)?))
}

fn math1(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let x = match arg(args, 0) {
        Value::Number(n) => n,
        v => vm.to_number(&v)?,
    };
    let r = match info.data {
        0 => {
            if x < 0.0 {
                -x
            } else if x == 0.0 {
                0.0
            } else {
                x
            }
        }
        1 => libm::floor(x),
        2 => libm::ceil(x),
        3 => {
            // round half up (towards +inf)
            if x.is_nan() || x.is_infinite() {
                x
            } else {
                let f = libm::floor(x);
                if x - f >= 0.5 {
                    f + 1.0
                } else if f == 0.0 && x < 0.0 {
                    -0.0
                } else {
                    f
                }
            }
        }
        4 => libm::trunc(x),
        5 => {
            if x.is_nan() {
                f64::NAN
            } else if x > 0.0 {
                1.0
            } else if x < 0.0 {
                -1.0
            } else {
                x
            }
        }
        6 => libm::sqrt(x),
        7 => libm::cbrt(x),
        8 => libm::exp(x),
        9 => libm::expm1(x),
        10 => libm::log(x),
        11 => libm::log2(x),
        12 => libm::log10(x),
        13 => libm::log1p(x),
        14 => libm::sin(x),
        15 => libm::cos(x),
        16 => libm::tan(x),
        17 => libm::asin(x),
        18 => libm::acos(x),
        19 => libm::atan(x),
        20 => libm::sinh(x),
        21 => libm::cosh(x),
        22 => libm::tanh(x),
        23 => libm::asinh(x),
        24 => libm::acosh(x),
        25 => libm::atanh(x),
        26 => (x as f32) as f64,
        27 => (to_uint32(x).leading_zeros()) as f64,
        _ => f64::NAN,
    };
    Ok(Value::Number(r))
}

fn math_max(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut m = f64::NEG_INFINITY;
    let mut nan = false;
    for a in args {
        let x = vm.to_number(a)?;
        if x.is_nan() {
            nan = true;
        } else if x > m || (x == 0.0 && m == 0.0 && !x.is_sign_negative()) {
            m = x;
        }
    }
    Ok(Value::Number(if nan { f64::NAN } else { m }))
}

fn math_min(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut m = f64::INFINITY;
    let mut nan = false;
    for a in args {
        let x = vm.to_number(a)?;
        if x.is_nan() {
            nan = true;
        } else if x < m || (x == 0.0 && m == 0.0 && x.is_sign_negative()) {
            m = x;
        }
    }
    Ok(Value::Number(if nan { f64::NAN } else { m }))
}

fn math_pow(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let x = vm.to_number(&arg(args, 0))?;
    let y = vm.to_number(&arg(args, 1))?;
    Ok(Value::Number(crate::vm::js_pow(x, y)))
}

fn math_atan2(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let y = vm.to_number(&arg(args, 0))?;
    let x = vm.to_number(&arg(args, 1))?;
    Ok(Value::Number(libm::atan2(y, x)))
}

fn math_hypot(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut s = 0.0;
    for a in args {
        let x = vm.to_number(a)?;
        if x.is_infinite() {
            return Ok(Value::Number(f64::INFINITY));
        }
        s += x * x;
    }
    Ok(Value::Number(libm::sqrt(s)))
}

fn math_random(vm: &mut Vm, _i: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(vm.random()))
}

fn math_imul(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let a = to_int32(vm.to_number(&arg(args, 0))?);
    let b = to_int32(vm.to_number(&arg(args, 1))?);
    Ok(Value::Number(a.wrapping_mul(b) as f64))
}
