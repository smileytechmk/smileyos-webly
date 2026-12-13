//! Dedicated Web Workers (W1): `new Worker(url)` runs the script in a realm of its own (its
//! own VM, like a frame's: `realms.rs`) with no document and no window - its global is a
//! `DedicatedWorkerGlobalScope` (`self`, `postMessage`, `onmessage`, `importScripts`,
//! `close`, timers, `fetch`, `XMLHttpRequest`, `crypto`).
//!
//! The realm that makes a worker owns it (a worker made in a frame realm is a kid of that
//! realm, a worker in a worker one of the worker). The Worker object and the worker's global
//! are the two ends of a MessagePort pair: messages go through the page's `Script` like every
//! message between realms (structured clone), and wait there until the worker's script ran.
//!
//! The worker's script comes from the realm that made it (`blob:` / `data:`, no network) or
//! is loaded like a frame's script file (`ReqKind::Parser`). `importScripts` is synchronous:
//! the literal addresses in a worker's code are loaded before it runs (`ReqKind::Import`),
//! others through the host's `SyncFetch` when it has one (`Script::set_sync_fetch`), else
//! they fail with a NetworkError (logged).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;

use smiley_js::object::CallInfo;
use smiley_js::value::Value;
use smiley_js::vm::{JsResult, Vm};

use super::clone::Cloned;
use super::loader::Loader;
use super::realms::{Kid, Post, WorkerKid, WorkerSpawn};
use super::{arg, host, host_ref, str_val, PageCtx, Script};
use crate::dom::{Document, NONE};

/// Workers one realm may run at once.
pub const MAX_WORKERS: usize = 4;
/// `importScripts` sources loaded ahead per worker.
pub const MAX_IMPORTS: usize = 16;
/// A message for a worker that never starts is dropped after this long (ms).
const HOLD_MS: f64 = 15_000.0;

pub fn init(vm: &mut Vm) {
    let g = vm.global;
    let fns: &[(&str, u32, smiley_js::NativeFn)] = &[
        ("__workerNew", 5, worker_new),
        ("__workerEnd", 1, worker_end),
        ("__workerClose", 0, worker_close),
        ("__importSync", 1, import_sync),
        ("__runScript", 2, run_script),
    ];
    for (n, l, f) in fns {
        super::def_method(vm, g, n, *l, *f, 0);
    }
}

fn diag(vm: &Vm, m: &str) {
    if let Some(f) = vm.host_ref::<super::DomHost>().and_then(|h| h.diag) {
        f(1, m);
    }
}

/// `__workerNew(url, code, module, name, blobs)`: a worker for this realm (made at its
/// `Script`'s next tick) -> [its realm, the Worker object's port, the worker's port].
fn worker_new(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let url = vm.to_rust_string(&arg(a, 0))?;
    let code = if arg(a, 1).is_nullish() { None } else { Some(vm.to_rust_string(&arg(a, 1))?) };
    let module = arg(a, 2).truthy();
    let name = vm.to_rust_string(&arg(a, 3))?;
    // the blob: addresses of this realm (a worker importScripts / fetches them)
    let blobs = super::clone::clone_out(vm, &arg(a, 4), &[]).unwrap_or(Cloned::Undef);
    let realm = super::realms::new_realm_id();
    let (mine, theirs) = (super::realms::new_port_id(), super::realms::new_port_id());
    let h = host(vm);
    let me = h.realm;
    let what = if code.is_some() { "its script from this page" } else { "its script loaded" };
    let line = alloc::format!("FRAMEDIAG [{}] new Worker({}{}): realm {}, {}", crate::url::host(&h.url), crate::netdiag::log_url(&url), if module { ", module" } else { "" }, realm, what);
    h.out.port_homes.push((mine, me));
    h.out.port_homes.push((theirs, realm));
    h.worker_spawns.push(WorkerSpawn { realm, url, code, module, name, blobs, self_pid: theirs, owner_pid: mine });
    diag(vm, &line);
    let arr = vm.new_array(alloc::vec![Value::Number(realm as f64), Value::Number(mine as f64), Value::Number(theirs as f64)]);
    Ok(Value::Object(arr))
}

/// `__workerEnd(realm)`: `worker.terminate()`.
fn worker_end(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let r = vm.to_number(&arg(a, 0))?;
    if r.is_finite() && r > 0.0 {
        host(vm).worker_ends.push(r as u32);
    }
    Ok(Value::Undefined)
}

/// `__workerClose()`: `self.close()` in a worker.
fn worker_close(vm: &mut Vm, _i: &CallInfo, _a: &[Value]) -> JsResult<Value> {
    host(vm).worker_close = true;
    Ok(Value::Undefined)
}

/// `__importSync(url)`: the source of a script a worker imports (null = it could not be
/// loaded): loaded ahead, else through the host's synchronous load.
fn import_sync(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let url = vm.to_rust_string(&arg(a, 0))?;
    let h = host(vm);
    if let Some(v) = h.imports.get(&url) {
        return Ok(match v {
            Some(t) => Value::string(t.clone()),
            None => Value::Null,
        });
    }
    let (from, sync) = (h.url.clone(), h.sync_fetch);
    // (a blob: worker's host is the one inside its address)
    let label = String::from(crate::url::host(from.strip_prefix("blob:").unwrap_or(&from)));
    let Some(f) = sync else {
        diag(vm, &alloc::format!("FRAMEDIAG [worker {}] importScripts({}): not loaded ahead, and this browser cannot wait for it", label, crate::netdiag::log_url(&url)));
        return Ok(Value::Null);
    };
    let got = f(&url, &from);
    diag(vm, &alloc::format!("FRAMEDIAG [worker {}] importScripts({}): not loaded ahead, loaded now: {}", label, crate::netdiag::log_url(&url), match &got {
        Some(b) => alloc::format!("{} KB", b.len() / 1024),
        None => String::from("failed"),
    }));
    let text = got.map(|b| String::from(crate::encoding::decode(&b, "")));
    host(vm).imports.insert(url, text.clone());
    Ok(match text {
        Some(t) => Value::string(t),
        None => Value::Null,
    })
}

/// `__runScript(code, url)`: runs an imported script at the worker's top level (its errors
/// go to the caller of `importScripts`).
fn run_script(vm: &mut Vm, _i: &CallInfo, a: &[Value]) -> JsResult<Value> {
    let code = vm.to_rust_string(&arg(a, 0))?;
    let file = vm.to_rust_string(&arg(a, 1))?;
    vm.eval_script(&code, &file)?;
    Ok(Value::Undefined)
}

/// The string literals of the `importScripts(...)` calls in `code` (what a worker will import
/// for sure: loaded before its script runs).
pub fn import_literals(code: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let b = code.as_bytes();
    let key = b"importScripts(";
    let mut i = 0;
    while let Some(p) = b[i..].windows(key.len()).position(|w| w == key) {
        let mut j = i + p + key.len();
        loop {
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            let Some(&q) = b.get(j) else { break };
            if !matches!(q, b'"' | b'\'' | b'`') {
                break;
            }
            let start = j + 1;
            let mut k = start;
            while k < b.len() && b[k] != q && b[k] != b'\n' {
                if b[k] == b'\\' || (q == b'`' && b[k] == b'$') {
                    // escapes / template parts: not a plain address
                    k = b.len();
                    break;
                }
                k += 1;
            }
            if k >= b.len() || b[k] != q {
                break;
            }
            if let Ok(s) = core::str::from_utf8(&b[start..k]) {
                if !s.is_empty() && out.len() < MAX_IMPORTS && !out.iter().any(|o| o == s) {
                    out.push(String::from(s));
                }
            }
            j = k + 1;
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if b.get(j) == Some(&b',') {
                j += 1;
                continue;
            }
            break;
        }
        i = i + p + key.len();
    }
    out
}

impl Script {
    /// Makes the workers this realm asked for and ends the ones it terminated (called at the
    /// start of each tick).
    pub(crate) fn sync_workers(&mut self, doc: &mut Document, ctx: &PageCtx) {
        let (spawns, ends) = {
            let h = host(&mut self.vm);
            if h.worker_spawns.is_empty() && h.worker_ends.is_empty() {
                (Vec::new(), Vec::new())
            } else {
                (core::mem::take(&mut h.worker_spawns), core::mem::take(&mut h.worker_ends))
            }
        };
        for r in ends {
            if let Some(i) = self.kids.iter().position(|k| k.realm == r && k.worker.is_some()) {
                let k = self.kids.remove(i);
                let line = alloc::format!("[workers] worker {} ended (terminate)", k.realm);
                self.note(1, &line);
            } else if let Some(a) = self.away.iter().find(|a| a.realm == r) {
                // on another core (MC2): dropped when it comes back
                a.lent.kill.store(true, core::sync::atomic::Ordering::Relaxed);
            }
        }
        for w in spawns {
            self.spawn_worker(doc, ctx, w);
        }
        // workers that called close()
        let mut i = 0;
        while i < self.kids.len() {
            if self.kids[i].worker.is_some() && host_ref(&self.kids[i].script.vm).worker_close {
                let k = self.kids.remove(i);
                let line = alloc::format!("[workers] worker {} closed itself", k.realm);
                self.note(1, &line);
                continue;
            }
            i += 1;
        }
    }

    fn spawn_worker(&mut self, doc: &mut Document, ctx: &PageCtx, w: WorkerSpawn) {
        let owner_url = host_ref(&self.vm).url.clone();
        if self.kids.iter().filter(|k| k.worker.is_some()).count() >= MAX_WORKERS {
            let line = alloc::format!("[workers] {}: more than {} workers, this one does not run", crate::netdiag::log_url(&w.url), MAX_WORKERS);
            self.note(2, &line);
            self.worker_error(doc, ctx, w.owner_pid, "Too many workers");
            return;
        }
        let (top_url, top_base) = {
            let h = host_ref(&self.vm);
            (h.top_url.clone(), h.top_base.clone())
        };
        let cfg = self.cfg;
        // a document of its own that nothing shows (the prelude needs one; scripts see none)
        let root = doc.create_document();
        let mut s = Script::build(&w.url, &w.url, (0.0, 0.0), cfg.now_fn, w.realm, root, 0, &top_url, &top_base, Some(&mut *doc));
        s.cfg = cfg;
        if let Some(f) = cfg.mem_low {
            s.vm.mem_low = Some(f);
        }
        // as many objects as a frame's realm: a worker is where a page puts its heavy work
        s.vm.max_objs = cfg.max_objs;
        s.vm.on_slice = self.vm.on_slice;
        s.vm.on_pause = self.vm.on_pause;
        s.vm.on_gc = self.vm.on_gc;
        s.vm.prof.clock_us = self.vm.prof.clock_us;
        if let Some(f) = cfg.diag {
            s.set_diag(f);
        }
        if let Some(f) = cfg.sync_fetch {
            s.set_sync_fetch(f);
        }
        host(&mut s.vm).is_worker = true;
        // its global becomes a worker's (no window / document), with the page's blob: addresses
        let wctx = PageCtx { layout: None, styles: None, viewport: (0.0, 0.0), scroll: (0.0, 0.0), now: ctx.now, reflow: None, style_key: 0 };
        let (spid, opid, name, blobs) = (w.self_pid, w.owner_pid, w.name.clone(), w.blobs.clone());
        s.with(doc, &wctx, |vm| {
            vm.begin_task(super::WORKER_BUDGET);
            let b = super::clone::clone_in(vm, &blobs, &mut |_vm, _id| Value::Null);
            Script::call_global(vm, "__workerScope", &[Value::Number(spid as f64), Value::Number(opid as f64), str_val(&name), b]);
            vm.run_jobs();
        });
        let mut imports: Vec<(String, u8)> = Vec::new();
        if let Some(code) = w.code.as_deref() {
            add_imports(&mut imports, &w.url, code);
        }
        let loader = Loader::single(if w.code.is_some() { None } else { Some(w.url.clone()) }, w.code, w.module);
        let line = alloc::format!(
            "[workers] {} runs in realm {}{}",
            crate::netdiag::log_url(&w.url),
            w.realm,
            if imports.is_empty() { String::new() } else { alloc::format!(" ({} imports loaded first)", imports.len()) }
        );
        self.note(1, &line);
        let now = (cfg.now_fn)();
        self.kids.push(Kid {
            realm: w.realm,
            iframe: NONE,
            root,
            url: w.url,
            origin_url: owner_url,
            script: Box::new(s),
            loader,
            origin: (0.0, 0.0),
            viewport: (0.0, 0.0),
            loaded: false,
            started: now,
            worker: Some(WorkerKid { self_pid: w.self_pid, owner_pid: w.owner_pid, imports, errors_seen: 0 }),
        });
    }

    /// `error` at the Worker object (port `pid`) of this realm.
    pub(crate) fn worker_error(&mut self, doc: &mut Document, ctx: &PageCtx, pid: u32, msg: &str) {
        self.with(doc, ctx, |vm| {
            Script::call_global(vm, "__onWorkerError", &[Value::Number(pid as f64), str_val(msg)]);
            vm.run_jobs();
        });
    }

    /// 0 = no such realm (here or below), 1 = a worker whose script has not run yet, 2 = ready.
    pub(crate) fn realm_state(&self, r: u32) -> u8 {
        if r == self.realm() {
            return 2;
        }
        if self.away.iter().any(|a| a.realm == r) {
            // on another core (MC2): its messages wait for its return
            return 1;
        }
        for k in &self.kids {
            if k.realm == r {
                return if k.worker.is_some() && !k.loader.done() { 1 } else { 2 };
            }
            let s = k.script.realm_state(r);
            if s != 0 {
                return s;
            }
        }
        0
    }

    /// True when post `p` must wait: its port's realm is not there yet (a worker made at the
    /// next tick) or has not run its script.
    pub(crate) fn post_waits(&self, p: &Post) -> bool {
        if p.to_port == 0 {
            return false;
        }
        match self.ports.get(&p.to_port) {
            Some(&r) => self.realm_state(r) != 2,
            None => true,
        }
    }

    /// Held messages that waited too long (their realm never came) are dropped (logged).
    pub(crate) fn expire_held(&mut self, now: f64) {
        let before = self.held.len();
        self.held.retain(|(_, t)| now - *t < HOLD_MS);
        let gone = before - self.held.len();
        if gone > 0 {
            if let Some(f) = host_ref(&self.vm).diag {
                f(1, &alloc::format!("FRAMEDIAG {} message(s) for a realm that never started: dropped", gone));
            }
        }
    }

    /// Before a worker's script runs: the imports it names are loaded (requests of the worker's
    /// realm, `ReqKind::Import`). True = all there (the script may run).
    pub(crate) fn worker_imports_ready(&mut self, i: usize) -> bool {
        let k = &mut self.kids[i];
        let Some(w) = k.worker.as_mut() else { return true };
        let h = host(&mut k.script.vm);
        for (idx, (url, st)) in w.imports.iter_mut().enumerate() {
            if *st == 0 {
                *st = 1;
                let id = h.next_req;
                h.next_req += 1;
                h.out.requests.push(super::NetRequest { id, method: String::from("GET"), url: url.clone(), headers: Vec::new(), body: None, kind: super::ReqKind::Import(idx), from: String::new() });
            }
        }
        w.imports.iter().all(|(_, st)| *st == 2)
    }

    /// An import of worker kid `i` arrived (`None` = failed): kept for its `importScripts`, and
    /// the literal imports in it are loaded too.
    pub(crate) fn worker_import_arrived(&mut self, i: usize, idx: usize, body: Option<String>) {
        let k = &mut self.kids[i];
        let Some(w) = k.worker.as_mut() else { return };
        let Some((url, st)) = w.imports.get_mut(idx) else { return };
        *st = 2;
        let url = url.clone();
        if let Some(t) = body.as_deref() {
            add_imports(&mut w.imports, &url, t);
        }
        host(&mut k.script.vm).imports.insert(url, body);
    }

    /// The worker's own script file arrived: the literal imports in it are loaded first.
    pub(crate) fn worker_script_arrived(&mut self, i: usize, code: &str) {
        let k = &mut self.kids[i];
        let url = k.url.clone();
        if let Some(w) = k.worker.as_mut() {
            add_imports(&mut w.imports, &url, code);
        }
    }

    /// After a tick of worker kid `i`: its errors become `error` events at its Worker object.
    pub(crate) fn worker_report(&mut self, doc: &mut Document, ctx: &PageCtx, i: usize) {
        let (pid, failed, errs) = {
            let k = &self.kids[i];
            let Some(w) = k.worker.as_ref() else { return };
            if !k.loader.done() {
                return;
            }
            (w.owner_pid, k.loader.failed, k.script.errors)
        };
        let seen = self.kids[i].worker.as_ref().map(|w| w.errors_seen).unwrap_or(0);
        let msg = if failed > 0 && seen == 0 {
            Some("Failed to load the worker's script")
        } else if errs > seen {
            Some("Uncaught error in the worker")
        } else {
            None
        };
        if let Some(w) = self.kids[i].worker.as_mut() {
            w.errors_seen = errs.max(if failed > 0 { 1 } else { 0 }).max(seen);
        }
        if let Some(m) = msg {
            self.worker_error(doc, ctx, pid, m);
        }
    }
}

/// The literal `importScripts` addresses of `code` (resolved against `base`, http(s) only:
/// blob: / data: ones come from the worker's own realm) not in `list` yet.
fn add_imports(list: &mut Vec<(String, u8)>, base: &str, code: &str) {
    for lit in import_literals(code) {
        if list.len() >= MAX_IMPORTS {
            break;
        }
        let u = crate::url::resolve(base, &lit);
        let low = u.to_ascii_lowercase();
        if !(low.starts_with("http://") || low.starts_with("https://")) {
            continue;
        }
        if !list.iter().any(|(x, _)| *x == u) {
            list.push((u, 0));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_imports() {
        let code = r#"importScripts("a.js", 'https://x.org/b.js'); importScripts(base + "c.js"); importScripts(`t.js`, `${x}.js`); importScripts( "d\".js" )"#;
        assert_eq!(import_literals(code), ["a.js", "https://x.org/b.js", "t.js"]);
        let mut list = Vec::new();
        add_imports(&mut list, "https://w.org/dir/worker.js", code);
        assert_eq!(list.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["https://w.org/dir/a.js", "https://x.org/b.js", "https://w.org/dir/t.js"]);
        add_imports(&mut list, "https://w.org/dir/worker.js", "importScripts('a.js')");
        assert_eq!(list.len(), 3);
    }
}
