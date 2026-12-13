//! Map, Set, WeakMap, WeakSet, WeakRef, FinalizationRegistry.

use alloc::boxed::Box;

use super::*;
use crate::vm::sym;

// kinds: 0 Map, 1 Set, 2 WeakMap, 3 WeakSet
pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let names = ["Map", "Set", "WeakMap", "WeakSet"];
    for (kind, name) in names.iter().enumerate() {
        let p = vm.new_object_with_proto(Some(op));
        let c = vm.new_native(name, 0, coll_ctor, kind as u32, true);
        vm.obj_mut(c).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(p), 0));
        vm.obj_mut(p).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(c), HIDDEN));
        let g = vm.global;
        let k = vm.key_str(name);
        vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(c), HIDDEN));
        vm.obj_mut(p).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str(name), CONFIGURABLE));
        let is_map = kind == 0 || kind == 2;
        method_data(vm, p, "has", 1, has, kind as u32);
        method_data(vm, p, "delete", 1, delete, kind as u32);
        if is_map {
            method_data(vm, p, "get", 1, get, kind as u32);
            method_data(vm, p, "set", 2, set, kind as u32);
        } else {
            method_data(vm, p, "add", 1, add, kind as u32);
        }
        if kind < 2 {
            method_data(vm, p, "clear", 0, clear, kind as u32);
            method_data(vm, p, "forEach", 1, for_each, kind as u32);
            getter_data(vm, p, "size", size, kind as u32);
            method_data(vm, p, "keys", 0, iter, 0);
            let values = method_data(vm, p, "values", 0, iter, 1);
            let entries = method_data(vm, p, "entries", 0, iter, 2);
            let it = if kind == 0 { entries } else { values };
            vm.obj_mut(p).props.insert(PropKey::Sym(sym::ITERATOR), Prop::data(Value::Object(it), HIDDEN));
            if kind == 1 {
                // keys === values for Set
                let v = vm.obj(p).props.get(&PropKey::Atom(vm.atoms.lookup("values").unwrap())).map(|p| p.cloned());
                if let Some(v) = v {
                    let k = vm.key_str("keys");
                    vm.obj_mut(p).props.insert(k, v);
                }
            }
        }
        match kind {
            0 => {
                vm.intr.map_proto = p.0;
                method(vm, c, "groupBy", 2, map_group_by);
            }
            1 => vm.intr.set_proto = p.0,
            2 => vm.intr.weakmap_proto = p.0,
            _ => vm.intr.weakset_proto = p.0,
        }
    }
    // WeakRef (strong in practice)
    let wp = vm.new_object_with_proto(Some(op));
    ctor(vm, "WeakRef", 1, weakref_ctor, wp);
    method(vm, wp, "deref", 0, weakref_deref);
    let fp = vm.new_object_with_proto(Some(op));
    ctor(vm, "FinalizationRegistry", 1, finreg_ctor, fp);
    method(vm, fp, "register", 2, noop);
    method(vm, fp, "unregister", 1, noop);
}

fn noop(_vm: &mut Vm, _i: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Undefined)
}

fn coll_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if info.new_target.is_undefined() {
        return vm.throw_type("Constructor requires 'new'");
    }
    let kind = info.data;
    let fallback = match kind {
        0 => vm.intr.map_proto,
        1 => vm.intr.set_proto,
        2 => vm.intr.weakmap_proto,
        _ => vm.intr.weakset_proto,
    };
    let proto = vm.proto_from_ctor(&info.new_target, fallback)?;
    let data = Box::new(MapData::new());
    let k = match kind {
        0 => ObjKind::Map(data),
        1 => ObjKind::Set(data),
        2 => ObjKind::WeakMap(data),
        _ => ObjKind::WeakSet(data),
    };
    let o = vm.alloc(Obj::new(k, Some(proto)));
    let init = arg(args, 0);
    if !init.is_nullish() {
        let items = vm.iterate_to_vec(&init)?;
        let adder_name = if kind == 0 || kind == 2 { "set" } else { "add" };
        let ak = vm.key_str(adder_name);
        let adder = vm.get(o, ak)?;
        for it in items {
            if kind == 0 || kind == 2 {
                if !it.is_object() {
                    return vm.throw_type("Iterator value is not an entry object");
                }
                let k = vm.get_elem(&it, &Value::Number(0.0))?;
                let v = vm.get_elem(&it, &Value::Number(1.0))?;
                vm.call(&adder, Value::Object(o), &[k, v])?;
            } else {
                vm.call(&adder, Value::Object(o), &[it])?;
            }
        }
    }
    Ok(Value::Object(o))
}

fn data<'a>(vm: &'a mut Vm, v: &Value, kind: u32) -> JsResult<&'a mut MapData> {
    let ok = match v {
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::Map(_) => kind == 0,
            ObjKind::Set(_) => kind == 1,
            ObjKind::WeakMap(_) => kind == 2,
            ObjKind::WeakSet(_) => kind == 3,
            _ => false,
        },
        _ => false,
    };
    if !ok {
        return vm.throw_type("Method called on incompatible receiver");
    }
    let o = v.as_object().unwrap();
    match &mut vm.obj_mut(o).kind {
        ObjKind::Map(d) | ObjKind::Set(d) | ObjKind::WeakMap(d) | ObjKind::WeakSet(d) => Ok(d),
        _ => unreachable!(),
    }
}

fn check_weak_key(vm: &mut Vm, kind: u32, k: &Value) -> JsResult<()> {
    if kind >= 2 && !matches!(k, Value::Object(_) | Value::Symbol(_)) {
        return vm.throw_type("Invalid value used as weak map key");
    }
    Ok(())
}

fn has(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = arg(args, 0);
    let d = data(vm, &info.this, info.data)?;
    Ok(Value::Bool(d.find(&k).is_some()))
}

fn get(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = arg(args, 0);
    let d = data(vm, &info.this, info.data)?;
    Ok(d.get(&k).cloned().unwrap_or(Value::Undefined))
}

fn set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = arg(args, 0);
    check_weak_key(vm, info.data, &k)?;
    let v = arg(args, 1);
    let d = data(vm, &info.this, info.data)?;
    d.set(k, v);
    Ok(info.this.clone())
}

fn add(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = arg(args, 0);
    check_weak_key(vm, info.data, &k)?;
    let d = data(vm, &info.this, info.data)?;
    if d.find(&k).is_none() {
        d.set(k, Value::Undefined);
    }
    Ok(info.this.clone())
}

fn delete(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = arg(args, 0);
    let d = data(vm, &info.this, info.data)?;
    Ok(Value::Bool(d.delete(&k)))
}

fn clear(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let d = data(vm, &info.this, info.data)?;
    d.clear();
    Ok(Value::Undefined)
}

fn size(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let d = data(vm, &info.this, info.data)?;
    Ok(Value::Number(d.live as f64))
}

fn for_each(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let f = arg(args, 0);
    let this_arg = arg(args, 1);
    let is_set = info.data == 1;
    let mut i = 0;
    let Value::Object(table) = &info.this else { return vm.throw_type("incompatible receiver") };
    vm.walking.push(*table);
    loop {
        let entry = {
            let d = match data(vm, &info.this, info.data) {
                Ok(d) => d,
                Err(e) => {
                    vm.walking.pop();
                    return Err(e);
                }
            };
            match d.entry_from(i) {
                Some((next, k, v)) => {
                    i = next;
                    (k.clone(), v.clone())
                }
                None => break,
            }
        };
        let v = if is_set { entry.0.clone() } else { entry.1 };
        let r = vm.call_back(&f, this_arg.clone(), &[v, entry.0, info.this.clone()], &[]);
        if r.is_err() {
            vm.walking.pop();
            return r;
        }
    }
    vm.walking.pop();
    Ok(Value::Undefined)
}

fn iter(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let Value::Object(o) = info.this else { return vm.throw_type("incompatible receiver") };
    let is_set = match &vm.obj(o).kind {
        ObjKind::Map(_) => false,
        ObjKind::Set(_) => true,
        _ => return vm.throw_type("incompatible receiver"),
    };
    let kind = match info.data {
        0 => IterKind::Keys,
        1 => IterKind::Values,
        _ => IterKind::Entries,
    };
    let p = ObjId(if is_set { vm.intr.set_iter_proto } else { vm.intr.map_iter_proto });
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::MapIter { obj: o, idx: 0, kind, done: false }, Some(p)))))
}

fn map_group_by(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let items = vm.iterate_to_vec(&arg(args, 0))?;
    let f = arg(args, 1);
    let p = ObjId(vm.intr.map_proto);
    let m = vm.alloc(Obj::new(ObjKind::Map(Box::new(MapData::new())), Some(p)));
    for (i, it) in items.into_iter().enumerate() {
        let k = vm.call(&f, Value::Undefined, &[it.clone(), Value::Number(i as f64)])?;
        let existing = match &vm.obj(m).kind {
            ObjKind::Map(d) => d.get(&k).cloned(),
            _ => None,
        };
        match existing {
            Some(Value::Object(arr)) => {
                if let ObjKind::Array(v) = &mut vm.obj_mut(arr).kind {
                    v.push(it);
                }
            }
            _ => {
                let arr = vm.new_array(alloc::vec![it]);
                if let ObjKind::Map(d) = &mut vm.obj_mut(m).kind {
                    d.set(k, Value::Object(arr));
                }
            }
        }
    }
    Ok(Value::Object(m))
}

fn weakref_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.object_proto)?;
    let o = vm.new_object_with_proto(Some(proto));
    let k = vm.key_str("__target");
    vm.obj_mut(o).props.insert(k, Prop::data(arg(args, 0), 0));
    Ok(Value::Object(o))
}

fn weakref_deref(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let Value::Object(o) = info.this else { return Ok(Value::Undefined) };
    let k = vm.key_str("__target");
    vm.get(o, k)
}

fn finreg_ctor(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.object_proto)?;
    Ok(Value::Object(vm.new_object_with_proto(Some(proto))))
}
