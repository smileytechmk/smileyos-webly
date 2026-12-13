//! Object constructor and Object.prototype.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use super::*;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let c = ctor(vm, "Object", 1, object_ctor, op);
    vm.intr.object_ctor = c.0;
    method(vm, c, "keys", 1, keys);
    method(vm, c, "values", 1, values);
    method(vm, c, "entries", 1, entries);
    method(vm, c, "assign", 2, assign);
    method(vm, c, "create", 2, create);
    method(vm, c, "defineProperty", 3, define_property);
    method(vm, c, "defineProperties", 2, define_properties);
    method(vm, c, "getOwnPropertyNames", 1, get_own_property_names);
    method(vm, c, "getOwnPropertySymbols", 1, get_own_property_symbols);
    method(vm, c, "getOwnPropertyDescriptor", 2, get_own_property_descriptor);
    method(vm, c, "getOwnPropertyDescriptors", 1, get_own_property_descriptors);
    method(vm, c, "getPrototypeOf", 1, get_prototype_of);
    method(vm, c, "setPrototypeOf", 2, set_prototype_of);
    method(vm, c, "freeze", 1, freeze);
    method(vm, c, "isFrozen", 1, is_frozen);
    method(vm, c, "seal", 1, seal);
    method(vm, c, "isSealed", 1, is_sealed);
    method(vm, c, "preventExtensions", 1, prevent_extensions);
    method(vm, c, "isExtensible", 1, is_extensible);
    method(vm, c, "is", 2, is);
    method(vm, c, "fromEntries", 1, from_entries);
    method(vm, c, "hasOwn", 2, has_own);
    method(vm, c, "groupBy", 2, group_by);

    method(vm, op, "hasOwnProperty", 1, has_own_property);
    method(vm, op, "isPrototypeOf", 1, is_prototype_of);
    method(vm, op, "propertyIsEnumerable", 1, property_is_enumerable);
    method(vm, op, "toString", 0, to_string);
    method(vm, op, "toLocaleString", 0, to_locale_string);
    method(vm, op, "valueOf", 0, value_of);
    method(vm, op, "__defineGetter__", 2, define_getter);
    method(vm, op, "__defineSetter__", 2, define_setter);
    method(vm, op, "__lookupGetter__", 1, lookup_getter);
    // __proto__ accessor
    let g = vm.new_native("get __proto__", 0, proto_get, 0, false);
    let s = vm.new_native("set __proto__", 1, proto_set, 0, false);
    vm.obj_mut(op).props.insert(PropKey::Atom(a::PROTO), Prop::accessor(Some(g), Some(s), CONFIGURABLE));
}

fn object_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if let Value::Object(nt) = &info.new_target {
        if nt.0 != vm.intr.object_ctor {
            let p = vm.proto_from_ctor(&info.new_target, vm.intr.object_proto)?;
            return Ok(Value::Object(vm.new_object_with_proto(Some(p))));
        }
    }
    let v = arg(args, 0);
    if v.is_nullish() {
        return Ok(Value::Object(vm.new_object()));
    }
    Ok(Value::Object(vm.to_object(&v)?))
}

fn keys(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let ks = vm.own_enum_string_keys(o)?;
    let v: Vec<Value> = ks.iter().map(|k| vm.key_to_value(k)).collect();
    Ok(Value::Object(vm.new_array(v)))
}

fn values(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let ks = vm.own_enum_string_keys(o)?;
    let mut v = Vec::with_capacity(ks.len());
    for k in ks {
        v.push(vm.get(o, k)?);
    }
    Ok(Value::Object(vm.new_array(v)))
}

fn entries(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let ks = vm.own_enum_string_keys(o)?;
    let mut v = Vec::with_capacity(ks.len());
    for k in ks {
        let val = vm.get(o, k)?;
        let kv = vm.key_to_value(&k);
        let pair = vm.new_array(alloc::vec![kv, val]);
        v.push(Value::Object(pair));
    }
    Ok(Value::Object(vm.new_array(v)))
}

fn assign(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let t = vm.to_object(&arg(args, 0))?;
    for src in args.iter().skip(1) {
        let o = match src {
            Value::Undefined | Value::Null => continue,
            Value::Object(o) => *o,
            _ => vm.to_object(src)?,
        };
        let ks = vm.own_keys(o)?;
        for k in ks {
            let Some(p) = vm.get_own_property(o, k)? else { continue };
            if !p.enumerable() {
                continue;
            }
            let v = vm.get(o, k)?;
            if !vm.set(t, k, v, &Value::Object(t))? {
                let ks = vm.key_to_string(&k);
                return vm.throw_type(&format!("Cannot assign to read only property '{}'", ks));
            }
        }
    }
    Ok(Value::Object(t))
}

fn create(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let proto = match arg(args, 0) {
        Value::Object(p) => Some(p),
        Value::Null => None,
        _ => return vm.throw_type("Object prototype may only be an Object or null"),
    };
    let o = vm.new_object_with_proto(proto);
    let props = arg(args, 1);
    if !props.is_undefined() {
        define_props_from(vm, o, &props)?;
    }
    Ok(Value::Object(o))
}

/// ToPropertyDescriptor + DefinePropertyOrThrow
pub fn define_from_descriptor(vm: &mut Vm, o: ObjId, k: PropKey, desc: &Value) -> JsResult<()> {
    let Value::Object(d) = desc else { return vm.throw_type("Property description must be an object") };
    let d = *d;
    let has = |vm: &mut Vm, name: Atom| vm.has_property(d, PropKey::Atom(name));
    let getter = if has(vm, a::GET)? { Some(vm.get(d, PropKey::Atom(a::GET))?) } else { None };
    let setter = if has(vm, a::SET)? { Some(vm.get(d, PropKey::Atom(a::SET))?) } else { None };
    let value = if has(vm, a::VALUE)? { Some(vm.get(d, PropKey::Atom(a::VALUE))?) } else { None };
    let writable = if has(vm, a::WRITABLE)? { Some(vm.get(d, PropKey::Atom(a::WRITABLE))?.truthy()) } else { None };
    let enumerable = if has(vm, a::ENUMERABLE)? { Some(vm.get(d, PropKey::Atom(a::ENUMERABLE))?.truthy()) } else { None };
    let configurable = if has(vm, a::CONFIGURABLE)? { Some(vm.get(d, PropKey::Atom(a::CONFIGURABLE))?.truthy()) } else { None };
    if let Some(g) = &getter {
        if !g.is_undefined() && !vm.is_callable(g) {
            return vm.throw_type("Getter must be a function");
        }
    }
    if let Some(s) = &setter {
        if !s.is_undefined() && !vm.is_callable(s) {
            return vm.throw_type("Setter must be a function");
        }
    }
    define_property_desc(vm, o, k, value, writable, getter, setter, enumerable, configurable)
}

#[allow(clippy::too_many_arguments)]
pub fn define_property_desc(
    vm: &mut Vm,
    o: ObjId,
    k: PropKey,
    value: Option<Value>,
    writable: Option<bool>,
    getter: Option<Value>,
    setter: Option<Value>,
    enumerable: Option<bool>,
    configurable: Option<bool>,
) -> JsResult<()> {
    // proxies
    if let ObjKind::Proxy { target, handler } = &vm.obj(o).kind {
        let (t, h) = (*target, *handler);
        let trap = vm.get(h, PropKey::Atom(a::DEFINE_PROPERTY))?;
        let dobj = make_descriptor_object(vm, value.clone(), writable, getter.clone(), setter.clone(), enumerable, configurable);
        if !trap.is_nullish() {
            let kv = vm.key_to_value(&k);
            vm.call(&trap, Value::Object(h), &[Value::Object(t), kv, Value::Object(dobj)])?;
            return Ok(());
        }
        return define_property_desc(vm, t, k, value, writable, getter, setter, enumerable, configurable);
    }
    let existing = vm.get_own_property(o, k)?;
    if let Some(ex) = &existing {
        if !ex.configurable() {
            // allow only compatible changes (value on writable data props)
            let is_data_change = getter.is_none() && setter.is_none();
            if !is_data_change || (!ex.writable() && value.is_some()) || configurable == Some(true) {
                if let (PropVal::Data(old), Some(v)) = (&ex.val, &value) {
                    if strict_equals(old, v) && getter.is_none() && setter.is_none() {
                        return Ok(());
                    }
                }
                let ks = vm.key_to_string(&k);
                return vm.throw_type(&format!("Cannot redefine property: {}", ks));
            }
        }
    } else if !vm.obj(o).extensible {
        let ks = vm.key_to_string(&k);
        return vm.throw_type(&format!("Cannot define property {}, object is not extensible", ks));
    }
    let old_flags = existing.as_ref().map(|p| p.flags).unwrap_or(0);
    let flag = |b: Option<bool>, bit: u8| -> u8 {
        match b {
            Some(true) => bit,
            Some(false) => 0,
            None => old_flags & bit,
        }
    };
    if getter.is_some() || setter.is_some() {
        let (mut g, mut s) = match existing.as_ref().map(|p| &p.val) {
            Some(PropVal::Accessor(acc)) => (acc.getter(), acc.setter()),
            _ => (None, None),
        };
        if let Some(gv) = getter {
            g = gv.as_object();
        }
        if let Some(sv) = setter {
            s = sv.as_object();
        }
        let flags = flag(enumerable, ENUMERABLE) | flag(configurable, CONFIGURABLE);
        // arrays: accessor on an index -> convert the element storage
        if let (ObjKind::Array(_), PropKey::Index(_)) = (&vm.obj(o).kind, k) {
            array_index_to_prop(vm, o, k);
        }
        vm.define_accessor(o, k, g, s, flags);
    } else {
        let v = match (value, existing.as_ref().map(|p| &p.val)) {
            (Some(v), _) => v,
            (None, Some(PropVal::Data(v))) => v.clone(),
            _ => Value::Undefined,
        };
        let was_accessor = matches!(existing.as_ref().map(|p| &p.val), Some(PropVal::Accessor(..)));
        let wflag = if was_accessor && writable.is_none() { 0 } else { flag(writable, WRITABLE) };
        let flags = wflag | flag(enumerable, ENUMERABLE) | flag(configurable, CONFIGURABLE);
        match (&vm.obj(o).kind, k) {
            (ObjKind::Array(_), PropKey::Index(_)) if flags == DEFAULT_FLAGS => {
                vm.define_data(o, k, v, DEFAULT_FLAGS);
            }
            (ObjKind::Array(_), PropKey::Index(_)) => {
                array_index_to_prop(vm, o, k);
                vm.obj_mut(o).props.insert(k, Prop::data(v, flags));
            }
            (ObjKind::Array(_), PropKey::Atom(at)) if at == a::LENGTH => {
                vm.define_data(o, k, v, DEFAULT_FLAGS);
                if writable == Some(false) {
                    vm.obj_mut(o).extensible = false;
                }
            }
            _ => {
                vm.obj_mut(o).props.insert(k, Prop::data(v, flags));
            }
        }
    }
    Ok(())
}

/// An array element with a special descriptor moves into the property map (the element
/// slot becomes a hole so the property is found).
fn array_index_to_prop(vm: &mut Vm, o: ObjId, k: PropKey) {
    if let PropKey::Index(i) = k {
        if let ObjKind::Array(arr) = &mut vm.obj_mut(o).kind {
            if (i as usize) < arr.len() {
                arr[i as usize] = Value::Empty;
            }
        }
    }
}

pub fn make_descriptor_object(vm: &mut Vm, value: Option<Value>, writable: Option<bool>, getter: Option<Value>, setter: Option<Value>, enumerable: Option<bool>, configurable: Option<bool>) -> ObjId {
    let d = vm.new_object();
    if let Some(v) = value {
        vm.define_data(d, PropKey::Atom(a::VALUE), v, DEFAULT_FLAGS);
    }
    if let Some(w) = writable {
        vm.define_data(d, PropKey::Atom(a::WRITABLE), Value::Bool(w), DEFAULT_FLAGS);
    }
    if let Some(g) = getter {
        vm.define_data(d, PropKey::Atom(a::GET), g, DEFAULT_FLAGS);
    }
    if let Some(s) = setter {
        vm.define_data(d, PropKey::Atom(a::SET), s, DEFAULT_FLAGS);
    }
    if let Some(e) = enumerable {
        vm.define_data(d, PropKey::Atom(a::ENUMERABLE), Value::Bool(e), DEFAULT_FLAGS);
    }
    if let Some(c) = configurable {
        vm.define_data(d, PropKey::Atom(a::CONFIGURABLE), Value::Bool(c), DEFAULT_FLAGS);
    }
    d
}

pub fn descriptor_of(vm: &mut Vm, p: &Prop) -> Value {
    let d = match &p.val {
        PropVal::Data(v) => make_descriptor_object(vm, Some(v.clone()), Some(p.writable()), None, None, Some(p.enumerable()), Some(p.configurable())),
        PropVal::Accessor(acc) => {
            let gv = acc.getter().map(Value::Object).unwrap_or(Value::Undefined);
            let sv = acc.setter().map(Value::Object).unwrap_or(Value::Undefined);
            make_descriptor_object(vm, None, None, Some(gv), Some(sv), Some(p.enumerable()), Some(p.configurable()))
        }
    };
    Value::Object(d)
}

fn define_property(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(o) = arg(args, 0) else { return vm.throw_type("Object.defineProperty called on non-object") };
    let k = vm.to_property_key(&arg(args, 1))?;
    define_from_descriptor(vm, o, k, &arg(args, 2))?;
    Ok(Value::Object(o))
}

fn define_props_from(vm: &mut Vm, o: ObjId, props: &Value) -> JsResult<()> {
    let p = vm.to_object(props)?;
    let ks = vm.own_keys(p)?;
    for k in ks {
        let Some(pp) = vm.get_own_property(p, k)? else { continue };
        if !pp.enumerable() {
            continue;
        }
        let d = vm.get(p, k)?;
        define_from_descriptor(vm, o, k, &d)?;
    }
    Ok(())
}

fn define_properties(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(o) = arg(args, 0) else { return vm.throw_type("Object.defineProperties called on non-object") };
    define_props_from(vm, o, &arg(args, 1))?;
    Ok(Value::Object(o))
}

fn get_own_property_names(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let ks = vm.own_keys(o)?;
    let v: Vec<Value> = ks.iter().filter(|k| !matches!(k, PropKey::Sym(_))).map(|k| vm.key_to_value(k)).collect();
    Ok(Value::Object(vm.new_array(v)))
}

fn get_own_property_symbols(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let ks = vm.own_keys(o)?;
    let v: Vec<Value> = ks.iter().filter(|k| matches!(k, PropKey::Sym(_))).map(|k| vm.key_to_value(k)).collect();
    Ok(Value::Object(vm.new_array(v)))
}

fn get_own_property_descriptor(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let k = vm.to_property_key(&arg(args, 1))?;
    match vm.get_own_property(o, k)? {
        Some(p) => Ok(descriptor_of(vm, &p)),
        None => Ok(Value::Undefined),
    }
}

fn get_own_property_descriptors(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let out = vm.new_object();
    let ks = vm.own_keys(o)?;
    for k in ks {
        if let Some(p) = vm.get_own_property(o, k)? {
            let d = descriptor_of(vm, &p);
            vm.define_data(out, k, d, DEFAULT_FLAGS);
        }
    }
    Ok(Value::Object(out))
}

fn get_prototype_of(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    Ok(vm.get_prototype_of(o)?.map(Value::Object).unwrap_or(Value::Null))
}

fn set_prototype_of(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let v = arg(args, 0);
    let p = match arg(args, 1) {
        Value::Object(p) => Some(p),
        Value::Null => None,
        _ => return vm.throw_type("Object prototype may only be an Object or null"),
    };
    if let Value::Object(o) = v {
        // cycle check
        let mut cur = p;
        while let Some(c) = cur {
            if c == o {
                return vm.throw_type("Cyclic __proto__ value");
            }
            cur = vm.obj(c).proto;
        }
        vm.obj_mut(o).proto = p;
    }
    Ok(v)
}

fn freeze(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let v = arg(args, 0);
    if let Value::Object(o) = v {
        set_integrity(vm, o, true);
    }
    Ok(v)
}

fn seal(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let v = arg(args, 0);
    if let Value::Object(o) = v {
        set_integrity(vm, o, false);
    }
    Ok(v)
}

fn set_integrity(vm: &mut Vm, o: ObjId, frozen: bool) {
    vm.settle_stack(o);
    // arrays: move elements into non-writable properties
    if frozen {
        if let ObjKind::Array(arr) = &mut vm.obj_mut(o).kind {
            let items: Vec<Value> = core::mem::take(arr);
            let n = items.len();
            for (i, v) in items.into_iter().enumerate() {
                if !matches!(v, Value::Empty) {
                    vm.obj_mut(o).props.insert(PropKey::Index(i as u32), Prop::data(v, ENUMERABLE));
                }
            }
            if let ObjKind::Array(arr) = &mut vm.obj_mut(o).kind {
                arr.resize(n, Value::Empty);
            }
        }
    }
    let obj = vm.obj_mut(o);
    obj.extensible = false;
    obj.props.map_flags(|flags, data| {
        let flags = flags & !CONFIGURABLE;
        if frozen && data {
            flags & !WRITABLE
        } else {
            flags
        }
    });
}

fn is_frozen(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    match arg(args, 0) {
        Value::Object(o) => {
            let obj = vm.obj(o);
            if obj.extensible {
                return Ok(Value::Bool(false));
            }
            if let ObjKind::Array(a) = &obj.kind {
                if a.iter().any(|v| !matches!(v, Value::Empty)) {
                    return Ok(Value::Bool(false));
                }
            }
            Ok(Value::Bool(obj.props.values().all(|p| !p.configurable() && !(matches!(p.val, PropVal::Data(_)) && p.writable()))))
        }
        _ => Ok(Value::Bool(true)),
    }
}

fn is_sealed(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    match arg(args, 0) {
        Value::Object(o) => {
            let obj = vm.obj(o);
            if obj.extensible {
                return Ok(Value::Bool(false));
            }
            if let ObjKind::Array(a) = &obj.kind {
                if a.iter().any(|v| !matches!(v, Value::Empty)) {
                    return Ok(Value::Bool(false));
                }
            }
            Ok(Value::Bool(obj.props.values().all(|p| !p.configurable())))
        }
        _ => Ok(Value::Bool(true)),
    }
}

fn prevent_extensions(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let v = arg(args, 0);
    if let Value::Object(o) = v {
        vm.obj_mut(o).extensible = false;
    }
    Ok(v)
}

fn is_extensible(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(match arg(args, 0) {
        Value::Object(o) => vm.obj(o).extensible,
        _ => false,
    }))
}

fn is(_vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(same_value(&arg(args, 0), &arg(args, 1))))
}

fn from_entries(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let items = vm.iterate_to_vec(&arg(args, 0))?;
    let o = vm.new_object();
    for it in items {
        let k = vm.get_elem(&it, &Value::Number(0.0))?;
        let v = vm.get_elem(&it, &Value::Number(1.0))?;
        let key = vm.to_property_key(&k)?;
        vm.define_data(o, key, v, DEFAULT_FLAGS);
    }
    Ok(Value::Object(o))
}

fn has_own(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = vm.to_object(&arg(args, 0))?;
    let k = vm.to_property_key(&arg(args, 1))?;
    Ok(Value::Bool(vm.has_own_property(o, k)?))
}

fn group_by(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let items = vm.iterate_to_vec(&arg(args, 0))?;
    let f = arg(args, 1);
    let out = vm.new_object_with_proto(None);
    for (i, it) in items.into_iter().enumerate() {
        let k = vm.call(&f, Value::Undefined, &[it.clone(), Value::Number(i as f64)])?;
        let key = vm.to_property_key(&k)?;
        let cur = vm.get(out, key)?;
        match cur {
            Value::Object(arr) => {
                if let ObjKind::Array(v) = &mut vm.obj_mut(arr).kind {
                    v.push(it);
                }
            }
            _ => {
                let arr = vm.new_array(alloc::vec![it]);
                vm.define_data(out, key, Value::Object(arr), DEFAULT_FLAGS);
            }
        }
    }
    Ok(Value::Object(out))
}

fn has_own_property(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = vm.to_property_key(&arg(args, 0))?;
    let o = this_obj(vm, info)?;
    Ok(Value::Bool(vm.has_own_property(o, k)?))
}

fn is_prototype_of(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(v) = arg(args, 0) else { return Ok(Value::Bool(false)) };
    let o = this_obj(vm, info)?;
    let mut cur = vm.get_prototype_of(v)?;
    while let Some(c) = cur {
        if c == o {
            return Ok(Value::Bool(true));
        }
        cur = vm.get_prototype_of(c)?;
    }
    Ok(Value::Bool(false))
}

fn property_is_enumerable(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = vm.to_property_key(&arg(args, 0))?;
    let o = this_obj(vm, info)?;
    Ok(Value::Bool(vm.get_own_property(o, k)?.map(|p| p.enumerable()).unwrap_or(false)))
}

pub fn class_tag(vm: &mut Vm, v: &Value) -> JsResult<String> {
    let o = match v {
        Value::Undefined => return Ok(String::from("Undefined")),
        Value::Null => return Ok(String::from("Null")),
        _ => vm.to_object(v)?,
    };
    let tag = vm.get(o, PropKey::Sym(sym::TO_STRING_TAG))?;
    if let Value::String(s) = tag {
        return Ok(String::from(s.as_str()));
    }
    let obj = vm.obj(o);
    Ok(String::from(match &obj.kind {
        ObjKind::Array(_) => "Array",
        ObjKind::Function(_) => "Function",
        ObjKind::Error(_) => "Error",
        ObjKind::Boolean(_) => "Boolean",
        ObjKind::Number(_) => "Number",
        ObjKind::String(_) => "String",
        ObjKind::Date(_) => "Date",
        ObjKind::RegExp(_) => "RegExp",
        ObjKind::Arguments => "Arguments",
        ObjKind::Proxy { .. } if obj.is_callable() => "Function",
        _ => "Object",
    }))
}

fn to_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let t = class_tag(vm, &info.this)?;
    Ok(Value::string(format!("[object {}]", t)))
}

fn to_locale_string(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let f = vm.get_value_prop(&info.this, PropKey::Atom(a::TO_STRING))?;
    vm.call(&f, info.this.clone(), &[])
}

fn value_of(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Object(this_obj(vm, info)?))
}

fn define_getter(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let k = vm.to_property_key(&arg(args, 0))?;
    define_property_desc(vm, o, k, None, None, Some(arg(args, 1)), None, Some(true), Some(true))?;
    Ok(Value::Undefined)
}

fn define_setter(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    let k = vm.to_property_key(&arg(args, 0))?;
    define_property_desc(vm, o, k, None, None, None, Some(arg(args, 1)), Some(true), Some(true))?;
    Ok(Value::Undefined)
}

fn lookup_getter(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut cur = Some(this_obj(vm, info)?);
    let k = vm.to_property_key(&arg(args, 0))?;
    while let Some(c) = cur {
        if let Some(p) = vm.obj(c).props.get(&k) {
            if let Some(g) = match p.val { PropVal::Accessor(acc) => acc.getter(), _ => None } {
                if g.0 != vm.intr.error_stack_get {
                    return Ok(Value::Object(g));
                }
            }
            return Ok(Value::Undefined);
        }
        cur = vm.obj(c).proto;
    }
    Ok(Value::Undefined)
}

fn proto_get(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let o = this_obj(vm, info)?;
    Ok(vm.get_prototype_of(o)?.map(Value::Object).unwrap_or(Value::Null))
}

fn proto_set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if let Value::Object(o) = &info.this {
        match arg(args, 0) {
            Value::Object(p) => {
                let mut cur = Some(p);
                while let Some(c) = cur {
                    if c == *o {
                        return vm.throw_type("Cyclic __proto__ value");
                    }
                    cur = vm.obj(c).proto;
                }
                vm.obj_mut(*o).proto = Some(p);
            }
            Value::Null => vm.obj_mut(*o).proto = None,
            _ => {}
        }
    }
    Ok(Value::Undefined)
}
