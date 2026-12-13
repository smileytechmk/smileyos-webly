//! element.style, classList, dataset, getComputedStyle.

use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;

use smiley_js::object::{CallInfo, Obj, ObjKind, Prop, PropKey};
use smiley_js::value::{ObjId, Value};
use smiley_js::vm::{JsResult, Vm};

use super::node::{remove_attr, set_attr};
use super::*;
use crate::css::style::{ComputedStyle, Display, Position};
use crate::css::values::{Color, Len};

/// Cached sub-object (style / classList / dataset) of a node wrapper.
pub fn sub_object(vm: &mut Vm, n: NodeId, tag: u32) -> Value {
    let w = wrap(vm, n);
    let Value::Object(wo) = w else { return Value::Null };
    let key = vm.key_str(match tag {
        T_STYLE => "@style",
        T_CLASSLIST => "@classList",
        _ => "@dataset",
    });
    if let Some(Prop { val: smiley_js::object::PropVal::Data(v @ Value::Object(_)), .. }) = vm.obj(wo).props.get(&key).map(|p| p.cloned()) {
        return v;
    }
    let p = {
        let pr = &host(vm).protos;
        match tag {
            T_STYLE => pr.style_decl,
            T_CLASSLIST => pr.token_list,
            _ => pr.dom_string_map,
        }
    };
    let o = vm.alloc(Obj::new(ObjKind::Host { tag, id: n }, Some(ObjId(p))));
    vm.obj_mut(wo).props.insert(key, Prop::data(Value::Object(o), 0));
    Value::Object(o)
}

pub fn computed_object(vm: &mut Vm, n: NodeId) -> Value {
    let p = host(vm).protos.style_decl;
    Value::Object(vm.alloc(Obj::new(ObjKind::Host { tag: T_COMPUTED, id: n }, Some(ObjId(p)))))
}

// ---------------------------------------------------------------- names

/// backgroundColor -> background-color, cssFloat -> float, webkitX -> -webkit-x
pub fn css_name(js: &str) -> String {
    if js == "cssFloat" {
        return String::from("float");
    }
    if js.starts_with("--") || js.contains('-') {
        return String::from(js);
    }
    let mut out = String::new();
    for (i, c) in js.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i == 0 {
                out.push('-');
            } else {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    if out.starts_with("webkit-") || out.starts_with("moz-") || out.starts_with("ms-") {
        out.insert(0, '-');
    }
    out
}

fn js_name(css: &str) -> String {
    let mut out = String::new();
    let mut up = false;
    for c in css.trim_start_matches('-').chars() {
        if c == '-' {
            up = true;
        } else if up {
            out.push(c.to_ascii_uppercase());
            up = false;
        } else {
            out.push(c);
        }
    }
    out
}

/// Parsed inline style: (name, value, important)
fn decls(h: &DomHost, n: NodeId) -> Vec<(String, String, bool)> {
    let s = h.doc.attr(n, "style").unwrap_or("");
    if s.trim().is_empty() {
        return Vec::new();
    }
    crate::css::parse_inline_style(s).into_iter().map(|d| (d.name, crate::css::tokenizer::serialize(&d.value), d.important)).collect()
}

fn write_decls(vm: &mut Vm, n: NodeId, d: &[(String, String, bool)]) {
    let mut s = String::new();
    for (k, v, imp) in d {
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(k);
        s.push_str(": ");
        s.push_str(v.trim());
        if *imp {
            s.push_str(" !important");
        }
        s.push(';');
    }
    if s.is_empty() {
        remove_attr(vm, n, "style");
    } else {
        set_attr(vm, n, "style", &s);
    }
}

fn set_prop(vm: &mut Vm, n: NodeId, name: &str, value: &str, important: bool) {
    let mut d = decls(host(vm), n);
    let v = value.trim();
    // number without unit for lengths is ignored by browsers; keep as-is
    if v.is_empty() {
        d.retain(|x| x.0 != name);
    } else if let Some(x) = d.iter_mut().find(|x| x.0 == name) {
        x.1 = String::from(v);
        x.2 = important;
    } else {
        d.push((String::from(name), String::from(v), important));
    }
    write_decls(vm, n, &d);
}

// ---------------------------------------------------------------- host hooks

pub fn host_get(vm: &mut Vm, _o: ObjId, tag: u32, id: u32, k: &PropKey) -> Option<JsResult<Value>> {
    if tag == T_NODE || tag == T_CLASSLIST {
        return None;
    }
    let PropKey::Atom(a) = k else {
        if let (PropKey::Index(i), T_STYLE) = (k, tag) {
            let d = decls(host(vm), id);
            return Some(Ok(d.get(*i as usize).map(|x| Value::string(x.0.clone())).unwrap_or(Value::Undefined)));
        }
        return None;
    };
    let name = String::from(vm.atoms.get(*a).as_str());
    match tag {
        T_STYLE => {
            // methods / prototype members win
            if matches!(name.as_str(), "setProperty" | "getPropertyValue" | "removeProperty" | "getPropertyPriority" | "item" | "constructor" | "toString" | "hasOwnProperty" | "valueOf" | "__proto__") {
                return None;
            }
            let h = host(vm);
            let d = decls(h, id);
            if name == "cssText" {
                return Some(Ok(Value::string(String::from(h.doc.attr(id, "style").unwrap_or("")))));
            }
            if name == "length" {
                return Some(Ok(Value::Number(d.len() as f64)));
            }
            let css = css_name(&name);
            Some(Ok(Value::string(d.iter().find(|x| x.0 == css).map(|x| x.1.clone()).unwrap_or_default())))
        }
        T_DATASET => {
            if name == "constructor" || name == "toString" || name == "__proto__" || name == "hasOwnProperty" || name == "valueOf" {
                return None;
            }
            let attr = data_attr(&name);
            let h = host(vm);
            Some(Ok(match h.doc.attr(id, &attr) {
                Some(v) => Value::string(String::from(v)),
                None => Value::Undefined,
            }))
        }
        T_COMPUTED => {
            if matches!(name.as_str(), "getPropertyValue" | "setProperty" | "removeProperty" | "item" | "getPropertyPriority" | "constructor" | "toString" | "__proto__") {
                return None;
            }
            let css = css_name(&name);
            Some(Ok(Value::string(computed_value(vm, id, &css))))
        }
        _ => None,
    }
}

pub fn host_set(vm: &mut Vm, _o: ObjId, tag: u32, id: u32, k: &PropKey, v: &Value) -> Option<JsResult<()>> {
    if tag == T_NODE || tag == T_CLASSLIST || tag == T_COMPUTED {
        return None;
    }
    let PropKey::Atom(a) = k else { return None };
    let name = String::from(vm.atoms.get(*a).as_str());
    let val = match v {
        Value::Null | Value::Undefined => String::new(),
        Value::Number(x) => smiley_js::numconv::num_to_str(*x),
        other => match vm.to_rust_string(other) {
            Ok(s) => s,
            Err(e) => return Some(Err(e)),
        },
    };
    match tag {
        T_STYLE => {
            if name == "cssText" {
                if val.is_empty() {
                    remove_attr(vm, id, "style");
                } else {
                    set_attr(vm, id, "style", &val);
                }
                return Some(Ok(()));
            }
            let (v2, imp) = match val.strip_suffix("!important") {
                Some(x) => (String::from(x.trim()), true),
                None => (val, false),
            };
            set_prop(vm, id, &css_name(&name), &v2, imp);
            Some(Ok(()))
        }
        T_DATASET => {
            if matches!(v, Value::Undefined) {
                remove_attr(vm, id, &data_attr(&name));
            } else {
                set_attr(vm, id, &data_attr(&name), &val);
            }
            Some(Ok(()))
        }
        _ => None,
    }
}

pub fn host_keys(vm: &mut Vm, _o: ObjId, tag: u32, id: u32) -> Option<Vec<PropKey>> {
    match tag {
        T_DATASET => {
            let names: Vec<String> = host(vm).doc.element(id).map(|e| e.attrs.iter().filter_map(|(k, _)| k.strip_prefix("data-").map(js_name)).collect()).unwrap_or_default();
            Some(names.iter().map(|n| vm.key_str(n)).collect())
        }
        T_STYLE => {
            let d = decls(host(vm), id);
            Some((0..d.len()).map(|i| PropKey::Index(i as u32)).collect())
        }
        _ => None,
    }
}

/// fooBar -> data-foo-bar
fn data_attr(js: &str) -> String {
    let mut s = String::from("data-");
    for c in js.chars() {
        if c.is_ascii_uppercase() {
            s.push('-');
            s.push(c.to_ascii_lowercase());
        } else {
            s.push(c);
        }
    }
    s
}

pub fn style_method(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(o) = info.this else { return vm.throw_type("Illegal invocation") };
    let (tag, id) = match vm.obj(o).kind {
        ObjKind::Host { tag, id } => (tag, id),
        _ => return vm.throw_type("Illegal invocation"),
    };
    let name = vm.to_rust_string(&arg(args, 0))?;
    match info.data {
        0 => {
            if tag == T_STYLE {
                let v = if arg(args, 1).is_nullish() { String::new() } else { vm.to_rust_string(&arg(args, 1))? };
                let imp = arg(args, 2).is_object() || vm.to_rust_string(&arg(args, 2)).map(|s| s == "important").unwrap_or(false);
                set_prop(vm, id, &name, &v, imp);
            }
            Ok(Value::Undefined)
        }
        1 => {
            if tag == T_COMPUTED {
                return Ok(Value::string(computed_value(vm, id, &name)));
            }
            let d = decls(host(vm), id);
            Ok(Value::string(d.iter().find(|x| x.0 == name).map(|x| x.1.clone()).unwrap_or_default()))
        }
        2 => {
            if tag == T_STYLE {
                let mut d = decls(host(vm), id);
                let old = d.iter().find(|x| x.0 == name).map(|x| x.1.clone()).unwrap_or_default();
                d.retain(|x| x.0 != name);
                write_decls(vm, id, &d);
                return Ok(Value::string(old));
            }
            Ok(Value::str(""))
        }
        3 => {
            let d = decls(host(vm), id);
            Ok(Value::str(if d.iter().any(|x| x.0 == name && x.2) { "important" } else { "" }))
        }
        _ => {
            let i = vm.to_number(&arg(args, 0))?;
            let d = decls(host(vm), id);
            Ok(Value::string(d.get(i as usize).map(|x| x.0.clone()).unwrap_or_default()))
        }
    }
}

// ---------------------------------------------------------------- classList

fn classes(h: &DomHost, n: NodeId) -> Vec<String> {
    h.doc.attr(n, "class").unwrap_or("").split_ascii_whitespace().map(String::from).collect()
}

fn write_classes(vm: &mut Vm, n: NodeId, c: &[String]) {
    set_attr(vm, n, "class", &c.join(" "));
}

fn list_node(vm: &mut Vm, this: &Value) -> JsResult<NodeId> {
    if let Value::Object(o) = this {
        if let ObjKind::Host { tag: T_CLASSLIST, id } = vm.obj(*o).kind {
            return Ok(id);
        }
    }
    vm.throw_type("Illegal invocation")
}

pub fn classlist_method(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = list_node(vm, &info.this)?;
    let mut c = classes(host(vm), n);
    match info.data {
        0 => {
            let mut changed = false;
            for a in args {
                let s = vm.to_rust_string(a)?;
                if s.is_empty() || s.contains(' ') {
                    let p = vm.intr.syntax_error_proto;
                    return Err(vm.make_error(p, "The token provided must not be empty or contain whitespace."));
                }
                if !c.contains(&s) {
                    c.push(s);
                    changed = true;
                }
            }
            if changed {
                write_classes(vm, n, &c);
            }
            Ok(Value::Undefined)
        }
        1 => {
            let before = c.len();
            for a in args {
                let s = vm.to_rust_string(a)?;
                c.retain(|x| *x != s);
            }
            if c.len() != before {
                write_classes(vm, n, &c);
            }
            Ok(Value::Undefined)
        }
        2 => {
            let s = vm.to_rust_string(&arg(args, 0))?;
            let has = c.contains(&s);
            let want = if args.len() > 1 && !arg(args, 1).is_undefined() { arg(args, 1).truthy() } else { !has };
            if want && !has {
                c.push(s);
                write_classes(vm, n, &c);
            } else if !want && has {
                c.retain(|x| *x != s);
                write_classes(vm, n, &c);
            }
            Ok(Value::Bool(want))
        }
        3 => {
            let s = vm.to_rust_string(&arg(args, 0))?;
            Ok(Value::Bool(c.contains(&s)))
        }
        4 => {
            let a = vm.to_rust_string(&arg(args, 0))?;
            let b = vm.to_rust_string(&arg(args, 1))?;
            match c.iter().position(|x| *x == a) {
                Some(i) => {
                    c[i] = b;
                    c.dedup();
                    write_classes(vm, n, &c);
                    Ok(Value::Bool(true))
                }
                None => Ok(Value::Bool(false)),
            }
        }
        5 => {
            let i = vm.to_number(&arg(args, 0))?;
            Ok(c.get(i as usize).map(|s| Value::string(s.clone())).unwrap_or(Value::Null))
        }
        6 => {
            let f = arg(args, 0);
            for (i, s) in c.iter().enumerate() {
                vm.call(&f, arg(args, 1), &[Value::string(s.clone()), Value::Number(i as f64), info.this.clone()])?;
            }
            Ok(Value::Undefined)
        }
        7 => Ok(Value::string(c.join(" "))),
        8 => Ok(Value::Bool(true)),
        _ => {
            let arr = vm.new_array(c.into_iter().map(Value::string).collect());
            let kind = match info.data {
                9 => IterKind::Entries,
                10 => IterKind::Keys,
                _ => IterKind::Values,
            };
            Ok(smiley_js::builtins::iterator::make_array_iter(vm, arr, kind))
        }
    }
}

use smiley_js::object::IterKind;

pub fn classlist_get(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let n = list_node(vm, &info.this)?;
    let c = classes(host(vm), n);
    Ok(if info.data == 0 { Value::Number(c.len() as f64) } else { Value::string(c.join(" ")) })
}

pub fn classlist_set(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let n = list_node(vm, &info.this)?;
    let s = vm.to_rust_string(&arg(args, 0))?;
    set_attr(vm, n, "class", &s);
    Ok(Value::Undefined)
}

// ---------------------------------------------------------------- computed style

fn color_str(c: Color) -> String {
    if c.a == 255 {
        format!("rgb({}, {}, {})", c.r, c.g, c.b)
    } else {
        let a = c.a as f32 / 255.0;
        let a = (a * 100.0 + 0.5) as i32 as f32 / 100.0;
        format!("rgba({}, {}, {}, {})", c.r, c.g, c.b, smiley_js::numconv::num_to_str(a as f64))
    }
}

fn px(v: f32) -> String {
    format!("{}px", smiley_js::numconv::num_to_str(((v * 100.0) as i32) as f64 / 100.0))
}

fn len_str(l: Len) -> String {
    match l {
        Len::Auto => String::from("auto"),
        Len::None => String::from("none"),
        Len::Val(p, pct) => {
            if pct == 0.0 {
                px(p)
            } else if p == 0.0 {
                format!("{}%", smiley_js::numconv::num_to_str(pct as f64))
            } else {
                format!("calc({}% + {})", pct, px(p))
            }
        }
        Len::MinContent => String::from("min-content"),
        Len::MaxContent => String::from("max-content"),
        Len::FitContent => String::from("fit-content"),
    }
}

fn display_str(d: Display) -> &'static str {
    match d {
        Display::None => "none",
        Display::Block => "block",
        Display::Inline => "inline",
        Display::InlineBlock => "inline-block",
        Display::Flex => "flex",
        Display::InlineFlex => "inline-flex",
        Display::Grid => "grid",
        Display::InlineGrid => "inline-grid",
        Display::ListItem => "list-item",
        Display::Table => "table",
        Display::InlineTable => "inline-table",
        Display::TableRow => "table-row",
        Display::TableCell => "table-cell",
        Display::TableRowGroup => "table-row-group",
        Display::TableHeaderGroup => "table-header-group",
        Display::TableFooterGroup => "table-footer-group",
        Display::TableColumn => "table-column",
        Display::TableColumnGroup => "table-column-group",
        Display::TableCaption => "table-caption",
        Display::Contents => "contents",
        Display::FlowRoot => "flow-root",
    }
}

pub fn computed_value(vm: &mut Vm, n: NodeId, name: &str) -> String {
    // (rect lays out again if the page changed: the styles below are then current too)
    let rect = super::node::rect(vm, n);
    let h = host(vm);
    // inline style wins (the cascade may be stale)
    if let Some(v) = decls(h, n).into_iter().find(|x| x.0 == name).map(|x| x.1) {
        if !matches!(name, "width" | "height") || !v.contains('%') {
            return v;
        }
    }
    if name.starts_with("--") {
        return String::new();
    }
    if h.styles.is_null() {
        return String::new();
    }
    let styles = unsafe { &*h.styles };
    let Some(s) = styles.get(n) else {
        return if name == "display" { String::from("none") } else { String::new() };
    };
    let s: &ComputedStyle = s;
    let side = |i: usize| i;
    match name {
        "display" => String::from(display_str(s.display)),
        "position" => String::from(match s.position {
            Position::Static => "static",
            Position::Relative => "relative",
            Position::Absolute => "absolute",
            Position::Fixed => "fixed",
            Position::Sticky => "sticky",
        }),
        "visibility" => String::from(if s.visible { "visible" } else { "hidden" }),
        "opacity" => smiley_js::numconv::num_to_str(s.opacity as f64),
        "color" => color_str(s.color),
        "background-color" => color_str(s.bg_color),
        "background-image" => s.bg_image.as_ref().map(|u| format!("url(\"{}\")", u)).unwrap_or_else(|| String::from("none")),
        // borders that take space (a side whose style is none has none), never below zero
        "width" => rect.map(|r| px(crate::css::values::fmax(0.0, r.2 - s.border(1) - s.border(3)))).unwrap_or_else(|| len_str(s.width)),
        "height" => rect.map(|r| px(crate::css::values::fmax(0.0, r.3 - s.border(0) - s.border(2)))).unwrap_or_else(|| len_str(s.height)),
        "min-width" => len_str(s.min_width),
        "min-height" => len_str(s.min_height),
        "max-width" => len_str(s.max_width),
        "max-height" => len_str(s.max_height),
        "margin-top" => len_str(s.margin[side(0)]),
        "margin-right" => len_str(s.margin[1]),
        "margin-bottom" => len_str(s.margin[2]),
        "margin-left" => len_str(s.margin[3]),
        "padding-top" => len_str(s.padding[0]),
        "padding-right" => len_str(s.padding[1]),
        "padding-bottom" => len_str(s.padding[2]),
        "padding-left" => len_str(s.padding[3]),
        "top" => len_str(s.inset[0]),
        "right" => len_str(s.inset[1]),
        "bottom" => len_str(s.inset[2]),
        "left" => len_str(s.inset[3]),
        // the computed width of a border whose style is none / hidden is 0
        "border-top-width" => px(s.border(0)),
        "border-right-width" => px(s.border(1)),
        "border-bottom-width" => px(s.border(2)),
        "border-left-width" => px(s.border(3)),
        "font-size" => px(s.font_size),
        "font-weight" => format!("{}", s.font_weight),
        "font-style" => String::from(if s.italic { "italic" } else { "normal" }),
        "font-family" if s.family >= crate::css::fonts::FIRST_WEB_FAMILY => {
            let generic = match s.family_fb as u16 {
                crate::css::style::FAMILY_MONO | crate::css::style::FAMILY_COURIER => "monospace",
                crate::css::style::FAMILY_SERIF | crate::css::style::FAMILY_TIMES => "serif",
                _ => "sans-serif",
            };
            format!("\"{}\", {}", crate::css::fonts::family_name(s.family).unwrap_or_default(), generic)
        }
        "font-family" => String::from(match s.family {
            crate::css::style::FAMILY_MONO => "monospace",
            crate::css::style::FAMILY_SERIF => "serif",
            crate::css::style::FAMILY_ARIAL => "Arial, sans-serif",
            crate::css::style::FAMILY_TIMES => "\"Times New Roman\", serif",
            crate::css::style::FAMILY_COURIER => "\"Courier New\", monospace",
            _ => "sans-serif",
        }),
        "line-height" => String::from("normal"),
        "text-align" => String::from(match s.text_align {
            crate::css::style::TextAlign::Left => "start",
            crate::css::style::TextAlign::Right => "right",
            crate::css::style::TextAlign::Center => "center",
            crate::css::style::TextAlign::Justify => "justify",
        }),
        "z-index" => s.z_index.map(|z| format!("{}", z)).unwrap_or_else(|| String::from("auto")),
        "overflow" | "overflow-y" | "overflow-x" => String::from(match if name == "overflow-x" { s.overflow_x } else { s.overflow_y } {
            crate::css::style::Overflow::Visible => "visible",
            crate::css::style::Overflow::Hidden => "hidden",
            crate::css::style::Overflow::Scroll => "scroll",
            crate::css::style::Overflow::Auto => "auto",
            crate::css::style::Overflow::Clip => "clip",
        }),
        "float" => String::from(match s.float {
            crate::css::style::Float::None => "none",
            crate::css::style::Float::Left => "left",
            crate::css::style::Float::Right => "right",
        }),
        "box-sizing" => String::from(if s.box_border { "border-box" } else { "content-box" }),
        "pointer-events" => String::from(if s.pointer_events { "auto" } else { "none" }),
        "cursor" => String::from(if s.pointer { "pointer" } else { "auto" }),
        "transform" => String::from("none"),
        "transition-duration" | "animation-duration" | "transition-delay" | "animation-delay" => String::from("0s"),
        "animation-name" => String::from("none"),
        "flex-direction" => String::from(match s.flex_dir {
            crate::css::style::FlexDir::Row => "row",
            crate::css::style::FlexDir::RowReverse => "row-reverse",
            crate::css::style::FlexDir::Column => "column",
            crate::css::style::FlexDir::ColumnReverse => "column-reverse",
        }),
        "flex-grow" => smiley_js::numconv::num_to_str(s.flex_grow as f64),
        "flex-shrink" => smiley_js::numconv::num_to_str(s.flex_shrink as f64),
        "white-space" => String::from("normal"),
        "direction" => String::from("ltr"),
        "content" => String::from("normal"),
        _ => String::new(),
    }
}
