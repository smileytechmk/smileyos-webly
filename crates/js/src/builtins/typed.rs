//! ArrayBuffer, typed arrays, DataView (little-endian host).

use alloc::vec;
use alloc::vec::Vec;

use super::*;
use crate::vm::sym;

const KINDS: [(TypedKind, &str); 9] = [
    (TypedKind::Int8, "Int8Array"),
    (TypedKind::Uint8, "Uint8Array"),
    (TypedKind::Uint8Clamped, "Uint8ClampedArray"),
    (TypedKind::Int16, "Int16Array"),
    (TypedKind::Uint16, "Uint16Array"),
    (TypedKind::Int32, "Int32Array"),
    (TypedKind::Uint32, "Uint32Array"),
    (TypedKind::Float32, "Float32Array"),
    (TypedKind::Float64, "Float64Array"),
];

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let abp = vm.new_object_with_proto(Some(op));
    vm.intr.arraybuffer_proto = abp.0;
    let abc = ctor(vm, "ArrayBuffer", 1, arraybuffer_ctor, abp);
    method(vm, abc, "isView", 1, is_view);
    getter(vm, abp, "byteLength", ab_byte_length);
    method(vm, abp, "slice", 2, ab_slice);
    vm.obj_mut(abp).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("ArrayBuffer"), CONFIGURABLE));

    // %TypedArray%.prototype
    let tap = vm.new_object_with_proto(Some(op));
    vm.intr.typed_array_proto = tap.0;
    getter(vm, tap, "length", ta_length);
    getter(vm, tap, "byteLength", ta_byte_length);
    getter(vm, tap, "byteOffset", ta_byte_offset);
    getter(vm, tap, "buffer", ta_buffer);
    method(vm, tap, "set", 2, ta_set);
    method(vm, tap, "subarray", 2, ta_subarray);
    method(vm, tap, "slice", 2, ta_slice);
    method(vm, tap, "fill", 1, ta_fill);
    // generic array methods work through indices + length
    let ap = ObjId(vm.intr.array_proto);
    // these answer a typed array of the same kind (the generic Array ones answer an Array,
    // and Array's default sort compares as text)
    method(vm, tap, "map", 1, ta_map);
    method(vm, tap, "filter", 1, ta_filter);
    method(vm, tap, "sort", 1, ta_sort);
    method(vm, tap, "toSorted", 1, ta_to_sorted);
    method(vm, tap, "toReversed", 0, ta_to_reversed);
    method(vm, tap, "with", 2, ta_with);
    method(vm, tap, "copyWithin", 2, ta_copy_within);
    for name in ["join", "indexOf", "lastIndexOf", "includes", "forEach", "reduce", "reduceRight", "some", "every", "find", "findIndex", "findLast", "findLastIndex", "reverse", "keys", "values", "entries", "at", "toString", "toLocaleString"] {
        let k = vm.key_str(name);
        if let Some(p) = vm.obj(ap).props.get(&k).map(|p| p.cloned()) {
            vm.obj_mut(tap).props.insert(k, p);
        }
    }
    let values = ObjId(vm.intr.array_values);
    vm.obj_mut(tap).props.insert(PropKey::Sym(sym::ITERATOR), Prop::data(Value::Object(values), HIDDEN));
    for (i, (_, name)) in KINDS.iter().enumerate() {
        let p = vm.new_object_with_proto(Some(tap));
        let c = vm.new_native(name, 3, typed_ctor, i as u32, true);
        vm.obj_mut(c).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(p), 0));
        vm.obj_mut(p).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(c), HIDDEN));
        let bpe = Value::Number(KINDS[i].0.size() as f64);
        constant(vm, c, "BYTES_PER_ELEMENT", bpe.clone());
        constant(vm, p, "BYTES_PER_ELEMENT", bpe);
        method_data(vm, c, "from", 1, typed_from, i as u32);
        method_data(vm, c, "of", 0, typed_of, i as u32);
        vm.obj_mut(p).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str(name), CONFIGURABLE));
        let g = vm.global;
        let k = vm.key_str(name);
        vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(c), HIDDEN));
        vm.intr.typed_protos[i] = p.0;
    }
    // DataView
    let dvp = vm.new_object_with_proto(Some(op));
    vm.intr.dataview_proto = dvp.0;
    ctor(vm, "DataView", 1, dataview_ctor, dvp);
    getter(vm, dvp, "byteLength", dv_byte_length);
    getter(vm, dvp, "buffer", dv_buffer);
    for (i, (_, name)) in KINDS.iter().enumerate() {
        if i == 2 {
            continue;
        }
        let base = &name[..name.len() - 5]; // strip "Array"
        method_data(vm, dvp, &alloc::format!("get{}", base), 1, dv_get, i as u32);
        method_data(vm, dvp, &alloc::format!("set{}", base), 2, dv_set, i as u32);
    }
}

fn buf_bytes(vm: &Vm, b: ObjId) -> &Vec<u8> {
    match &vm.obj(b).kind {
        ObjKind::ArrayBuffer(v) => v,
        _ => panic!("not a buffer"),
    }
}

impl Vm {
    pub fn new_array_buffer(&mut self, bytes: Vec<u8>) -> ObjId {
        let p = ObjId(self.intr.arraybuffer_proto);
        self.alloc(Obj::new(ObjKind::ArrayBuffer(bytes), Some(p)))
    }

    pub fn new_typed(&mut self, kind_idx: usize, buffer: ObjId, offset: u32, length: u32) -> ObjId {
        let p = ObjId(self.intr.typed_protos[kind_idx]);
        self.alloc(Obj::new(ObjKind::TypedArray { kind: KINDS[kind_idx].0, buffer, offset, length }, Some(p)))
    }

    pub fn typed_get(&self, o: ObjId, i: usize) -> Option<Value> {
        let ObjKind::TypedArray { kind, buffer, offset, length } = &self.obj(o).kind else { return None };
        if i >= *length as usize {
            return None;
        }
        let sz = kind.size();
        let at = *offset as usize + i * sz;
        let b = match &self.obj(*buffer).kind {
            ObjKind::ArrayBuffer(v) => v,
            _ => return None,
        };
        if at + sz > b.len() {
            return None;
        }
        let s = &b[at..at + sz];
        Some(Value::Number(match kind {
            TypedKind::Int8 => s[0] as i8 as f64,
            TypedKind::Uint8 | TypedKind::Uint8Clamped => s[0] as f64,
            TypedKind::Int16 => i16::from_le_bytes([s[0], s[1]]) as f64,
            TypedKind::Uint16 => u16::from_le_bytes([s[0], s[1]]) as f64,
            TypedKind::Int32 => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64,
            TypedKind::Uint32 => u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64,
            TypedKind::Float32 => f32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f64,
            TypedKind::Float64 => f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]),
        }))
    }

    pub fn typed_set(&mut self, o: ObjId, i: usize, n: f64) {
        let (kind, buffer, offset, length) = match &self.obj(o).kind {
            ObjKind::TypedArray { kind, buffer, offset, length } => (*kind, *buffer, *offset, *length),
            _ => return,
        };
        if i >= length as usize {
            return;
        }
        let sz = kind.size();
        let at = offset as usize + i * sz;
        let bytes: Vec<u8> = match kind {
            TypedKind::Int8 => vec![to_int32(n) as i8 as u8],
            TypedKind::Uint8 => vec![to_int32(n) as u8],
            TypedKind::Uint8Clamped => {
                let c = if n.is_nan() || n <= 0.0 {
                    0.0
                } else if n >= 255.0 {
                    255.0
                } else {
                    libm::rint(n)
                };
                vec![c as u8]
            }
            TypedKind::Int16 => (to_int32(n) as i16).to_le_bytes().to_vec(),
            TypedKind::Uint16 => (to_int32(n) as u16).to_le_bytes().to_vec(),
            TypedKind::Int32 => to_int32(n).to_le_bytes().to_vec(),
            TypedKind::Uint32 => to_uint32(n).to_le_bytes().to_vec(),
            TypedKind::Float32 => (n as f32).to_le_bytes().to_vec(),
            TypedKind::Float64 => n.to_le_bytes().to_vec(),
        };
        if let ObjKind::ArrayBuffer(b) = &mut self.obj_mut(buffer).kind {
            if at + sz <= b.len() {
                b[at..at + sz].copy_from_slice(&bytes);
            }
        }
    }

    /// Bytes of a typed array / ArrayBuffer / DataView (for host APIs: TextDecoder, fetch bodies).
    pub fn buffer_source_bytes(&self, v: &Value) -> Option<Vec<u8>> {
        let Value::Object(o) = v else { return None };
        match &self.obj(*o).kind {
            ObjKind::ArrayBuffer(b) => Some(b.clone()),
            ObjKind::TypedArray { kind, buffer, offset, length } => {
                let b = buf_bytes(self, *buffer);
                let s = *offset as usize;
                let e = s + *length as usize * kind.size();
                Some(b[s.min(b.len())..e.min(b.len())].to_vec())
            }
            ObjKind::DataView { buffer, offset, length } => {
                let b = buf_bytes(self, *buffer);
                let s = *offset as usize;
                let e = s + *length as usize;
                Some(b[s.min(b.len())..e.min(b.len())].to_vec())
            }
            _ => None,
        }
    }
}

fn arraybuffer_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if info.new_target.is_undefined() {
        return vm.throw_type("Constructor ArrayBuffer requires 'new'");
    }
    let n = vm.to_int(&arg(args, 0))?;
    if n < 0.0 || n > 256.0 * 1024.0 * 1024.0 {
        return vm.throw_range("Array buffer allocation failed");
    }
    Ok(Value::Object(vm.new_array_buffer(vec![0u8; n as usize])))
}

fn is_view(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(matches!(arg(args, 0), Value::Object(o) if matches!(vm.obj(o).kind, ObjKind::TypedArray { .. } | ObjKind::DataView { .. }))))
}

fn this_buf(vm: &mut Vm, v: &Value) -> JsResult<ObjId> {
    match v {
        Value::Object(o) if matches!(vm.obj(*o).kind, ObjKind::ArrayBuffer(_)) => Ok(*o),
        _ => vm.throw_type("not an ArrayBuffer"),
    }
}

fn ab_byte_length(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let b = this_buf(vm, &info.this)?;
    Ok(Value::Number(buf_bytes(vm, b).len() as f64))
}

fn ab_slice(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let b = this_buf(vm, &info.this)?;
    let len = buf_bytes(vm, b).len();
    let s = rel_index(vm.to_number(&arg(args, 0))?, len);
    let e = if arg(args, 1).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 1))?, len) };
    let bytes = if s < e { buf_bytes(vm, b)[s..e].to_vec() } else { Vec::new() };
    Ok(Value::Object(vm.new_array_buffer(bytes)))
}

fn typed_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if info.new_target.is_undefined() {
        return vm.throw_type("Constructor requires 'new'");
    }
    let ki = info.data as usize;
    let sz = KINDS[ki].0.size();
    let a0 = arg(args, 0);
    match &a0 {
        Value::Object(o) if matches!(vm.obj(*o).kind, ObjKind::ArrayBuffer(_)) => {
            let blen = buf_bytes(vm, *o).len();
            let off = vm.to_int(&arg(args, 1))? as usize;
            if off % sz != 0 {
                return vm.throw_range("start offset of typed array should be a multiple of the element size");
            }
            let len = if arg(args, 2).is_undefined() {
                if (blen - off.min(blen)) % sz != 0 {
                    return vm.throw_range("byte length of typed array should be a multiple of the element size");
                }
                (blen - off.min(blen)) / sz
            } else {
                vm.to_int(&arg(args, 2))? as usize
            };
            if off + len * sz > blen {
                return vm.throw_range("Invalid typed array length");
            }
            Ok(Value::Object(vm.new_typed(ki, *o, off as u32, len as u32)))
        }
        Value::Object(_) => {
            let items = if matches!(vm.get_value_prop(&a0, PropKey::Sym(sym::ITERATOR))?, Value::Undefined | Value::Null) { vm.array_like_to_vec(&a0)? } else { vm.iterate_to_vec(&a0)? };
            let b = vm.new_array_buffer(vec![0u8; items.len() * sz]);
            let t = vm.new_typed(ki, b, 0, items.len() as u32);
            for (i, v) in items.iter().enumerate() {
                let n = vm.to_number(v)?;
                vm.typed_set(t, i, n);
            }
            Ok(Value::Object(t))
        }
        _ => {
            let n = vm.to_int(&a0)?;
            if n < 0.0 || n * sz as f64 > 256.0 * 1024.0 * 1024.0 {
                return vm.throw_range("Invalid typed array length");
            }
            let b = vm.new_array_buffer(vec![0u8; n as usize * sz]);
            Ok(Value::Object(vm.new_typed(ki, b, 0, n as u32)))
        }
    }
}

fn typed_from(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let items = vm.iterate_to_vec(&arg(args, 0))?;
    let f = arg(args, 1);
    let ki = info.data as usize;
    let sz = KINDS[ki].0.size();
    let b = vm.new_array_buffer(vec![0u8; items.len() * sz]);
    let t = vm.new_typed(ki, b, 0, items.len() as u32);
    for (i, v) in items.into_iter().enumerate() {
        let v = if f.is_undefined() { v } else { vm.call_back(&f, Value::Undefined, &[v, Value::Number(i as f64)], &[Value::Object(t)])? };
        let n = vm.to_number(&v)?;
        vm.typed_set(t, i, n);
    }
    Ok(Value::Object(t))
}

fn typed_of(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let ki = info.data as usize;
    let sz = KINDS[ki].0.size();
    let b = vm.new_array_buffer(vec![0u8; args.len() * sz]);
    let t = vm.new_typed(ki, b, 0, args.len() as u32);
    for (i, v) in args.iter().enumerate() {
        let n = vm.to_number(v)?;
        vm.typed_set(t, i, n);
    }
    Ok(Value::Object(t))
}

fn this_ta(vm: &mut Vm, v: &Value) -> JsResult<(ObjId, TypedKind, ObjId, u32, u32)> {
    if let Value::Object(o) = v {
        if let ObjKind::TypedArray { kind, buffer, offset, length } = &vm.obj(*o).kind {
            return Ok((*o, *kind, *buffer, *offset, *length));
        }
    }
    vm.throw_type("this is not a typed array.")
}

fn kind_index(k: TypedKind) -> usize {
    KINDS.iter().position(|(x, _)| *x == k).unwrap_or(1)
}

fn ta_length(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(this_ta(vm, &info.this)?.4 as f64))
}

fn ta_byte_length(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let t = this_ta(vm, &info.this)?;
    Ok(Value::Number((t.4 as usize * t.1.size()) as f64))
}

fn ta_byte_offset(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(this_ta(vm, &info.this)?.3 as f64))
}

fn ta_buffer(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Object(this_ta(vm, &info.this)?.2))
}

fn ta_set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, _, _, _, len) = this_ta(vm, &info.this)?;
    let off = vm.to_int(&arg(args, 1))? as usize;
    let src = arg(args, 0);
    let items = if let Value::Object(so) = &src {
        if matches!(vm.obj(*so).kind, ObjKind::TypedArray { .. }) {
            let (_, _, _, _, sl) = this_ta(vm, &src)?;
            (0..sl as usize).map(|i| vm.typed_get(*so, i).unwrap_or(Value::Number(0.0))).collect()
        } else {
            vm.array_like_to_vec(&src)?
        }
    } else {
        Vec::new()
    };
    if off + items.len() > len as usize {
        return vm.throw_range("offset is out of bounds");
    }
    for (i, v) in items.iter().enumerate() {
        let n = vm.to_number(v)?;
        vm.typed_set(o, off + i, n);
    }
    Ok(Value::Undefined)
}

fn ta_subarray(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (_, kind, buffer, offset, len) = this_ta(vm, &info.this)?;
    let len = len as usize;
    let s = rel_index(vm.to_number(&arg(args, 0))?, len);
    let e = if arg(args, 1).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 1))?, len) };
    let n = e.saturating_sub(s);
    Ok(Value::Object(vm.new_typed(kind_index(kind), buffer, offset + (s * kind.size()) as u32, n as u32)))
}

fn ta_slice(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, kind, _, _, len) = this_ta(vm, &info.this)?;
    let len = len as usize;
    let s = rel_index(vm.to_number(&arg(args, 0))?, len);
    let e = if arg(args, 1).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 1))?, len) };
    let n = e.saturating_sub(s);
    let b = vm.new_array_buffer(vec![0u8; n * kind.size()]);
    let t = vm.new_typed(kind_index(kind), b, 0, n as u32);
    for i in 0..n {
        if let Some(Value::Number(x)) = vm.typed_get(o, s + i) {
            vm.typed_set(t, i, x);
        }
    }
    Ok(Value::Object(t))
}

/// The elements of a typed array as numbers.
fn ta_numbers(vm: &Vm, o: ObjId, len: usize) -> Vec<f64> {
    (0..len).map(|i| match vm.typed_get(o, i) { Some(Value::Number(x)) => x, _ => 0.0 }).collect()
}

/// A new typed array of `kind` holding `vals`.
fn ta_make(vm: &mut Vm, kind: TypedKind, vals: &[f64]) -> Value {
    let b = vm.new_array_buffer(vec![0u8; vals.len() * kind.size()]);
    let t = vm.new_typed(kind_index(kind), b, 0, vals.len() as u32);
    for (i, v) in vals.iter().enumerate() {
        vm.typed_set(t, i, *v);
    }
    Value::Object(t)
}

fn ta_callback(vm: &mut Vm, args: &[Value]) -> JsResult<(Value, Value)> {
    let f = arg(args, 0);
    if !vm.is_callable(&f) {
        let d = vm.debug_value(&f);
        return vm.throw_type(&alloc::format!("{} is not a function", d));
    }
    Ok((f, arg(args, 1)))
}

fn ta_map(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, kind, _, _, len) = this_ta(vm, &info.this)?;
    let (f, this_arg) = ta_callback(vm, args)?;
    let mut out = Vec::with_capacity(len as usize);
    for i in 0..len as usize {
        let v = vm.typed_get(o, i).unwrap_or(Value::Undefined);
        let r = vm.call_back(&f, this_arg.clone(), &[v, Value::Number(i as f64), Value::Object(o)], &[])?;
        out.push(vm.to_number(&r)?);
    }
    Ok(ta_make(vm, kind, &out))
}

fn ta_filter(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, kind, _, _, len) = this_ta(vm, &info.this)?;
    let (f, this_arg) = ta_callback(vm, args)?;
    let mut out = Vec::new();
    for i in 0..len as usize {
        let v = vm.typed_get(o, i).unwrap_or(Value::Undefined);
        let r = vm.call_back(&f, this_arg.clone(), &[v.clone(), Value::Number(i as f64), Value::Object(o)], &[])?;
        if r.truthy() {
            if let Value::Number(x) = v {
                out.push(x);
            }
        }
    }
    Ok(ta_make(vm, kind, &out))
}

/// Sorted elements: by number (NaN last, -0 before +0) or with the page's comparator.
fn ta_sorted(vm: &mut Vm, o: ObjId, len: usize, cmp: &Value) -> JsResult<Vec<f64>> {
    if !cmp.is_undefined() && !vm.is_callable(cmp) {
        return vm.throw_type("The comparison function must be either a function or undefined");
    }
    let mut nums = ta_numbers(vm, o, len);
    if cmp.is_undefined() {
        nums.sort_by(|a, b| match (a.is_nan(), b.is_nan()) {
            (true, true) => core::cmp::Ordering::Equal,
            (true, false) => core::cmp::Ordering::Greater,
            (false, true) => core::cmp::Ordering::Less,
            _ => a.partial_cmp(b).unwrap_or(core::cmp::Ordering::Equal).then_with(|| b.is_sign_negative().cmp(&a.is_sign_negative())),
        });
        return Ok(nums);
    }
    let mut vals: Vec<Value> = nums.into_iter().map(Value::Number).collect();
    super::array::sort_values(vm, &mut vals, cmp)?;
    Ok(vals.into_iter().map(|v| if let Value::Number(x) = v { x } else { 0.0 }).collect())
}

fn ta_sort(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, _, _, _, len) = this_ta(vm, &info.this)?;
    let nums = ta_sorted(vm, o, len as usize, &arg(args, 0))?;
    for (i, v) in nums.into_iter().enumerate() {
        vm.typed_set(o, i, v);
    }
    Ok(info.this.clone())
}

fn ta_to_sorted(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, kind, _, _, len) = this_ta(vm, &info.this)?;
    let nums = ta_sorted(vm, o, len as usize, &arg(args, 0))?;
    Ok(ta_make(vm, kind, &nums))
}

fn ta_to_reversed(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let (o, kind, _, _, len) = this_ta(vm, &info.this)?;
    let mut nums = ta_numbers(vm, o, len as usize);
    nums.reverse();
    Ok(ta_make(vm, kind, &nums))
}

fn ta_with(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, kind, _, _, len) = this_ta(vm, &info.this)?;
    let rel = vm.to_int(&arg(args, 0))?;
    let v = vm.to_number(&arg(args, 1))?;
    let at = if rel < 0.0 { rel + len as f64 } else { rel };
    if at < 0.0 || at >= len as f64 {
        return vm.throw_range("Invalid typed array index");
    }
    let mut nums = ta_numbers(vm, o, len as usize);
    nums[at as usize] = v;
    Ok(ta_make(vm, kind, &nums))
}

fn ta_copy_within(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, _, _, _, len) = this_ta(vm, &info.this)?;
    let len = len as usize;
    let to = rel_index(vm.to_number(&arg(args, 0))?, len);
    let from = rel_index(vm.to_number(&arg(args, 1))?, len);
    let end = if arg(args, 2).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 2))?, len) };
    let n = end.saturating_sub(from).min(len - to);
    let nums = ta_numbers(vm, o, len);
    for i in 0..n {
        vm.typed_set(o, to + i, nums[from + i]);
    }
    Ok(info.this.clone())
}

fn ta_fill(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (o, _, _, _, len) = this_ta(vm, &info.this)?;
    let len = len as usize;
    let v = vm.to_number(&arg(args, 0))?;
    let s = if arg(args, 1).is_undefined() { 0 } else { rel_index(vm.to_number(&arg(args, 1))?, len) };
    let e = if arg(args, 2).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 2))?, len) };
    for i in s..e {
        vm.typed_set(o, i, v);
    }
    Ok(info.this.clone())
}

fn dataview_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(b) = arg(args, 0) else { return vm.throw_type("First argument to DataView constructor must be an ArrayBuffer") };
    if !matches!(vm.obj(b).kind, ObjKind::ArrayBuffer(_)) {
        return vm.throw_type("First argument to DataView constructor must be an ArrayBuffer");
    }
    let blen = buf_bytes(vm, b).len();
    let off = vm.to_int(&arg(args, 1))? as usize;
    let len = if arg(args, 2).is_undefined() { blen.saturating_sub(off) } else { vm.to_int(&arg(args, 2))? as usize };
    if off + len > blen {
        return vm.throw_range("Invalid DataView length");
    }
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.dataview_proto)?;
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::DataView { buffer: b, offset: off as u32, length: len as u32 }, Some(proto)))))
}

fn this_dv(vm: &mut Vm, v: &Value) -> JsResult<(ObjId, u32, u32)> {
    if let Value::Object(o) = v {
        if let ObjKind::DataView { buffer, offset, length } = &vm.obj(*o).kind {
            return Ok((*buffer, *offset, *length));
        }
    }
    vm.throw_type("not a DataView")
}

fn dv_byte_length(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(this_dv(vm, &info.this)?.2 as f64))
}

fn dv_buffer(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Object(this_dv(vm, &info.this)?.0))
}

fn dv_get(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (b, off, len) = this_dv(vm, &info.this)?;
    let idx = vm.to_int(&arg(args, 0))? as usize;
    let little = arg(args, 1).truthy();
    let kind = KINDS[info.data as usize].0;
    let sz = kind.size();
    if idx + sz > len as usize {
        return vm.throw_range("Offset is outside the bounds of the DataView");
    }
    let at = off as usize + idx;
    let mut bytes: Vec<u8> = buf_bytes(vm, b)[at..at + sz].to_vec();
    if !little {
        bytes.reverse();
    }
    let tmp = vm.new_array_buffer(bytes);
    let t = vm.new_typed(info.data as usize, tmp, 0, 1);
    Ok(vm.typed_get(t, 0).unwrap_or(Value::Undefined))
}

fn dv_set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let (b, off, len) = this_dv(vm, &info.this)?;
    let idx = vm.to_int(&arg(args, 0))? as usize;
    let n = vm.to_number(&arg(args, 1))?;
    let little = arg(args, 2).truthy();
    let kind = KINDS[info.data as usize].0;
    let sz = kind.size();
    if idx + sz > len as usize {
        return vm.throw_range("Offset is outside the bounds of the DataView");
    }
    let tmp = vm.new_array_buffer(vec![0u8; sz]);
    let t = vm.new_typed(info.data as usize, tmp, 0, 1);
    vm.typed_set(t, 0, n);
    let mut bytes = buf_bytes(vm, tmp).clone();
    if !little {
        bytes.reverse();
    }
    let at = off as usize + idx;
    if let ObjKind::ArrayBuffer(v) = &mut vm.obj_mut(b).kind {
        v[at..at + sz].copy_from_slice(&bytes);
    }
    Ok(Value::Undefined)
}
