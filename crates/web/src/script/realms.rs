//! Script realms of embedded pages (F2): a frame whose document has `<script>`s runs them in
//! a JS world of its own (its own VM: window, globals, built-ins), as browsers do. A
//! cross-origin frame never sees the page's objects; the two talk through `postMessage`
//! (structured clone, `clone.rs`) and `MessageChannel` ports.
//!
//! The page's `Script` owns the realms of the frames in its document, each of those owns the
//! realms of the frames in its own document (frames nest). The host keeps talking to the
//! page's `Script` only: its requests come out of the page's outbox (with `NetRequest::from`
//! = the frame's address, for Origin / Referer), answers go back through `Script::complete`
//! (routed by request id), user events through `Script::dispatch` (routed by the realm the
//! target node is in), and frame navigations come out as `frames` navigations. Messages
//! between realms are routed by the top `Script` at the end of each call into it (they arrive
//! as a task, never inside the sender's).

use alloc::boxed::Box;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use smiley_js::value::Value;
use smiley_js::vm::Vm;

use super::clone::Cloned;
use super::loader::Loader;
use super::{host, host_ref, str_val, NetRequest, PageCtx, ReqKind, Script};
use crate::dom::{Document, NodeId, NONE};
use crate::frames;

/// Realm ids: unique in the whole process (0 = a page's own realm).
static NEXT_REALM: AtomicU32 = AtomicU32::new(1);
/// MessagePort ids for ports that cross realms.
static NEXT_PORT: AtomicU32 = AtomicU32::new(1);

/// At most this many frame realms under one realm (a page full of ad frames must not make a
/// VM per frame).
pub const MAX_KIDS: usize = 8;

pub fn new_port_id() -> u32 {
    NEXT_PORT.fetch_add(1, Ordering::Relaxed)
}

/// A new realm id (a frame's or a worker's).
pub fn new_realm_id() -> u32 {
    NEXT_REALM.fetch_add(1, Ordering::Relaxed)
}

/// What a realm hands to the realms it makes.
#[derive(Clone, Copy)]
pub struct KidCfg {
    pub mem_low: Option<fn(usize) -> bool>,
    pub max_objs: u32,
    pub diag: Option<fn(u8, &str)>,
    /// cookies for an address (`document.cookie` of frame documents); None = none
    pub cookies: Option<fn(&str) -> Vec<(String, String)>>,
    pub now_fn: fn() -> f64,
    /// the host's synchronous load (a worker's `importScripts` not loaded ahead)
    pub sync_fetch: Option<super::SyncFetch>,
    /// MC2: the host runs a closure on another core (true = taken).
    /// A worker's turn then runs there while this realm goes on (`try_offload`).
    pub offload: Option<Offload>,
}

/// The host's "run this on another core"; Err gives the closure back when it cannot now.
pub type Offload = fn(Box<dyn FnOnce() + Send>) -> Result<(), Box<dyn FnOnce() + Send>>;

/// A worker kid lent to another core for one job (MC2). The job writes `back` and `lines`,
/// then sets `done`; nobody reads them before `done` (Acquire).
pub struct Lent {
    pub done: AtomicBool,
    /// the page wants the worker gone: the job stops between turns and the kid is dropped
    pub kill: AtomicBool,
    back: core::cell::UnsafeCell<Option<Box<Kid>>>,
    lines: core::cell::UnsafeCell<Vec<(u8, String)>>,
    /// the kid's `loaded` flipped in the job (its "scripts done" line is written by the page)
    just_loaded: AtomicBool,
}
unsafe impl Sync for Lent {}
unsafe impl Send for Lent {}

/// A kid is `Send` only while it is lent: nothing else touches it until `done`.
struct SendKid(Box<Kid>);
unsafe impl Send for SendKid {}

/// What the page keeps about a lent worker kid.
pub struct Away {
    pub realm: u32,
    pub(crate) lent: Arc<Lent>,
    /// network answers for its requests that came while it was away (replayed on return)
    pending: Vec<(NetRequest, super::NetResponse)>,
    since: f64,
}

/// A job on another core runs at most this long in one go (then the page offloads it again
/// when its work is due): keeps a worker's turns and the page's view of it in step.
const AWAY_TURN_MS: f64 = 1000.0;
/// A page that goes away waits this long for its workers' jobs (a job whose core faulted
/// never ends: then the kid is left to it).
const JOIN_MAX_MS: f64 = 10_000.0;

/// A worker a realm asked for (`new Worker`), made by its `Script` at the next tick
/// (`workers.rs`).
#[derive(Clone)]
pub struct WorkerSpawn {
    pub realm: u32,
    pub url: String,
    /// its script, when the realm had it (`blob:` / `data:`); None = load `url`
    pub code: Option<String>,
    pub module: bool,
    pub name: String,
    /// the realm's blob: addresses (array of [url, bytes, type])
    pub blobs: Cloned,
    /// the port of the worker's global / of the Worker object
    pub self_pid: u32,
    pub owner_pid: u32,
}

/// What a worker kid has that a frame kid does not.
pub struct WorkerKid {
    pub self_pid: u32,
    pub owner_pid: u32,
    /// `importScripts` addresses loaded before its script runs: (url, 0 queued / 1 loading /
    /// 2 here)
    pub imports: Vec<(String, u8)>,
    /// errors already reported to the Worker object
    pub errors_seen: u32,
}

/// A message on its way to another realm: to a window (a browsing context: 0 = the page,
/// else its iframe) or to a MessagePort another realm holds (`to_port` != 0).
#[derive(Clone, Debug)]
pub struct Post {
    pub to_ctx: u32,
    pub to_port: u32,
    pub data: Cloned,
    /// "*", "/" (the sender's own origin) or an origin
    pub target_origin: String,
    pub from_ctx: u32,
    pub from_origin: String,
    pub from_realm: u32,
    /// transferred ports: (port id, id of its other end)
    pub ports: Vec<(u32, u32)>,
    /// the other ends of transferred ports, which stay with the sender
    pub kept: Vec<u32>,
}

/// The realm of one frame document.
pub struct Kid {
    pub realm: u32,
    pub iframe: NodeId,
    /// the document (a new document in the frame = a new realm)
    pub root: NodeId,
    pub url: String,
    /// the address whose origin the document has (`about:` frames: the one around them)
    pub origin_url: String,
    pub script: Box<Script>,
    pub loader: Loader,
    /// where the frame's viewport is on the page, and its size (from the last layout)
    pub origin: (f32, f32),
    pub viewport: (f32, f32),
    /// its scripts ran and its `load` fired
    pub loaded: bool,
    pub started: f64,
    /// a worker (no frame: `iframe` is NONE)
    pub worker: Option<WorkerKid>,
}

impl Kid {
    /// The context calls into the frame's realm run with.
    pub fn ctx<'a>(&self, outer: &PageCtx<'a>) -> PageCtx<'a> {
        PageCtx { layout: outer.layout, styles: outer.styles, viewport: self.viewport, scroll: (0.0, 0.0), now: outer.now, reflow: outer.reflow, style_key: 0 }
    }

    /// "frame <host>" / "worker <host>": how its log lines start.
    fn tag(&self) -> String {
        let l = self.label();
        if self.worker.is_some() {
            l
        } else {
            alloc::format!("frame {}", l)
        }
    }

    fn label(&self) -> String {
        if self.worker.is_some() {
            return alloc::format!("worker {}", crate::url::host(&self.origin_url));
        }
        let h = crate::url::host(&self.url);
        if h.is_empty() {
            String::from(if self.url.starts_with("about:") { self.url.as_str() } else { "frame" })
        } else {
            String::from(h)
        }
    }
}

/// The frame's viewport on the page: (origin, size). From the last layout (the frame's own
/// `<html>` box sits at the iframe's content box), else the iframe's size attributes.
fn geometry(doc: &Document, ctx: &PageCtx, iframe: NodeId, root: NodeId) -> ((f32, f32), (f32, f32)) {
    use crate::css::values::fmax;
    if let Some(lr) = ctx.layout {
        let el = doc.doc_element_of(root);
        let fr = lr.rect_of(iframe);
        let er = if el != NONE { lr.rect_of(el) } else { None };
        match (fr, er) {
            (Some(f), Some(e)) => {
                let ix = fmax(0.0, e.0 - f.0);
                let iy = fmax(0.0, e.1 - f.1);
                return ((e.0, e.1), (fmax(0.0, f.2 - 2.0 * ix), fmax(0.0, f.3 - 2.0 * iy)));
            }
            (Some(f), None) => return ((f.0, f.1), (f.2, f.3)),
            _ => {}
        }
    }
    let (w, h) = frames::frame_size_attr(doc, iframe);
    ((0.0, 0.0), (w.unwrap_or(300.0), h.unwrap_or(150.0)))
}

/// Event coordinates for a frame: `init` is in the coordinates of the realm that forwards it
/// (`origin` = where that realm's viewport is on the page, `scroll` = its scroll), the frame's
/// viewport is at `kid_origin` on the page.
fn frame_init(init: &[(&str, Value)], scroll: (f32, f32), origin: (f32, f32), kid_origin: (f32, f32)) -> Vec<(&'static str, Value)> {
    let dx = (scroll.0 + origin.0 - kid_origin.0) as f64;
    let dy = (scroll.1 + origin.1 - kid_origin.1) as f64;
    let mut out: Vec<(&'static str, Value)> = Vec::new();
    let client = |k: &str| init.iter().find(|(n, _)| *n == k).and_then(|(_, v)| if let Value::Number(n) = v { Some(*n) } else { None });
    let (cx, cy) = (client("clientX"), client("clientY"));
    for (k, v) in init {
        let key: &'static str = match *k {
            "clientX" => "clientX",
            "clientY" => "clientY",
            "pageX" => "pageX",
            "pageY" => "pageY",
            "x" => "x",
            "y" => "y",
            "screenX" => "screenX",
            "screenY" => "screenY",
            "offsetX" => "offsetX",
            "offsetY" => "offsetY",
            "button" => "button",
            "buttons" => "buttons",
            "detail" => "detail",
            "key" => "key",
            "code" => "code",
            "keyCode" => "keyCode",
            "which" => "which",
            "charCode" => "charCode",
            "shiftKey" => "shiftKey",
            "ctrlKey" => "ctrlKey",
            "altKey" => "altKey",
            "metaKey" => "metaKey",
            "repeat" => "repeat",
            "deltaX" => "deltaX",
            "deltaY" => "deltaY",
            "deltaZ" => "deltaZ",
            "deltaMode" => "deltaMode",
            "inputType" => "inputType",
            "data" => "data",
            "pointerId" => "pointerId",
            "pointerType" => "pointerType",
            "isPrimary" => "isPrimary",
            "width" => "width",
            "height" => "height",
            "pressure" => "pressure",
            _ => continue,
        };
        let v = match (key, v) {
            ("clientX" | "x", Value::Number(n)) => Value::Number(n + dx - scroll.0 as f64),
            ("clientY" | "y", Value::Number(n)) => Value::Number(n + dy - scroll.1 as f64),
            // a frame does not scroll (yet): its page coordinates are its client ones
            ("pageX", Value::Number(_)) => Value::Number(cx.map(|c| c + dx - scroll.0 as f64).unwrap_or(0.0)),
            ("pageY", Value::Number(_)) => Value::Number(cy.map(|c| c + dy - scroll.1 as f64).unwrap_or(0.0)),
            _ => v.clone(),
        };
        out.push((key, v));
    }
    out
}

impl Script {
    /// The realm this `Script` runs (0 = a page's own).
    pub fn realm(&self) -> u32 {
        host_ref(&self.vm).realm
    }

    /// Frame realms below this one (whole tree).
    pub fn frame_realms(&self) -> usize {
        self.kids.iter().map(|k| 1 + k.script.frame_realms()).sum()
    }

    /// True if realm `r` is one of the frame realms below this one.
    pub(crate) fn holds(&self, r: u32) -> bool {
        self.kids.iter().any(|k| k.realm == r || k.script.holds(r))
    }

    /// Index of the kid that is realm `r` or holds it.
    pub(crate) fn kid_toward(&self, r: u32) -> Option<usize> {
        self.kids.iter().position(|k| k.realm == r || k.script.holds(r))
    }

    /// The kid that is realm `r` (anywhere below).
    pub(crate) fn kid_mut(&mut self, r: u32) -> Option<&mut Kid> {
        if let Some(i) = self.kids.iter().position(|k| k.realm == r) {
            return Some(&mut self.kids[i]);
        }
        self.kids.iter_mut().find_map(|k| k.script.kid_mut(r))
    }

    /// Makes realms for the frame documents (in documents this realm handles) that have
    /// scripts; drops the realms whose frame left the page or shows another document.
    pub(crate) fn sync_kids(&mut self, doc: &mut Document, ctx: &PageCtx) {
        self.sync_workers(doc, ctx);
        if self.kids.is_empty() && doc.frames.is_empty() {
            return;
        }
        let me = self.realm();
        let mut i = 0;
        while i < self.kids.len() {
            let k = &self.kids[i];
            let alive = k.worker.is_some() || (doc.is_connected(k.iframe) && doc.frames.get(&k.iframe).map(|f| f.root == k.root && f.realm == k.realm).unwrap_or(false));
            if alive {
                i += 1;
                continue;
            }
            let k = self.kids.remove(i);
            let line = alloc::format!("[frames] scripts of {} stopped (the frame left or shows another page)", crate::netdiag::log_url(&k.url));
            self.note(1, &line);
            drop_kid(doc, k);
        }
        if doc.frames.is_empty() {
            return;
        }
        // frames not looked at yet (a new document: a new root)
        let cands: Vec<(NodeId, NodeId)> = doc.frames.iter().filter(|(_, f)| f.realm == 0 && f.writing.is_none()).map(|(&i, f)| (i, f.root)).collect();
        self.checked.retain(|c| cands.contains(c));
        for (ifr, root) in cands {
            if self.checked.contains(&(ifr, root)) {
                continue;
            }
            if !doc.is_connected(ifr) || frames::realm_of_node(doc, ifr) != me {
                continue;
            }
            self.checked.push((ifr, root));
            if !frames::has_scripts(doc, root) {
                continue;
            }
            if frames::scripts_blocked(doc, ifr) {
                let line = alloc::format!("[frames] {}: sandboxed frame, its scripts do not run", crate::netdiag::log_url(&doc.frames[&ifr].url));
                self.note(1, &line);
                continue;
            }
            if self.kids.len() >= MAX_KIDS {
                let line = alloc::format!("[frames] {}: too many frames with scripts ({}), this one's do not run", crate::netdiag::log_url(&doc.frames[&ifr].url), MAX_KIDS);
                self.note(2, &line);
                continue;
            }
            self.make_kid(doc, ctx, ifr, root);
        }
    }

    fn make_kid(&mut self, doc: &mut Document, ctx: &PageCtx, ifr: NodeId, root: NodeId) {
        let (top_url, top_base) = {
            let h = host_ref(&self.vm);
            (h.top_url.clone(), h.top_base.clone())
        };
        let url = doc.frames[&ifr].url.clone();
        let base = frames::base_of_doc(doc, root, &top_base);
        let origin_url = {
            let o = frames::doc_origin(doc, root, &top_url);
            if url.starts_with("about:") { o } else { url.clone() }
        };
        let (origin, viewport) = geometry(doc, ctx, ifr, root);
        let realm = NEXT_REALM.fetch_add(1, Ordering::Relaxed);
        let cfg = self.cfg;
        let mut s = Script::build(&url, &base, viewport, cfg.now_fn, realm, root, ifr, &top_url, &top_base, Some(&mut *doc));
        s.cfg = cfg;
        if let Some(f) = cfg.mem_low {
            s.vm.mem_low = Some(f);
        }
        s.vm.max_objs = cfg.max_objs;
        // the host's hooks of this realm's VM: long scripts hand the CPU back / keep the
        // network moving / stop when the page is left, as the page's do
        s.vm.on_slice = self.vm.on_slice;
        s.vm.on_pause = self.vm.on_pause;
        s.vm.on_gc = self.vm.on_gc;
        s.vm.prof.clock_us = self.vm.prof.clock_us;
        if let Some(f) = cfg.diag {
            s.set_diag(f);
        }
        if let Some(cf) = cfg.cookies {
            s.set_cookies(cf(&origin_url));
        }
        host(&mut s.vm).frame_origin = origin;
        let loader = Loader::collect_in(doc, root, &base);
        let n = loader.items.len();
        if let Some(f) = doc.frames.get_mut(&ifr) {
            f.realm = realm;
            f.realm_busy = true;
        }
        let line = alloc::format!("[frames] {} runs its own scripts ({} scripts, realm {}, {}x{})", crate::netdiag::log_url(&url), n, realm, viewport.0 as i32, viewport.1 as i32);
        self.note(1, &line);
        let now = (cfg.now_fn)();
        self.kids.push(Kid { realm, iframe: ifr, root, url, origin_url, script: Box::new(s), loader, origin, viewport, loaded: false, started: now, worker: None });
    }

    /// A console line of this realm (the host logs it).
    pub(crate) fn note(&mut self, lvl: u8, m: &str) {
        let h = host(&mut self.vm);
        if h.out.console.len() < 500 {
            h.out.console.push((lvl, String::from(m)));
        }
    }

}

impl Kid {
    /// One turn of this kid (frame or worker): its script files that are ready, then its
    /// timers / tasks. `lines` collects what the owner logs. true = its scripts just finished
    /// (`loaded` flipped now: the owner clears the frame's `realm_busy` and writes the line).
    /// Runs inline in `tick_kids`, or on another core for a worker (MC2, `try_offload`).
    pub(crate) fn turn(&mut self, doc: &mut Document, ctx: &PageCtx, budget_ms: f64, now_fn: fn() -> f64, may_run: bool, lines: &mut Vec<(u8, String)>) -> bool {
        let worker = self.worker.is_some();
        let kctx = self.ctx(ctx);
        let mut just_loaded = false;
        if !self.loader.done() {
            let want = self.loader.wanted(6);
            {
                let h = host(&mut self.script.vm);
                for (idx, url) in want {
                    let id = h.next_req;
                    h.next_req += 1;
                    h.out.requests.push(NetRequest { id, method: String::from("GET"), url, headers: Vec::new(), body: None, kind: ReqKind::Parser(idx), from: String::new() });
                }
            }
            let label = self.tag();
            let t0 = now_fn();
            if may_run {
                let script = &mut self.script;
                self.loader.run_ready(script, doc, &kctx, &mut |name, bytes, ok| {
                    let ms = now_fn() - t0;
                    if !ok || bytes >= 64 * 1024 || ms >= 100.0 || worker {
                        lines.push((1, alloc::format!("[{}] ran {} ({} KB): {} [{} ms]", label, crate::netdiag::log_url(name), bytes / 1024, if ok { "ok" } else { "ERROR" }, ms as u64)));
                    }
                });
            }
            if self.loader.done() && !self.loaded {
                self.loaded = true;
                just_loaded = true;
                let errs = self.script.errors;
                let what = if worker { "[workers] script of" } else { "[frames] scripts of" };
                let failed = if self.loader.failed > 0 { ", it did not load" } else { "" };
                lines.push((1, alloc::format!("{} {} done in {} ms, {} errors{}", what, crate::netdiag::log_url(&self.url), (now_fn() - self.started) as u64, errs, failed)));
            }
        }
        self.script.tick_budget_ms = budget_ms;
        self.script.tick(doc, &kctx);
        just_loaded
    }

    /// Work is due for this kid now (a timer, a tick that asked to go on, a script file ready).
    pub(crate) fn due(&self, now: f64) -> bool {
        let s = &self.script;
        let timer = s.tick_wait_ms >= 0.0 && now - s.ticked_at >= s.tick_wait_ms;
        let ready = !self.loader.done() && self.loader.items.iter().any(|it| it.st == super::loader::St::Ready);
        s.tick_more || timer || ready
    }
}

impl Script {
    /// MC2: worker kid `i` has work due and the host can run it on another core: the kid
    /// leaves `kids` for `away`, its turns run there (at most `AWAY_TURN_MS` in a row), and
    /// `reclaim_away` takes it back. false = not offloaded (runs inline as before).
    fn try_offload(&mut self, i: usize, doc: &mut Document, ctx: &PageCtx) -> bool {
        let Some(offload) = self.cfg.offload else { return false };
        if self.kids[i].worker.is_none() {
            return false;
        }
        let now = (self.cfg.now_fn)();
        if !self.kids[i].due(now) || !self.worker_imports_ready(i) {
            return false;
        }
        // what it asked for so far leaves with the page's outbox now
        self.absorb(doc, i);
        let realm = self.kids[i].realm;
        let lent = Arc::new(Lent { done: AtomicBool::new(false), kill: AtomicBool::new(false), back: core::cell::UnsafeCell::new(None), lines: core::cell::UnsafeCell::new(Vec::new()), just_loaded: AtomicBool::new(false) });
        let kid = SendKid(Box::new(self.kids.remove(i)));
        let job_lent = lent.clone();
        let now_fn = self.cfg.now_fn;
        let budget = self.tick_budget_ms.max(16.0);
        let job = move || {
            let kid = kid;
            let mut kid = kid.0;
            // a document of its own: a worker touches no node (its root stays in the page's)
            let mut doc = Document::new();
            let mut lines: Vec<(u8, String)> = Vec::new();
            let t0 = now_fn();
            let mut loaded = false;
            loop {
                let now = now_fn();
                let ctx = PageCtx { layout: None, styles: None, viewport: (0.0, 0.0), scroll: (0.0, 0.0), now, reflow: None, style_key: 0 };
                loaded |= kid.turn(&mut doc, &ctx, budget, now_fn, true, &mut lines);
                if job_lent.kill.load(Ordering::Relaxed) || !kid.script.tick_more || kid.script.out_of_memory() || now_fn() - t0 >= AWAY_TURN_MS {
                    break;
                }
            }
            // SAFETY: the owner reads `back` / `lines` only after `done` is set (Acquire)
            unsafe {
                *job_lent.back.get() = Some(kid);
                *job_lent.lines.get() = lines;
            }
            job_lent.just_loaded.store(loaded, Ordering::Relaxed);
            job_lent.done.store(true, Ordering::Release);
        };
        self.away.push(Away { realm, lent, pending: Vec::new(), since: now });
        match offload(Box::new(job)) {
            Ok(()) => {
                if let Some(d) = host_ref(&self.vm).diag {
                    d(1, &alloc::format!("FRAMEDIAG worker realm {} runs on another core", realm));
                }
            }
            Err(job) => {
                // no core free now: the same turn runs here, the kid comes straight back
                job();
                self.reclaim_away(doc, ctx);
            }
        }
        true
    }

    /// Lent kids whose job ended come back into `kids`: their lines, the answers that waited,
    /// the usual after-turn work (`worker_report`, out of memory, tick flags).
    fn reclaim_away(&mut self, doc: &mut Document, ctx: &PageCtx) {
        if self.away.is_empty() {
            return;
        }
        let mut j = 0;
        while j < self.away.len() {
            if !self.away[j].lent.done.load(Ordering::Acquire) {
                j += 1;
                continue;
            }
            let a = self.away.remove(j);
            // SAFETY: `done` was set after these were written, and the job is over
            let (kid, lines, just_loaded) = unsafe { ((*a.lent.back.get()).take(), core::mem::take(&mut *a.lent.lines.get()), a.lent.just_loaded.load(Ordering::Relaxed)) };
            for (lvl, l) in lines {
                self.note(lvl, &l);
            }
            let Some(kid) = kid else { continue };
            if a.lent.kill.load(Ordering::Relaxed) {
                let line = alloc::format!("[workers] worker {} ended (terminate)", a.realm);
                self.note(1, &line);
                drop_kid(doc, *kid);
                continue;
            }
            let ms = ((self.cfg.now_fn)() - a.since) as u64;
            if let Some(d) = host_ref(&self.vm).diag {
                d(1, &alloc::format!("FRAMEDIAG worker realm {} back from another core after {} ms", a.realm, ms));
            }
            self.kids.push(*kid);
            let i = self.kids.len() - 1;
            let _ = just_loaded;
            for (req, resp) in a.pending {
                self.complete_kid_at(i, doc, ctx, req, resp);
            }
            if self.after_turn(i, doc, ctx) {
                // removed (out of memory)
                continue;
            }
            // more work due = another job at the next tick
            if self.kids[i].due((self.cfg.now_fn)()) {
                self.tick_more = true;
            }
        }
    }

    /// After a kid's turn: the worker's error report, the out-of-memory stop, this realm's
    /// tick flags, and what the kid asked for. true = the kid was removed.
    fn after_turn(&mut self, i: usize, doc: &mut Document, ctx: &PageCtx) -> bool {
        if self.kids[i].worker.is_some() {
            self.worker_report(doc, ctx, i);
        }
        // a frame that ran out of memory stops (the page goes on)
        if self.kids[i].script.out_of_memory() {
            let k = self.kids.remove(i);
            let line = alloc::format!("[frames] scripts of {} stopped: out of memory", crate::netdiag::log_url(&k.url));
            self.note(2, &line);
            drop_kid(doc, k);
            return true;
        }
        let (more, wait) = (self.kids[i].script.tick_more, self.kids[i].script.tick_wait_ms);
        // (a frame script that arrived and waits for its turn: the next tick runs it)
        let ready = self.kids[i].loader.items.iter().any(|it| it.st == super::loader::St::Ready);
        if more || (!self.kids[i].loader.done() && ready) {
            self.tick_more = true;
        }
        if wait >= 0.0 && (self.tick_wait_ms < 0.0 || wait < self.tick_wait_ms) {
            self.tick_wait_ms = wait;
        }
        self.absorb(doc, i);
        false
    }

    /// Waits for every lent kid (the page goes away): their jobs end at their next turn
    /// boundary (`kill`), a running task at its budget.
    pub(crate) fn join_away(&mut self) {
        let now_fn = self.cfg.now_fn;
        let diag = host_ref(&self.vm).diag;
        for a in self.away.drain(..) {
            a.lent.kill.store(true, Ordering::Relaxed);
            let t0 = now_fn();
            while !a.lent.done.load(Ordering::Acquire) {
                if now_fn() - t0 > JOIN_MAX_MS {
                    // the job never ends (its core faulted): the kid stays with it (leaked)
                    if let Some(d) = diag {
                        d(1, &alloc::format!("FRAMEDIAG worker realm {} did not come back from its core in {} ms: left there", a.realm, JOIN_MAX_MS as u64));
                    }
                    break;
                }
                core::hint::spin_loop();
            }
        }
    }

    /// The kids on other cores right now.
    pub fn away_count(&self) -> usize {
        self.away.len()
    }

    /// Runs the frame realms one step: their page scripts (in order, as they arrive), their
    /// timers, the realms inside them. Called from `tick`.
    pub(crate) fn tick_kids(&mut self, doc: &mut Document, ctx: &PageCtx) {
        self.reclaim_away(doc, ctx);
        let mut i = 0;
        while i < self.kids.len() {
            let worker = self.kids[i].worker.is_some();
            if !worker {
                let (o, v) = geometry(doc, ctx, self.kids[i].iframe, self.kids[i].root);
                let k = &mut self.kids[i];
                k.origin = o;
                k.viewport = v;
                host(&mut k.script.vm).frame_origin = o;
            }
            // MC2: a worker with work due goes to another core when the host has one
            if worker && self.try_offload(i, doc, ctx) {
                continue;
            }
            // a worker's script waits for the scripts it imports (`importScripts` is synchronous)
            let may_run = !worker || self.worker_imports_ready(i);
            let (budget, now_fn) = (self.tick_budget_ms, self.cfg.now_fn);
            let mut lines: Vec<(u8, String)> = Vec::new();
            let just_loaded = self.kids[i].turn(doc, ctx, budget, now_fn, may_run, &mut lines);
            for (lvl, l) in lines {
                self.note(lvl, &l);
            }
            if just_loaded {
                let (ifr, realm) = (self.kids[i].iframe, self.kids[i].realm);
                if let Some(f) = doc.frames.get_mut(&ifr) {
                    if f.realm == realm {
                        f.realm_busy = false;
                    }
                }
            }
            if self.after_turn(i, doc, ctx) {
                continue;
            }
            i += 1;
        }
    }

    /// Takes what kid `i` asked for into this realm's outbox (requests get ids of this realm,
    /// remembered in `routes`; the frame's own navigation becomes a frame navigation).
    pub(crate) fn absorb(&mut self, doc: &mut Document, i: usize) {
        let (realm, iframe, url, origin_url, label) = {
            let k = &self.kids[i];
            (k.realm, k.iframe, k.url.clone(), k.origin_url.clone(), k.label())
        };
        let ob = self.kids[i].script.take_outbox_all();
        if let Some(u) = ob.url_changed.as_ref() {
            self.kids[i].url = u.clone();
        }
        let h = host(&mut self.vm);
        for mut r in ob.requests {
            let outer = h.next_req;
            h.next_req += 1;
            self.routes.insert(outer, (realm, r.id));
            r.id = outer;
            if r.from.is_empty() {
                r.from = origin_url.clone();
            }
            h.out.requests.push(r);
        }
        for (lvl, m) in ob.console {
            if h.out.console.len() < 500 {
                // lines of a realm further down already carry their frame / worker
                let m = if m.starts_with("[frame") || m.starts_with("[worker") { m } else if label.starts_with("worker") { alloc::format!("[{}] {}", label, m) } else { alloc::format!("[frame {}] {}", label, m) };
                h.out.console.push((lvl, m));
            }
        }
        if iframe != NONE {
            if let Some((u, _)) = ob.navigate {
                // `location = ..` in the frame: the frame loads it (`frames::take_loads`)
                crate::frames::navigate(doc, iframe, &u, None, &url);
            }
            if let Some(u) = ob.url_changed {
                if let Some(f) = doc.frames.get_mut(&iframe) {
                    f.url = u;
                }
            }
        }
        h.out.alerts.extend(ob.alerts);
        if ob.clipboard.is_some() {
            h.out.clipboard = ob.clipboard;
        }
        h.out.styles_changed |= ob.styles_changed;
        if ob.focus.is_some() {
            h.out.focus = ob.focus;
        }
        if ob.form_submit.is_some() && h.out.form_submit.is_none() {
            h.out.form_submit = ob.form_submit;
        }
        for w in ob.cookie_writes {
            h.out.frame_cookie_writes.push((origin_url.clone(), w));
        }
        h.out.frame_cookie_writes.extend(ob.frame_cookie_writes);
        for n in ob.scrolled {
            if !h.out.scrolled.contains(&n) {
                h.out.scrolled.push(n);
            }
        }
        h.out.posts.extend(ob.posts);
        h.out.nav_ctx.extend(ob.nav_ctx);
        h.out.port_homes.extend(ob.port_homes);
    }

    /// `absorb` for the whole tree below (deepest first).
    pub(crate) fn absorb_all(&mut self, doc: &mut Document) {
        for i in 0..self.kids.len() {
            self.kids[i].script.absorb_all(doc);
            self.absorb(doc, i);
        }
    }

    /// A network answer for a request a frame realm made (`routes`). True if it was one.
    pub(crate) fn complete_kid(&mut self, doc: &mut Document, ctx: &PageCtx, req: &NetRequest, resp: super::NetResponse) -> bool {
        let Some((realm, inner)) = self.routes.remove(&req.id) else { return false };
        let inner_req = NetRequest { id: inner, ..req.clone() };
        let Some(i) = self.kids.iter().position(|k| k.realm == realm) else {
            // a kid on another core (MC2): its answer waits for its return
            if let Some(a) = self.away.iter_mut().find(|a| a.realm == realm) {
                a.pending.push((inner_req, resp));
            }
            return true;
        };
        self.complete_kid_at(i, doc, ctx, inner_req, resp);
        true
    }

    fn complete_kid_at(&mut self, i: usize, doc: &mut Document, ctx: &PageCtx, inner_req: NetRequest, resp: super::NetResponse) {
        let inner = inner_req.id;
        let kctx = self.kids[i].ctx(ctx);
        // a request the kid handed on from a realm inside it goes on down (its own `routes`);
        // only the kid's own script files are its loader's
        let own_parser = matches!(inner_req.kind, ReqKind::Parser(_) | ReqKind::Import(_)) && !self.kids[i].script.routes.contains_key(&inner);
        match inner_req.kind {
            ReqKind::Parser(idx) if own_parser => {
                let ok = resp.error.is_none() && (200..300).contains(&resp.status);
                let body = if ok { Some(String::from(crate::encoding::decode(&resp.body, ""))) } else { None };
                if !ok {
                    let why = resp.error.clone().unwrap_or_else(|| alloc::format!("HTTP {}", resp.status));
                    let line = alloc::format!("[{}] script {} failed: {}", self.kids[i].tag(), crate::netdiag::log_url(&inner_req.url), why);
                    self.note(2, &line);
                }
                if let (Some(code), true) = (body.as_deref(), self.kids[i].worker.is_some()) {
                    self.worker_script_arrived(i, code);
                }
                self.kids[i].loader.arrived(idx, body);
            }
            ReqKind::Import(idx) if own_parser => {
                let ok = resp.error.is_none() && (200..300).contains(&resp.status);
                let body = if ok { Some(String::from(crate::encoding::decode(&resp.body, ""))) } else { None };
                let line = alloc::format!("[{}] import {} loaded ahead: {}", self.kids[i].tag(), crate::netdiag::log_url(&inner_req.url), match &body {
                    Some(b) => alloc::format!("{} KB", b.len() / 1024),
                    None => resp.error.clone().unwrap_or_else(|| alloc::format!("HTTP {}", resp.status)),
                });
                self.note(1, &line);
                self.worker_import_arrived(i, idx, body);
            }
            _ => {
                let k = &mut self.kids[i];
                k.script.complete(doc, &kctx, &inner_req, resp);
            }
        }
        self.absorb(doc, i);
    }

    /// Runs `f` with the `Script` of realm `r` (this one or one below) and its context.
    pub(crate) fn in_realm<R>(&mut self, doc: &mut Document, ctx: &PageCtx, r: u32, f: impl FnOnce(&mut Script, &mut Document, &PageCtx) -> R) -> Option<R> {
        if r == self.realm() {
            return Some(f(self, doc, ctx));
        }
        let i = self.kid_toward(r)?;
        let kctx = self.kids[i].ctx(ctx);
        let out = self.kids[i].script.in_realm(doc, &kctx, r, f);
        self.absorb(doc, i);
        out
    }

    /// `dispatch` of a user event whose target is in a frame realm below: coordinates moved
    /// into the frame's. None when the target is in this realm's documents.
    pub(crate) fn dispatch_down(&mut self, doc: &mut Document, ctx: &PageCtx, target: NodeId, kind: &str, init: &[(&str, Value)]) -> Option<bool> {
        if target == NONE || self.kids.is_empty() {
            return None;
        }
        let r = frames::realm_of_node(doc, target);
        if r == self.realm() {
            return None;
        }
        let i = self.kid_toward(r)?;
        let my_origin = host_ref(&self.vm).frame_origin;
        let init2 = frame_init(init, ctx.scroll, my_origin, self.kids[i].origin);
        let kctx = self.kids[i].ctx(ctx);
        let ok = self.kids[i].script.dispatch(doc, &kctx, target, kind, &init2);
        self.absorb(doc, i);
        Some(ok)
    }

    /// The top `Script` (the page's) after each call from the host: what the frame realms
    /// asked for comes up, then the messages between realms are delivered (each in a task of
    /// its own in the receiving realm). Messages sent by the receivers wait for the next call.
    pub(crate) fn after_call(&mut self, doc: &mut Document, ctx: &PageCtx) {
        if self.realm() != 0 {
            return;
        }
        if !self.kids.is_empty() {
            self.absorb_all(doc);
        }
        let (new_posts, navs, homes) = {
            let h = host(&mut self.vm);
            (core::mem::take(&mut h.out.posts), core::mem::take(&mut h.out.nav_ctx), core::mem::take(&mut h.out.port_homes))
        };
        for (pid, r) in homes {
            self.ports.insert(pid, r);
        }
        // messages that waited (a worker that had not started) go first, in order;
        // the clock is read only when there is something to stamp or expire
        let now = if new_posts.is_empty() && self.held.is_empty() { 0.0 } else { (self.cfg.now_fn)() };
        let mut posts: Vec<(Post, f64)> = core::mem::take(&mut self.held);
        posts.extend(new_posts.into_iter().map(|p| (p, now)));
        for (key, url, referrer) in navs {
            if key == 0 {
                host(&mut self.vm).out.navigate = Some((url, false));
            } else {
                frames::navigate(doc, key, &url, None, &referrer);
            }
        }
        for (p, t) in posts {
            if self.post_waits(&p) {
                self.held.push((p, t));
            } else {
                self.deliver(doc, ctx, p);
            }
        }
        if !self.held.is_empty() {
            self.expire_held(now);
        }
        if !self.kids.is_empty() {
            self.absorb_all(doc);
        }
        // answers to those messages: delivered at the next call (the host ticks soon)
        if !host_ref(&self.vm).out.posts.is_empty() || !host_ref(&self.vm).out.nav_ctx.is_empty() || !host_ref(&self.vm).out.port_homes.is_empty() {
            self.tick_more = true;
        }
        // waiting messages: their worker starts in a coming tick
        if !self.held.is_empty() && (self.tick_wait_ms < 0.0 || self.tick_wait_ms > 50.0) {
            self.tick_wait_ms = 50.0;
        }
    }

    /// Delivers one message (top `Script` only).
    fn deliver(&mut self, doc: &mut Document, ctx: &PageCtx, p: Post) {
        let top_url = host_ref(&self.vm).top_url.clone();
        // which realm, and the document whose origin must match
        let (realm, root, frame_msg) = if p.to_port != 0 {
            match self.ports.get(&p.to_port) {
                Some(&r) => (r, NONE, NONE),
                None => return,
            }
        } else if p.to_ctx == 0 {
            (0, doc.root, NONE)
        } else {
            let Some(f) = doc.frames.get(&p.to_ctx) else { return };
            if !doc.is_connected(p.to_ctx) {
                return;
            }
            if f.realm != 0 {
                (f.realm, f.root, NONE)
            } else {
                // a frame without scripts of its own: the realm that handles its document
                // gets it at the frame's window object (F1c)
                (frames::realm_of_doc(doc, f.root), f.root, p.to_ctx)
            }
        };
        let have = if root != NONE { frames::doc_origin(doc, root, &top_url) } else { String::from("(port)") };
        if p.to_port == 0 {
            let to = p.target_origin.as_str();
            let want = if to == "/" { p.from_origin.as_str() } else { to };
            if want != "*" && !crate::url::origin(want).eq_ignore_ascii_case(&have) && !want.eq_ignore_ascii_case(&have) {
                let line = alloc::format!(
                    "Failed to execute 'postMessage' on 'DOMWindow': The target origin provided ('{}') does not match the recipient window's origin ('{}').",
                    crate::netdiag::log_url(want),
                    have
                );
                self.note(3, &line);
                self.msg_diag(&p, &have, realm, "dropped (target origin)");
                return;
            }
        }
        for &(pid, _) in &p.ports {
            self.ports.insert(pid, realm);
        }
        for &pid in &p.kept {
            self.ports.insert(pid, p.from_realm);
        }
        // (the line after the delivery: how many listeners it found)
        let found = self.in_realm(doc, ctx, realm, |s, doc, ctx| {
            s.with(doc, ctx, |vm| {
                vm.begin_task(super::task_budget(vm));
                let port_list: Vec<(u32, u32)> = p.ports.clone();
                let mut make_port = |vm: &mut Vm, id: u32| -> Value {
                    let peer = port_list.iter().find(|(x, _)| *x == id).map(|(_, y)| *y).unwrap_or(0);
                    Script::call_global(vm, "__portFor", &[Value::Number(id as f64), Value::Number(peer as f64)]).unwrap_or(Value::Null)
                };
                let data = super::clone::clone_in(vm, &p.data, &mut make_port);
                let mut ports = Vec::new();
                for &(id, _) in &p.ports {
                    ports.push(make_port(vm, id));
                }
                let ports = Value::Object(vm.new_array(ports));
                // (the receiver's listeners may compute long: collected at their safe points)
                let r = if p.to_port != 0 {
                    Script::call_global_collecting(vm, "__onPortMessage", &[Value::Number(p.to_port as f64), data, ports])
                } else if frame_msg != NONE {
                    let w = super::wrap(vm, frame_msg);
                    Script::call_global_collecting(vm, "__onFrameMessage", &[w, data, str_val(&p.from_origin), Value::Number(p.from_ctx as f64), ports])
                } else {
                    Script::call_global_collecting(vm, "__onMessage", &[data, str_val(&p.from_origin), Value::Number(p.from_ctx as f64), ports])
                };
                vm.run_jobs_collecting();
                match r {
                    Some(Value::Number(n)) => n as i32,
                    _ => -2,
                }
            })
        });
        let what = match found {
            Some(-1) => String::from("delivered: no such port there"),
            Some(n) if n >= 0 => alloc::format!("delivered to {} listener{}", n, if n == 1 { "" } else { "s" }),
            _ => String::from("delivered (listeners unknown)"),
        };
        self.msg_diag(&p, &have, realm, &what);
    }
}

/// The shape of a message for the log: kind and size, the names of an object's first keys,
/// the keys of a JSON string - never a value (messages carry tokens) except a short word
/// without digits (`netdiag::word_like`: an event name).
fn shape(c: &Cloned, depth: u32) -> String {
    match c {
        Cloned::Undef => String::from("undefined"),
        Cloned::Null => String::from("null"),
        Cloned::Bool(_) => String::from("bool"),
        Cloned::Num(_) => String::from("number"),
        // a JSON text: its keys and value kinds; a short word (an event name) as it is
        Cloned::Str(s) => match crate::netdiag::message_shape(s) {
            Some(j) if depth == 0 => alloc::format!("json{}", j),
            _ if crate::netdiag::word_like(s) => alloc::format!("\"{}\"", s),
            _ => alloc::format!("string({})", s.len()),
        },
        Cloned::Arr { len, items, .. } => {
            if depth > 0 || items.is_empty() {
                alloc::format!("array({})", len)
            } else {
                let first: Vec<String> = items.iter().take(4).map(|(_, v)| shape(v, depth + 1)).collect();
                alloc::format!("array({})[{}]", len, first.join(","))
            }
        }
        Cloned::Obj(props) => {
            if depth > 0 {
                return alloc::format!("object({})", props.len());
            }
            let keys: Vec<String> = props.iter().take(6).map(|(k, v)| alloc::format!("{}:{}", k.chars().take(20).collect::<String>(), shape(v, depth + 1))).collect();
            alloc::format!("object{{{}}}", keys.join(","))
        }
        Cloned::Map(m) => alloc::format!("Map({})", m.len()),
        Cloned::Set(m) => alloc::format!("Set({})", m.len()),
        Cloned::Buf(b) => alloc::format!("ArrayBuffer({})", b.len()),
        Cloned::View { kind, len, .. } => alloc::format!("{}({})", kind, len),
        Cloned::Port(_) => String::from("MessagePort"),
        Cloned::Ref(_) => String::from("ref"),
        _ => String::from("value"),
    }
}

impl Script {
    /// FRAMEDIAG: one line per message between realms (the first 60 of a page): from where to
    /// where, its shape, what happened.
    fn msg_diag(&mut self, p: &Post, to_origin: &str, realm: u32, what: &str) {
        self.msg_diag += 1;
        let n = self.msg_diag;
        let Some(f) = host_ref(&self.vm).diag else { return };
        if n > 60 {
            if n == 61 {
                f(1, "FRAMEDIAG more messages between frames are not logged");
            }
            return;
        }
        let to = if p.to_port != 0 { alloc::format!("port {}", p.to_port) } else if p.to_ctx == 0 { String::from("the page") } else { alloc::format!("frame {}", p.to_ctx) };
        let line = alloc::format!(
            "FRAMEDIAG message #{} {} (realm {}) -> {} {} (realm {}): {}{} | {}",
            n,
            p.from_origin,
            p.from_realm,
            to,
            to_origin,
            realm,
            shape(&p.data, 0),
            if p.ports.is_empty() { String::new() } else { alloc::format!(" + {} ports", p.ports.len()) },
            what
        );
        f(1, &line);
    }
}

/// A realm goes: its frame (if still there) has none any more; the realms inside it go too.
fn drop_kid(doc: &mut Document, mut k: Kid) {
    for g in core::mem::take(&mut k.script.kids) {
        drop_kid(doc, g);
    }
    if let Some(f) = doc.frames.get_mut(&k.iframe) {
        if f.realm == k.realm {
            f.realm = 0;
            f.realm_busy = false;
        }
    }
}

/// Port ids of transferred ports, by the objects (`__post` / `__portPost`).
pub(crate) fn port_list(vm: &mut Vm, v: &Value) -> Result<Vec<(smiley_js::value::ObjId, u32, u32)>, Value> {
    let mut out = Vec::new();
    if !matches!(v, Value::Object(_)) {
        return Ok(out);
    }
    for item in vm.array_like_to_vec(v)? {
        // [port, id, peer]
        let p = vm.get_elem(&item, &Value::Number(0.0))?;
        let id = vm.get_elem(&item, &Value::Number(1.0))?;
        let peer = vm.get_elem(&item, &Value::Number(2.0))?;
        if let (Value::Object(o), Value::Number(a), Value::Number(b)) = (p, id, peer) {
            out.push((o, a as u32, b as u32));
        }
    }
    Ok(out)
}

/// Keys of the frames (browsing contexts) in the document of context `key` (0 = the page):
/// `window.frames` / `length` of any window, also cross-origin ones.
pub(crate) fn ctx_frames(doc: &Document, key: u32) -> Vec<NodeId> {
    let root = if key == 0 {
        doc.root
    } else {
        match doc.frames.get(&key) {
            Some(f) => f.root,
            None => return Vec::new(),
        }
    };
    doc.descendants(root).filter(|&n| doc.is_tag(n, "iframe")).collect()
}

/// The context around context `key`: 0 for a frame in the page's document, the iframe of the
/// frame document it is in otherwise; None for the page.
pub(crate) fn ctx_parent(doc: &Document, key: u32) -> Option<u32> {
    if key == 0 {
        return None;
    }
    let t = doc.top_of(key);
    if t == doc.root {
        return Some(0);
    }
    let o = doc.frame_owner(t);
    if o == NONE {
        Some(0)
    } else {
        Some(o)
    }
}
