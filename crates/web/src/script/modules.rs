//! ES modules for web pages: `<script type=module>`, static imports, `import()`,
//! import maps.
//!
//! Each module has a namespace object (created up front, so cycles work). The
//! compiler mirrors writes to exported bindings onto it, importers read through it.
//! Sources arrive asynchronously (the host fetches `ReqKind::Module` requests); a
//! module is evaluated once its whole dependency graph is compiled, dependencies
//! first.

use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use smiley_js::bytecode::FuncCode;
use smiley_js::value::{ObjId, Value};
use smiley_js::vm::{JsResult, Vm};

use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MSt {
    Fetching,
    Compiled,
    Evaluating,
    Done,
    Failed,
}

pub struct ModRec {
    pub url: String,
    pub st: MSt,
    pub ns: ObjId,
    pub code: Option<Arc<FuncCode>>,
    pub deps: Vec<usize>,
    /// import() promises waiting for this module
    pub waiters: Vec<ObjId>,
    /// <script type=module> element that started this graph (load / error event)
    pub node: NodeId,
}

/// Resolves a module specifier (import map, relative / absolute URL).
pub fn resolve_spec(vm: &mut Vm, referrer: &str, spec: &str) -> Option<String> {
    let h = host(vm);
    // import map: exact match, then the longest "prefix/" match
    let mut best: Option<(usize, String)> = None;
    for (k, v) in &h.import_map {
        if k == spec {
            return Some(crate::url::resolve(&h.base.clone(), v));
        }
        if k.ends_with('/') && spec.starts_with(k.as_str()) && best.as_ref().map(|b| k.len() > b.0).unwrap_or(true) {
            best = Some((k.len(), alloc::format!("{}{}", v, &spec[k.len()..])));
        }
    }
    if let Some((_, u)) = best {
        return Some(crate::url::resolve(&h.base.clone(), &u));
    }
    let bare = !(spec.starts_with("./") || spec.starts_with("../") || spec.starts_with('/') || spec.contains("://") || spec.starts_with("data:"));
    if bare {
        return None;
    }
    let base = if referrer.contains("://") { String::from(referrer) } else { h.base.clone() };
    Some(crate::url::resolve(&base, spec))
}

/// The module record for `url`, requesting it if new.
pub fn request(vm: &mut Vm, url: &str) -> usize {
    if let Some(i) = host_ref(vm).modules.iter().position(|m| m.url == url) {
        return i;
    }
    let ns = new_ns(vm);
    let h = host(vm);
    let idx = h.modules.len();
    h.modules.push(ModRec { url: String::from(url), st: MSt::Fetching, ns, code: None, deps: Vec::new(), waiters: Vec::new(), node: NONE });
    let id = h.next_req;
    h.next_req += 1;
    h.out.requests.push(NetRequest { id, method: String::from("GET"), url: String::from(url), headers: Vec::new(), body: None, kind: ReqKind::Module(idx), from: String::new() });
    idx
}

fn new_ns(vm: &mut Vm) -> ObjId {
    let ns = vm.new_object_with_proto(None);
    vm.roots.push(Value::Object(ns));
    ns
}

/// An inline `<script type=module>`: compiled now, evaluated when its imports are in.
pub fn inline(vm: &mut Vm, src: &str, node: NodeId) -> usize {
    let n = host_ref(vm).modules.len();
    let url = alloc::format!("{}#module{}", host_ref(vm).url, n);
    let ns = new_ns(vm);
    let h = host(vm);
    let idx = h.modules.len();
    h.modules.push(ModRec { url, st: MSt::Fetching, ns, code: None, deps: Vec::new(), waiters: Vec::new(), node });
    source(vm, idx, src);
    idx
}

/// An external `<script type=module src>`.
pub fn entry(vm: &mut Vm, url: &str, node: NodeId) -> usize {
    let idx = request(vm, url);
    let h = host(vm);
    if h.modules[idx].node == NONE {
        h.modules[idx].node = node;
    }
    // already evaluated (the same module imported earlier): just fire load
    if h.modules[idx].st == MSt::Done {
        let w = wrap(vm, node);
        Script::call_global(vm, "__fireSimple", &[w, str_val("load")]);
    }
    idx
}

/// Source of module `idx` arrived (or an inline module).
pub fn source(vm: &mut Vm, idx: usize, src: &str) {
    let url = host_ref(vm).modules[idx].url.clone();
    let code = match vm.compile_module(src, &url) {
        Ok(c) => c,
        Err(e) => {
            let m = vm.error_to_string(&e);
            host(vm).out.console.push((3, m));
            fail(vm, idx, "SyntaxError in module");
            return;
        }
    };
    let mut deps = Vec::new();
    for spec in code.deps.clone() {
        match resolve_spec(vm, &url, &spec) {
            Some(u) => deps.push(request(vm, &u)),
            None => {
                let msg = alloc::format!("Failed to resolve module specifier \"{}\" (from {})", spec, url);
                host(vm).out.console.push((3, msg));
                fail(vm, idx, "module specifier");
                return;
            }
        }
    }
    let h = host(vm);
    let m = &mut h.modules[idx];
    m.code = Some(code);
    m.deps = deps;
    m.st = MSt::Compiled;
    try_eval(vm);
}

/// Module `idx` could not be loaded / compiled.
pub fn fail(vm: &mut Vm, idx: usize, why: &str) {
    if host_ref(vm).modules[idx].st == MSt::Failed {
        return;
    }
    host(vm).modules[idx].st = MSt::Failed;
    let url = host_ref(vm).modules[idx].url.clone();
    let waiters = core::mem::take(&mut host(vm).modules[idx].waiters);
    for p in waiters {
        let e = vm.type_error(&alloc::format!("Failed to fetch dynamically imported module: {} ({})", url, why));
        vm.reject_promise(p, e);
    }
    let node = host_ref(vm).modules[idx].node;
    if node != NONE {
        let w = wrap(vm, node);
        Script::call_global(vm, "__fireSimple", &[w, str_val("error")]);
    }
    // everything importing it fails too
    let parents: Vec<usize> = host_ref(vm).modules.iter().enumerate().filter(|(_, m)| m.deps.contains(&idx) && m.st != MSt::Failed && m.st != MSt::Done).map(|(i, _)| i).collect();
    for p in parents {
        fail(vm, p, why);
    }
}

/// Graph state below `idx`: Some(true) = ready to evaluate, Some(false) = still
/// fetching, None = a dependency failed.
fn graph_ready(mods: &[ModRec], idx: usize, seen: &mut Vec<bool>) -> Option<bool> {
    if seen[idx] {
        return Some(true);
    }
    seen[idx] = true;
    match mods[idx].st {
        MSt::Failed => return None,
        MSt::Fetching => return Some(false),
        _ => {}
    }
    let mut ready = true;
    for &d in &mods[idx].deps {
        match graph_ready(mods, d, seen) {
            None => return None,
            Some(false) => ready = false,
            Some(true) => {}
        }
    }
    Some(ready)
}

/// Evaluates every compiled module whose graph is complete.
pub fn try_eval(vm: &mut Vm) {
    let mut guard = 0;
    loop {
        guard += 1;
        if guard > 1000 {
            break;
        }
        let n = host_ref(vm).modules.len();
        let mut pick = None;
        for i in 0..n {
            if host_ref(vm).modules[i].st != MSt::Compiled {
                continue;
            }
            let mut seen = alloc::vec![false; n];
            match graph_ready(&host_ref(vm).modules, i, &mut seen) {
                Some(true) => {
                    pick = Some(i);
                    break;
                }
                None => {
                    fail(vm, i, "a dependency failed");
                }
                Some(false) => {}
            }
        }
        let Some(i) = pick else { break };
        eval(vm, i);
    }
}

/// Evaluates `idx` after its dependencies (post-order; cycles tolerated).
fn eval(vm: &mut Vm, idx: usize) {
    if host_ref(vm).modules[idx].st != MSt::Compiled {
        return;
    }
    host(vm).modules[idx].st = MSt::Evaluating;
    let deps = host_ref(vm).modules[idx].deps.clone();
    for d in &deps {
        eval(vm, *d);
    }
    let (code, ns, url) = {
        let m = &host_ref(vm).modules[idx];
        (m.code.clone().unwrap(), m.ns, m.url.clone())
    };
    let dep_ns: Vec<Value> = deps.iter().map(|d| Value::Object(host_ref(vm).modules[*d].ns)).collect();
    let meta = vm.new_object();
    let k = vm.key_str("url");
    vm.define_data(meta, k, Value::string(url.clone()), smiley_js::object::DEFAULT_FLAGS);
    let nested = !vm.frames.is_empty();
    let steps = vm.steps;
    if !nested {
        vm.begin_task(super::SCRIPT_BUDGET);
    }
    let r = vm.eval_module(code, ns, meta, dep_ns);
    if nested {
        vm.restore_steps(steps);
    }
    host(vm).modules[idx].code = None; // compiled code is not needed any more
    match r {
        Ok(_) => {
            host(vm).modules[idx].st = MSt::Done;
            let waiters = core::mem::take(&mut host(vm).modules[idx].waiters);
            for p in waiters {
                let _ = vm.resolve_promise(p, Value::Object(ns));
            }
            let node = host_ref(vm).modules[idx].node;
            if node != NONE {
                let w = wrap(vm, node);
                Script::call_global(vm, "__fireSimple", &[w, str_val("load")]);
            }
        }
        Err(e) => {
            let m = vm.error_to_string(&e);
            host(vm).out.console.push((3, m));
            host(vm).modules[idx].st = MSt::Done;
            let waiters = core::mem::take(&mut host(vm).modules[idx].waiters);
            for p in waiters {
                vm.reject_promise(p, e.clone());
            }
        }
    }
    vm.run_jobs();
}

/// `import(spec)` from JavaScript.
pub fn dynamic_import(vm: &mut Vm, referrer: &str, spec: &str) -> JsResult<Value> {
    let Some(url) = resolve_spec(vm, referrer, spec) else {
        return Err(vm.type_error(&alloc::format!("Failed to resolve module specifier \"{}\"", spec)));
    };
    let idx = request(vm, &url);
    let m = &host_ref(vm).modules[idx];
    match m.st {
        MSt::Done => Ok(Value::Object(m.ns)),
        MSt::Failed => Err(vm.type_error(&alloc::format!("Failed to fetch dynamically imported module: {}", url))),
        _ => {
            let p = vm.new_promise();
            vm.roots.push(Value::Object(p));
            host(vm).modules[idx].waiters.push(p);
            Ok(Value::Object(p))
        }
    }
}

/// Modules still loading or waiting (DOMContentLoaded waits for entry modules).
pub fn pending(vm: &Vm) -> usize {
    host_ref(vm).modules.iter().filter(|m| matches!(m.st, MSt::Fetching | MSt::Compiled | MSt::Evaluating)).count()
}

/// `<script type=importmap>` text.
pub fn add_import_map(vm: &mut Vm, text: &str) {
    let code = alloc::format!("(function(){{try{{var m=JSON.parse({});var o=m&&m.imports||{{}};return Object.keys(o).map(function(k){{return [k,String(o[k])]}})}}catch(e){{return []}}}})()", json_quote(text));
    let Ok(v) = vm.eval_script_opts(&code, "importmap", true) else { return };
    let Ok(list) = vm.array_like_to_vec(&v) else { return };
    for pair in list {
        let Ok(kv) = vm.array_like_to_vec(&pair) else { continue };
        if kv.len() == 2 {
            let (Ok(k), Ok(val)) = (vm.to_rust_string(&kv[0]), vm.to_rust_string(&kv[1])) else { continue };
            host(vm).import_map.push((k, val));
        }
    }
}

fn json_quote(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&alloc::format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
