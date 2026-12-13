//! Native helpers the JavaScript prelude builds the web platform on.

use alloc::string::String;
use alloc::vec::Vec;

use smiley_js::object::{CallInfo, ObjKind};
use smiley_js::value::Value;
use smiley_js::vm::{JsResult, Vm};

use super::*;

pub fn init(vm: &mut Vm) {
    let g = vm.global;
    let fns: &[(&str, u32, smiley_js::NativeFn)] = &[
        ("__now", 0, now),
        ("__viewport", 0, viewport),
        ("__scrollPos", 0, scroll_pos),
        ("__scrollTo", 2, scroll_to),
        ("__resolve", 2, resolve),
        ("__net", 4, net),
        ("__navigate", 2, navigate),
        ("__history", 2, history),
        ("__location", 0, location),
        ("__media", 1, media),
        ("__storage", 4, storage),
        ("__computedStyle", 1, computed_style),
        ("__hide", 3, hide_props),
        ("__textDecode", 2, text_decode),
        ("__textEncode", 1, text_encode),
        ("__alert", 1, alert),
        ("__clipWrite", 1, clip_write),
        ("__moNew", 0, super::node::mo_new),
        ("__moObserve", 4, super::node::mo_observe),
        ("__moDisconnect", 1, super::node::mo_disconnect),
        ("__moTake", 1, super::node::mo_take),
        ("__moDone", 0, super::node::mo_done),
        ("__ioNew", 0, super::node::io_new),
        ("__ioPass", 7, super::node::io_pass),
        ("__ioForget", 2, super::node::io_forget),
        ("__setUpgrading", 1, set_upgrading),
        ("__readyState", 0, ready_state),
        ("__submitForm", 2, submit_form),
        ("__userAgent", 0, user_agent),
        ("__parseHTML", 1, parse_html),
        ("__nodeName", 1, node_name),
        ("__isNode", 1, is_node),
        ("__formData", 1, form_data),
        ("__focused", 0, focused),
        ("__runJobs", 0, run_jobs),
        ("__setSheetText", 2, set_sheet_text),
        ("__diag", 2, diag),
        ("__fnWhere", 1, fn_where),
        ("__pseudoContent", 2, pseudo_content),
        ("__random", 1, random_bytes),
        ("__digest", 2, crypto_digest),
        ("__hmac", 3, crypto_hmac),
        ("__kdf", 6, crypto_kdf),
        ("__aes", 7, crypto_aes),
        ("__b64enc", 1, b64_encode),
        ("__b64dec", 2, b64_decode),
        ("__joinBytes", 1, join_bytes),
        ("__task", 0, task_start),
        ("__steps", 0, task_steps),
        ("__frameDoc", 1, frame_doc),
        ("__frameOwner", 1, frame_owner),
        ("__frameUrl", 2, frame_url),
        ("__frameNavigate", 3, frame_navigate),
        ("__navTarget", 2, nav_target),
        // windows of other realms (frames that run their own scripts) and messages to them
        ("__ctxSelf", 0, ctx_self),
        ("__ctxName", 1, ctx_name),
        ("__ctxParent", 1, ctx_parent),
        ("__ctxFrames", 1, ctx_frames),
        ("__ctxNode", 1, ctx_node),
        ("__ctxOrigin", 1, ctx_origin),
        ("__ctxDoc", 1, ctx_doc),
        ("__ctxUrl", 1, ctx_url),
        ("__ctxNavigate", 3, ctx_navigate),
        ("__ctxClosed", 1, ctx_closed),
        ("__frameRealm", 1, frame_realm),
        ("__nodeKey", 1, node_key),
        ("__post", 5, post_message),
        ("__portNew", 0, port_new),
        ("__portPost", 4, port_post),
    ];
    for (n, l, f) in fns {
        def_method(vm, g, n, *l, *f, 0);
    }
    def_accessor(vm, g, "document", document_get, None, 0);
    super::workers::init(vm);
}

/// TICKDIAG (temporary): `__diag(kind, msg)` to the host (0 = now running, 1 = log line).
fn diag(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(f) = host(vm).diag else { return Ok(Value::Undefined) };
    let kind = match arg(a, 0) {
        Value::Number(n) => n as u8,
        _ => 1,
    };
    let m = vm.to_rust_string(&arg(a, 1))?;
    f(kind, &m);
    Ok(Value::Undefined)
}

/// TICKDIAG (temporary): "name (file:line fn@offset)" of a function, through bound
/// functions; "native name" / "?" otherwise.
fn fn_where(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    use smiley_js::object::Func;
    let mut v = arg(a, 0);
    for _ in 0..4 {
        let Value::Object(o) = v else { break };
        let next = match &vm.obj(o).kind {
            ObjKind::Function(Func::Closure(c)) => {
                let code = &c.code;
                let name = code.name.as_str();
                let name = if name.is_empty() { "<anon>" } else { name };
                let file = &code.file;
                let mut i = file.len().saturating_sub(36);
                while !file.is_char_boundary(i) {
                    i += 1;
                }
                let line = code.lines.first().map(|l| l.1).unwrap_or(0);
                let s = alloc::format!("{} ({}:{} fn@{})", name, &file[i..], line, code.src_range.0);
                return Ok(Value::str(&s));
            }
            ObjKind::Function(Func::Bound(b)) => Value::Object(b.target),
            ObjKind::Function(Func::Native { .. }) => return Ok(Value::str("native")),
            _ => break,
        };
        v = next;
    }
    Ok(Value::str("?"))
}

fn document_get(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let r = host(vm).my_root();
    Ok(wrap(vm, r))
}

// ------------------------------------------------------------------ frames (see frames.rs)

/// `__frameDoc(iframe)`: the frame's document (null: no iframe in the page; undefined: a
/// cross-origin frame, the prelude throws its SecurityError).
fn frame_doc(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(ifr) = node_of(vm, &arg(a, 0)) else { return Ok(Value::Null) };
    let h = host(vm);
    if !h.doc.is_tag(ifr, "iframe") || !h.doc.is_connected(ifr) {
        return Ok(Value::Null);
    }
    let (url, base) = (h.url.clone(), h.base.clone());
    if !crate::frames::accessible(&h.doc, ifr, &url, &base) {
        return Ok(Value::Undefined);
    }
    Ok(super::node::frame_document(vm, ifr))
}

/// `__frameOwner(document)`: the iframe whose document it is (null for the page's own).
fn frame_owner(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(d) = node_of(vm, &arg(a, 0)) else { return Ok(Value::Null) };
    let h = host(vm);
    // a frame realm's own document is this window's: its iframe is not this realm's business
    if h.realm != 0 && d == h.root {
        return Ok(Value::Null);
    }
    let o = h.doc.frame_owner(d);
    Ok(wrap(vm, o))
}

// ------------------------------------------------------------------ other realms' windows
// A window is a browsing context: the page (key 0) or a frame (key = its iframe node). Other
// realms' windows are proxies in the prelude (`winFor`); these answer their questions.

fn ctx_key(vm: &mut Vm, v: &Value) -> JsResult<u32> {
    let n = vm.to_number(v)?;
    Ok(if n.is_finite() && n >= 0.0 { n as u32 } else { u32::MAX })
}

/// The document of context `key` (NONE = no such window now).
fn ctx_root(h: &DomHost, key: u32) -> NodeId {
    if key == 0 {
        return h.doc.root;
    }
    match h.doc.frames.get(&key) {
        Some(f) if h.doc.is_connected(key) => f.root,
        _ => NONE,
    }
}

fn ctx_self(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(host(vm).ctx_key as f64))
}

fn ctx_name(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    if k == 0 || k == u32::MAX || k as usize >= h.doc.nodes.len() {
        return Ok(Value::str(""));
    }
    Ok(Value::string(String::from(h.doc.attr(k, "name").unwrap_or(""))))
}

/// `__ctxParent(key)`: the window around it (-1 for the page).
fn ctx_parent(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    if k == u32::MAX || (k != 0 && k as usize >= h.doc.nodes.len()) {
        return Ok(Value::Number(-1.0));
    }
    Ok(Value::Number(match super::realms::ctx_parent(&h.doc, k) {
        Some(p) => p as f64,
        None => -1.0,
    }))
}

/// `__ctxFrames(key)`: the keys of the frames in that window's document (any origin).
fn ctx_frames(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    let list = if k == u32::MAX || (k != 0 && k as usize >= h.doc.nodes.len()) { Vec::new() } else { super::realms::ctx_frames(&h.doc, k) };
    let vals: Vec<Value> = list.into_iter().map(|n| Value::Number(n as f64)).collect();
    Ok(Value::Object(vm.new_array(vals)))
}

/// `__ctxNode(key)`: the iframe of a frame in a document this realm handles (its window is the
/// realm's `frameWin`), null otherwise.
fn ctx_node(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    if k == 0 || k == u32::MAX || k as usize >= h.doc.nodes.len() || !h.doc.is_tag(k, "iframe") {
        return Ok(Value::Null);
    }
    if crate::frames::realm_of_node(&h.doc, k) != h.realm {
        return Ok(Value::Null);
    }
    Ok(wrap(vm, k))
}

/// `__ctxOrigin(key)`: the origin of that window's document ("null" if none).
fn ctx_origin(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    let r = if k == u32::MAX || (k != 0 && k as usize >= h.doc.nodes.len()) { NONE } else { ctx_root(h, k) };
    if r == NONE {
        return Ok(Value::str("null"));
    }
    Ok(Value::string(crate::frames::doc_origin(&h.doc, r, &h.top_url)))
}

/// True if this realm's document has the origin of the document rooted at `r`.
fn same_origin(h: &DomHost, r: NodeId) -> bool {
    let mine = crate::frames::doc_origin(&h.doc, h.my_root(), &h.top_url);
    mine != "null" && crate::frames::doc_origin(&h.doc, r, &h.top_url).eq_ignore_ascii_case(&mine)
}

/// `__ctxDoc(key)`: that window's document when this realm may reach it (same origin),
/// undefined otherwise (the prelude throws a SecurityError).
fn ctx_doc(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    let r = if k == u32::MAX || (k != 0 && k as usize >= h.doc.nodes.len()) { NONE } else { ctx_root(h, k) };
    if r == NONE {
        return Ok(Value::Null);
    }
    if !same_origin(h, r) {
        return Ok(Value::Undefined);
    }
    Ok(wrap(vm, r))
}

/// `__ctxUrl(key)`: that window's address (same origin only, else undefined).
fn ctx_url(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    let r = if k == u32::MAX || (k != 0 && k as usize >= h.doc.nodes.len()) { NONE } else { ctx_root(h, k) };
    if r == NONE || !same_origin(h, r) {
        return Ok(Value::Undefined);
    }
    Ok(Value::string(if k == 0 { h.top_url.clone() } else { crate::frames::doc_url(&h.doc, r, &h.top_url) }))
}

/// `__ctxNavigate(key, url, replace)`: `otherWindow.location = url` (allowed across origins).
fn ctx_navigate(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let u = vm.to_rust_string(&arg(a, 1))?;
    let h = host(vm);
    if k == u32::MAX {
        return Ok(Value::Undefined);
    }
    let url = crate::url::resolve(&h.base.clone(), u.trim());
    if url.trim_start().to_ascii_lowercase().starts_with("javascript:") {
        return Ok(Value::Undefined);
    }
    let referrer = h.url.clone();
    if k == h.ctx_key {
        h.out.navigate = Some((url, arg(a, 2).truthy()));
    } else if h.out.nav_ctx.len() < 16 {
        h.out.nav_ctx.push((k, url, referrer));
    }
    Ok(Value::Undefined)
}

fn ctx_closed(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let h = host(vm);
    if k == 0 {
        return Ok(Value::Bool(false));
    }
    Ok(Value::Bool(k == u32::MAX || k as usize >= h.doc.nodes.len() || ctx_root(h, k) == NONE))
}

/// `__nodeKey(iframe)`: the window key of a frame (its node number), -1 for no node.
fn node_key(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(node_of(vm, &arg(a, 0)).map(|n| n as f64).unwrap_or(-1.0)))
}

/// `__frameRealm(iframe)`: the realm running the frame's document's own scripts (0 = none).
fn frame_realm(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(ifr) = node_of(vm, &arg(a, 0)) else { return Ok(Value::Number(0.0)) };
    let h = host(vm);
    Ok(Value::Number(h.doc.frames.get(&ifr).map(|f| f.realm).unwrap_or(0) as f64))
}

/// The transfer list of `__post` / `__portPost`: ([port, id, peer], ...) + the kept ids.
fn transfer(vm: &mut Vm, list: &Value, kept: &Value) -> JsResult<(Vec<(smiley_js::value::ObjId, u32)>, Vec<(u32, u32)>, Vec<u32>)> {
    let pl = super::realms::port_list(vm, list)?;
    let objs: Vec<(smiley_js::value::ObjId, u32)> = pl.iter().map(|(o, id, _)| (*o, *id)).collect();
    let ids: Vec<(u32, u32)> = pl.iter().map(|(_, id, peer)| (*id, *peer)).collect();
    let mut keep = Vec::new();
    if let Value::Object(_) = kept {
        for v in vm.array_like_to_vec(kept)? {
            if let Value::Number(n) = v {
                keep.push(n as u32);
            }
        }
    }
    Ok((objs, ids, keep))
}

/// `__post(key, data, targetOrigin, transfer, kept)`: `otherWindow.postMessage(..)` to a
/// window of another realm. The data is cloned now (`DataCloneError` here, as in browsers);
/// the top `Script` delivers it after this call.
fn post_message(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let k = ctx_key(vm, &arg(a, 0))?;
    let to = if arg(a, 2).is_nullish() { String::from("/") } else { vm.to_rust_string(&arg(a, 2))? };
    let (objs, ports, kept) = transfer(vm, &arg(a, 3), &arg(a, 4))?;
    let data = super::clone::clone_out(vm, &arg(a, 1), &objs)?;
    let h = host(vm);
    if k == u32::MAX || h.out.posts.len() >= 512 {
        return Ok(Value::Undefined);
    }
    let from_origin = crate::frames::doc_origin(&h.doc, h.my_root(), &h.top_url);
    let (from_ctx, from_realm) = (h.ctx_key, h.realm);
    h.out.posts.push(super::realms::Post { to_ctx: k, to_port: 0, data, target_origin: to, from_ctx, from_origin, from_realm, ports, kept });
    Ok(Value::Undefined)
}

fn port_new(_vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(super::realms::new_port_id() as f64))
}

/// `__portPost(peerId, data, transfer, kept)`: a message on a MessagePort whose other end
/// lives in another realm.
fn port_post(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let peer = ctx_key(vm, &arg(a, 0))?;
    let (objs, ports, kept) = transfer(vm, &arg(a, 2), &arg(a, 3))?;
    let data = super::clone::clone_out(vm, &arg(a, 1), &objs)?;
    let h = host(vm);
    if peer == 0 || peer == u32::MAX || h.out.posts.len() >= 512 {
        return Ok(Value::Undefined);
    }
    // (a worker has no document: its origin is its script's - for the FRAME log line)
    let from_origin = if h.is_worker { crate::url::origin(h.url.strip_prefix("blob:").unwrap_or(&h.url)) } else { crate::frames::doc_origin(&h.doc, h.my_root(), &h.top_url) };
    let (from_ctx, from_realm) = (h.ctx_key, h.realm);
    h.out.posts.push(super::realms::Post { to_ctx: 0, to_port: peer, data, target_origin: String::from("*"), from_ctx, from_origin, from_realm, ports, kept });
    Ok(Value::Undefined)
}

/// `__frameUrl(iframe)`: the frame document's address; `__frameUrl(iframe, url)` changes it
/// without a load (the frame's history.pushState / a #fragment), same origin only.
fn frame_url(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(ifr) = node_of(vm, &arg(a, 0)) else { return Ok(Value::str("about:blank")) };
    let set = arg(a, 1);
    if !set.is_nullish() {
        let u = vm.to_rust_string(&set)?;
        let h = host(vm);
        let page_base = h.base.clone();
        if let Some(f) = h.doc.frames.get_mut(&ifr) {
            let base = if f.url.starts_with("about:") { page_base } else { f.url.clone() };
            let nu = crate::url::resolve(&base, u.trim());
            if crate::url::origin(&nu).eq_ignore_ascii_case(&crate::url::origin(&base)) {
                f.url = nu;
            }
        }
        return Ok(Value::Undefined);
    }
    let h = host(vm);
    Ok(Value::string(h.doc.frames.get(&ifr).map(|f| f.url.clone()).unwrap_or_else(|| String::from("about:blank"))))
}

/// `__frameNavigate(iframe, url, replace)`: `frame.contentWindow.location = url` (the host
/// loads it). The address is resolved against the page: the page's scripts asked.
fn frame_navigate(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(ifr) = node_of(vm, &arg(a, 0)) else { return Ok(Value::Undefined) };
    let u = vm.to_rust_string(&arg(a, 1))?;
    super::frame_diag(vm, ifr, 11, "a script navigates the frame (its location)");
    let h = host(vm);
    let url = crate::url::resolve(&h.base.clone(), u.trim());
    let referrer = h.url.clone();
    crate::frames::navigate(&mut h.doc, ifr, &url, None, &referrer);
    Ok(Value::Undefined)
}

/// `__navTarget(el, submitter)`: the iframe a link / form goes into (its target names a
/// frame, or it is in a frame's document), null for the page itself.
fn nav_target(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(el) = node_of(vm, &arg(a, 0)) else { return Ok(Value::Null) };
    let sub = node_of(vm, &arg(a, 1)).unwrap_or(NONE);
    match crate::frames::target_of(&host(vm).doc, el, sub) {
        crate::frames::Target::Frame(f) => Ok(wrap(vm, f)),
        _ => Ok(Value::Null),
    }
}

fn set_sheet_text(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(n) = node_of(vm, &arg(a, 0)) else { return Ok(Value::Undefined) };
    let t = vm.to_rust_string(&arg(a, 1))?;
    let h = host(vm);
    h.doc.set_text_content(n, &t);
    h.out.styles_changed = true;
    Ok(Value::Undefined)
}

fn run_jobs(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    vm.run_jobs_collecting();
    Ok(Value::Undefined)
}

fn now(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(vm.now()))
}

/// A timer / message / animation-frame callback starts: a task of its own, with the whole
/// step budget (`TASK_BUDGET`) instead of what the callbacks before it in this tick left.
/// Only from the prelude's `tickRun` right under `__tick` (a page calling it in a loop
/// must not escape the step limit).
fn task_start(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let from_tick = vm.frames.len() == 2 && {
        let c = &vm.frames[1].code;
        c.name.as_str() == "tickRun" && &*c.file == "prelude.js"
    };
    if from_tick {
        vm.restart_steps();
    }
    Ok(Value::Undefined)
}

/// Steps of the running task so far (TICKDIAG).
fn task_steps(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    Ok(Value::Number(vm.steps as f64))
}

fn viewport(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let (w, h) = host(vm).viewport;
    Ok(Value::Object(vm.new_array(alloc::vec![Value::Number(w as f64), Value::Number(h as f64)])))
}

fn scroll_pos(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let (x, y) = host(vm).scroll;
    Ok(Value::Object(vm.new_array(alloc::vec![Value::Number(x as f64), Value::Number(y as f64)])))
}

fn scroll_to(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let x = vm.to_number(&arg(a, 0))?;
    let y = vm.to_number(&arg(a, 1))?;
    let h = host(vm);
    let x = if x.is_nan() { h.scroll.0 as f64 } else { x };
    let y = if y.is_nan() { h.scroll.1 as f64 } else { y };
    h.out.scroll_to = Some((x as f32, y as f32));
    h.scroll = (x as f32, y as f32);
    Ok(Value::Undefined)
}

fn resolve(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let u = vm.to_rust_string(&arg(a, 0))?;
    let base = if arg(a, 1).is_nullish() { host(vm).base.clone() } else { vm.to_rust_string(&arg(a, 1))? };
    Ok(Value::string(crate::url::resolve(&base, u.trim())))
}

/// __net(method, url, headers [[k,v]...], body) -> request id
fn net(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let method = vm.to_rust_string(&arg(a, 0))?.to_ascii_uppercase();
    let url = vm.to_rust_string(&arg(a, 1))?;
    let mut headers = Vec::new();
    if let Value::Object(_) = arg(a, 2) {
        for pair in vm.array_like_to_vec(&arg(a, 2))? {
            let k = vm.get_elem(&pair, &Value::Number(0.0))?;
            let v = vm.get_elem(&pair, &Value::Number(1.0))?;
            headers.push((vm.to_rust_string(&k)?, vm.to_rust_string(&v)?));
        }
    }
    let body = match arg(a, 3) {
        Value::Undefined | Value::Null => None,
        Value::String(s) => Some(s.as_str().as_bytes().to_vec()),
        v => match vm.buffer_source_bytes(&v) {
            Some(b) => Some(b),
            None => Some(vm.to_rust_string(&v)?.into_bytes()),
        },
    };
    let h = host(vm);
    let id = h.next_req;
    h.next_req += 1;
    let url = crate::url::resolve(&h.base.clone(), url.trim());
    h.out.requests.push(NetRequest { id, method, url, headers, body, kind: ReqKind::Data, from: String::new() });
    Ok(Value::Number(id as f64))
}

fn navigate(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let u = vm.to_rust_string(&arg(a, 0))?;
    let replace = arg(a, 1).truthy();
    let h = host(vm);
    let url = crate::url::resolve(&h.url.clone(), u.trim());
    h.out.navigate = Some((url, replace));
    Ok(Value::Undefined)
}

/// __history("push"|"replace", url) / __history("go", n)
fn history(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let op = vm.to_rust_string(&arg(a, 0))?;
    if op == "go" {
        let n = vm.to_number(&arg(a, 1))?;
        host(vm).out.history_go = n as i32;
        return Ok(Value::Undefined);
    }
    if arg(a, 1).is_nullish() {
        return Ok(Value::Undefined);
    }
    let u = vm.to_rust_string(&arg(a, 1))?;
    let h = host(vm);
    let url = crate::url::resolve(&h.url.clone(), u.trim());
    h.url = url.clone();
    h.out.url_changed = Some(url);
    Ok(Value::Undefined)
}

fn location(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    Ok(Value::string(host(vm).url.clone()))
}

fn media(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let q = vm.to_rust_string(&arg(a, 0))?;
    let h = host(vm);
    let env = crate::css::MediaEnv { width: h.viewport.0, height: h.viewport.1, dark: h.dark };
    Ok(Value::Bool(crate::css::media_attr_matches(&q, &env)))
}

/// __storage(op, local?, key, value): op get/set/remove/clear/keys/length
fn storage(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let op = vm.to_rust_string(&arg(a, 0))?;
    let local = arg(a, 1).truthy();
    let key = if arg(a, 2).is_undefined() { String::new() } else { vm.to_rust_string(&arg(a, 2))? };
    let val = if arg(a, 3).is_undefined() { String::new() } else { vm.to_rust_string(&arg(a, 3))? };
    let h = host(vm);
    // LSDIAG (temporary): which stored keys a page reads and writes (names + sizes only:
    // values can hold ids or tokens)
    if let Some(f) = h.diag {
        // each (storage, op, key) once: pages poll the same keys every second
        let seen_key = alloc::format!("{}{}{}", local as u8, op, key);
        if h.ls_seen.len() < 150 && op != "len" && !h.ls_seen.contains(&seen_key) {
            h.ls_seen.push(seen_key);
            let st = if local { &h.local_storage } else { &h.session_storage };
            let k = super::diag_mask(&key, 60);
            let line = match op.as_str() {
                "get" => alloc::format!("LSDIAG {} get {} -> {}", if local { "local" } else { "session" }, k, st.get(&key).map(|v| alloc::format!("{} bytes", v.len())).unwrap_or_else(|| String::from("null"))),
                "set" => alloc::format!("LSDIAG {} set {} = {} bytes (had {})", if local { "local" } else { "session" }, k, val.len(), st.get(&key).map(|v| alloc::format!("{} bytes", v.len())).unwrap_or_else(|| String::from("nothing"))),
                _ => alloc::format!("LSDIAG {} {} {} ({} keys)", if local { "local" } else { "session" }, op, k, st.len()),
            };
            f(1, &line);
        }
    }
    let st = if local { &mut h.local_storage } else { &mut h.session_storage };
    let r = match op.as_str() {
        "get" => st.get(&key).map(|v| Value::string(v.clone())).unwrap_or(Value::Null),
        "set" => {
            let total: usize = st.iter().map(|(k, v)| k.len() + v.len()).sum();
            if total + key.len() + val.len() > 5 * 1024 * 1024 {
                let p = vm.intr.error_proto;
                return Err(vm.make_error(p, "QuotaExceededError: The quota has been exceeded."));
            }
            st.insert(key, val);
            if local {
                h.out.storage_dirty = true;
            }
            Value::Undefined
        }
        "remove" => {
            st.remove(&key);
            if local {
                h.out.storage_dirty = true;
            }
            Value::Undefined
        }
        "clear" => {
            st.clear();
            if local {
                h.out.storage_dirty = true;
            }
            Value::Undefined
        }
        "keys" => {
            let keys: Vec<Value> = st.keys().map(|k| Value::string(k.clone())).collect();
            return Ok(Value::Object(vm.new_array(keys)));
        }
        _ => Value::Number(st.len() as f64),
    };
    Ok(r)
}

/// __hide(obj, k1, v1, k2, v2, ...): own non-enumerable writable data properties in one
/// native call (the prelude's `hide` = one Object.defineProperty + descriptor object per
/// property: URL / Event constructors made it the hottest JS function, JSPROF 10-01).
fn hide_props(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Value::Object(o) = arg(a, 0) else { return Ok(Value::Undefined) };
    let flags = smiley_js::object::WRITABLE | smiley_js::object::CONFIGURABLE;
    let mut i = 1;
    while i + 1 < a.len() {
        let k = vm.to_property_key(&a[i])?;
        vm.define_data(o, k, a[i + 1].clone(), flags);
        i += 2;
    }
    Ok(Value::Undefined)
}

fn computed_style(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    match node_of(vm, &arg(a, 0)) {
        Some(n) => Ok(super::style::computed_object(vm, n)),
        None => vm.throw_type("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'."),
    }
}

/// getComputedStyle(el, "::before" / "::after").content: the cascaded `content` as CSS text
/// ("\"desktop\"") or "none". Elements added since the last restyle are styled on demand.
fn pseudo_content(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(n) = node_of(vm, &arg(a, 0)) else { return Ok(Value::string(String::from("none"))) };
    let after = arg(a, 1).truthy();
    let h = host(vm);
    let mut found = None;
    if !h.styles.is_null() {
        let st = unsafe { &*h.styles };
        if st.get(n).is_some() {
            found = Some(if after { st.after.get(&n).cloned() } else { st.before.get(&n).cloned() });
        }
    }
    if found.is_none() {
        if let Some((idx, env)) = h.rules.as_ref() {
            let cas = crate::css::style::Cascade { index: idx, env: *env, state: crate::css::selectors::State::none(), base: &h.base };
            if let Some((_, b, af)) = cas.compute_chain(&h.doc, n) {
                found = Some(if after { af } else { b });
            }
        }
    }
    let mut out = String::new();
    if let Some(Some(ps)) = found {
        if let Some(parts) = ps.content.as_ref() {
            for p in parts {
                match p {
                    crate::css::style::ContentPart::Str(t) => out.push_str(t),
                    crate::css::style::ContentPart::Attr(k) => out.push_str(h.doc.attr(n, k).unwrap_or("")),
                    _ => {}
                }
            }
            return Ok(Value::string(alloc::format!("\"{}\"", out)));
        }
    }
    Ok(Value::string(String::from("none")))
}

fn text_decode(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let bytes = vm.buffer_source_bytes(&arg(a, 0)).unwrap_or_default();
    let enc = if arg(a, 1).is_undefined() { String::from("utf-8") } else { vm.to_rust_string(&arg(a, 1))? };
    let ct = alloc::format!("text/plain; charset={}", enc);
    Ok(Value::string(crate::encoding::decode(&bytes, &ct)))
}

fn text_encode(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let s = if arg(a, 0).is_undefined() { String::new() } else { vm.to_rust_string(&arg(a, 0))? };
    let bytes = s.into_bytes();
    let n = bytes.len() as u32;
    let buf = vm.new_array_buffer(bytes);
    Ok(Value::Object(vm.new_typed(1, buf, 0, n)))
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Base64 of `bytes` (with `=` padding).
pub fn b64_text(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for ch in bytes.chunks(3) {
        let n = (ch[0] as u32) << 16 | (*ch.get(1).unwrap_or(&0) as u32) << 8 | *ch.get(2).unwrap_or(&0) as u32;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if ch.len() > 1 { B64[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if ch.len() > 2 { B64[n as usize & 63] as char } else { '=' });
    }
    out
}

/// The bytes of base64 text the way `atob` reads it (WHATWG forgiving-base64): ASCII white
/// space is skipped, one or two `=` may end it, a length of 4n + 1 or any other character
/// is wrong (None).
pub fn b64_bytes(text: &str) -> Option<Vec<u8>> {
    let mut d: Vec<u8> = text.bytes().filter(|b| !matches!(b, b'\t' | b'\n' | 0x0C | b'\r' | b' ')).collect();
    if d.len() % 4 == 0 {
        if d.ends_with(b"==") {
            d.truncate(d.len() - 2);
        } else if d.ends_with(b"=") {
            d.truncate(d.len() - 1);
        }
    }
    if d.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(d.len() / 4 * 3 + 2);
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in d {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// `btoa` in one pass (the prelude built the answer 4 characters at a time, a new string each
/// time: n^2, seconds for Facebook's compressed log batches): the base64 of a string whose
/// characters are all U+0000-U+00FF, or of the bytes of a buffer / typed array. Null = a
/// character above U+00FF (the prelude throws the DOMException).
fn b64_encode(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let v = arg(a, 0);
    let bytes: Vec<u8> = match &v {
        Value::String(s) if s.is_ascii() => s.as_str().as_bytes().to_vec(),
        Value::String(s) => {
            let mut b = Vec::with_capacity(s.len());
            for c in s.as_str().chars() {
                let n = c as u32;
                if n > 0xFF {
                    return Ok(Value::Null);
                }
                b.push(n as u8);
            }
            b
        }
        other => match vm.buffer_source_bytes(other) {
            Some(b) => b,
            None => return Ok(Value::Null),
        },
    };
    Ok(Value::string(b64_text(&bytes)))
}

/// `atob` in one pass: one character U+0000-U+00FF per byte, or a Uint8Array when the second
/// argument is true (a `data:` address); null = not base64 (the prelude throws the DOMException).
fn b64_decode(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Value::String(s) = arg(a, 0) else { return Ok(Value::Null) };
    let Some(b) = b64_bytes(s.as_str()) else { return Ok(Value::Null) };
    if arg(a, 1).truthy() {
        let n = b.len() as u32;
        let buf = vm.new_array_buffer(b);
        return Ok(Value::Object(vm.new_typed(1, buf, 0, n)));
    }
    Ok(Value::string(b.iter().map(|&x| x as char).collect::<String>()))
}

/// The bytes of a Blob's parts in one Uint8Array: strings as UTF-8, buffers / typed arrays /
/// DataViews as they are (the prelude copied them one byte at a time into a JS array: 1.7 s for
/// a blob of bbc.com in QEMU).
fn join_bytes(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let items: Vec<Value> = match arg(a, 0) {
        Value::Object(o) => match &vm.obj(o).kind {
            ObjKind::Array(v) => v.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    };
    let mut out: Vec<u8> = Vec::new();
    for v in &items {
        match v {
            Value::String(s) => out.extend_from_slice(s.as_str().as_bytes()),
            Value::Undefined | Value::Empty => {}
            other => match vm.buffer_source_bytes(other) {
                Some(b) => out.extend_from_slice(&b),
                None => {
                    let t = vm.to_rust_string(other)?;
                    out.extend_from_slice(t.as_bytes());
                }
            },
        }
    }
    let n = out.len() as u32;
    let buf = vm.new_array_buffer(out);
    Ok(Value::Object(vm.new_typed(1, buf, 0, n)))
}

fn alert(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let s = if arg(a, 0).is_undefined() { String::new() } else { vm.to_rust_string(&arg(a, 0))? };
    host(vm).out.alerts.push(s);
    Ok(Value::Undefined)
}

const CLIP_MAX: usize = 256 * 1024;

fn clip_write(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let s = vm.to_rust_string(&arg(a, 0))?;
    if s.len() > CLIP_MAX {
        return Ok(Value::Bool(false));
    }
    host(vm).out.clipboard = Some(s);
    Ok(Value::Bool(true))
}


fn set_upgrading(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    host(vm).upgrading = node_of(vm, &arg(a, 0)).unwrap_or(NONE);
    Ok(Value::Undefined)
}

fn ready_state(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    Ok(Value::str(host(vm).ready_state))
}

fn submit_form(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    if let Some(f) = node_of(vm, &arg(a, 0)) {
        let sub = node_of(vm, &arg(a, 1)).unwrap_or(NONE);
        host(vm).out.form_submit = Some((f, sub));
    }
    Ok(Value::Undefined)
}

fn user_agent(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    Ok(Value::string(host(vm).user_agent.clone()))
}

/// Parses HTML into a detached <html> element (DOMParser).
fn parse_html(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let src = vm.to_rust_string(&arg(a, 0))?;
    let h = host(vm);
    let html = h.doc.create_element("html");
    let head = h.doc.create_element("head");
    let body = h.doc.create_element("body");
    h.doc.append_child(html, head);
    h.doc.append_child(html, body);
    crate::html::parse_fragment(&mut host(vm).doc, body, &src);
    // move head-ish elements
    let h = host(vm);
    let kids: Vec<NodeId> = h.doc.children(body).collect();
    for k in kids {
        if matches!(h.doc.tag(k), "title" | "meta" | "link" | "style" | "base") {
            h.doc.append_child(head, k);
        }
    }
    Ok(wrap(vm, html))
}

fn node_name(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    match node_of(vm, &arg(a, 0)) {
        Some(n) => Ok(Value::string(String::from(host(vm).doc.tag(n)))),
        None => Ok(Value::str("")),
    }
}

fn is_node(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    Ok(Value::Bool(node_of(vm, &arg(a, 0)).is_some()))
}

/// [[name, value], ...] of a form's successful controls (FormData)
fn form_data(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let Some(form) = node_of(vm, &arg(a, 0)) else { return Ok(Value::Object(vm.new_array(Vec::new()))) };
    let h = host(vm);
    let fields: Vec<NodeId> = h.doc.descendants(form).filter(|&d| matches!(h.doc.tag(d), "input" | "select" | "textarea")).collect();
    let mut pairs = Vec::new();
    for f in fields {
        let Some(e) = h.doc.element(f) else { continue };
        if e.has_attr("disabled") {
            continue;
        }
        let name = String::from(e.attr("name").unwrap_or(""));
        if name.is_empty() {
            continue;
        }
        let ty = e.attr("type").unwrap_or("text").to_ascii_lowercase();
        if (ty == "checkbox" || ty == "radio") && !e.checked.unwrap_or_else(|| e.has_attr("checked")) {
            continue;
        }
        if matches!(ty.as_str(), "submit" | "button" | "reset" | "image" | "file") {
            continue;
        }
        let v = super::node::element_value(h, f);
        pairs.push((name, v));
    }
    let mut out = Vec::new();
    for (k, v) in pairs {
        let p = vm.new_array(alloc::vec![Value::string(k), Value::string(v)]);
        out.push(Value::Object(p));
    }
    Ok(Value::Object(vm.new_array(out)))
}

fn focused(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    let f = host(vm).focus;
    Ok(wrap(vm, f))
}

#[allow(dead_code)]
fn unused(_k: ObjKind) {}

// ------------------------------------------------------------------ crypto (see webcrypto.rs)
// None of these may log an argument: they are keys, passwords and secret text.

fn bytes_out(vm: &mut Vm, bytes: Vec<u8>) -> Value {
    let n = bytes.len() as u32;
    let buf = vm.new_array_buffer(bytes);
    Value::Object(vm.new_typed(1, buf, 0, n))
}

fn bytes_arg(vm: &Vm, v: &Value) -> Vec<u8> {
    vm.buffer_source_bytes(v).unwrap_or_default()
}

/// `__random(n)` -> Uint8Array of n random bytes (n <= 65536, as getRandomValues allows).
fn random_bytes(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let n = vm.to_int(&arg(a, 0))?;
    let n = if n > 0.0 { (n as usize).min(65536) } else { 0 };
    let mut out = alloc::vec![0u8; n];
    webcrypto::random_fill(&mut out);
    Ok(bytes_out(vm, out))
}

/// `__digest(hash, data)` -> Uint8Array, null for an unknown hash.
fn crypto_digest(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let name = vm.to_rust_string(&arg(a, 0))?;
    let Some(h) = webcrypto::Hash::parse(&name) else { return Ok(Value::Null) };
    let data = bytes_arg(vm, &arg(a, 1));
    Ok(bytes_out(vm, webcrypto::digest(h, &data)))
}

/// `__hmac(hash, key, data)` -> Uint8Array, null for an unknown hash.
fn crypto_hmac(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let name = vm.to_rust_string(&arg(a, 0))?;
    let Some(h) = webcrypto::Hash::parse(&name) else { return Ok(Value::Null) };
    let key = bytes_arg(vm, &arg(a, 1));
    let data = bytes_arg(vm, &arg(a, 2));
    Ok(bytes_out(vm, webcrypto::hmac(h, &key, &data)))
}

/// `__kdf(kind, hash, key, salt, info | iterations, bytes)` -> Uint8Array or null.
/// kind = "PBKDF2" | "HKDF".
fn crypto_kdf(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let kind = vm.to_rust_string(&arg(a, 0))?;
    let name = vm.to_rust_string(&arg(a, 1))?;
    let Some(h) = webcrypto::Hash::parse(&name) else { return Ok(Value::Null) };
    let key = bytes_arg(vm, &arg(a, 2));
    let salt = bytes_arg(vm, &arg(a, 3));
    let len = vm.to_int(&arg(a, 5))?;
    if !(0.0..=65536.0).contains(&len) {
        return Ok(Value::Null);
    }
    let out = if kind == "PBKDF2" {
        let it = vm.to_int(&arg(a, 4))?;
        // a page cannot keep the script task busy for minutes
        if !(1.0..=5_000_000.0).contains(&it) {
            return Ok(Value::Null);
        }
        Some(webcrypto::pbkdf2(h, &key, &salt, it as u32, len as usize))
    } else {
        let info = bytes_arg(vm, &arg(a, 4));
        webcrypto::hkdf(h, &key, &salt, &info, len as usize)
    };
    Ok(match out {
        Some(o) => bytes_out(vm, o),
        None => Value::Null,
    })
}

/// `__aes(mode, encrypt, key, iv, data, aad, n)` -> Uint8Array, or null when the key /
/// iv is unusable or the data does not check out. mode = "GCM" (n = tag bytes) | "CBC" |
/// "CTR" (n = counter bits) | "KW".
fn crypto_aes(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let mode = vm.to_rust_string(&arg(a, 0))?;
    let encrypt = arg(a, 1).truthy();
    let key = bytes_arg(vm, &arg(a, 2));
    let iv = bytes_arg(vm, &arg(a, 3));
    let data = bytes_arg(vm, &arg(a, 4));
    let aad = bytes_arg(vm, &arg(a, 5));
    let n = vm.to_int(&arg(a, 6))?;
    let n = if n > 0.0 { n as usize } else { 0 };
    let out = match mode.as_str() {
        "GCM" => webcrypto::aes_gcm(encrypt, &key, &iv, &data, &aad, n),
        "CBC" => webcrypto::aes_cbc(encrypt, &key, &iv, &data),
        "CTR" => webcrypto::aes_ctr(&key, &iv, n as u32, &data),
        "KW" => webcrypto::aes_kw(encrypt, &key, &data),
        _ => None,
    };
    Ok(match out {
        Some(o) => bytes_out(vm, o),
        None => Value::Null,
    })
}
