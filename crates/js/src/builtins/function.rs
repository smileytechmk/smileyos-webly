//! Function constructor and Function.prototype.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use super::*;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let fp = ObjId(vm.intr.function_proto);
    let c = ctor(vm, "Function", 1, function_ctor, fp);
    vm.intr.function_ctor = c.0;
    vm.intr.fn_call = method(vm, fp, "call", 1, call).0;
    vm.intr.fn_apply = method(vm, fp, "apply", 2, apply).0;
    method(vm, fp, "bind", 1, bind);
    method(vm, fp, "toString", 0, to_string);
    let hi = vm.new_native("[Symbol.hasInstance]", 1, has_instance, 0, false);
    vm.obj_mut(fp).props.insert(PropKey::Sym(sym::HAS_INSTANCE), Prop::data(Value::Object(hi), 0));
    let te = vm.new_native("", 0, throw_type_error, 0, false);
    vm.intr.throw_type_error = te.0;

    // generator / async function prototypes
    let op = ObjId(vm.intr.object_proto);
    let gfp = vm.new_object_with_proto(Some(fp));
    vm.intr.generator_function_proto = gfp.0;
    let afp = vm.new_object_with_proto(Some(fp));
    vm.intr.async_function_proto = afp.0;
    let agfp = vm.new_object_with_proto(Some(fp));
    vm.intr.async_generator_function_proto = agfp.0;
    let _ = op;
    let tag = |vm: &mut Vm, o: ObjId, s: &str| {
        vm.obj_mut(o).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str(s), CONFIGURABLE));
    };
    tag(vm, gfp, "GeneratorFunction");
    tag(vm, afp, "AsyncFunction");
    tag(vm, agfp, "AsyncGeneratorFunction");
    let gc = vm.new_native("GeneratorFunction", 1, generator_function_ctor, 1, true);
    vm.obj_mut(gc).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(gfp), 0));
    vm.obj_mut(gfp).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(gc), CONFIGURABLE));
    let ac = vm.new_native("AsyncFunction", 1, generator_function_ctor, 2, true);
    vm.obj_mut(ac).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(afp), 0));
    vm.obj_mut(afp).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(ac), CONFIGURABLE));
}

fn throw_type_error(vm: &mut Vm, _i: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    vm.throw_type("'caller', 'callee', and 'arguments' properties may not be accessed")
}

/// new Function(a, b, body)
pub fn make_function(vm: &mut Vm, args: &[Value], is_async: bool, is_gen: bool) -> JsResult<Value> {
    let mut params = String::new();
    let n = args.len();
    for (i, a) in args.iter().enumerate() {
        if i + 1 == n {
            break;
        }
        if i > 0 {
            params.push(',');
        }
        params.push_str(vm.to_js_string(a)?.as_str());
    }
    let body = if n > 0 { String::from(vm.to_js_string(&args[n - 1])?.as_str()) } else { String::new() };
    let f = match crate::parser::parse_function_ctor(&params, &body, is_async, is_gen) {
        Ok(f) => f,
        Err(e) => return Err(vm.syntax_error(&e.msg)),
    };
    let src = format!("function anonymous({}\n) {{\n{}\n}}", params, body);
    let code = match crate::compiler::compile_function_ctor(&f, Arc::from(src.as_str()), &mut vm.atoms) {
        Ok(c) => c,
        Err(e) => return Err(vm.syntax_error(&e.msg)),
    };
    let o = vm.make_closure(code, None, None);
    Ok(Value::Object(o))
}

fn function_ctor(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    make_function(vm, args, false, false)
}

fn generator_function_ctor(vm: &mut Vm, i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    make_function(vm, args, i.data == 2, i.data == 1)
}

fn call(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let this = arg(args, 0);
    let rest = if args.len() > 1 { &args[1..] } else { &[] };
    vm.call_back(&info.this, this, rest, &[])
}

fn apply(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let this = arg(args, 0);
    let list = arg(args, 1);
    let items = if list.is_nullish() { Vec::new() } else { vm.array_like_to_vec(&list)? };
    vm.call_back(&info.this, this, &items, &[])
}

fn bind(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(t) = &info.this else { return vm.throw_type("Bind must be called on a function") };
    if !vm.obj(*t).is_callable() {
        return vm.throw_type("Bind must be called on a function");
    }
    let t = *t;
    let this = arg(args, 0);
    let bargs: Vec<Value> = if args.len() > 1 { args[1..].to_vec() } else { Vec::new() };
    let proto = vm.obj(t).proto;
    let nb = bargs.len();
    let o = vm.alloc(Obj::new(ObjKind::Function(Func::Bound(alloc::boxed::Box::new(BoundFn { target: t, this, args: bargs }))), proto));
    let tl = vm.get(t, PropKey::Atom(a::LENGTH))?;
    let len = match tl {
        Value::Number(n) => {
            let l = n - nb as f64;
            if l > 0.0 {
                l
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    let name = vm.get(t, PropKey::Atom(a::NAME))?;
    let name = match name {
        Value::String(s) => format!("bound {}", s),
        _ => String::from("bound "),
    };
    vm.obj_mut(o).props.insert(PropKey::Atom(a::LENGTH), Prop::data(Value::Number(len), CONFIGURABLE));
    vm.obj_mut(o).props.insert(PropKey::Atom(a::NAME), Prop::data(Value::string(name), CONFIGURABLE));
    Ok(Value::Object(o))
}

fn to_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let Value::Object(f) = &info.this else { return vm.throw_type("Function.prototype.toString requires that 'this' be a Function") };
    let s = match &vm.obj(*f).kind {
        ObjKind::Function(Func::Closure(c)) => c.code.source_text(),
        ObjKind::Function(_) => {
            let n = fn_name_of(vm, *f);
            format!("function {}() {{ [native code] }}", n)
        }
        _ => return vm.throw_type("Function.prototype.toString requires that 'this' be a Function"),
    };
    Ok(Value::string(s))
}

fn has_instance(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(f) = &info.this else { return Ok(Value::Bool(false)) };
    let f = *f;
    if !vm.obj(f).is_callable() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(vm.ordinary_has_instance(f, &arg(args, 0))?))
}
