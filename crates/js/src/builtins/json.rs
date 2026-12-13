//! JSON.

use alloc::string::String;
use alloc::vec::Vec;

use super::*;
use crate::numconv::num_to_str;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let j = vm.new_object();
    let g = vm.global;
    let k = vm.key_str("JSON");
    vm.obj_mut(g).props.insert(k, Prop::data(Value::Object(j), HIDDEN));
    method(vm, j, "parse", 2, parse);
    method(vm, j, "stringify", 3, stringify);
    vm.obj_mut(j).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("JSON"), CONFIGURABLE));
}

struct P<'a> {
    b: &'a [u8],
    s: &'a str,
    i: usize,
}

impl<'a> P<'a> {
    fn ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn value(&mut self, vm: &mut Vm, depth: u32) -> Result<Value, String> {
        if depth > 5000 {
            return Err(String::from("JSON nested too deeply"));
        }
        self.ws();
        let Some(&c) = self.b.get(self.i) else { return Err(String::from("Unexpected end of JSON input")) };
        match c {
            b'{' => {
                self.i += 1;
                let o = vm.new_object();
                self.ws();
                if self.b.get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return Ok(Value::Object(o));
                }
                loop {
                    self.ws();
                    if self.b.get(self.i) != Some(&b'"') {
                        return Err(self.err("Expected property name"));
                    }
                    let k = self.string()?;
                    self.ws();
                    if self.b.get(self.i) != Some(&b':') {
                        return Err(self.err("Expected ':'"));
                    }
                    self.i += 1;
                    let v = self.value(vm, depth + 1)?;
                    let key = vm.key_str(&k);
                    vm.define_data(o, key, v, DEFAULT_FLAGS);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return Ok(Value::Object(o));
                        }
                        _ => return Err(self.err("Expected ',' or '}'")),
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                self.ws();
                if self.b.get(self.i) == Some(&b']') {
                    self.i += 1;
                    return Ok(Value::Object(vm.new_array(items)));
                }
                loop {
                    items.push(self.value(vm, depth + 1)?);
                    self.ws();
                    match self.b.get(self.i) {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return Ok(Value::Object(vm.new_array(items)));
                        }
                        _ => return Err(self.err("Expected ',' or ']'")),
                    }
                }
            }
            b'"' => Ok(Value::string(self.string()?)),
            b't' if self.s[self.i..].starts_with("true") => {
                self.i += 4;
                Ok(Value::Bool(true))
            }
            b'f' if self.s[self.i..].starts_with("false") => {
                self.i += 5;
                Ok(Value::Bool(false))
            }
            b'n' if self.s[self.i..].starts_with("null") => {
                self.i += 4;
                Ok(Value::Null)
            }
            b'-' | b'0'..=b'9' => {
                let st = self.i;
                if self.b[self.i] == b'-' {
                    self.i += 1;
                }
                let ds = self.i;
                while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                    self.i += 1;
                }
                if self.i == ds {
                    return Err(self.err("No number after minus sign"));
                }
                if self.i < self.b.len() && self.b[self.i] == b'.' {
                    self.i += 1;
                    let fs = self.i;
                    while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                        self.i += 1;
                    }
                    if self.i == fs {
                        return Err(self.err("Unterminated fractional number"));
                    }
                }
                if self.i < self.b.len() && (self.b[self.i] == b'e' || self.b[self.i] == b'E') {
                    self.i += 1;
                    if self.i < self.b.len() && (self.b[self.i] == b'+' || self.b[self.i] == b'-') {
                        self.i += 1;
                    }
                    while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                        self.i += 1;
                    }
                }
                let n: f64 = self.s[st..self.i].parse().map_err(|_| self.err("Bad number"))?;
                Ok(Value::Number(n))
            }
            _ => Err(self.err("Unexpected token")),
        }
    }

    fn err(&self, m: &str) -> String {
        let ch = self.s[self.i.min(self.s.len())..].chars().next().map(|c| alloc::format!(" '{}'", c)).unwrap_or_default();
        alloc::format!("{}{} in JSON at position {}", m, ch, self.i)
    }

    fn string(&mut self) -> Result<String, String> {
        self.i += 1;
        let mut out = String::new();
        let mut hi: Option<u32> = None;
        loop {
            let st = self.i;
            while self.i < self.b.len() && self.b[self.i] != b'"' && self.b[self.i] != b'\\' && self.b[self.i] >= 0x20 {
                self.i += 1;
            }
            if self.i > st {
                if hi.take().is_some() {
                    out.push('\u{fffd}');
                }
                out.push_str(&self.s[st..self.i]);
            }
            let Some(&c) = self.b.get(self.i) else { return Err(String::from("Unterminated string in JSON")) };
            if c == b'"' {
                self.i += 1;
                if hi.is_some() {
                    out.push('\u{fffd}');
                }
                return Ok(out);
            }
            if c < 0x20 {
                return Err(self.err("Bad control character in string literal"));
            }
            self.i += 1;
            let Some(&e) = self.b.get(self.i) else { return Err(String::from("Unterminated string in JSON")) };
            self.i += 1;
            let ch = match e {
                b'"' => '"' as u32,
                b'\\' => '\\' as u32,
                b'/' => '/' as u32,
                b'b' => 8,
                b'f' => 12,
                b'n' => 10,
                b'r' => 13,
                b't' => 9,
                b'u' => {
                    if self.i + 4 > self.b.len() {
                        return Err(self.err("Bad Unicode escape"));
                    }
                    let h = u32::from_str_radix(&self.s[self.i..self.i + 4], 16).map_err(|_| self.err("Bad Unicode escape"))?;
                    self.i += 4;
                    h
                }
                _ => return Err(self.err("Bad escaped character")),
            };
            if (0xd800..0xdc00).contains(&ch) {
                if hi.take().is_some() {
                    out.push('\u{fffd}');
                }
                hi = Some(ch);
                continue;
            }
            if (0xdc00..0xe000).contains(&ch) {
                if let Some(h) = hi.take() {
                    out.push(char::from_u32(0x10000 + ((h - 0xd800) << 10) + (ch - 0xdc00)).unwrap_or('\u{fffd}'));
                } else {
                    out.push('\u{fffd}');
                }
                continue;
            }
            if hi.take().is_some() {
                out.push('\u{fffd}');
            }
            out.push(char::from_u32(ch).unwrap_or('\u{fffd}'));
        }
    }
}

pub fn parse_json(vm: &mut Vm, s: &str) -> JsResult<Value> {
    let mut p = P { b: s.as_bytes(), s, i: 0 };
    let v = match p.value(vm, 0) {
        Ok(v) => v,
        Err(e) => return Err(vm.syntax_error(&e)),
    };
    p.ws();
    if p.i < p.b.len() {
        let e = p.err("Unexpected non-whitespace character after JSON");
        return Err(vm.syntax_error(&e));
    }
    Ok(v)
}

fn parse(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = to_str_arg(vm, args, 0)?;
    let v = parse_json(vm, s.as_str())?;
    let reviver = arg(args, 1);
    if vm.is_callable(&reviver) {
        let root = vm.new_object();
        vm.define_data(root, PropKey::Atom(a::EMPTY), v, DEFAULT_FLAGS);
        return revive(vm, root, PropKey::Atom(a::EMPTY), &reviver);
    }
    Ok(v)
}

fn revive(vm: &mut Vm, holder: ObjId, key: PropKey, reviver: &Value) -> JsResult<Value> {
    let v = vm.get(holder, key)?;
    if let Value::Object(o) = v {
        let keys = vm.own_enum_string_keys(o)?;
        for k in keys {
            let nv = revive(vm, o, k, reviver)?;
            if nv.is_undefined() {
                vm.delete_prop(o, k)?;
            } else {
                vm.define_data(o, k, nv, DEFAULT_FLAGS);
            }
        }
    }
    let kv = vm.key_to_value(&key);
    let v = vm.get(holder, key)?;
    vm.call(reviver, Value::Object(holder), &[kv, v])
}

pub fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&alloc::format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

struct S {
    replacer: Value,
    allow: Option<Vec<PropKey>>,
    gap: String,
    stack: Vec<ObjId>,
}

fn ser(vm: &mut Vm, st: &mut S, holder: ObjId, key: PropKey, indent: &str, out: &mut String) -> JsResult<bool> {
    let mut v = vm.get(holder, key)?;
    if matches!(v, Value::Object(_) | Value::BigInt(_)) {
        let tj = vm.get_value_prop(&v, PropKey::Atom(a::TO_JSON))?;
        if vm.is_callable(&tj) {
            let kv = vm.key_to_value(&key);
            v = vm.call(&tj, v.clone(), &[kv])?;
        }
    }
    if vm.is_callable(&st.replacer) {
        let kv = vm.key_to_value(&key);
        v = vm.call(&st.replacer.clone(), Value::Object(holder), &[kv, v])?;
    }
    // unwrap primitive wrappers
    if let Value::Object(o) = &v {
        match &vm.obj(*o).kind {
            ObjKind::Number(_) => v = Value::Number(vm.to_number(&v)?),
            ObjKind::String(_) => v = Value::String(vm.to_js_string(&v)?),
            ObjKind::Boolean(b) => v = Value::Bool(*b),
            ObjKind::BigInt(b) => v = Value::BigInt(b.clone()),
            _ => {}
        }
    }
    if let Value::BigInt(_) = v {
        return vm.throw_type("Do not know how to serialize a BigInt");
    }
    match &v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => {
            if n.is_finite() {
                out.push_str(&num_to_str(*n));
            } else {
                out.push_str("null");
            }
        }
        Value::String(s) => quote(s.as_str(), out),
        Value::Object(o) if !vm.obj(*o).is_callable() => {
            let o = *o;
            if st.stack.contains(&o) {
                return vm.throw_type("Converting circular structure to JSON");
            }
            if st.stack.len() > 2000 {
                return vm.throw_range("Maximum call stack size exceeded");
            }
            st.stack.push(o);
            let inner = alloc::format!("{}{}", indent, st.gap);
            if super::array::is_array_value(vm, &v) {
                let l = vm.get(o, PropKey::Atom(a::LENGTH))?;
                let n = vm.to_length(&l)?;
                out.push('[');
                for i in 0..n {
                    if i > 0 {
                        out.push(',');
                    }
                    if !st.gap.is_empty() {
                        out.push('\n');
                        out.push_str(&inner);
                    }
                    if !ser(vm, st, o, PropKey::Index(i as u32), &inner, out)? {
                        out.push_str("null");
                    }
                }
                if n > 0 && !st.gap.is_empty() {
                    out.push('\n');
                    out.push_str(indent);
                }
                out.push(']');
            } else {
                let keys = match &st.allow {
                    Some(a) => a.clone(),
                    None => vm.own_enum_string_keys(o)?,
                };
                out.push('{');
                let mut first = true;
                for k in keys {
                    let mark = out.len();
                    if !first {
                        out.push(',');
                    }
                    if !st.gap.is_empty() {
                        out.push('\n');
                        out.push_str(&inner);
                    }
                    let ks = vm.key_to_string(&k);
                    quote(&ks, out);
                    out.push(':');
                    if !st.gap.is_empty() {
                        out.push(' ');
                    }
                    if ser(vm, st, o, k, &inner, out)? {
                        first = false;
                    } else {
                        out.truncate(mark);
                    }
                }
                if !first && !st.gap.is_empty() {
                    out.push('\n');
                    out.push_str(indent);
                }
                out.push('}');
            }
            st.stack.pop();
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub fn stringify_value(vm: &mut Vm, v: Value, replacer: Value, space: Value) -> JsResult<Value> {
    let mut allow = None;
    if super::array::is_array_value(vm, &replacer) {
        let items = vm.array_like_to_vec(&replacer)?;
        let mut keys = Vec::new();
        for it in items {
            match it {
                Value::String(_) | Value::Number(_) => {
                    let k = vm.to_property_key(&it)?;
                    if !keys.contains(&k) {
                        keys.push(k);
                    }
                }
                _ => {}
            }
        }
        allow = Some(keys);
    }
    let gap = match &space {
        Value::Number(n) => {
            let n = if *n > 10.0 { 10.0 } else { *n };
            if n >= 1.0 {
                " ".repeat(n as usize)
            } else {
                String::new()
            }
        }
        Value::String(s) => s.as_str().chars().take(10).collect(),
        _ => String::new(),
    };
    let mut st = S { replacer, allow, gap, stack: Vec::new() };
    let root = vm.new_object();
    vm.define_data(root, PropKey::Atom(a::EMPTY), v, DEFAULT_FLAGS);
    let mut out = String::new();
    if ser(vm, &mut st, root, PropKey::Atom(a::EMPTY), "", &mut out)? {
        Ok(Value::string(out))
    } else {
        Ok(Value::Undefined)
    }
}

fn stringify(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    stringify_value(vm, arg(args, 0), arg(args, 1), arg(args, 2))
}
