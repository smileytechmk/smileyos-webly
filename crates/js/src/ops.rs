//! Abstract operations: conversions, property access, equality, iteration.

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::atoms::a;
use crate::numconv::{array_index, num_to_str, str_to_num};
use crate::object::*;
use crate::value::*;
use crate::vm::{sym, JsResult, Vm};

impl Vm {
    // ------------------------------------------------------------------ keys

    pub fn to_property_key(&mut self, v: &Value) -> JsResult<PropKey> {
        Ok(match v {
            Value::Number(n) => {
                let n = *n;
                if n >= 0.0 && n < 4294967295.0 && n == (n as u32) as f64 {
                    PropKey::Index(n as u32)
                } else {
                    let s = num_to_str(n);
                    PropKey::Atom(self.atoms.intern(&s))
                }
            }
            Value::String(s) => self.str_key(s),
            Value::Symbol(s) => PropKey::Sym(*s),
            Value::Undefined | Value::Empty => PropKey::Atom(a::UNDEFINED),
            Value::Null => PropKey::Atom(self.atoms.intern("null")),
            Value::Bool(b) => PropKey::Atom(self.atoms.intern(if *b { "true" } else { "false" })),
            Value::BigInt(b) => {
                let s = b.to_string_radix(10);
                PropKey::Atom(self.atoms.intern(&s))
            }
            Value::Object(_) => {
                let p = self.to_primitive(v, Some("string"))?;
                return self.to_property_key(&p);
            }
        })
    }

    pub fn str_key(&mut self, s: &JsStr) -> PropKey {
        let b = s.as_str().as_bytes();
        if !b.is_empty() && b[0].is_ascii_digit() {
            if let Some(i) = array_index(s.as_str()) {
                return PropKey::Index(i);
            }
        }
        PropKey::Atom(self.atoms.intern_js(s))
    }

    pub fn key_str(&mut self, s: &str) -> PropKey {
        if let Some(i) = array_index(s) {
            return PropKey::Index(i);
        }
        PropKey::Atom(self.atoms.intern(s))
    }

    /// Key as a JS value (string or symbol).
    pub fn key_to_value(&self, k: &PropKey) -> Value {
        match k {
            PropKey::Atom(at) => Value::String(self.atoms.get(*at).clone()),
            PropKey::Index(i) => Value::string(format!("{}", i)),
            PropKey::Sym(s) => Value::Symbol(*s),
        }
    }

    pub fn key_to_string(&self, k: &PropKey) -> String {
        match k {
            PropKey::Atom(at) => String::from(self.atoms.get(*at).as_str()),
            PropKey::Index(i) => format!("{}", i),
            PropKey::Sym(s) => format!("Symbol({})", self.symbols[s.0 as usize].desc.as_ref().map(|d| d.as_str()).unwrap_or("")),
        }
    }

    // ------------------------------------------------------------------ conversions

    pub fn to_object(&mut self, v: &Value) -> JsResult<ObjId> {
        match v {
            Value::Object(o) => Ok(*o),
            Value::Undefined | Value::Null | Value::Empty => self.throw_type("Cannot convert undefined or null to object"),
            Value::Bool(b) => {
                let p = ObjId(self.intr.boolean_proto);
                Ok(self.alloc(Obj::new(ObjKind::Boolean(*b), Some(p))))
            }
            Value::Number(n) => {
                let p = ObjId(self.intr.number_proto);
                Ok(self.alloc(Obj::new(ObjKind::Number(*n), Some(p))))
            }
            Value::String(s) => {
                let p = ObjId(self.intr.string_proto);
                Ok(self.alloc(Obj::new(ObjKind::String(s.clone()), Some(p))))
            }
            Value::Symbol(s) => {
                let p = ObjId(self.intr.symbol_proto);
                Ok(self.alloc(Obj::new(ObjKind::Symbol(*s), Some(p))))
            }
            Value::BigInt(b) => {
                let p = ObjId(self.intr.bigint_proto);
                Ok(self.alloc(Obj::new(ObjKind::BigInt(b.clone()), Some(p))))
            }
        }
    }

    /// Prototype used for property lookups on primitives (no allocation).
    fn primitive_proto(&self, v: &Value) -> Option<ObjId> {
        match v {
            Value::Bool(_) => Some(ObjId(self.intr.boolean_proto)),
            Value::Number(_) => Some(ObjId(self.intr.number_proto)),
            Value::String(_) => Some(ObjId(self.intr.string_proto)),
            Value::Symbol(_) => Some(ObjId(self.intr.symbol_proto)),
            Value::BigInt(_) => Some(ObjId(self.intr.bigint_proto)),
            _ => None,
        }
    }

    pub fn to_primitive(&mut self, v: &Value, hint: Option<&str>) -> JsResult<Value> {
        let Value::Object(o) = v else { return Ok(v.clone()) };
        let o = *o;
        // Symbol.toPrimitive
        let ex = self.get(o, PropKey::Sym(sym::TO_PRIMITIVE))?;
        if !ex.is_nullish() {
            let h = Value::str(hint.unwrap_or("default"));
            let r = self.call(&ex, v.clone(), &[h])?;
            if r.is_object() {
                return self.throw_type("Cannot convert object to primitive value");
            }
            return Ok(r);
        }
        let order: [Atom; 2] = if hint == Some("string") { [a::TO_STRING, a::VALUE_OF] } else { [a::VALUE_OF, a::TO_STRING] };
        for m in order {
            let f = self.get(o, PropKey::Atom(m))?;
            if self.is_callable(&f) {
                let r = self.call(&f, v.clone(), &[])?;
                if !r.is_object() {
                    return Ok(r);
                }
            }
        }
        self.throw_type("Cannot convert object to primitive value")
    }

    pub fn to_number(&mut self, v: &Value) -> JsResult<f64> {
        Ok(match v {
            Value::Number(n) => *n,
            Value::Undefined | Value::Empty => f64::NAN,
            Value::Null => 0.0,
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::String(s) => str_to_num(s.as_str()),
            Value::Symbol(_) => return self.throw_type("Cannot convert a Symbol value to a number"),
            Value::BigInt(_) => return self.throw_type("Cannot convert a BigInt value to a number"),
            Value::Object(_) => {
                let p = self.to_primitive(v, Some("number"))?;
                return self.to_number(&p);
            }
        })
    }

    pub fn to_js_string(&mut self, v: &Value) -> JsResult<JsStr> {
        Ok(match v {
            Value::String(s) => s.clone(),
            Value::Number(n) => JsStr::from_string(num_to_str(*n)),
            Value::Undefined | Value::Empty => JsStr::new("undefined"),
            Value::Null => JsStr::new("null"),
            Value::Bool(b) => JsStr::new(if *b { "true" } else { "false" }),
            Value::Symbol(_) => return self.throw_type("Cannot convert a Symbol value to a string"),
            Value::BigInt(b) => JsStr::from_string(b.to_string_radix(10)),
            Value::Object(_) => {
                let p = self.to_primitive(v, Some("string"))?;
                return self.to_js_string(&p);
            }
        })
    }

    pub fn to_rust_string(&mut self, v: &Value) -> JsResult<String> {
        Ok(String::from(self.to_js_string(v)?.as_str()))
    }

    /// ToString that never throws (for messages / console).
    pub fn to_string_lossy(&mut self, v: &Value) -> String {
        match v {
            Value::Symbol(s) => format!("Symbol({})", self.symbols[s.0 as usize].desc.as_ref().map(|d| d.as_str()).unwrap_or("")),
            _ => match self.to_js_string(v) {
                Ok(s) => String::from(s.as_str()),
                Err(_) => String::from("[object]"),
            },
        }
    }

    pub fn to_int(&mut self, v: &Value) -> JsResult<f64> {
        Ok(to_integer(self.to_number(v)?))
    }

    pub fn to_length(&mut self, v: &Value) -> JsResult<usize> {
        let n = self.to_int(v)?;
        Ok(if n <= 0.0 {
            0
        } else if n > 9007199254740991.0 {
            usize::MAX
        } else {
            n as usize
        })
    }

    pub fn type_of(&self, v: &Value) -> &'static str {
        match v {
            Value::Object(o) => {
                if self.obj(*o).is_callable() {
                    "function"
                } else {
                    "object"
                }
            }
            _ => v.type_name(),
        }
    }

    pub fn add_values(&mut self, a: Value, b: Value) -> JsResult<Value> {
        let pa = self.to_primitive(&a, None)?;
        let pb = self.to_primitive(&b, None)?;
        if matches!(pa, Value::String(_)) || matches!(pb, Value::String(_)) {
            let sa = self.to_js_string(&pa)?;
            let sb = self.to_js_string(&pb)?;
            return Ok(Value::String(JsStr::concat(&sa, &sb)));
        }
        if let (Value::BigInt(x), Value::BigInt(y)) = (&pa, &pb) {
            return Ok(Value::BigInt(Arc::new(x.add(y))));
        }
        if matches!(pa, Value::BigInt(_)) || matches!(pb, Value::BigInt(_)) {
            return self.throw_type("Cannot mix BigInt and other types, use explicit conversions");
        }
        let x = self.to_number(&pa)?;
        let y = self.to_number(&pb)?;
        Ok(Value::Number(x + y))
    }

    /// ToNumeric: primitive number or BigInt.
    pub fn to_numeric(&mut self, v: &Value) -> JsResult<Value> {
        match v {
            Value::Number(_) | Value::BigInt(_) => Ok(v.clone()),
            _ => {
                let p = self.to_primitive(v, Some("number"))?;
                if let Value::BigInt(_) = p {
                    return Ok(p);
                }
                Ok(Value::Number(self.to_number(&p)?))
            }
        }
    }

    /// Binary arithmetic / bitwise op where at least one operand may be a BigInt.
    /// Returns None when both operands are Numbers (caller does the f64 path).
    pub fn bigint_binop(&mut self, a: &Value, b: &Value, op: crate::bytecode::Op) -> JsResult<Result<Value, (f64, f64)>> {
        use crate::bytecode::Op;
        let na = self.to_numeric(a)?;
        let nb = self.to_numeric(b)?;
        let (x, y) = match (&na, &nb) {
            (Value::BigInt(x), Value::BigInt(y)) => (x.clone(), y.clone()),
            (Value::Number(x), Value::Number(y)) => return Ok(Err((*x, *y))),
            _ => return self.throw_type("Cannot mix BigInt and other types, use explicit conversions"),
        };
        let r = match op {
            Op::Add => x.add(&y),
            Op::Sub => x.sub(&y),
            Op::Mul => x.mul(&y),
            Op::Div | Op::Mod => match x.divrem(&y) {
                Some((q, r)) => {
                    if op == Op::Div {
                        q
                    } else {
                        r
                    }
                }
                None => return self.throw_range("Division by zero"),
            },
            Op::Exp => {
                if y.is_negative() {
                    return self.throw_range("Exponent must be non-negative");
                }
                match x.pow(&y) {
                    Some(v) => v,
                    None => return self.throw_range("Maximum BigInt size exceeded"),
                }
            }
            Op::BitAnd => x.and(&y),
            Op::BitOr => x.or(&y),
            Op::BitXor => x.xor(&y),
            Op::Shl | Op::Shr => {
                let amt = if op == Op::Shl { y.as_ref().clone() } else { y.neg() };
                match x.shift_left_signed(&amt) {
                    Some(v) => v,
                    None => return self.throw_range("Maximum BigInt size exceeded"),
                }
            }
            _ => return self.throw_type("BigInts have no unsigned right shift, use >> instead"),
        };
        Ok(Ok(Value::BigInt(Arc::new(r))))
    }

    pub fn loose_equals(&mut self, a: &Value, b: &Value) -> JsResult<bool> {
        Ok(match (a, b) {
            (Value::Undefined | Value::Null | Value::Empty, Value::Undefined | Value::Null | Value::Empty) => true,
            (Value::Undefined | Value::Null, _) | (_, Value::Undefined | Value::Null) => false,
            (Value::Number(x), Value::Number(y)) => x == y,
            (Value::String(x), Value::String(y)) => x == y,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Symbol(x), Value::Symbol(y)) => x == y,
            (Value::Object(x), Value::Object(y)) => x == y,
            (Value::Number(x), Value::String(s)) | (Value::String(s), Value::Number(x)) => *x == str_to_num(s.as_str()),
            (Value::BigInt(x), Value::BigInt(y)) => x == y,
            (Value::BigInt(x), Value::Number(n)) | (Value::Number(n), Value::BigInt(x)) => x.cmp_f64(*n) == Some(core::cmp::Ordering::Equal),
            (Value::BigInt(x), Value::String(s)) | (Value::String(s), Value::BigInt(x)) => {
                crate::bigint::BigInt::from_js_string(s.as_str()).map(|y| **x == y).unwrap_or(false)
            }
            (Value::Bool(x), _) => {
                let n = Value::Number(if *x { 1.0 } else { 0.0 });
                return self.loose_equals(&n, b);
            }
            (_, Value::Bool(y)) => {
                let n = Value::Number(if *y { 1.0 } else { 0.0 });
                return self.loose_equals(a, &n);
            }
            (Value::Object(_), Value::Number(_) | Value::String(_) | Value::Symbol(_) | Value::BigInt(_)) => {
                let p = self.to_primitive(a, None)?;
                return self.loose_equals(&p, b);
            }
            (Value::Number(_) | Value::String(_) | Value::Symbol(_) | Value::BigInt(_), Value::Object(_)) => {
                let p = self.to_primitive(b, None)?;
                return self.loose_equals(a, &p);
            }
            _ => false,
        })
    }

    pub fn compare_values(&mut self, a: Value, b: Value, op: crate::bytecode::Op) -> JsResult<bool> {
        use crate::bytecode::Op;
        let pa = self.to_primitive(&a, Some("number"))?;
        let pb = self.to_primitive(&b, Some("number"))?;
        if let (Value::String(x), Value::String(y)) = (&pa, &pb) {
            return Ok(match op {
                Op::Lt => x < y,
                Op::Le => x <= y,
                Op::Gt => x > y,
                _ => x >= y,
            });
        }
        if matches!(pa, Value::BigInt(_)) || matches!(pb, Value::BigInt(_)) {
            use crate::bigint::BigInt;
            use core::cmp::Ordering;
            let to_big = |v: &Value| -> Option<Result<BigInt, f64>> {
                match v {
                    Value::BigInt(b) => Some(Ok(b.as_ref().clone())),
                    Value::String(s) => BigInt::from_js_string(s.as_str()).map(Ok),
                    _ => None,
                }
            };
            let ord: Option<Ordering> = match (to_big(&pa), to_big(&pb)) {
                (Some(Ok(x)), Some(Ok(y))) => Some(x.cmp(&y)),
                (Some(Ok(x)), None) => {
                    let n = self.to_number(&pb)?;
                    x.cmp_f64(n)
                }
                (None, Some(Ok(y))) => {
                    let n = self.to_number(&pa)?;
                    y.cmp_f64(n).map(|o| o.reverse())
                }
                _ => None, // unparsable string -> undefined -> false
            };
            let Some(o) = ord else { return Ok(false) };
            return Ok(match op {
                Op::Lt => o == Ordering::Less,
                Op::Le => o != Ordering::Greater,
                Op::Gt => o == Ordering::Greater,
                _ => o != Ordering::Less,
            });
        }
        let x = self.to_number(&pa)?;
        let y = self.to_number(&pb)?;
        Ok(match op {
            Op::Lt => x < y,
            Op::Le => x <= y,
            Op::Gt => x > y,
            _ => x >= y,
        })
    }

    pub fn instance_of(&mut self, v: &Value, c: &Value) -> JsResult<bool> {
        let Value::Object(co) = c else { return self.throw_type("Right-hand side of 'instanceof' is not callable") };
        let h = self.get(*co, PropKey::Sym(sym::HAS_INSTANCE))?;
        if !h.is_nullish() && !self.is_default_has_instance(&h) {
            let r = self.call(&h, c.clone(), &[v.clone()])?;
            return Ok(r.truthy());
        }
        if !self.is_callable(c) {
            return self.throw_type("Right-hand side of 'instanceof' is not callable");
        }
        self.ordinary_has_instance(*co, v)
    }

    fn is_default_has_instance(&self, _h: &Value) -> bool {
        false
    }

    pub fn ordinary_has_instance(&mut self, c: ObjId, v: &Value) -> JsResult<bool> {
        if let ObjKind::Function(Func::Bound(b)) = &self.obj(c).kind {
            let t = b.target;
            return self.instance_of(v, &Value::Object(t));
        }
        let Value::Object(mut o) = v else { return Ok(false) };
        let p = self.get(c, PropKey::Atom(a::PROTOTYPE))?;
        let Value::Object(p) = p else { return self.throw_type("Function has non-object prototype in instanceof check") };
        loop {
            let next = self.get_prototype_of(o)?;
            match next {
                Some(n) => {
                    if n == p {
                        return Ok(true);
                    }
                    o = n;
                }
                None => return Ok(false),
            }
        }
    }

    pub fn get_prototype_of(&mut self, o: ObjId) -> JsResult<Option<ObjId>> {
        if let ObjKind::Proxy { target, handler } = &self.obj(o).kind {
            let (t, h) = (*target, *handler);
            let trap = self.get(h, PropKey::Atom(a::GET_PROTOTYPE_OF))?;
            if !trap.is_nullish() {
                let r = self.call(&trap, Value::Object(h), &[Value::Object(t)])?;
                return Ok(r.as_object());
            }
            return self.get_prototype_of(t);
        }
        Ok(self.obj(o).proto)
    }

    // ------------------------------------------------------------------ property access

    /// [[Get]] with receiver = the object itself.
    pub fn get(&mut self, o: ObjId, k: PropKey) -> JsResult<Value> {
        self.get_with(o, k, &Value::Object(o))
    }

    pub fn get_with(&mut self, o: ObjId, k: PropKey, receiver: &Value) -> JsResult<Value> {
        let mut cur = o;
        let mut depth = 0;
        loop {
            depth += 1;
            if depth > 10000 {
                return self.throw_range("prototype chain too long");
            }
            let obj = self.obj(cur);
            // exotic objects
            match &obj.kind {
                ObjKind::Array(v) => match k {
                    PropKey::Index(i) => {
                        if let Some(x) = v.get(i as usize) {
                            if !matches!(x, Value::Empty) {
                                return Ok(x.clone());
                            }
                        }
                    }
                    PropKey::Atom(at) if at == a::LENGTH => return Ok(Value::Number(v.len() as f64)),
                    _ => {}
                },
                ObjKind::String(s) => match k {
                    PropKey::Index(i) => {
                        if (i as usize) < s.len() {
                            let u = s.code_unit(i as usize).unwrap_or(0);
                            return Ok(Value::String(JsStr::from_utf16(&[u])));
                        }
                    }
                    PropKey::Atom(at) if at == a::LENGTH => return Ok(Value::Number(s.len() as f64)),
                    _ => {}
                },
                ObjKind::TypedArray { .. } => {
                    if let PropKey::Index(i) = k {
                        return Ok(self.typed_get(cur, i as usize).unwrap_or(Value::Undefined));
                    }
                }
                ObjKind::Proxy { target, handler } => {
                    let (t, h) = (*target, *handler);
                    return self.proxy_get(t, h, k, receiver);
                }
                ObjKind::Host { tag, id } => {
                    if let Some(hg) = self.host_get {
                        let (tag, id) = (*tag, *id);
                        let t0 = if self.prof.on && self.native_depth == 0 { self.prof.now() } else { 0 };
                        let r = hg(self, cur, tag, id, &k);
                        self.prof_host(t0);
                        if let Some(r) = r {
                            return r;
                        }
                    }
                }
                _ => {}
            }
            let obj = self.obj(cur);
            if let Some(p) = obj.props.lookup(&k, &self.name_slots) {
                return match p.val {
                    PropVal::Data(v) => Ok(v.clone()),
                    PropVal::Accessor(acc) => match acc.getter() {
                        Some(g) => {
                            if g.0 == self.intr.error_stack_get {
                                return Ok(self.settle_stack(cur));
                            }
                            self.call(&Value::Object(g), receiver.clone(), &[])
                        }
                        None => Ok(Value::Undefined),
                    },
                };
            }
            match obj.proto {
                Some(p) => cur = p,
                None => return Ok(Value::Undefined),
            }
        }
    }

    /// `v.name` (the `GetProp` steps, R4.2a): a data property found on a chain of plain
    /// objects through the places the name was found before, else the full [[Get]]
    /// (`get_value_prop`) - the same answer either way.
    #[inline(always)]
    pub fn get_named(&mut self, v: &Value, at: Atom) -> JsResult<Value> {
        let start = match v {
            Value::Object(o) => *o,
            Value::String(_) if at != a::LENGTH => ObjId(self.intr.string_proto),
            _ => return self.get_named_slow(v, at),
        };
        match self.plain_get(start, at) {
            Some(x) => Ok(x),
            None => self.get_named_slow(v, at),
        }
    }

    /// `get_named` the long way (the full [[Get]]); makes room for new names first.
    #[inline(never)]
    fn get_named_slow(&mut self, v: &Value, at: Atom) -> JsResult<Value> {
        if self.name_slots.get(at.0).is_none() {
            self.name_slots.fit(self.atoms.strs.len().max(at.0 as usize + 1));
        }
        self.get_value_prop(v, PropKey::Atom(at))
    }

    /// What [[Get]] gives for `at` when the objects from `o` up the prototype chain are
    /// plain for this key (no proxy, no host object) and the key is a data property or
    /// nowhere: None for anything else (an accessor, a long chain, a name without a place
    /// in `name_slots` yet), which the full [[Get]] then does.
    #[inline(always)]
    fn plain_get(&self, o: ObjId, at: Atom) -> Option<Value> {
        let slot = self.name_slots.get(at.0)?;
        let mut cur = o;
        for _ in 0..64 {
            let obj = self.objs[cur.0 as usize].as_ref()?;
            match &obj.kind {
                ObjKind::Proxy { .. } | ObjKind::Host { .. } => return None,
                // their `length` is not a stored property (same answer as `get_with`)
                ObjKind::Array(v) if at == a::LENGTH => return Some(Value::Number(v.len() as f64)),
                ObjKind::String(s) if at == a::LENGTH => return Some(Value::Number(s.len() as f64)),
                _ => {}
            }
            if let Some(i) = obj.props.find_atom(at.0, slot) {
                return match obj.props.val_at(i) {
                    PropVal::Data(x) => Some(x.clone()),
                    PropVal::Accessor(_) => None,
                };
            }
            match obj.proto {
                Some(p) => cur = p,
                None => return Some(Value::Undefined),
            }
        }
        None
    }

    /// Property read on any value (primitives use their prototypes).
    pub fn get_value_prop(&mut self, v: &Value, k: PropKey) -> JsResult<Value> {
        match v {
            Value::Object(o) => self.get(*o, k),
            Value::String(s) => {
                match k {
                    PropKey::Atom(at) if at == a::LENGTH => return Ok(Value::Number(s.len() as f64)),
                    PropKey::Index(i) => {
                        if (i as usize) < s.len() {
                            if s.is_ascii() {
                                return Ok(Value::String(JsStr::new(&s.as_str()[i as usize..i as usize + 1])));
                            }
                            let u = s.code_unit(i as usize).unwrap_or(0);
                            return Ok(Value::String(JsStr::from_utf16(&[u])));
                        }
                        return Ok(Value::Undefined);
                    }
                    _ => {}
                }
                let p = ObjId(self.intr.string_proto);
                self.get_with(p, k, v)
            }
            Value::Undefined | Value::Null | Value::Empty => {
                let ks = self.key_to_string(&k);
                self.throw_type(&format!("Cannot read properties of {} (reading '{}')", if v.is_undefined() || matches!(v, Value::Empty) { "undefined" } else { "null" }, ks))
            }
            _ => {
                let p = self.primitive_proto(v).unwrap();
                self.get_with(p, k, v)
            }
        }
    }

    pub fn get_elem(&mut self, o: &Value, k: &Value) -> JsResult<Value> {
        // fast path: array[int]
        if let (Value::Object(oid), Value::Number(n)) = (o, k) {
            let n = *n;
            if n >= 0.0 && n == (n as u32) as f64 {
                if let ObjKind::Array(v) = &self.obj(*oid).kind {
                    if let Some(x) = v.get(n as usize) {
                        if !matches!(x, Value::Empty) {
                            return Ok(x.clone());
                        }
                    }
                }
            }
        }
        if o.is_nullish() {
            let ks = self.to_string_lossy(k);
            return self.throw_type(&format!("Cannot read properties of {} (reading '{}')", if o.is_undefined() { "undefined" } else { "null" }, ks));
        }
        let key = self.to_property_key(k)?;
        self.get_value_prop(o, key)
    }

    pub fn set_elem(&mut self, o: &Value, k: &Value, v: Value, strict: bool) -> JsResult<()> {
        if let (Value::Object(oid), Value::Number(n)) = (o, k) {
            let n = *n;
            if n >= 0.0 && n == (n as u32) as f64 {
                let i = n as usize;
                if let ObjKind::Array(arr) = &mut self.obj_mut(*oid).kind {
                    if i < arr.len() {
                        arr[i] = v;
                        return Ok(());
                    }
                }
            }
        }
        if o.is_nullish() {
            let ks = self.to_string_lossy(k);
            return self.throw_type(&format!("Cannot set properties of {} (setting '{}')", if o.is_undefined() { "undefined" } else { "null" }, ks));
        }
        let key = self.to_property_key(k)?;
        self.set_value_prop(o, key, v, strict)
    }

    pub fn set_value_prop(&mut self, o: &Value, k: PropKey, v: Value, strict: bool) -> JsResult<()> {
        match o {
            Value::Object(oid) => {
                let oid = *oid;
                // fast path: own writable data property on an ordinary object
                let slots = &self.name_slots;
                let obj = self.objs[oid.0 as usize].as_mut().expect("dangling object");
                if let Some(p) = obj.props.lookup_mut(&k, slots) {
                    if p.writable() {
                        if let PropVal::Data(slot) = p.val {
                            let is_plain = true;
                            if is_plain {
                                *slot = v;
                                return Ok(());
                            }
                        }
                    }
                }
                let ok = self.set(oid, k, v, &Value::Object(oid))?;
                if !ok && strict {
                    let ks = self.key_to_string(&k);
                    return self.throw_type(&format!("Cannot assign to read only property '{}' of object", ks));
                }
                Ok(())
            }
            Value::Undefined | Value::Null | Value::Empty => {
                let ks = self.key_to_string(&k);
                self.throw_type(&format!("Cannot set properties of {} (setting '{}')", if o.is_undefined() { "undefined" } else { "null" }, ks))
            }
            _ => {
                // primitives: setters on the prototype chain still run
                let p = self.primitive_proto(o).unwrap();
                let _ = self.set(p, k, v, o)?;
                Ok(())
            }
        }
    }

    /// [[Set]]. Returns false when the assignment failed (read-only etc).
    pub fn set(&mut self, o: ObjId, k: PropKey, v: Value, receiver: &Value) -> JsResult<bool> {
        let mut cur = o;
        let mut depth = 0;
        loop {
            depth += 1;
            if depth > 10000 {
                return self.throw_range("prototype chain too long");
            }
            // exotic behavior on the *first* object (the receiver when it's the target)
            match &self.obj(cur).kind {
                ObjKind::Array(_) if cur == o && receiver.as_object() == Some(o) => match k {
                    PropKey::Index(i) => {
                        let i = i as usize;
                        if !self.obj(o).extensible {
                            let has = matches!(&self.obj(o).kind, ObjKind::Array(a) if i < a.len());
                            if !has {
                                return Ok(false);
                            }
                        }
                        // check setters on the prototype chain only if the element is a hole
                        let is_hole = matches!(&self.obj(o).kind, ObjKind::Array(a) if i >= a.len() || matches!(a[i], Value::Empty));
                        if !is_hole || !self.proto_chain_has_accessor(o, &k) {
                            if let ObjKind::Array(arr) = &mut self.obj_mut(o).kind {
                                if i < arr.len() {
                                    arr[i] = v;
                                    return Ok(true);
                                }
                                if i > arr.len() + 1_000_000 {
                                    // very sparse: keep as a normal property
                                } else {
                                    arr.resize(i, Value::Empty);
                                    arr.push(v);
                                    return Ok(true);
                                }
                            }
                        }
                    }
                    PropKey::Atom(at) if at == a::LENGTH => {
                        let n = self.to_number(&v)?;
                        if n < 0.0 || n != (n as u32) as f64 {
                            return self.throw_range("Invalid array length");
                        }
                        if let ObjKind::Array(arr) = &mut self.obj_mut(o).kind {
                            arr.resize(n as usize, Value::Empty);
                        }
                        return Ok(true);
                    }
                    _ => {}
                },
                ObjKind::TypedArray { .. } if cur == o => {
                    if let PropKey::Index(i) = k {
                        let n = self.to_number(&v)?;
                        self.typed_set(o, i as usize, n);
                        return Ok(true);
                    }
                }
                ObjKind::Proxy { target, handler } => {
                    let (t, h) = (*target, *handler);
                    return self.proxy_set(t, h, k, v, receiver);
                }
                ObjKind::Host { tag, id } if cur == o => {
                    if let Some(hs) = self.host_set {
                        let (tag, id) = (*tag, *id);
                        let t0 = if self.prof.on && self.native_depth == 0 { self.prof.now() } else { 0 };
                        let r = hs(self, o, tag, id, &k, &v);
                        self.prof_host(t0);
                        if let Some(r) = r {
                            r?;
                            return Ok(true);
                        }
                    }
                }
                ObjKind::String(s) if cur == o => {
                    if let PropKey::Index(i) = k {
                        if (i as usize) < s.len() {
                            return Ok(false);
                        }
                    }
                    if k == PropKey::Atom(a::LENGTH) {
                        return Ok(false);
                    }
                }
                _ => {}
            }
            let obj = self.obj(cur);
            if let Some(p) = obj.props.lookup(&k, &self.name_slots) {
                match p.val {
                    PropVal::Accessor(acc) => {
                        let s = acc.setter();
                        if s == Some(ObjId(self.intr.error_stack_set)) && p.configurable() {
                            self.settle_stack(cur);
                            continue;
                        }
                        return match s {
                            Some(s) => {
                                self.call(&Value::Object(s), receiver.clone(), &[v])?;
                                Ok(true)
                            }
                            None => Ok(false),
                        };
                    }
                    PropVal::Data(_) => {
                        if !p.writable() {
                            return Ok(false);
                        }
                        if cur == o && receiver.as_object() == Some(o) {
                            let slots = &self.name_slots;
                            if let Some(p) = self.objs[o.0 as usize].as_mut().expect("dangling object").props.lookup_mut(&k, slots) {
                                *p.val = PropVal::Data(v);
                            }
                            return Ok(true);
                        }
                        break;
                    }
                }
            }
            match obj.proto {
                Some(p) => cur = p,
                None => break,
            }
        }
        // define on the receiver
        let Value::Object(r) = receiver else { return Ok(false) };
        let mut r = *r;
        // receiver is a proxy (Reflect.set(target, k, v, proxy) in a set trap):
        // [[DefineOwnProperty]] goes through its defineProperty trap or to its target
        let mut hops = 0;
        while let ObjKind::Proxy { target, handler } = &self.obj(r).kind {
            let (t, h) = (*target, *handler);
            hops += 1;
            if hops > 100 {
                return Ok(false);
            }
            let trap = self.get(h, PropKey::Atom(a::DEFINE_PROPERTY))?;
            if trap.is_nullish() {
                r = t;
                continue;
            }
            let existing = self.proxy_get_own_property(t, h, k)?;
            let desc = self.new_object();
            self.define_data(desc, PropKey::Atom(a::VALUE), v, DEFAULT_FLAGS);
            if existing.is_none() {
                for at in [a::WRITABLE, a::ENUMERABLE, a::CONFIGURABLE] {
                    self.define_data(desc, PropKey::Atom(at), Value::Bool(true), DEFAULT_FLAGS);
                }
            }
            let kv = self.key_to_value(&k);
            let res = self.call(&trap, Value::Object(h), &[Value::Object(t), kv, Value::Object(desc)])?;
            return Ok(res.truthy());
        }
        if r != o {
            // receiver differs (super / Reflect.set): own data property update or define
            if let Some(p) = self.obj_mut(r).props.get_mut(&k) {
                if let PropVal::Data(_) = p.val {
                    if !p.writable() {
                        return Ok(false);
                    }
                    *p.val = PropVal::Data(v);
                    return Ok(true);
                }
                return Ok(false);
            }
        }
        if !self.obj(r).extensible {
            return Ok(false);
        }
        self.define_data(r, k, v, DEFAULT_FLAGS);
        Ok(true)
    }

    fn proto_chain_has_accessor(&self, o: ObjId, k: &PropKey) -> bool {
        let mut cur = self.obj(o).proto;
        while let Some(c) = cur {
            if let Some(p) = self.obj(c).props.get(k) {
                return matches!(p.val, PropVal::Accessor(..)) || !p.writable();
            }
            cur = self.obj(c).proto;
        }
        false
    }

    /// Defines an own data property (CreateDataProperty semantics, no checks).
    pub fn define_data(&mut self, o: ObjId, k: PropKey, v: Value, flags: u8) {
        if let ObjKind::Array(arr) = &mut self.obj_mut(o).kind {
            match k {
                PropKey::Index(i) if flags == DEFAULT_FLAGS => {
                    let i = i as usize;
                    if i < arr.len() {
                        arr[i] = v;
                        return;
                    }
                    if i <= arr.len() + 1_000_000 {
                        arr.resize(i, Value::Empty);
                        arr.push(v);
                        return;
                    }
                }
                PropKey::Atom(at) if at == a::LENGTH => {
                    if let Value::Number(n) = v {
                        if n >= 0.0 && n == (n as u32) as f64 {
                            arr.resize(n as usize, Value::Empty);
                        }
                    }
                    return;
                }
                _ => {}
            }
        }
        self.obj_mut(o).props.insert(k, Prop::data(v, flags));
    }

    pub fn define_accessor(&mut self, o: ObjId, k: PropKey, g: Option<ObjId>, s: Option<ObjId>, flags: u8) {
        self.obj_mut(o).props.insert(k, Prop::accessor(g, s, flags));
    }

    pub fn has_own_property(&mut self, o: ObjId, k: PropKey) -> JsResult<bool> {
        Ok(self.get_own_property(o, k)?.is_some())
    }

    /// Own property descriptor (exotic objects included).
    pub fn get_own_property(&mut self, o: ObjId, k: PropKey) -> JsResult<Option<Prop>> {
        match &self.obj(o).kind {
            ObjKind::Array(v) => match k {
                PropKey::Index(i) => {
                    if let Some(x) = v.get(i as usize) {
                        if !matches!(x, Value::Empty) {
                            let flags = if self.obj(o).extensible || true { DEFAULT_FLAGS } else { DEFAULT_FLAGS };
                            return Ok(Some(Prop::data(x.clone(), flags)));
                        }
                    }
                }
                PropKey::Atom(at) if at == a::LENGTH => return Ok(Some(Prop::data(Value::Number(v.len() as f64), WRITABLE))),
                _ => {}
            },
            ObjKind::String(s) => match k {
                PropKey::Index(i) if (i as usize) < s.len() => {
                    let u = s.code_unit(i as usize).unwrap_or(0);
                    return Ok(Some(Prop::data(Value::String(JsStr::from_utf16(&[u])), ENUMERABLE)));
                }
                PropKey::Atom(at) if at == a::LENGTH => return Ok(Some(Prop::data(Value::Number(s.len() as f64), 0))),
                _ => {}
            },
            ObjKind::TypedArray { length, .. } => {
                if let PropKey::Index(i) = k {
                    if (i as usize) < *length as usize {
                        let v = self.typed_get(o, i as usize).unwrap_or(Value::Undefined);
                        return Ok(Some(Prop::data(v, WRITABLE | ENUMERABLE)));
                    }
                    return Ok(None);
                }
            }
            ObjKind::Proxy { target, handler } => {
                let (t, h) = (*target, *handler);
                return self.proxy_get_own_property(t, h, k);
            }
            ObjKind::Host { tag, id } => {
                if let Some(hg) = self.host_get {
                    let (tag, id) = (*tag, *id);
                    if !self.obj(o).props.contains(&k) {
                        if let Some(r) = hg(self, o, tag, id, &k) {
                            let v = r?;
                            if !v.is_undefined() {
                                return Ok(Some(Prop::data(v, DEFAULT_FLAGS)));
                            }
                        }
                    }
                }
            }
            ObjKind::Error(Some(_)) if k == PropKey::Atom(a::STACK) => {
                self.settle_stack(o);
            }
            _ => {}
        }
        Ok(self.obj(o).props.lookup(&k, &self.name_slots).map(|p| p.cloned()))
    }

    pub fn has_property(&mut self, o: ObjId, k: PropKey) -> JsResult<bool> {
        let mut cur = o;
        loop {
            if let ObjKind::Proxy { target, handler } = &self.obj(cur).kind {
                let (t, h) = (*target, *handler);
                let trap = self.get(h, PropKey::Atom(a::HAS))?;
                if !trap.is_nullish() {
                    let kv = self.key_to_value(&k);
                    let r = self.call(&trap, Value::Object(h), &[Value::Object(t), kv])?;
                    return Ok(r.truthy());
                }
                cur = t;
                continue;
            }
            if self.get_own_property(cur, k)?.is_some() {
                return Ok(true);
            }
            match self.obj(cur).proto {
                Some(p) => cur = p,
                None => return Ok(false),
            }
        }
    }

    pub fn delete_prop(&mut self, o: ObjId, k: PropKey) -> JsResult<bool> {
        match &mut self.obj_mut(o).kind {
            ObjKind::Array(v) => match k {
                PropKey::Index(i) => {
                    let i = i as usize;
                    if i < v.len() {
                        if i == v.len() - 1 && false {
                            v.pop();
                        } else {
                            v[i] = Value::Empty;
                        }
                        return Ok(true);
                    }
                }
                PropKey::Atom(at) if at == a::LENGTH => return Ok(false),
                _ => {}
            },
            ObjKind::Proxy { target, handler } => {
                let (t, h) = (*target, *handler);
                let trap = self.get(h, PropKey::Atom(a::DELETE_PROPERTY))?;
                if !trap.is_nullish() {
                    let kv = self.key_to_value(&k);
                    let r = self.call(&trap, Value::Object(h), &[Value::Object(t), kv])?;
                    return Ok(r.truthy());
                }
                return self.delete_prop(t, k);
            }
            _ => {}
        }
        if let Some(p) = self.obj(o).props.get(&k) {
            if !p.configurable() {
                return Ok(false);
            }
            self.obj_mut(o).props.remove(&k);
        }
        Ok(true)
    }

    pub fn delete_value_prop(&mut self, o: &Value, k: PropKey, strict: bool) -> JsResult<bool> {
        match o {
            Value::Object(oid) => {
                let r = self.delete_prop(*oid, k)?;
                if !r && strict {
                    let ks = self.key_to_string(&k);
                    return self.throw_type(&format!("Cannot delete property '{}'", ks));
                }
                Ok(r)
            }
            Value::Undefined | Value::Null => self.throw_type("Cannot convert undefined or null to object"),
            _ => Ok(true),
        }
    }

    /// Own property keys in spec order: indices, strings, symbols. Private symbols skipped.
    pub fn own_keys(&mut self, o: ObjId) -> JsResult<Vec<PropKey>> {
        if let ObjKind::Proxy { target, handler } = &self.obj(o).kind {
            let (t, h) = (*target, *handler);
            let trap = self.get(h, PropKey::Atom(a::OWN_KEYS))?;
            if !trap.is_nullish() {
                let r = self.call(&trap, Value::Object(h), &[Value::Object(t)])?;
                let items = self.array_like_to_vec(&r)?;
                let mut out = Vec::new();
                for it in items {
                    out.push(self.to_property_key(&it)?);
                }
                return Ok(out);
            }
            return self.own_keys(t);
        }
        let mut idx: Vec<u32> = Vec::new();
        let mut strs = Vec::new();
        let mut syms = Vec::new();
        match &self.obj(o).kind {
            ObjKind::Array(v) => {
                for (i, x) in v.iter().enumerate() {
                    if !matches!(x, Value::Empty) {
                        idx.push(i as u32);
                    }
                }
                strs.push(PropKey::Atom(a::LENGTH));
            }
            ObjKind::String(s) => {
                for i in 0..s.len() {
                    idx.push(i as u32);
                }
                strs.push(PropKey::Atom(a::LENGTH));
            }
            ObjKind::TypedArray { length, .. } => {
                for i in 0..*length {
                    idx.push(i);
                }
            }
            ObjKind::Host { tag, id } => {
                if let Some(hk) = self.host_keys {
                    let (tag, id) = (*tag, *id);
                    if let Some(keys) = hk(self, o, tag, id) {
                        for k in keys {
                            match k {
                                PropKey::Index(i) => idx.push(i),
                                PropKey::Atom(_) => strs.push(k),
                                PropKey::Sym(_) => syms.push(k),
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        let mut sorted_needed = !idx.is_empty();
        for k in self.obj(o).props.keys() {
            match k {
                PropKey::Index(i) => {
                    idx.push(i);
                    sorted_needed = true;
                }
                PropKey::Atom(_) => strs.push(k),
                PropKey::Sym(s) => {
                    if !self.symbols[s.0 as usize].private {
                        syms.push(k);
                    }
                }
            }
        }
        if sorted_needed {
            idx.sort_unstable();
            idx.dedup();
        }
        let mut out: Vec<PropKey> = idx.into_iter().map(PropKey::Index).collect();
        out.extend(strs);
        out.extend(syms);
        Ok(out)
    }

    /// Own enumerable string-keyed properties (Object.keys order).
    pub fn own_enum_string_keys(&mut self, o: ObjId) -> JsResult<Vec<PropKey>> {
        let keys = self.own_keys(o)?;
        let mut out = Vec::new();
        let is_proxy = matches!(self.obj(o).kind, ObjKind::Proxy { .. });
        for k in keys {
            if let PropKey::Sym(_) = k {
                continue;
            }
            if is_proxy {
                if let Some(p) = self.get_own_property(o, k)? {
                    if p.enumerable() {
                        out.push(k);
                    }
                }
                continue;
            }
            let en = match &self.obj(o).kind {
                ObjKind::Array(_) | ObjKind::String(_) | ObjKind::TypedArray { .. } if matches!(k, PropKey::Index(_)) => {
                    // elements (for strings, only real indices)
                    self.obj(o).props.get(&k).map(|p| p.enumerable()).unwrap_or(true)
                }
                _ => match self.obj(o).props.get(&k) {
                    Some(p) => p.enumerable(),
                    None => matches!(self.obj(o).kind, ObjKind::Host { .. }),
                },
            };
            if en && !(k == PropKey::Atom(a::LENGTH) && matches!(self.obj(o).kind, ObjKind::Array(_) | ObjKind::String(_))) {
                out.push(k);
            }
        }
        Ok(out)
    }

    pub fn copy_data_props(&mut self, target: ObjId, src: &Value, exclude: &[PropKey]) -> JsResult<()> {
        let o = match src {
            Value::Undefined | Value::Null | Value::Empty => return Ok(()),
            Value::Object(o) => *o,
            Value::String(_) => self.to_object(src)?,
            _ => return Ok(()),
        };
        let keys = self.own_keys(o)?;
        for k in keys {
            if exclude.contains(&k) {
                continue;
            }
            let Some(p) = self.get_own_property(o, k)? else { continue };
            if !p.enumerable() {
                continue;
            }
            let v = self.get(o, k)?;
            self.define_data(target, k, v, DEFAULT_FLAGS);
        }
        Ok(())
    }

    pub fn super_get(&mut self, this: &Value, k: PropKey) -> JsResult<Value> {
        let home = self.frames.last().and_then(|f| f.home);
        let Some(home) = home else { return self.throw_type("'super' keyword unexpected here") };
        let proto = self.obj(home).proto;
        match proto {
            Some(p) => self.get_with(p, k, this),
            None => Ok(Value::Undefined),
        }
    }

    pub fn super_set(&mut self, this: &Value, k: PropKey, v: Value) -> JsResult<()> {
        let home = self.frames.last().and_then(|f| f.home);
        let Some(home) = home else { return self.throw_type("'super' keyword unexpected here") };
        let proto = self.obj(home).proto;
        if let Some(p) = proto {
            self.set(p, k, v, this)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ iteration

    pub fn get_iterator_record(&mut self, v: &Value, is_async: bool) -> JsResult<ObjId> {
        // fast path for plain arrays with the default iterator
        if !is_async {
            if let Value::Object(o) = v {
                if let ObjKind::Array(_) = &self.obj(*o).kind {
                    if self.array_iter_is_default(*o) {
                        let p = ObjId(self.intr.object_proto);
                        return Ok(self.alloc(Obj::new(ObjKind::ArrayFastIter { arr: *o, idx: 0 }, Some(p))));
                    }
                }
            }
        }
        let mut method = Value::Undefined;
        if is_async {
            let m = self.get_value_prop(v, PropKey::Sym(sym::ASYNC_ITERATOR))?;
            if !m.is_nullish() {
                method = m;
            }
        }
        if method.is_undefined() {
            if v.is_nullish() {
                return self.throw_type(&format!("{} is not iterable", self.debug_value(v)));
            }
            method = self.get_value_prop(v, PropKey::Sym(sym::ITERATOR))?;
        }
        if !self.is_callable(&method) {
            let d = self.debug_value(v);
            return self.throw_type(&format!("{} is not iterable", d));
        }
        let it = self.call(&method, v.clone(), &[])?;
        if !it.is_object() {
            return self.throw_type("Result of the Symbol.iterator method is not an object");
        }
        let next = self.get_value_prop(&it, PropKey::Atom(a::NEXT))?;
        let p = ObjId(self.intr.object_proto);
        let Value::Object(iter) = it else { return self.throw_type("Result of the Symbol.iterator method is not an object") };
        Ok(self.alloc(Obj::new(ObjKind::IterRecord { iter, next, done: false }, Some(p))))
    }

    fn array_iter_is_default(&mut self, arr: ObjId) -> bool {
        // own Symbol.iterator not overridden and Array.prototype[Symbol.iterator] untouched
        if self.obj(arr).props.contains(&PropKey::Sym(sym::ITERATOR)) {
            return false;
        }
        if self.obj(arr).proto != Some(ObjId(self.intr.array_proto)) {
            return false;
        }
        let ap = ObjId(self.intr.array_proto);
        match self.obj(ap).props.get(&PropKey::Sym(sym::ITERATOR)) {
            Some(PropRef { val: PropVal::Data(Value::Object(f)), .. }) => f.0 == self.intr.array_values,
            _ => false,
        }
    }

    /// Next value from an iterator record, None when done.
    pub fn iter_step(&mut self, rec: &Value) -> JsResult<Option<Value>> {
        let Value::Object(r) = rec else { return Ok(None) };
        let r = *r;
        match &mut self.obj_mut(r).kind {
            ObjKind::ArrayFastIter { arr, idx } => {
                let (arr, i) = (*arr, *idx as usize);
                let v = match &self.obj(arr).kind {
                    ObjKind::Array(v) => {
                        if i < v.len() {
                            Some(match &v[i] {
                                Value::Empty => Value::Undefined,
                                x => x.clone(),
                            })
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                if let ObjKind::ArrayFastIter { idx, .. } = &mut self.obj_mut(r).kind {
                    *idx += 1;
                }
                if v.is_none() {
                    if let ObjKind::ArrayFastIter { idx, .. } = &mut self.obj_mut(r).kind {
                        *idx = u32::MAX;
                    }
                }
                Ok(v)
            }
            ObjKind::IterRecord { iter, next, done } => {
                if *done {
                    return Ok(None);
                }
                let (it, nx) = (Value::Object(*iter), next.clone());
                let res = match self.call(&nx, it, &[]) {
                    Ok(v) => v,
                    Err(e) => {
                        self.mark_rec_done(r);
                        return Err(e);
                    }
                };
                let Value::Object(ro) = res else {
                    self.mark_rec_done(r);
                    return self.throw_type("Iterator result is not an object");
                };
                let d = self.get(ro, PropKey::Atom(a::DONE))?;
                if d.truthy() {
                    self.mark_rec_done(r);
                    return Ok(None);
                }
                Ok(Some(self.get(ro, PropKey::Atom(a::VALUE))?))
            }
            _ => Ok(None),
        }
    }

    /// Calls next() on an iterator record without inspecting the result (for await).
    pub fn iter_call_next(&mut self, rec: &Value) -> JsResult<Value> {
        let Value::Object(r) = rec else { return self.throw_type("bad iterator") };
        let r = *r;
        match &self.obj(r).kind {
            ObjKind::ArrayFastIter { .. } => {
                let v = self.iter_step(rec)?;
                let done = v.is_none();
                Ok(Value::Object(self.iter_result(v.unwrap_or(Value::Undefined), done)))
            }
            ObjKind::IterRecord { iter, next, .. } => {
                let (it, nx) = (Value::Object(*iter), next.clone());
                self.call(&nx, it, &[])
            }
            _ => Ok(Value::Object(self.iter_result(Value::Undefined, true))),
        }
    }

    fn mark_rec_done(&mut self, r: ObjId) {
        if let ObjKind::IterRecord { done, .. } = &mut self.obj_mut(r).kind {
            *done = true;
        }
    }

    pub fn iter_close(&mut self, rec: &Value) -> JsResult<()> {
        let Value::Object(r) = rec else { return Ok(()) };
        let it = match &self.obj(*r).kind {
            ObjKind::IterRecord { iter, done: false, .. } => Value::Object(*iter),
            _ => return Ok(()),
        };
        self.mark_rec_done(*r);
        let ret = self.get_value_prop(&it, PropKey::Atom(a::RETURN))?;
        if !ret.is_nullish() {
            self.call(&ret, it, &[])?;
        }
        Ok(())
    }

    pub fn yield_star_step(&mut self, rec: &Value, sent: Value) -> JsResult<(bool, Value)> {
        let Value::Object(r) = rec else { return Ok((true, Value::Undefined)) };
        let r = *r;
        match &self.obj(r).kind {
            ObjKind::ArrayFastIter { .. } => match self.iter_step(rec)? {
                Some(v) => Ok((false, v)),
                None => Ok((true, Value::Undefined)),
            },
            ObjKind::IterRecord { iter, next, .. } => {
                let (it, nx) = (Value::Object(*iter), next.clone());
                let res = self.call(&nx, it, &[sent])?;
                let Value::Object(ro) = res else { return self.throw_type("Iterator result is not an object") };
                let d = self.get(ro, PropKey::Atom(a::DONE))?;
                let v = self.get(ro, PropKey::Atom(a::VALUE))?;
                Ok((d.truthy(), v))
            }
            _ => Ok((true, Value::Undefined)),
        }
    }

    /// Collects all values of an iterable (spread / Array.from).
    pub fn iterate_to_vec(&mut self, v: &Value) -> JsResult<Vec<Value>> {
        if let Value::Object(o) = v {
            let is_arr = matches!(self.obj(*o).kind, ObjKind::Array(_));
            if is_arr && self.array_iter_is_default(*o) {
                let arr = match &self.obj(*o).kind {
                    ObjKind::Array(a) => a.clone(),
                    _ => unreachable!(),
                };
                return Ok(arr.into_iter().map(|x| if let Value::Empty = x { Value::Undefined } else { x }).collect());
            }
        }
        if let Value::String(s) = v {
            return Ok(s.as_str().chars().map(|c| Value::string(String::from(c))).collect());
        }
        let rec = Value::Object(self.get_iterator_record(v, false)?);
        let mut out = Vec::new();
        while let Some(x) = self.iter_step(&rec)? {
            out.push(x);
            if out.len() > 50_000_000 {
                return self.throw_range("too many elements");
            }
        }
        Ok(out)
    }

    /// Array-like (length + indices) to a vector.
    pub fn array_like_to_vec(&mut self, v: &Value) -> JsResult<Vec<Value>> {
        let Value::Object(o) = v else { return self.throw_type("CreateListFromArrayLike called on non-object") };
        if let ObjKind::Array(arr) = &self.obj(*o).kind {
            return Ok(arr.iter().map(|x| if let Value::Empty = x { Value::Undefined } else { x.clone() }).collect());
        }
        let len = self.get(*o, PropKey::Atom(a::LENGTH))?;
        let n = self.to_length(&len)?;
        let n = n.min(10_000_000);
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            out.push(self.get(*o, PropKey::Index(i as u32))?);
        }
        Ok(out)
    }

    pub fn for_in_start(&mut self, v: &Value) -> JsResult<ObjId> {
        let mut keys = Vec::new();
        let obj = match v {
            Value::Undefined | Value::Null | Value::Empty => None,
            _ => Some(self.to_object(v)?),
        };
        if let Some(o) = obj {
            let mut seen: Vec<PropKey> = Vec::new();
            let mut cur = Some(o);
            let mut depth = 0;
            while let Some(c) = cur {
                depth += 1;
                if depth > 1000 {
                    break;
                }
                let own = self.own_keys(c)?;
                for k in own {
                    if let PropKey::Sym(_) = k {
                        continue;
                    }
                    if seen.contains(&k) && seen.len() < 5000 {
                        continue;
                    }
                    let p = self.get_own_property(c, k)?;
                    let en = p.as_ref().map(|p| p.enumerable()).unwrap_or(false);
                    if seen.len() < 5000 {
                        seen.push(k);
                    }
                    if en {
                        keys.push(self.key_to_value(&k));
                    }
                }
                cur = self.get_prototype_of(c)?;
            }
        }
        let p = ObjId(self.intr.object_proto);
        Ok(self.alloc(Obj::new(ObjKind::ForIn { keys, idx: 0, obj: obj.unwrap_or(p) }, Some(p))))
    }

    pub fn for_in_next(&mut self, rec: &Value) -> JsResult<Option<Value>> {
        let Value::Object(r) = rec else { return Ok(None) };
        let r = *r;
        loop {
            let (k, obj) = match &mut self.obj_mut(r).kind {
                ObjKind::ForIn { keys, idx, obj } => {
                    if *idx as usize >= keys.len() {
                        return Ok(None);
                    }
                    let k = keys[*idx as usize].clone();
                    *idx += 1;
                    (k, *obj)
                }
                _ => return Ok(None),
            };
            // skip keys deleted during iteration
            let key = self.to_property_key(&k)?;
            if self.has_property(obj, key)? {
                return Ok(Some(k));
            }
        }
    }
}
