//! String.

use alloc::string::String;
use alloc::vec::Vec;

use super::*;
use crate::numconv::trim_js;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let sp = vm.alloc(Obj::new(ObjKind::String(JsStr::new("")), Some(op)));
    vm.intr.string_proto = sp.0;
    let c = ctor(vm, "String", 1, string_ctor, sp);
    method(vm, c, "fromCharCode", 1, from_char_code);
    method(vm, c, "fromCodePoint", 1, from_code_point);
    method(vm, c, "raw", 1, raw);
    let m: &[(&str, u32, NativeFn)] = &[
        ("at", 1, at),
        ("charAt", 1, char_at),
        ("charCodeAt", 1, char_code_at),
        ("codePointAt", 1, code_point_at),
        ("concat", 1, concat),
        ("endsWith", 1, ends_with),
        ("includes", 1, includes),
        ("indexOf", 1, index_of),
        ("lastIndexOf", 1, last_index_of),
        ("localeCompare", 1, locale_compare),
        ("match", 1, match_),
        ("matchAll", 1, match_all),
        ("normalize", 0, normalize),
        ("padEnd", 1, pad_end),
        ("padStart", 1, pad_start),
        ("repeat", 1, repeat),
        ("replace", 2, replace),
        ("replaceAll", 2, replace_all),
        ("search", 1, search),
        ("slice", 2, slice),
        ("split", 2, split),
        ("startsWith", 1, starts_with),
        ("substring", 2, substring),
        ("substr", 2, substr),
        ("toLowerCase", 0, to_lower),
        ("toUpperCase", 0, to_upper),
        ("toLocaleLowerCase", 0, to_lower),
        ("toLocaleUpperCase", 0, to_upper),
        ("toString", 0, value_of),
        ("valueOf", 0, value_of),
        ("trim", 0, trim),
        ("trimStart", 0, trim_start),
        ("trimEnd", 0, trim_end),
        ("trimLeft", 0, trim_start),
        ("trimRight", 0, trim_end),
        ("isWellFormed", 0, is_well_formed),
        ("toWellFormed", 0, value_of),
    ];
    for (n, l, f) in m {
        method(vm, sp, n, *l, *f);
    }
    method_sym(vm, sp, sym::ITERATOR, "[Symbol.iterator]", 0, iterator);
}

fn string_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = if args.is_empty() {
        JsStr::new("")
    } else if let (Value::Symbol(s), true) = (&args[0], info.new_target.is_undefined()) {
        let d = vm.symbols[s.0 as usize].desc.clone();
        JsStr::from_string(alloc::format!("Symbol({})", d.map(|d| String::from(d.as_str())).unwrap_or_default()))
    } else {
        vm.to_js_string(&args[0])?
    };
    if info.new_target.is_undefined() {
        return Ok(Value::String(s));
    }
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.string_proto)?;
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::String(s), Some(proto)))))
}

fn this_str(vm: &mut Vm, info: &CallInfo) -> JsResult<JsStr> {
    match &info.this {
        Value::String(s) => Ok(s.clone()),
        Value::Object(o) => {
            if let ObjKind::String(s) = &vm.obj(*o).kind {
                return Ok(s.clone());
            }
            vm.to_js_string(&info.this)
        }
        Value::Undefined | Value::Null => vm.throw_type("String.prototype method called on null or undefined"),
        v => vm.to_js_string(v),
    }
}

fn from_char_code(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut u = Vec::with_capacity(args.len());
    for a in args {
        let n = vm.to_number(a)?;
        u.push(to_uint32(n) as u16);
    }
    Ok(Value::String(JsStr::from_utf16(&u)))
}

fn from_code_point(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut s = String::new();
    for a in args {
        let n = vm.to_number(a)?;
        if n < 0.0 || n > 1114111.0 || n != libm::trunc(n) {
            return vm.throw_range("Invalid code point");
        }
        s.push(char::from_u32(n as u32).unwrap_or('\u{fffd}'));
    }
    Ok(Value::string(s))
}

fn raw(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let strs = arg(args, 0);
    let r = vm.get_value_prop(&strs, PropKey::Atom(a::RAW))?;
    let parts = vm.array_like_to_vec(&r)?;
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        out.push_str(vm.to_js_string(p)?.as_str());
        if i + 1 < parts.len() {
            if let Some(v) = args.get(i + 1) {
                out.push_str(vm.to_js_string(v)?.as_str());
            }
        }
    }
    Ok(Value::string(out))
}

fn at(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let n = vm.to_int(&arg(args, 0))?;
    let len = s.len() as f64;
    let i = if n < 0.0 { len + n } else { n };
    if i < 0.0 || i >= len {
        return Ok(Value::Undefined);
    }
    Ok(Value::String(s.substring(i as usize, i as usize + 1)))
}

fn char_at(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let n = vm.to_int(&arg(args, 0))?;
    if n < 0.0 || n >= s.len() as f64 {
        return Ok(Value::str(""));
    }
    let i = n as usize;
    if s.is_ascii() {
        return Ok(Value::String(JsStr::new(&s.as_str()[i..i + 1])));
    }
    Ok(Value::String(JsStr::from_utf16(&[s.code_unit(i).unwrap_or(0)])))
}

fn char_code_at(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let n = match arg(args, 0) {
        Value::Number(n) => to_integer(n),
        v => vm.to_int(&v)?,
    };
    if n < 0.0 || n >= s.len() as f64 {
        return Ok(Value::Number(f64::NAN));
    }
    Ok(Value::Number(s.code_unit(n as usize).unwrap_or(0) as f64))
}

fn code_point_at(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let n = vm.to_int(&arg(args, 0))?;
    if n < 0.0 || n >= s.len() as f64 {
        return Ok(Value::Undefined);
    }
    let i = n as usize;
    let hi = s.code_unit(i).unwrap_or(0) as u32;
    if (0xd800..0xdc00).contains(&hi) {
        if let Some(lo) = s.code_unit(i + 1) {
            let lo = lo as u32;
            if (0xdc00..0xe000).contains(&lo) {
                return Ok(Value::Number((0x10000 + ((hi - 0xd800) << 10) + (lo - 0xdc00)) as f64));
            }
        }
    }
    Ok(Value::Number(hi as f64))
}

fn concat(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let mut s = String::from(this_str(vm, info)?.as_str());
    for a in args {
        s.push_str(vm.to_js_string(a)?.as_str());
    }
    Ok(Value::string(s))
}

fn no_regexp(vm: &mut Vm, v: &Value, name: &str) -> JsResult<()> {
    if let Value::Object(o) = v {
        if let ObjKind::RegExp(_) = vm.obj(*o).kind {
            return vm.throw_type(&alloc::format!("First argument to String.prototype.{} must not be a regular expression", name));
        }
    }
    Ok(())
}

/// UTF-16 index of `needle` in `hay` at or after `from`.
pub fn find16(hay: &JsStr, needle: &JsStr, from: usize) -> Option<usize> {
    if hay.is_ascii() && needle.is_ascii() {
        if from > hay.len() {
            return None;
        }
        return hay.as_str()[from..].find(needle.as_str()).map(|i| i + from);
    }
    let h = hay.to_utf16();
    let n = needle.to_utf16();
    if n.is_empty() {
        return if from <= h.len() { Some(from) } else { None };
    }
    if n.len() > h.len() {
        return None;
    }
    (from..=h.len() - n.len()).find(|&i| h[i..i + n.len()] == n[..])
}

pub fn rfind16(hay: &JsStr, needle: &JsStr, from: usize) -> Option<usize> {
    let h = hay.to_utf16();
    let n = needle.to_utf16();
    if n.len() > h.len() {
        return None;
    }
    let start = from.min(h.len() - n.len());
    (0..=start).rev().find(|&i| h[i..i + n.len()] == n[..])
}

fn ends_with(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    no_regexp(vm, &arg(args, 0), "endsWith")?;
    let t = to_str_arg(vm, args, 0)?;
    let end = if arg(args, 1).is_undefined() { s.len() } else { rel_index(vm.to_number(&arg(args, 1))?, s.len()).min(s.len()) };
    if t.len() > end {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(s.substring(end - t.len(), end) == t))
}

fn starts_with(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    no_regexp(vm, &arg(args, 0), "startsWith")?;
    let t = to_str_arg(vm, args, 0)?;
    let p = if arg(args, 1).is_undefined() { 0 } else { vm.to_int(&arg(args, 1))? as usize };
    if s.is_ascii() && t.is_ascii() {
        return Ok(Value::Bool(p <= s.len() && s.as_str()[p..].starts_with(t.as_str())));
    }
    if p + t.len() > s.len() {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(s.substring(p, p + t.len()) == t))
}

fn includes(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    no_regexp(vm, &arg(args, 0), "includes")?;
    let t = to_str_arg(vm, args, 0)?;
    let p = if arg(args, 1).is_undefined() { 0 } else { vm.to_int(&arg(args, 1))? as usize };
    Ok(Value::Bool(find16(&s, &t, p.min(s.len())).is_some()))
}

fn index_of(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let t = to_str_arg(vm, args, 0)?;
    let p = if arg(args, 1).is_undefined() { 0 } else { vm.to_int(&arg(args, 1))? as usize };
    Ok(Value::Number(find16(&s, &t, p.min(s.len())).map(|i| i as f64).unwrap_or(-1.0)))
}

fn last_index_of(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let t = to_str_arg(vm, args, 0)?;
    let n = vm.to_number(&arg(args, 1))?;
    let p = if n.is_nan() { usize::MAX } else { to_integer(n) as usize };
    Ok(Value::Number(rfind16(&s, &t, p).map(|i| i as f64).unwrap_or(-1.0)))
}

fn locale_compare(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let t = to_str_arg(vm, args, 0)?;
    // case-insensitive first, then by code units (close enough to locale order)
    let a = s.as_str().to_lowercase();
    let b = t.as_str().to_lowercase();
    let o = a.cmp(&b).then_with(|| s.cmp(&t));
    Ok(Value::Number(match o {
        core::cmp::Ordering::Less => -1.0,
        core::cmp::Ordering::Equal => 0.0,
        core::cmp::Ordering::Greater => 1.0,
    }))
}

fn normalize(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::String(this_str(vm, info)?))
}

fn pad(vm: &mut Vm, info: &CallInfo, args: &[Value], at_start: bool) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let max = vm.to_length(&arg(args, 0))?;
    if max <= s.len() {
        return Ok(Value::String(s));
    }
    let fill = if arg(args, 1).is_undefined() { JsStr::new(" ") } else { to_str_arg(vm, args, 1)? };
    if fill.is_empty() {
        return Ok(Value::String(s));
    }
    let need = max - s.len();
    if need > 100_000_000 {
        return vm.throw_range("Invalid string length");
    }
    let fu = fill.to_utf16();
    let mut padv: Vec<u16> = Vec::with_capacity(need);
    while padv.len() < need {
        padv.push(fu[padv.len() % fu.len()]);
    }
    let p = JsStr::from_utf16(&padv);
    Ok(Value::String(if at_start { JsStr::concat(&p, &s) } else { JsStr::concat(&s, &p) }))
}

fn pad_start(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    pad(vm, info, args, true)
}
fn pad_end(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    pad(vm, info, args, false)
}

fn repeat(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let n = vm.to_int(&arg(args, 0))?;
    if n < 0.0 || n.is_infinite() {
        return vm.throw_range("Invalid count value");
    }
    if s.as_str().len() as f64 * n > 256.0 * 1024.0 * 1024.0 {
        return vm.throw_range("Invalid string length");
    }
    Ok(Value::string(s.as_str().repeat(n as usize)))
}

fn is_regexp(vm: &Vm, v: &Value) -> Option<ObjId> {
    match v {
        Value::Object(o) if matches!(vm.obj(*o).kind, ObjKind::RegExp(_)) => Some(*o),
        _ => None,
    }
}

/// Expands $-patterns in a replacement string.
pub fn expand_replacement(repl: &str, matched: &str, s: &JsStr, pos: usize, caps: &[Value], groups: &Value, vm: &mut Vm) -> JsResult<String> {
    let mut out = String::new();
    let b: Vec<char> = repl.chars().collect();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '$' && i + 1 < b.len() {
            let n = b[i + 1];
            match n {
                '$' => {
                    out.push('$');
                    i += 2;
                    continue;
                }
                '&' => {
                    out.push_str(matched);
                    i += 2;
                    continue;
                }
                '`' => {
                    out.push_str(s.substring(0, pos).as_str());
                    i += 2;
                    continue;
                }
                '\'' => {
                    let end = pos + JsStr::new(matched).len();
                    out.push_str(s.substring(end, s.len()).as_str());
                    i += 2;
                    continue;
                }
                '0'..='9' => {
                    let d1 = n.to_digit(10).unwrap() as usize;
                    let (idx, w) = if i + 2 < b.len() && b[i + 2].is_ascii_digit() {
                        let d2 = b[i + 2].to_digit(10).unwrap() as usize;
                        let two = d1 * 10 + d2;
                        if two >= 1 && two <= caps.len() {
                            (two, 3)
                        } else {
                            (d1, 2)
                        }
                    } else {
                        (d1, 2)
                    };
                    if idx >= 1 && idx <= caps.len() {
                        let v = &caps[idx - 1];
                        if !v.is_undefined() {
                            out.push_str(vm.to_js_string(v)?.as_str());
                        }
                        i += w;
                        continue;
                    }
                }
                '<' => {
                    if !groups.is_undefined() {
                        if let Some(end) = b[i + 2..].iter().position(|&c| c == '>') {
                            let name: String = b[i + 2..i + 2 + end].iter().collect();
                            let k = vm.key_str(&name);
                            let v = vm.get_value_prop(groups, k)?;
                            if !v.is_undefined() {
                                out.push_str(vm.to_js_string(&v)?.as_str());
                            }
                            i += 3 + end;
                            continue;
                        }
                    }
                }
                _ => {}
            }
        }
        out.push(c);
        i += 1;
    }
    Ok(out)
}

fn replace_impl(vm: &mut Vm, info: &CallInfo, args: &[Value], all: bool) -> JsResult<Value> {
    let pat = arg(args, 0);
    let repl = arg(args, 1);
    if let Some(re) = is_regexp(vm, &pat) {
        let s = this_str(vm, info)?;
        if all {
            let flags = vm.get(re, PropKey::Atom(a::FLAGS))?;
            let fs = vm.to_js_string(&flags)?;
            if !fs.as_str().contains('g') {
                return vm.throw_type("replaceAll must be called with a global RegExp");
            }
        }
        return super::regexp::regexp_replace(vm, re, &s, &repl);
    }
    if let Value::Object(po) = &pat {
        // custom Symbol.replace
        let r = vm.get(*po, PropKey::Sym(sym::REPLACE))?;
        if vm.is_callable(&r) {
            let s = this_str(vm, info)?;
            return vm.call(&r, pat.clone(), &[Value::String(s), repl]);
        }
    }
    let s = this_str(vm, info)?;
    let p = vm.to_js_string(&pat)?;
    let func = vm.is_callable(&repl);
    let rs = if func { JsStr::new("") } else { vm.to_js_string(&repl)? };
    let mut out = String::new();
    let mut last = 0usize;
    let mut from = 0usize;
    loop {
        let Some(i) = find16(&s, &p, from) else { break };
        out.push_str(s.substring(last, i).as_str());
        let r = if func {
            let v = vm.call_back(&repl, Value::Undefined, &[Value::String(p.clone()), Value::Number(i as f64), Value::String(s.clone())], &[])?;
            String::from(vm.to_js_string(&v)?.as_str())
        } else {
            expand_replacement(rs.as_str(), p.as_str(), &s, i, &[], &Value::Undefined, vm)?
        };
        out.push_str(&r);
        last = i + p.len();
        from = if p.is_empty() { i + 1 } else { last };
        if !all || from > s.len() {
            break;
        }
    }
    out.push_str(s.substring(last.min(s.len()), s.len()).as_str());
    Ok(Value::string(out))
}

fn replace(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    replace_impl(vm, info, args, false)
}

fn replace_all(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    replace_impl(vm, info, args, true)
}

fn to_regexp(vm: &mut Vm, v: &Value, flags: &str) -> JsResult<ObjId> {
    if let Some(r) = is_regexp(vm, v) {
        return Ok(r);
    }
    let src = if v.is_undefined() { String::from("(?:)") } else { String::from(vm.to_js_string(v)?.as_str()) };
    match vm.new_regexp(&src, flags)? {
        Value::Object(o) => Ok(o),
        _ => vm.throw_type("bad regexp"),
    }
}

fn match_(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let re = to_regexp(vm, &arg(args, 0), "")?;
    super::regexp::regexp_match(vm, re, &s)
}

fn match_all(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let pat = arg(args, 0);
    let re = if let Some(r) = is_regexp(vm, &pat) {
        let flags = vm.get(r, PropKey::Atom(a::FLAGS))?;
        let fs = vm.to_js_string(&flags)?;
        if !fs.as_str().contains('g') {
            return vm.throw_type("matchAll must be called with a global RegExp");
        }
        // clone so lastIndex of the original is untouched
        let src = vm.get(r, PropKey::Atom(a::SOURCE))?;
        let src = vm.to_js_string(&src)?;
        let li = vm.get(r, PropKey::Atom(a::LAST_INDEX))?;
        let n = vm.new_regexp(src.as_str(), fs.as_str())?.as_object().unwrap();
        vm.set(n, PropKey::Atom(a::LAST_INDEX), li, &Value::Object(n))?;
        n
    } else {
        to_regexp(vm, &pat, "g")?
    };
    let p = ObjId(vm.intr.regexp_string_iter_proto);
    let unicode = matches!(&vm.obj(re).kind, ObjKind::RegExp(r) if r.flags.unicode);
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::RegExpStringIter { re, s, global: true, unicode, done: false }, Some(p)))))
}

fn search(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let re = to_regexp(vm, &arg(args, 0), "")?;
    super::regexp::regexp_search(vm, re, &s)
}

fn slice(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let len = s.len();
    let st = rel_index(vm.to_number(&arg(args, 0))?, len);
    let e = if arg(args, 1).is_undefined() { len } else { rel_index(vm.to_number(&arg(args, 1))?, len) };
    Ok(Value::String(s.substring(st, e)))
}

fn clamp(n: f64, len: usize) -> usize {
    if n.is_nan() || n < 0.0 {
        0
    } else if n > len as f64 {
        len
    } else {
        n as usize
    }
}

fn substring(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let len = s.len();
    let a = clamp(vm.to_int(&arg(args, 0))?, len);
    let b = if arg(args, 1).is_undefined() { len } else { clamp(vm.to_int(&arg(args, 1))?, len) };
    let (x, y) = if a < b { (a, b) } else { (b, a) };
    Ok(Value::String(s.substring(x, y)))
}

fn substr(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let len = s.len();
    let st = rel_index(vm.to_number(&arg(args, 0))?, len);
    let n = if arg(args, 1).is_undefined() { len } else { clamp(vm.to_int(&arg(args, 1))?, len) };
    Ok(Value::String(s.substring(st, (st + n).min(len))))
}

fn split(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let sep = arg(args, 0);
    let lim = arg(args, 1);
    let limit = if lim.is_undefined() { u32::MAX as usize } else { to_uint32(vm.to_number(&lim)?) as usize };
    if let Some(re) = is_regexp(vm, &sep) {
        let s = this_str(vm, info)?;
        return super::regexp::regexp_split(vm, re, &s, limit);
    }
    let s = this_str(vm, info)?;
    if limit == 0 {
        return Ok(Value::Object(vm.new_array(Vec::new())));
    }
    if sep.is_undefined() {
        return Ok(Value::Object(vm.new_array(alloc::vec![Value::String(s)])));
    }
    let p = vm.to_js_string(&sep)?;
    let mut out = Vec::new();
    if p.is_empty() {
        if s.is_ascii() {
            for i in 0..s.len().min(limit) {
                out.push(Value::String(JsStr::new(&s.as_str()[i..i + 1])));
            }
        } else {
            let u = s.to_utf16();
            for &c in u.iter().take(limit) {
                out.push(Value::String(JsStr::from_utf16(&[c])));
            }
        }
        return Ok(Value::Object(vm.new_array(out)));
    }
    if s.is_ascii() && p.is_ascii() {
        for part in s.as_str().split(p.as_str()) {
            if out.len() >= limit {
                break;
            }
            out.push(Value::String(JsStr::new(part)));
        }
        return Ok(Value::Object(vm.new_array(out)));
    }
    let mut last = 0;
    while let Some(i) = find16(&s, &p, last) {
        if out.len() >= limit {
            break;
        }
        out.push(Value::String(s.substring(last, i)));
        last = i + p.len();
    }
    if out.len() < limit {
        out.push(Value::String(s.substring(last, s.len())));
    }
    Ok(Value::Object(vm.new_array(out)))
}

fn to_lower(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    if s.is_ascii() {
        return Ok(Value::string(s.as_str().to_ascii_lowercase()));
    }
    Ok(Value::string(s.as_str().to_lowercase()))
}

fn to_upper(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    if s.is_ascii() {
        return Ok(Value::string(s.as_str().to_ascii_uppercase()));
    }
    Ok(Value::string(s.as_str().to_uppercase()))
}

fn value_of(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    match &info.this {
        Value::String(s) => Ok(Value::String(s.clone())),
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::String(s) => Ok(Value::String(s.clone())),
            _ => vm.throw_type("String.prototype.valueOf requires that 'this' be a String"),
        },
        _ => vm.throw_type("String.prototype.valueOf requires that 'this' be a String"),
    }
}

fn trim(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    Ok(Value::str(trim_js(s.as_str())))
}

fn is_js_ws(c: char) -> bool {
    trim_js(c.encode_utf8(&mut [0; 4])).is_empty()
}

fn trim_start(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    Ok(Value::str(s.as_str().trim_start_matches(is_js_ws)))
}

fn trim_end(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    Ok(Value::str(s.as_str().trim_end_matches(is_js_ws)))
}

fn is_well_formed(_vm: &mut Vm, _info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(true))
}

fn iterator(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let s = this_str(vm, info)?;
    let p = ObjId(vm.intr.string_iter_proto);
    Ok(Value::Object(vm.alloc(Obj::new(ObjKind::StringIter { s, idx: 0 }, Some(p)))))
}
