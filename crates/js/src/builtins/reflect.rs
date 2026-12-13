//! Reflect and Proxy.

use alloc::vec::Vec;

use super::object::{define_from_descriptor, descriptor_of};
use super::*;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let r = vm.new_object();
    let g = vm.global;
    let k = vm.key_str("Reflect");
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(r), HIDDEN));
    vm.obj_mut(r).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("Reflect"), CONFIGURABLE));
    method(vm, r, "apply", 3, r_apply);
    method(vm, r, "construct", 2, r_construct);
    method(vm, r, "defineProperty", 3, r_define_property);
    method(vm, r, "deleteProperty", 2, r_delete_property);
    method(vm, r, "get", 2, r_get);
    method(vm, r, "getOwnPropertyDescriptor", 2, r_gopd);
    method(vm, r, "getPrototypeOf", 1, r_get_prototype_of);
    method(vm, r, "has", 2, r_has);
    method(vm, r, "isExtensible", 1, r_is_extensible);
    method(vm, r, "ownKeys", 1, r_own_keys);
    method(vm, r, "preventExtensions", 1, r_prevent_extensions);
    method(vm, r, "set", 3, r_set);
    method(vm, r, "setPrototypeOf", 2, r_set_prototype_of);

    let pc = vm.new_native("Proxy", 2, proxy_ctor, 0, true);
    vm.intr.proxy_ctor = pc.0;
    let k = vm.key_str("Proxy");
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(pc), HIDDEN));
    method(vm, pc, "revocable", 2, proxy_revocable);
}

fn target(vm: &mut Vm, args: &[Value]) -> JsResult<ObjId> {
    match arg(args, 0) {
        Value::Object(o) => Ok(o),
        _ => vm.throw_type("Reflect method called on non-object"),
    }
}

fn r_apply(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let list = arg(args, 2);
    let items = if list.is_nullish() { Vec::new() } else { vm.array_like_to_vec(&list)? };
    vm.call_back(&arg(args, 0), arg(args, 1), &items, &[])
}

fn r_construct(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let f = arg(args, 0);
    let items = vm.array_like_to_vec(&arg(args, 1))?;
    let nt = if args.len() > 2 { arg(args, 2) } else { f.clone() };
    vm.construct(&f, &items, &nt)
}

fn r_define_property(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    let k = vm.to_property_key(&arg(args, 1))?;
    Ok(Value::Bool(define_from_descriptor(vm, o, k, &arg(args, 2)).is_ok()))
}

fn r_delete_property(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    let k = vm.to_property_key(&arg(args, 1))?;
    Ok(Value::Bool(vm.delete_prop(o, k)?))
}

fn r_get(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    let k = vm.to_property_key(&arg(args, 1))?;
    let recv = if args.len() > 2 { arg(args, 2) } else { Value::Object(o) };
    vm.get_with(o, k, &recv)
}

fn r_gopd(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    let k = vm.to_property_key(&arg(args, 1))?;
    match vm.get_own_property(o, k)? {
        Some(p) => Ok(descriptor_of(vm, &p)),
        None => Ok(Value::Undefined),
    }
}

fn r_get_prototype_of(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    Ok(vm.get_prototype_of(o)?.map(Value::Object).unwrap_or(Value::Null))
}

fn r_has(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    let k = vm.to_property_key(&arg(args, 1))?;
    Ok(Value::Bool(vm.has_property(o, k)?))
}

fn r_is_extensible(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    Ok(Value::Bool(vm.obj(o).extensible))
}

fn r_own_keys(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    let ks = vm.own_keys(o)?;
    let v: Vec<Value> = ks.iter().map(|k| vm.key_to_value(k)).collect();
    Ok(Value::Object(vm.new_array(v)))
}

fn r_prevent_extensions(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    vm.obj_mut(o).extensible = false;
    Ok(Value::Bool(true))
}

fn r_set(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    let k = vm.to_property_key(&arg(args, 1))?;
    let recv = if args.len() > 3 { arg(args, 3) } else { Value::Object(o) };
    Ok(Value::Bool(vm.set(o, k, arg(args, 2), &recv)?))
}

fn r_set_prototype_of(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = target(vm, args)?;
    match arg(args, 1) {
        Value::Object(p) => vm.obj_mut(o).proto = Some(p),
        Value::Null => vm.obj_mut(o).proto = None,
        _ => return vm.throw_type("Object prototype may only be an Object or null"),
    }
    Ok(Value::Bool(true))
}

fn proxy_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if info.new_target.is_undefined() {
        return vm.throw_type("Constructor Proxy requires 'new'");
    }
    make_proxy(vm, args)
}

fn make_proxy(vm: &mut Vm, args: &[Value]) -> JsResult<Value> {
    let (Value::Object(t), Value::Object(h)) = (arg(args, 0), arg(args, 1)) else {
        return vm.throw_type("Cannot create proxy with a non-object as target or handler");
    };
    let callable = vm.obj(t).is_callable();
    let mut o = Obj::new(ObjKind::Proxy { target: t, handler: h }, vm.obj(t).proto);
    if callable {
        o.class = CLASS_CALLABLE_PROXY;
    }
    Ok(Value::Object(vm.alloc(o)))
}

fn proxy_revocable(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let p = make_proxy(vm, args)?;
    let o = vm.new_object();
    let kp = vm.key_str("proxy");
    let kr = vm.key_str("revoke");
    vm.define_data(o, kp, p, DEFAULT_FLAGS);
    let rv = vm.new_native("", 0, super::iterator::return_this, 0, false);
    vm.define_data(o, kr, Value::Object(rv), DEFAULT_FLAGS);
    Ok(Value::Object(o))
}

impl Vm {
    pub fn proxy_get(&mut self, t: ObjId, h: ObjId, k: PropKey, receiver: &Value) -> JsResult<Value> {
        let trap = self.get(h, PropKey::Atom(a::GET))?;
        if trap.is_nullish() {
            return self.get_with(t, k, receiver);
        }
        let kv = self.key_to_value(&k);
        self.call(&trap, Value::Object(h), &[Value::Object(t), kv, receiver.clone()])
    }

    pub fn proxy_set(&mut self, t: ObjId, h: ObjId, k: PropKey, v: Value, receiver: &Value) -> JsResult<bool> {
        let trap = self.get(h, PropKey::Atom(a::SET))?;
        if trap.is_nullish() {
            let recv = if receiver.as_object().map(|r| matches!(self.obj(r).kind, ObjKind::Proxy { .. })).unwrap_or(false) { Value::Object(t) } else { receiver.clone() };
            return self.set(t, k, v, &recv);
        }
        let kv = self.key_to_value(&k);
        let r = self.call(&trap, Value::Object(h), &[Value::Object(t), kv, v, receiver.clone()])?;
        Ok(r.truthy())
    }

    pub fn proxy_get_own_property(&mut self, t: ObjId, h: ObjId, k: PropKey) -> JsResult<Option<Prop>> {
        let trap = self.get(h, PropKey::Atom(a::GET_OWN_PROPERTY_DESCRIPTOR))?;
        if trap.is_nullish() {
            return self.get_own_property(t, k);
        }
        let kv = self.key_to_value(&k);
        let d = self.call(&trap, Value::Object(h), &[Value::Object(t), kv])?;
        let Value::Object(d) = d else { return Ok(None) };
        let en = self.get(d, PropKey::Atom(a::ENUMERABLE))?.truthy();
        let cf = self.get(d, PropKey::Atom(a::CONFIGURABLE))?.truthy();
        let g = self.get(d, PropKey::Atom(a::GET))?;
        let s = self.get(d, PropKey::Atom(a::SET))?;
        let mut flags = 0;
        if en {
            flags |= ENUMERABLE;
        }
        if cf {
            flags |= CONFIGURABLE;
        }
        if g.is_object() || s.is_object() {
            return Ok(Some(Prop::accessor(g.as_object(), s.as_object(), flags)));
        }
        let v = self.get(d, PropKey::Atom(a::VALUE))?;
        if self.get(d, PropKey::Atom(a::WRITABLE))?.truthy() {
            flags |= WRITABLE;
        }
        Ok(Some(Prop::data(v, flags)))
    }

    pub fn proxy_call(&mut self, p: ObjId, this: Value, args: &[Value]) -> JsResult<Value> {
        let (t, h) = match &self.obj(p).kind {
            ObjKind::Proxy { target, handler } => (*target, *handler),
            _ => return self.throw_type("not a proxy"),
        };
        let trap = self.get(h, PropKey::Atom(a::APPLY))?;
        if trap.is_nullish() {
            return self.call(&Value::Object(t), this, args);
        }
        let arr = self.new_array(args.to_vec());
        self.call(&trap, Value::Object(h), &[Value::Object(t), this, Value::Object(arr)])
    }

    pub fn proxy_construct(&mut self, p: ObjId, args: &[Value], nt: &Value) -> JsResult<Value> {
        let (t, h) = match &self.obj(p).kind {
            ObjKind::Proxy { target, handler } => (*target, *handler),
            _ => return self.throw_type("not a proxy"),
        };
        let trap = self.get(h, PropKey::Atom(a::CONSTRUCT))?;
        let nt = if let Value::Object(n) = nt {
            if *n == p {
                Value::Object(t)
            } else {
                nt.clone()
            }
        } else {
            Value::Object(t)
        };
        if trap.is_nullish() {
            return self.construct(&Value::Object(t), args, &nt);
        }
        let arr = self.new_array(args.to_vec());
        let r = self.call(&trap, Value::Object(h), &[Value::Object(t), Value::Object(arr), nt])?;
        if !r.is_object() {
            return self.throw_type("proxy [[Construct]] must return an object");
        }
        Ok(r)
    }
}
