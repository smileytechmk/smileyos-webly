//! JavaScript for web pages: DOM bindings + event loop on top of `smiley-js`.
//!
//! The Document stays owned by the page; while scripts run it is moved into the
//! VM's host state (`DomHost`) and moved back afterwards (`Script::with`). Wrappers
//! for DOM nodes are created lazily and remembered in `Node::js`.
//!
//! Most of the web platform that is plain logic (events, EventTarget, timers, URL,
//! fetch/XHR objects, observers...) is written in JavaScript (`prelude.js`) over a
//! small set of native helpers (`host_fns.rs`).

use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::string::String;
use alloc::vec::Vec;

use smiley_js::object::{CallInfo, Obj, ObjKind, Prop, PropKey, HIDDEN};
use smiley_js::value::{ObjId, Value};
use smiley_js::vm::Vm;

use crate::css::style::Styles;
use crate::dom::{Document, NodeData, NodeId, NONE};
use crate::layout::LayoutResult;

pub mod clone;
pub mod host_fns;
pub mod loader;
pub mod modules;
pub mod node;
pub mod realms;
pub mod style;
pub mod webcrypto;
pub mod workers;

pub const T_NODE: u32 = 1;
pub const T_STYLE: u32 = 2;
pub const T_CLASSLIST: u32 = 3;
pub const T_DATASET: u32 = 4;
pub const T_COMPUTED: u32 = 5;

/// A network request made by the page (fetch, XHR, <script src>, module, CSS).
#[derive(Clone, Debug)]
pub struct NetRequest {
    pub id: u32,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub kind: ReqKind,
    /// The document that asks (its address goes into Origin / Referer): empty = the page;
    /// a frame realm's requests carry the frame's address (`realms`).
    pub from: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReqKind {
    /// fetch() / XMLHttpRequest (the JS side knows which)
    Data,
    /// <script src> inserted by a script (executed when it arrives)
    Script(NodeId),
    /// <link rel=stylesheet> inserted by a script
    Style(NodeId),
    /// ES module source (index into the module table)
    Module(usize),
    /// a script file of a frame document's HTML or a worker's own script (its realm's loader
    /// runs it in order; the host loads it like `Script`)
    Parser(usize),
    /// a script a worker will `importScripts`, loaded before its script runs (the host
    /// loads it like `Script`)
    Import(usize),
}

/// A synchronous load for the host to do (`importScripts` of a script that was not loaded
/// ahead): (address, the address of the realm that asks) -> the body; None = not now / failed.
pub type SyncFetch = fn(&str, &str) -> Option<Vec<u8>>;

#[derive(Clone, Debug, Default)]
pub struct NetResponse {
    pub status: u16,
    pub status_text: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    /// network error (then status is 0)
    pub error: Option<String>,
}

/// What the page asked the browser to do since the last `take_outbox`.
#[derive(Default)]
pub struct Outbox {
    pub requests: Vec<NetRequest>,
    /// (url, replace)
    pub navigate: Option<(String, bool)>,
    pub console: Vec<(u8, String)>,
    pub title: Option<String>,
    /// window.scrollTo(x, y)
    pub scroll_to: Option<(f32, f32)>,
    /// history.pushState/replaceState changed the address
    pub url_changed: Option<String>,
    pub alerts: Vec<String>,
    /// a <style>/<link> element was added / changed
    pub styles_changed: bool,
    /// history.back()/forward(): -1 / +1
    pub history_go: i32,
    /// localStorage changed (host may persist it)
    pub storage_dirty: bool,
    pub focus: Option<NodeId>,
    /// form.submit(): the browser builds and sends the request
    pub form_submit: Option<(NodeId, NodeId)>,
    /// raw `document.cookie = "..."` assignments (the browser's cookie jar stores them)
    pub cookie_writes: Vec<String>,
    /// elements whose own scroll position a script changed (`scrollTop`, `scrollTo`,
    /// `scrollIntoView`): the browser fires `scroll` at them
    pub scrolled: Vec<NodeId>,
    /// `document.cookie = ..` in frame documents: (the frame document's address, the raw
    /// assignment) - the browser's cookie jar stores them for that address
    pub frame_cookie_writes: Vec<(String, String)>,
    /// messages to other realms (routed inside `Script`, the host never sees them)
    pub posts: Vec<realms::Post>,
    /// navigations of other windows (`top.location = ..`): (context key, url, referrer)
    /// (handled inside `Script`)
    pub nav_ctx: Vec<(u32, String, String)>,
    /// MessagePort ids that now live in a realm: (port, realm) - a worker's port pair (the
    /// top `Script` routes messages by them)
    pub port_homes: Vec<(u32, u32)>,
    pub clipboard: Option<String>,
}

/// MutationObserver registrations and pending records in Rust (web-speed-3 J1.2): every DOM
/// change is matched here (`node::mo_note`) and only a matching one makes a record; the prelude
/// hears of them once per batch (`__moQueue` -> a microtask -> `__moTake` per observer). Before,
/// every change of a page with an observer was a call into the prelude's `__mutation`.
#[derive(Default)]
pub struct MoState {
    pub regs: Vec<MoReg>,
    /// per observer id, in the order of the changes
    pub pending: BTreeMap<u32, Vec<MoRec>>,
    /// the prelude was asked for a delivery microtask that has not run yet
    pub queued: bool,
    pub next: u32,
}

/// One `observe(target, options)` of an observer.
pub struct MoReg {
    pub mo: u32,
    pub target: NodeId,
    /// `MO_CHILD` | `MO_ATTR` | `MO_CDATA` | `MO_SUBTREE`
    pub flags: u8,
    /// `attributeFilter` (`Some(empty)` matches no attribute, as before)
    pub filter: Option<Vec<String>>,
}

/// A change an observer is told about: kind 0 childList, 1 attributes, 2 characterData.
pub struct MoRec {
    pub kind: u8,
    pub target: NodeId,
    pub attr: Option<String>,
    pub added: Vec<NodeId>,
    pub removed: Vec<NodeId>,
}

pub const MO_CHILD: u8 = 1;
pub const MO_ATTR: u8 = 2;
pub const MO_CDATA: u8 = 4;
pub const MO_SUBTREE: u8 = 8;

pub struct DomHost {
    pub doc: Document,
    pub url: String,
    pub base: String,
    pub layout: *const LayoutResult,
    pub styles: *const Styles,
    /// the host's cascade + layout on demand (None = none): a script that reads a size after
    /// changing the page gets a fresh layout, like a browser's forced reflow
    pub reflow: Option<*const ReflowFn<'static>>,
    /// the layout `reflow` made (the pointers above point into it). Kept after `with` while
    /// the host's `PageCtx::style_key` stays the same (L1.2): the next task's reads start from
    /// it, and the host's own restyle can take it (`Script::take_fresh`)
    pub fresh: Option<Box<Fresh>>,
    /// the host's own layout / styles of this call (`PageCtx`): what reads go back to when a
    /// forced reflow gave up after its kept styles were handed to it
    pub page_layout: *const LayoutResult,
    pub page_styles: *const Styles,
    /// `PageCtx::style_key` of this call (0 = nothing is kept after it)
    pub style_key: u64,
    /// where the rects and boxes of `layout` are (L1.1), made on the first size read of it
    pub rect_ix: Option<Box<crate::layout::RectIndex>>,
    /// the layout (`RectIndex::key`) `layout_ok_gen` was found for
    pub layout_ok_of: (usize, u32),
    /// document generation for which `fresh_layout` found the last layout still good (every
    /// change since it was in a detached subtree); u32::MAX = none
    pub layout_ok_gen: u32,
    pub viewport: (f32, f32),
    pub scroll: (f32, f32),
    pub now: f64,
    pub out: Outbox,
    pub next_req: u32,
    pub focus: NodeId,
    pub local_storage: BTreeMap<String, String>,
    pub session_storage: BTreeMap<String, String>,
    pub cookies: Vec<(String, String)>,
    pub ready_state: &'static str,
    pub current_script: NodeId,
    /// element being upgraded to a custom element (HTMLElement constructor returns it)
    pub upgrading: NodeId,
    pub protos: Protos,
    /// MutationObserver registrations and their pending records (web-speed-3 J1.2)
    pub mo: MoState,
    /// IntersectionObserver state in Rust (web-speed-3 J1.1, `node::io_pass`): per
    /// (observer id, element) the last state - 1000 + the threshold index while it
    /// intersects, else the threshold index; and the next observer id
    pub io_state: BTreeMap<(u32, NodeId), u16>,
    pub io_next: u32,
    /// answers of `getElementsByTagName` / `getElementsByClassName` (J1.3): (root, 0 tag | 1
    /// class, the argument, `doc.generation`, the elements) - asked again while nothing in the
    /// document changed (the prelude's `frames` / `length` ask for the iframes at every use)
    pub by_name: Vec<(NodeId, u8, String, u32, Vec<NodeId>)>,
    /// nodes whose <script> already ran (inline or loaded)
    pub ran_scripts: Vec<NodeId>,
    pub dark: bool,
    pub user_agent: String,
    /// TICKDIAG (temporary): host hook for `__diag(kind, msg)` - 0 = what runs now, 1 = log line
    pub diag: Option<fn(u8, &str)>,
    /// HYDRDIAG (temporary): the last firstChild / nextSibling steps (from, to, kind 7/10)
    pub walk: [(NodeId, NodeId, u8); 16],
    pub walk_i: usize,
    pub hydr_dumps: u8,
    /// LSDIAG (temporary): (storage, op, key) already logged
    pub ls_seen: Vec<String>,
    /// FRAMEDIAG (temporary): (frame, what) already logged
    pub frame_seen: Vec<(NodeId, u8)>,
    /// FRAMEDIAG (temporary): errors a frame realm threw so far (its own budget: the page's
    /// THROWDIAG lines are used up by the page long before a frame runs)
    pub frame_throws: core::cell::Cell<u32>,
    /// FRAMEDIAG (temporary): this realm's "Out of memory" was logged with its table report
    pub oom_noted: core::cell::Cell<bool>,
    /// workers this realm asked for (`new Worker`): its `Script` makes them at its next tick
    pub worker_spawns: Vec<realms::WorkerSpawn>,
    /// workers this realm ended (`terminate()`): their realm ids
    pub worker_ends: Vec<u32>,
    /// this realm is a worker (no document, no window)
    pub is_worker: bool,
    /// a worker called `close()`: its realm goes at the next tick
    pub worker_close: bool,
    /// a worker's `importScripts` sources loaded before its script ran (None = failed)
    pub imports: BTreeMap<String, Option<String>>,
    /// the host's synchronous load (`importScripts` of a script not loaded ahead)
    pub sync_fetch: Option<SyncFetch>,
    /// the page's rule index + media env (getComputedStyle of pseudo-elements / new nodes)
    pub rules: Option<(alloc::sync::Arc<crate::css::RuleIndex>, crate::css::MediaEnv)>,
    /// the `document` object (stable across document swaps)
    pub doc_obj: u32,
    pub modules: Vec<modules::ModRec>,
    /// <script type=importmap> "imports"
    pub import_map: Vec<(String, String)>,
    /// The script realm (0 = the page's own; else the realm of a frame document, `realms`),
    /// its document (`my_root`), its browsing-context key (0 = the page, else its iframe)
    /// and the page's address + base (the origin of other documents).
    pub realm: u32,
    pub root: NodeId,
    pub ctx_key: u32,
    pub top_url: String,
    pub top_base: String,
    /// Node wrappers of a frame realm (a node's own `js` slot belongs to the page's realm).
    pub side: BTreeMap<NodeId, u32>,
    /// Where this realm's viewport is on the page (a frame's content box): layout rectangles
    /// are moved by it (`getBoundingClientRect`, `elementFromPoint`).
    pub frame_origin: (f32, f32),
}

impl DomHost {
    /// The document of this realm (the page's, or the frame document of a frame realm).
    pub fn my_root(&self) -> NodeId {
        if self.realm == 0 {
            self.doc.root
        } else {
            self.root
        }
    }

    /// True if a script of this realm may touch node `n`: a node of its own document, of a
    /// same-origin document (a frame in it, the page around it), or one in no document (made
    /// by a script). A frame realm never gets the nodes of a cross-origin page.
    pub fn may_touch(&self, n: NodeId) -> bool {
        if self.realm == 0 || n as usize >= self.doc.nodes.len() {
            return self.realm == 0;
        }
        let t = self.doc.top_of(n);
        if t == self.root || !matches!(self.doc.node(t).data, NodeData::Document) {
            return true;
        }
        let mine = crate::frames::doc_origin(&self.doc, self.root, &self.top_url);
        mine != "null" && crate::frames::doc_origin(&self.doc, t, &self.top_url).eq_ignore_ascii_case(&mine)
    }
}

unsafe impl Send for DomHost {}

#[derive(Default, Clone)]
pub struct Protos {
    pub event_target: u32,
    pub node: u32,
    pub element: u32,
    pub html_element: u32,
    pub svg_element: u32,
    pub text: u32,
    pub comment: u32,
    pub document: u32,
    pub fragment: u32,
    pub doctype: u32,
    pub unknown: u32,
    pub style_decl: u32,
    pub token_list: u32,
    pub dom_string_map: u32,
    pub node_list: u32,
    pub by_tag: Vec<(&'static str, u32)>,
    pub html_element_ctor: u32,
}

pub struct PageCtx<'a> {
    pub layout: Option<&'a LayoutResult>,
    pub styles: Option<&'a Styles>,
    pub viewport: (f32, f32),
    pub scroll: (f32, f32),
    pub now: f64,
    /// cascade + layout on demand (None = reads use the last layout, stale or not)
    pub reflow: Option<&'a ReflowFn<'a>>,
    /// The host's style epoch: it changes whenever the host's styles, layout, rule index,
    /// viewport or change logs do. A forced reflow made under the same key is still good for
    /// the next call (it is kept and the reads start from it); 0 = keep nothing after a call.
    pub style_key: u64,
}

/// What a forced reflow starts from (the host's own styles, or the last forced reflow's,
/// handed over to be updated in place).
pub use crate::reflow::Prev;

/// The host's cascade + layout of the document as it is now, given what to start from
/// (elements that did not change keep their styles; the document is mutable only for the
/// dirty check, which undoes and redoes attribute changes - it leaves the document as it
/// was). The layout the reads used until now comes along: unchanged subtrees can be taken from it (S2,
/// `layout::layout_reusing`). None = the host cannot right now.
pub type ReflowFn<'a> = core::cell::RefCell<dyn FnMut(&mut Document, Prev<'_>, Option<&LayoutResult>) -> Option<Reflowed> + 'a>;

/// A forced reflow's result.
pub struct Reflowed {
    pub styles: Styles,
    pub layout: LayoutResult,
    /// the host's own number that goes with this layout (Webly: pictures without a size yet)
    pub note: u32,
}

/// Wraps a reflow closure for `PageCtx::reflow` (pins its signature).
pub fn reflow_fn<F>(f: F) -> core::cell::RefCell<F>
where
    F: FnMut(&mut Document, Prev<'_>, Option<&LayoutResult>) -> Option<Reflowed>,
{
    core::cell::RefCell::new(f)
}

/// A forced reflow kept for the reads after it (web-speed-3 L1.2).
pub struct Fresh {
    pub styles: Styles,
    pub layout: LayoutResult,
    /// (`attr_log`, `struct_log`) lengths when it was made: the changes after them are the
    /// ones the next reflow looks at
    pub mark: (usize, usize),
    /// `PageCtx::style_key` it was made under
    pub key: u64,
    /// `Document::scroll_gen` it was laid out with
    pub scroll_gen: u32,
    /// `Reflowed::note`
    pub note: u32,
}

pub fn host(vm: &mut Vm) -> &mut DomHost {
    vm.host_mut::<DomHost>().expect("no DOM host")
}

pub fn host_ref(vm: &Vm) -> &DomHost {
    vm.host_ref::<DomHost>().expect("no DOM host")
}

/// The JS wrapper object of a node (created on first use).
pub fn wrap(vm: &mut Vm, n: NodeId) -> Value {
    if n == NONE {
        return Value::Null;
    }
    let h = host(vm);
    if h.realm != 0 {
        return wrap_side(vm, n);
    }
    if n as usize >= h.doc.nodes.len() {
        return Value::Null;
    }
    let js = h.doc.node(n).js;
    if js != 0 {
        return Value::Object(ObjId(js - 1));
    }
    if n == h.doc.root && h.doc_obj != 0 {
        let o = h.doc_obj;
        h.doc.node_mut(n).js = o;
        return Value::Object(ObjId(o - 1));
    }
    let proto = proto_for(h, n);
    let o = vm.alloc(Obj::new(ObjKind::Host { tag: T_NODE, id: n }, Some(ObjId(proto))));
    let h = host(vm);
    h.doc.node_mut(n).js = o.0 + 1;
    if n == h.doc.root {
        h.doc_obj = o.0 + 1;
    }
    vm.roots.push(Value::Object(o));
    Value::Object(o)
}

/// `wrap` in a frame realm: wrappers live in the realm's own table (`DomHost::side`), and a
/// node the realm may not reach (a cross-origin page's) has none (null).
fn wrap_side(vm: &mut Vm, n: NodeId) -> Value {
    let h = host(vm);
    if n == h.root {
        // the realm's `document` (made while the prelude runs, before the real document is in)
        if h.doc_obj == 0 {
            let proto = h.protos.document;
            let o = vm.alloc(Obj::new(ObjKind::Host { tag: T_NODE, id: n }, Some(ObjId(proto))));
            let h = host(vm);
            h.doc_obj = o.0 + 1;
            h.side.insert(n, o.0);
            vm.roots.push(Value::Object(o));
        }
        return Value::Object(ObjId(host(vm).doc_obj - 1));
    }
    if n as usize >= h.doc.nodes.len() {
        return Value::Null;
    }
    if let Some(&o) = h.side.get(&n) {
        return Value::Object(ObjId(o));
    }
    if !h.may_touch(n) {
        return Value::Null;
    }
    let proto = proto_for(h, n);
    let o = vm.alloc(Obj::new(ObjKind::Host { tag: T_NODE, id: n }, Some(ObjId(proto))));
    host(vm).side.insert(n, o.0);
    vm.roots.push(Value::Object(o));
    Value::Object(o)
}

fn proto_for(h: &DomHost, n: NodeId) -> u32 {
    let p = &h.protos;
    match &h.doc.node(n).data {
        NodeData::Document => p.document,
        NodeData::Fragment => p.fragment,
        NodeData::Doctype(_) => p.doctype,
        NodeData::Text(_) => p.text,
        NodeData::Comment(_) => p.comment,
        NodeData::Element(e) => {
            if e.foreign {
                return p.svg_element;
            }
            for (t, id) in &p.by_tag {
                if *t == e.name {
                    return *id;
                }
            }
            if e.name.contains('-') {
                p.html_element
            } else {
                p.unknown
            }
        }
    }
}

/// NodeId of a wrapper value.
pub fn node_of(vm: &Vm, v: &Value) -> Option<NodeId> {
    match v {
        Value::Object(o) => match &vm.obj(*o).kind {
            ObjKind::Host { tag: T_NODE, id } => Some(*id),
            _ => None,
        },
        _ => None,
    }
}

pub fn str_val(s: &str) -> Value {
    Value::str(s)
}

pub fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Undefined)
}

pub struct Script {
    pub vm: Vm,
    pub errors: u32,
    pub tick_budget_ms: f64,
    pub tick_more: bool,
    pub tick_wait_ms: f64,
    /// when `tick` last ran (`now_fn` ms): `tick_wait_ms` counts from here
    pub ticked_at: f64,
    /// ms this realm's own timers have been held back for its kids' due work (W4a)
    pub deferred_ms: f64,
    deferred_from: f64,
    /// W4a: since when the page's script files wait for its kids (0 = they do not)
    files_from: f64,
    /// W4a: pumps in a row in which they waited
    files_held: u32,
    /// `DisplayList::serial` of the layout the last tick saw (observers re-check on a change)
    last_list: u32,
    /// realms of the frames in this realm's documents that run their own scripts (`realms`)
    pub(crate) kids: Vec<realms::Kid>,
    /// requests of frame realms handed on: the id given out -> (realm, the realm's own id)
    pub(crate) routes: BTreeMap<u32, (u32, u32)>,
    /// what the frame realms this one makes take over (memory hooks, object cap, cookies)
    pub(crate) cfg: realms::KidCfg,
    /// MessagePorts that crossed realms: port id -> the realm holding it (top `Script`)
    pub(crate) ports: BTreeMap<u32, u32>,
    /// frame documents already looked at for scripts: (iframe, document)
    pub(crate) checked: Vec<(NodeId, NodeId)>,
    /// FRAMEDIAG: messages between realms logged so far (their shape, never their content)
    pub(crate) msg_diag: u32,
    /// messages for a realm that is not there yet or has not run its script (a worker
    /// starting): delivered later (top `Script`), with the time they came
    pub(crate) held: Vec<(realms::Post, f64)>,
    /// worker kids lent to another core (MC2)
    pub(crate) away: Vec<realms::Away>,
    /// FRAMEDIAG (temporary): collections inside running scripts already logged, lines so far
    gc_seen: u32,
    gc_lines: u32,
}

/// Steps allowed per task (a timer callback, an event handler, a network answer; each
/// callback of a tick is a task of its own, see the prelude's `tickRun`). Was 40 M: bbc.com's
/// React hydrates the whole home page in one task, 89 M steps (47 M with the styled-components
/// intrinsics), and was stopped on every load, leaving the page without its scripts' clicks
/// (10-12). Page scripts run in `svc-jsrun`: the screen stays live meanwhile and leaving the
/// page stops them.
pub const TASK_BUDGET: u64 = 100_000_000;
/// A worker's task (its message handlers, timers): ten times a page task. A worker blocks
/// no page and runs in the sliced script task, and reCAPTCHA's proof of work needs more than
/// 100 M steps of this interpreter (10-17: stopped at 100 M after 17 s, fine in V8 in ~1 s).
pub const WORKER_BUDGET: u64 = 1_000_000_000;

/// The step budget of a task in this realm (a worker's is bigger).
pub(crate) fn task_budget(vm: &Vm) -> u64 {
    match vm.host_ref::<DomHost>() {
        Some(h) if h.is_worker => WORKER_BUDGET,
        _ => TASK_BUDGET,
    }
}
/// Steps allowed for running a script file (its top level and the promise jobs it starts).
/// Facebook's two-step page runs a 15 MB bundle that was stopped at TASK_BUDGET (10-12,
/// QEMU: 16 s); a browser has no such cap. Script files run in the page-script task
/// (`svc-jsrun`), the screen stays live meanwhile and leaving the page stops them.
pub const SCRIPT_BUDGET: u64 = 200_000_000;

/// JSDIAG (temporary): a script file that ran longer than a plain task may: how long.
fn long_script_diag(vm: &Vm, file: &str) {
    if vm.steps <= TASK_BUDGET {
        return;
    }
    if let Some(f) = vm.host_ref::<DomHost>().and_then(|h| h.diag) {
        let short: String = file.rsplit('/').next().unwrap_or(file).chars().take(60).collect();
        f(1, &alloc::format!("JSDIAG long script {}: {} M steps (plain tasks stop at {} M)", short, vm.steps / 1_000_000, TASK_BUDGET / 1_000_000));
    }
}

static PRELUDE: &str = include_str!("prelude.js");

/// Test aid (harshot `GC_STRESS=n`): every VM made after this asks for a collection at its
/// next safe point every n allocations (`Vm::gc_stress`); 0 = off.
pub static GC_STRESS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

fn console_sink(vm: &mut Vm, lvl: u8, msg: &str) {
    let h = host(vm);
    if h.out.console.len() < 500 {
        let m: String = msg.chars().take(2000).collect();
        h.out.console.push((lvl, m));
    }
}

/// HYDRDIAG (temporary): one DOM node as a short label.
fn hydr_label(doc: &Document, n: NodeId) -> String {
    if n == NONE {
        return String::from("null");
    }
    match &doc.node(n).data {
        NodeData::Element(e) => {
            let mut s = alloc::format!("<{}", e.name);
            if let Some(i) = e.attr("id") {
                s.push('#');
                s.push_str(i);
            }
            if let Some(c) = e.attr("class") {
                for k in c.split_ascii_whitespace().take(2) {
                    s.push('.');
                    s.push_str(k);
                }
            }
            s.push('>');
            s
        }
        NodeData::Text(t) => {
            let t: String = t.chars().take(30).map(|c| if c == '\n' { '~' } else { c }).collect();
            alloc::format!("#text\"{}\"", t)
        }
        NodeData::Comment(t) => {
            let t: String = t.chars().take(20).collect();
            alloc::format!("<!--{}-->", t)
        }
        NodeData::Document => String::from("#document"),
        NodeData::Fragment => String::from("#fragment"),
        NodeData::Doctype(_) => String::from("<!doctype>"),
    }
}

/// HYDRDIAG (temporary): a node with up to 5 ancestors, outermost first.
fn hydr_path(doc: &Document, n: NodeId) -> String {
    let mut chain = Vec::new();
    let mut p = if n == NONE { NONE } else { doc.node(n).parent };
    while p != NONE && chain.len() < 5 {
        chain.push(hydr_label(doc, p));
        p = doc.node(p).parent;
    }
    chain.reverse();
    chain.push(hydr_label(doc, n));
    chain.join(" > ")
}

/// HYDRDIAG (temporary): a React fiber's `type` as a short name.
fn fiber_name(vm: &mut Vm, fiber: ObjId) -> String {
    let get = |vm: &mut Vm, o: ObjId, k: &str| -> Value {
        let key = vm.key_str(k);
        vm.get(o, key).unwrap_or(Value::Undefined)
    };
    let ty = get(vm, fiber, "type");
    let tag = get(vm, fiber, "tag");
    let tag = if let Value::Number(n) = tag { n as i32 } else { -1 };
    let mut name = match &ty {
        Value::String(_) => vm.to_string_lossy(&ty),
        Value::Object(t) => {
            let t = *t;
            let mut n = String::new();
            for k in ["displayName", "name"] {
                if let Value::String(_) = get(vm, t, k) {
                    let v = get(vm, t, k);
                    n = vm.to_string_lossy(&v);
                    break;
                }
            }
            if n.is_empty() {
                for k in ["render", "type"] {
                    if let Value::Object(inner) = get(vm, t, k) {
                        let v = get(vm, inner, "name");
                        if let Value::String(_) = v {
                            n = alloc::format!("{}({})", k, vm.to_string_lossy(&v));
                            break;
                        }
                    }
                }
            }
            if n.is_empty() { String::from("obj") } else { n }
        }
        Value::Null | Value::Undefined => String::new(),
        _ => vm.to_string_lossy(&ty),
    };
    // host elements: class / id from the props React is about to hydrate
    if let Value::Object(props) = get(vm, fiber, "pendingProps") {
        for (k, pre) in [("id", "#"), ("className", ".")] {
            let v = get(vm, props, k);
            if let Value::String(_) = v {
                let v = vm.to_string_lossy(&v);
                let v: String = v.split_ascii_whitespace().take(2).collect::<Vec<_>>().join(".");
                name.push_str(pre);
                name.push_str(&v);
            }
        }
    }
    alloc::format!("{}[{}]", if name.is_empty() { "-" } else { &name }, tag)
}

/// HYDRDIAG (temporary): the fiber React failed to hydrate and its parents (from the
/// first argument of the JS function that built the error).
fn hydr_fibers(vm: &mut Vm) -> Option<String> {
    let f = match vm.top_arg(0) {
        Some(Value::Object(o)) => *o,
        _ => return None,
    };
    let mut out = Vec::new();
    let mut cur = Some(f);
    while let Some(o) = cur {
        if out.len() >= 16 {
            break;
        }
        out.push(fiber_name(vm, o));
        let key = vm.key_str("return");
        cur = match vm.get(o, key) {
            Ok(Value::Object(p)) => Some(p),
            _ => None,
        };
    }
    Some(out.join(" < "))
}

/// THROWDIAG (temporary): errors thrown by this page so far (the first `THROW_DIAG_MAX`
/// are logged, also the ones its own code catches: a page that stops without an error in
/// the log swallowed one).
static THROWS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
const THROW_DIAG_MAX: u32 = 60;

/// Diag text without ids and address queries (a key or an error message may hold a user
/// id or a one-time token): runs of 6+ digits become `#`, `?...` up to a space becomes `?…`.
pub fn diag_mask(s: &str, max: usize) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    let mut in_query = false;
    for c in s.chars() {
        if in_query {
            if c.is_whitespace() {
                in_query = false;
                out.push(c);
            }
            continue;
        }
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out.push_str(if digits.len() >= 6 { "#" } else { &digits });
            digits.clear();
        }
        if c == '?' {
            out.push_str("?…");
            in_query = true;
            continue;
        }
        out.push(c);
        if out.len() >= max {
            break;
        }
    }
    if !digits.is_empty() {
        out.push_str(if digits.len() >= 6 { "#" } else { &digits });
    }
    out.chars().take(max).collect()
}

/// A data property of `o` or its prototypes (no getters run).
fn plain_prop(vm: &Vm, o: smiley_js::ObjId, name: &str) -> Option<Value> {
    use smiley_js::object::PropVal;
    let a = vm.atoms.lookup(name)?;
    let mut cur = Some(o);
    for _ in 0..4 {
        let c = cur?;
        if let Some(p) = vm.obj(c).props.get(&PropKey::Atom(a)) {
            return match p.val {
                PropVal::Data(v) => Some(v.clone()),
                _ => None,
            };
        }
        cur = vm.obj(c).proto;
    }
    None
}

/// THROWDIAG (temporary): one line per thrown error (name: message | function (file:line)),
/// through the host's diag hook. Runs inside the unwinding: reads only, never runs JS.
fn throw_diag(vm: &Vm, v: &Value) {
    use core::sync::atomic::Ordering;
    let Some(f) = vm.host_ref::<DomHost>().and_then(|h| h.diag) else { return };
    let text = match v {
        Value::Object(o) => {
            // a thrown promise / thenable = React Suspense waiting for data, not an error
            if !matches!(vm.obj(*o).kind, ObjKind::Error(_)) {
                return;
            }
            let name = match plain_prop(vm, *o, "name") {
                Some(Value::String(s)) => String::from(s.as_str()),
                _ => String::from("Error"),
            };
            let msg = match plain_prop(vm, *o, "message") {
                Some(Value::String(s)) => diag_mask(s.as_str(), 140),
                _ => String::new(),
            };
            alloc::format!("{}: {}", name, msg)
        }
        Value::String(s) => alloc::format!("(string) {}", diag_mask(s.as_str(), 140)),
        Value::Number(n) => alloc::format!("(number) {}", n),
        Value::Undefined => String::from("(undefined)"),
        Value::Null => String::from("(null)"),
        _ => String::from("(other)"),
    };
    let at = |vm: &Vm| match vm.frames.last() {
        Some(fr) => {
            let file = fr.code.file.as_ref();
            let short = file.rsplit('/').next().unwrap_or(file);
            let short: String = short.chars().take(40).collect();
            let fname = if fr.code.name.is_empty() { "<anon>" } else { fr.code.name.as_str() };
            alloc::format!("{} ({}:{})", fname, short, fr.code.line_at(fr.pc.saturating_sub(1)))
        }
        None => String::from("(no frame)"),
    };
    // a script stopped for "Out of memory": what fills its object table (once a realm, FRAME
    // line without webdiag, also for the page)
    if vm.oom {
        if let Some(h) = vm.host_ref::<DomHost>() {
            if !h.oom_noted.get() {
                h.oom_noted.set(true);
                f(1, &alloc::format!("FRAMEDIAG [{}] out of memory: {} | at {}", realm_label(h), vm.table_report(), at(vm)));
            }
        }
    }
    // a frame realm: FRAME lines (written without webdiag), 40 per realm, the text without
    // token-like runs (`netdiag::redact`)
    if let Some(h) = vm.host_ref::<DomHost>().filter(|h| h.realm != 0) {
        let n = h.frame_throws.get() + 1;
        h.frame_throws.set(n);
        if n <= 40 {
            f(1, &alloc::format!("FRAMEDIAG [{}] threw #{} {} | {}", realm_label(h), n, crate::netdiag::redact(&text, 170), at(vm)));
        } else if n == 41 {
            f(1, &alloc::format!("FRAMEDIAG [{}] threw more errors: not logged", realm_label(h)));
        }
        return;
    }
    let n = THROWS.fetch_add(1, Ordering::Relaxed) + 1;
    if n > THROW_DIAG_MAX {
        if n == THROW_DIAG_MAX + 1 {
            f(1, "THROWDIAG more errors are not logged");
        }
        return;
    }
    f(1, &alloc::format!("THROWDIAG #{} {} | {}", n, text.chars().take(170).collect::<String>(), at(vm)));
}

/// FRAMEDIAG (temporary): "frame <host>", "worker <host>" or "page <host>" for log lines.
pub(crate) fn realm_label(h: &DomHost) -> String {
    let what = if h.is_worker {
        "worker"
    } else if h.realm != 0 {
        "frame"
    } else {
        "page"
    };
    let url = h.url.strip_prefix("blob:").unwrap_or(&h.url);
    alloc::format!("{} {}", what, crate::url::host(url))
}

/// FRAMEDIAG (temporary): the code that runs now, innermost first: the Facebook-style module
/// (`__d("Name"`) around each JS frame, else `function (file:line)`; repeats left out.
pub(crate) fn js_where(vm: &Vm, frames: usize) -> String {
    let mut parts: Vec<String> = Vec::new();
    for fr in vm.frames.iter().rev().take(frames) {
        let pc = fr.pc.saturating_sub(1);
        let module = fr.code.source.as_ref().and_then(|src| {
            let mut off = (fr.code.pos_at(pc).1 as usize).min(src.len());
            if off == 0 {
                off = (fr.code.src_range.0 as usize).min(src.len());
            }
            while off > 0 && !src.is_char_boundary(off) {
                off -= 1;
            }
            let at = src[..off].rfind("__d(\"")?;
            let rest = &src[at + 5..];
            let end = rest.find('"')?;
            let name = &rest[..end];
            (end <= 100 && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'.' | b'$' | b'-'))).then(|| String::from(name))
        });
        let part = match module {
            Some(m) => m,
            None => {
                let file = fr.code.file.as_ref();
                let short: String = file.rsplit('/').next().unwrap_or(file).chars().take(40).collect();
                let fname = if fr.code.name.is_empty() { "<anon>" } else { fr.code.name.as_str() };
                alloc::format!("{} ({}:{})", fname, short, fr.code.line_at(pc))
            }
        };
        if parts.last() != Some(&part) {
            parts.push(part);
        }
    }
    if parts.is_empty() {
        String::from("(no script)")
    } else {
        parts.join(" < ")
    }
}

/// FRAMEDIAG (temporary): a script touches an embedded page (`<iframe>`): what it did, the
/// frame (its address without the query, name, size attributes, the labels around it) and
/// the code that did it. Each (frame, what) once, at most 60 lines a page.
pub(crate) fn frame_diag(vm: &mut Vm, n: NodeId, what: u8, label: &str) {
    let Some(f) = vm.host_ref::<DomHost>().and_then(|h| h.diag) else { return };
    let h = host(vm);
    if !h.doc.is_tag(n, "iframe") || h.frame_seen.len() >= 60 || h.frame_seen.contains(&(n, what)) {
        return;
    }
    h.frame_seen.push((n, what));
    let doc = &h.doc;
    let src = doc.attr(n, "src").map(crate::netdiag::log_url).unwrap_or_else(|| String::from("(none)"));
    let mut attrs = String::new();
    if let Some(e) = doc.element(n) {
        for (k, v) in e.attrs.iter() {
            if matches!(k.as_str(), "src" | "class" | "style") {
                continue;
            }
            let v = if k == "srcdoc" { alloc::format!("<{} chars>", v.chars().count()) } else { diag_mask(v, 60) };
            attrs.push_str(&alloc::format!(" {}='{}'", k, v));
        }
    }
    // the nearest labels above it (aria-label / role / data-testid / id): what the page calls it
    let mut around = String::new();
    let mut c = doc.node(n).parent;
    let mut k = 0;
    while c != NONE && k < 12 && around.len() < 200 {
        for a in ["aria-label", "role", "data-testid", "id"] {
            if let Some(v) = doc.attr(c, a) {
                around.push_str(&alloc::format!(" {}={}", a, diag_mask(v, 50)));
            }
        }
        c = doc.node(c).parent;
        k += 1;
    }
    let connected = doc.is_connected(n);
    let line = alloc::format!(
        "FRAMEDIAG {} | iframe src {}{} | in document {} | labels above:{} | from {}",
        label,
        src,
        attrs,
        connected,
        if around.is_empty() { " -" } else { around.as_str() },
        js_where(vm, 12)
    );
    f(1, &line.chars().take(900).collect::<String>());
}

/// HYDRDIAG (temporary): on a React hydration error, log the DOM nodes React walked last.
fn hydr_diag(vm: &mut Vm, msg: &str) {
    if !(msg.contains("React error #418") || msg.contains("React error #419") || msg.contains("React error #423") || msg.contains("React error #425")) {
        return;
    }
    if host(vm).hydr_dumps >= 2 {
        return;
    }
    let full = vm.stack_trace(msg);
    let fibers = hydr_fibers(vm);
    // the source around the call site in the 3 innermost JS frames (which React check failed)
    let mut srcs = Vec::new();
    for f in vm.frames.iter().rev().take(3) {
        let Some(src) = f.code.source.as_ref() else { continue };
        let (_, off) = f.code.pos_at(f.pc.saturating_sub(1));
        let (a, b) = (f.code.src_range.0 as usize, f.code.src_range.1 as usize);
        let (mut lo, mut hi) = if b - a <= 700 { (a, b) } else { ((off as usize).saturating_sub(450).max(a), (off as usize + 250).min(b)) };
        hi = hi.min(src.len());
        while lo < hi && !src.is_char_boundary(lo) {
            lo += 1;
        }
        while hi > lo && !src.is_char_boundary(hi) {
            hi -= 1;
        }
        let name = if f.code.name.is_empty() { "<anon>" } else { f.code.name.as_str() };
        let t: String = src[lo..hi].chars().map(|c| if c == '\n' { ' ' } else { c }).collect();
        srcs.push(alloc::format!("HYDRDIAG   src {} @{} [{}..{}]: {}", name, off, lo, hi, t));
    }
    let h = host(vm);
    h.hydr_dumps += 1;
    let mut lines = Vec::new();
    let first = msg.lines().next().unwrap_or("");
    lines.push(alloc::format!("HYDRDIAG {}", first.chars().take(120).collect::<String>()));
    // fiber = what the client renders here ([n] = React work tag: 5 host element, 6 text,
    // 13 Suspense, 0 function component, 11 forwardRef, 14/15 memo, 3 root)
    lines.push(alloc::format!("HYDRDIAG   client fiber: {}", fibers.as_deref().unwrap_or("(no fiber arg)")));
    for l in full.lines().skip(1).take(8) {
        lines.push(alloc::format!("HYDRDIAG   js {}", l.trim()));
    }
    lines.extend(srcs);
    let doc = &h.doc;
    for k in 0..16 {
        let (from, to, kind) = h.walk[(h.walk_i + k) % 16];
        if kind == 0 {
            continue;
        }
        lines.push(alloc::format!("HYDRDIAG   walk {} {} -> {}", if kind == 7 { "firstChild " } else { "nextSibling" }, hydr_label(doc, from), hydr_label(doc, to)));
    }
    let (from, to, _) = h.walk[(h.walk_i + 15) % 16];
    lines.push(alloc::format!("HYDRDIAG   last at {}", hydr_path(doc, if to != NONE { to } else { from })));
    let parent = if from == NONE { NONE } else { doc.node(from).parent };
    if parent != NONE {
        let kids: Vec<String> = doc.children(parent).take(14).map(|c| hydr_label(doc, c)).collect();
        lines.push(alloc::format!("HYDRDIAG   siblings: {}", kids.join(" ")));
    }
    for l in lines {
        console_sink(vm, 2, &l);
    }
}

/// W4a: the longest a realm's own timers and script runs wait for its kids' due work.
pub const DEFER_MAX_MS: f64 = 3000.0;
/// W4a: pumps in a row the page's script files wait for its kids at most (see `files_wait_for_kids`).
pub const FILES_HOLD_MAX: u32 = 90;

impl Script {
    /// A request id that belongs to a frame's or worker's realm (routed down by `complete`).
    pub fn is_kid_request(&self, id: u32) -> bool {
        self.routes.contains_key(&id)
    }

    /// Kids (frames, workers, the realms inside them) have work due now: timers due, a tick
    /// that asked to go on, or a script file waiting to run. W4a (10-18): a captcha's frames
    /// and worker must not wait behind the page's long script jobs (reCAPTCHA gives itself
    /// 15 s), so the host and `tick` let them go first.
    pub fn kids_due(&self, now: f64) -> bool {
        self.kids.iter().any(|k| {
            let s = &k.script;
            let timer = s.tick_wait_ms >= 0.0 && now - s.ticked_at >= s.tick_wait_ms;
            let ready = !k.loader.done() && k.loader.items.iter().any(|it| it.st == loader::St::Ready);
            s.tick_more || timer || ready || s.kids_due(now)
        })
    }

    /// Whether this realm's own work may be put off for its kids now: they have work due and
    /// it has not waited more than `DEFER_MAX_MS` in a row (then it runs whatever the kids do).
    pub fn defer_for_kids(&mut self, now: f64) -> bool {
        if self.kids.is_empty() || !self.kids_due(now) {
            self.deferred_ms = 0.0;
            self.deferred_from = 0.0;
            return false;
        }
        if self.deferred_from == 0.0 {
            self.deferred_from = now;
        }
        self.deferred_ms = now - self.deferred_from;
        if self.deferred_ms > DEFER_MAX_MS {
            self.deferred_ms = 0.0;
            self.deferred_from = 0.0;
            return false;
        }
        true
    }

    /// A kid (or a realm inside one) waits for the network: one of its requests is in flight.
    pub fn kids_waiting(&self) -> bool {
        !self.routes.is_empty() || self.kids.iter().any(|k| k.script.kids_waiting())
    }

    /// Whether the page's own script files may wait for its kids now (W4a, host side): a kid
    /// has work due, waits for a network answer, or the host loads a frame (`host_busy`) -
    /// that answer will want the thread (reCAPTCHA's reload answer and its challenge frame
    /// came while a 14 MB page script ran for 3.5 s and the 15 s window closed, 10-18).
    /// The cap counts *pumps* held in a row (`FILES_HOLD_MAX`), not wall time: one pump that
    /// ran a 7 s worker job must not use the cap up, or the page's 6 s script follows right
    /// after it (02:53 / 02:55 logs, 10-18) - while a kid's timer loop that is always due
    /// (an advert's animation) lets a page file through every few dozen pumps.
    pub fn files_wait_for_kids(&mut self, now: f64, host_busy: bool) -> bool {
        let busy = !self.kids.is_empty() && (host_busy || self.kids_waiting() || self.kids_due(now));
        if !busy {
            self.files_held = 0;
            self.files_from = 0.0;
            return false;
        }
        if self.files_from == 0.0 {
            self.files_from = now;
        }
        self.files_held += 1;
        if self.files_held > FILES_HOLD_MAX {
            self.files_held = 0;
            self.files_from = 0.0;
            return false;
        }
        true
    }

    /// How long the page's script files have waited for its kids (0 = they do not wait).
    pub fn files_wait_ms(&self, now: f64) -> f64 {
        if self.files_from == 0.0 { 0.0 } else { now - self.files_from }
    }

    /// Every VM this script owns, its own first, then the realms of its frames and workers
    /// (recursively): `f(label, vm)`, label = "page" or the realm's number + address host.
    pub fn each_vm(&mut self, f: &mut dyn FnMut(&str, &mut Vm)) {
        self.each_vm_labeled("page", f);
    }
    fn each_vm_labeled(&mut self, label: &str, f: &mut dyn FnMut(&str, &mut Vm)) {
        f(label, &mut self.vm);
        for k in self.kids.iter_mut() {
            let host = k.url.split("//").nth(1).unwrap_or("").split('/').next().unwrap_or("");
            let l = alloc::format!("{} {} {}", if k.worker.is_some() { "worker" } else { "frame" }, k.realm, host);
            k.script.each_vm_labeled(&l, f);
        }
    }
    pub fn new(url: &str, base: &str, viewport: (f32, f32), now_fn: fn() -> f64) -> Script {
        THROWS.store(0, core::sync::atomic::Ordering::Relaxed);
        Self::build(url, base, viewport, now_fn, 0, NONE, 0, url, base, None)
    }

    /// A page world that was made before its document arrived (the host makes one on another core while the
    /// document downloads: web-speed-4 F3.1) gets the page it is for: the address the document really came
    /// from (a redirect), its base and the viewport. Only before any of the page's scripts ran. The prelude
    /// keeps none of the three (`location`, `document.URL`, `baseURI`, `innerWidth` .. ask the host each
    /// time): test `rebound_world_equals_a_fresh_one`. What it does keep is its start time
    /// (`performance.timeOrigin`), which then is the start of the navigation.
    pub fn rebind(&mut self, url: &str, base: &str, viewport: (f32, f32)) {
        THROWS.store(0, core::sync::atomic::Ordering::Relaxed);
        let h = host(&mut self.vm);
        h.url = String::from(url);
        h.base = String::from(base);
        h.top_url = String::from(url);
        h.top_base = String::from(base);
        h.viewport = viewport;
    }

    /// A realm: the page's (`realm` 0) or a frame document's (`root` = its document, `ctx` =
    /// its iframe; `top_url` / `top_base` = the page's).
    #[allow(clippy::too_many_arguments)]
    /// `doc`: the page's document for a frame realm (its prelude runs with it in place).
    pub(crate) fn build(url: &str, base: &str, viewport: (f32, f32), now_fn: fn() -> f64, realm: u32, root: NodeId, ctx: u32, top_url: &str, top_base: &str, doc: Option<&mut Document>) -> Script {
        // shares compiled scripts with earlier pages when the host enabled the code cache
        let mut vm = Vm::new_cached();
        vm.gc_stress = GC_STRESS.load(core::sync::atomic::Ordering::Relaxed);
        vm.console = Some(console_sink);
        vm.error_hook = Some(hydr_diag);
        vm.throw_hook = Some(throw_diag);
        vm.now_ms = Some(now_fn);
        let hostv = DomHost {
            doc: Document::new(),
            url: String::from(url),
            base: String::from(base),
            layout: core::ptr::null(),
            styles: core::ptr::null(),
            viewport,
            scroll: (0.0, 0.0),
            now: 0.0,
            out: Outbox::default(),
            next_req: 1,
            focus: NONE,
            local_storage: BTreeMap::new(),
            session_storage: BTreeMap::new(),
            cookies: Vec::new(),
            ready_state: "loading",
            current_script: NONE,
            upgrading: NONE,
            protos: Protos::default(),
            mo: MoState::default(),
            io_state: BTreeMap::new(),
            io_next: 1,
            by_name: Vec::new(),
            ran_scripts: Vec::new(),
            dark: false,
            doc_obj: 0,
            modules: Vec::new(),
            import_map: Vec::new(),
            user_agent: String::from("Mozilla/5.0 AppleWebKit/537.36 (KHTML, like Gecko) Webly/1.0 Chrome/120.0 Safari/537.36"),
            diag: None,
            walk: [(NONE, NONE, 0); 16],
            walk_i: 0,
            hydr_dumps: 0,
            ls_seen: Vec::new(),
            frame_seen: Vec::new(),
            frame_throws: core::cell::Cell::new(0),
            oom_noted: core::cell::Cell::new(false),
            worker_spawns: Vec::new(),
            worker_ends: Vec::new(),
            is_worker: false,
            reflow: None,
            fresh: None,
            page_layout: core::ptr::null(),
            page_styles: core::ptr::null(),
            style_key: 0,
            rect_ix: None,
            layout_ok_of: (0, 0),
            layout_ok_gen: u32::MAX,
            worker_close: false,
            imports: BTreeMap::new(),
            sync_fetch: None,
            rules: None,
            realm,
            root,
            ctx_key: ctx,
            top_url: String::from(top_url),
            top_base: String::from(top_base),
            side: BTreeMap::new(),
            frame_origin: (0.0, 0.0),
        };
        vm.host = Some(Box::new(hostv));
        vm.host_get = Some(style::host_get);
        vm.host_set = Some(style::host_set);
        vm.host_keys = Some(style::host_keys);
        vm.module_loader = Some(modules::dynamic_import);
        node::init(&mut vm);
        host_fns::init(&mut vm);
        let cfg = realms::KidCfg { mem_low: None, max_objs: vm.max_objs, diag: None, cookies: None, now_fn, sync_fetch: None, offload: None };
        let mut s = Script { vm, errors: 0, tick_budget_ms: 8.0, tick_more: false, tick_wait_ms: -1.0, ticked_at: 0.0, deferred_ms: 0.0, deferred_from: 0.0, files_from: 0.0, files_held: 0, last_list: 0, kids: Vec::new(), routes: BTreeMap::new(), cfg, ports: BTreeMap::new(), checked: Vec::new(), msg_diag: 0, held: Vec::new(), away: Vec::new(), gc_seen: 0, gc_lines: 0 };
        let mut empty = Document::new();
        let d = match doc {
            Some(d) => d,
            None => &mut empty,
        };
        let ctx = PageCtx { layout: None, styles: None, viewport, scroll: (0.0, 0.0), now: now_fn(), reflow: None, style_key: 0 };
        s.with(d, &ctx, |vm| {
            vm.begin_task(0);
            if let Err(e) = vm.eval_script(PRELUDE, "prelude.js") {
                let m = vm.error_to_string(&e);
                console_sink(vm, 3, &m);
            }
        });
        s
    }

    /// Runs `f` with `doc` moved into the VM (moved back afterwards).
    pub fn with<R>(&mut self, doc: &mut Document, ctx: &PageCtx, f: impl FnOnce(&mut Vm) -> R) -> R {
        {
            let h = host(&mut self.vm);
            core::mem::swap(&mut h.doc, doc);
            h.page_layout = ctx.layout.map(|l| l as *const LayoutResult).unwrap_or(core::ptr::null());
            h.page_styles = ctx.styles.map(|s| s as *const Styles).unwrap_or(core::ptr::null());
            h.style_key = ctx.style_key;
            // a forced reflow kept from an earlier call is newer than the host's layout while the
            // host's style epoch did not change (L1.2): the reads start from it. (A replaced
            // document, cleared change logs or a box scrolled since - its rects moved - drop it.)
            let d = &h.doc;
            let keep = ctx.style_key != 0
                && h.fresh.as_ref().map(|f| f.key == ctx.style_key && f.styles.nodes.len() <= d.nodes.len() && d.attr_log.len() >= f.mark.0 && d.struct_log.len() >= f.mark.1 && f.scroll_gen == d.scroll_gen).unwrap_or(false);
            if !keep {
                h.fresh = None;
            }
            match h.fresh.as_ref() {
                Some(f) => {
                    h.layout = &f.layout as *const LayoutResult;
                    h.styles = &f.styles as *const Styles;
                }
                None => {
                    h.layout = h.page_layout;
                    h.styles = h.page_styles;
                }
            }
            // (the closure lives as long as `ctx`, longer than this call)
            h.reflow = ctx.reflow.map(|r| unsafe { core::mem::transmute::<*const ReflowFn<'_>, *const ReflowFn<'static>>(r as *const ReflowFn<'_>) });
            h.viewport = ctx.viewport;
            h.scroll = ctx.scroll;
            h.now = ctx.now;
        }
        let r = f(&mut self.vm);
        // FRAMEDIAG (temporary): collections made inside running scripts (at safe points),
        // the first 12 calls with any, then every 50th
        if self.vm.gc_in_task != self.gc_seen {
            let n = self.vm.gc_in_task.wrapping_sub(self.gc_seen);
            self.gc_seen = self.vm.gc_in_task;
            self.gc_lines += 1;
            if self.gc_lines <= 12 || self.gc_lines % 50 == 0 {
                if let Some(d) = host_ref(&self.vm).diag {
                    let line = alloc::format!(
                        "FRAMEDIAG [{}] collected {} times while its scripts ran ({} in all): {} objects alive after the last, cap {}",
                        realm_label(host_ref(&self.vm)),
                        n,
                        self.vm.gc_in_task,
                        self.vm.live_at_gc,
                        self.vm.max_objs
                    );
                    d(1, &line);
                }
            }
        }
        // every way into the page (a network answer, an event, a script) can make garbage,
        // not only the timers of `tick`: collect when enough piled up (no script runs now)
        self.vm.maybe_gc();
        let h = host(&mut self.vm);
        core::mem::swap(&mut h.doc, doc);
        h.layout = core::ptr::null();
        h.styles = core::ptr::null();
        h.page_layout = core::ptr::null();
        h.page_styles = core::ptr::null();
        h.reflow = None;
        if h.style_key == 0 {
            h.fresh = None;
        }
        r
    }

    /// The forced reflow kept from the last calls (L1.4: the host's restyle takes it instead
    /// of doing the same work again), if it was made under `key` - the host's style epoch now.
    /// Whatever is kept is gone afterwards either way.
    pub fn take_fresh(&mut self, key: u64) -> Option<Box<Fresh>> {
        let f = host(&mut self.vm).fresh.take()?;
        if key != 0 && f.key == key {
            Some(f)
        } else {
            None
        }
    }

    /// Drops a kept forced reflow (memory short, a new document).
    pub fn drop_fresh(&mut self) {
        let h = host(&mut self.vm);
        h.fresh = None;
        h.rect_ix = None;
    }

    /// Cap on the page's objects (`Vm::max_objs`); the host's `mem_low` hook still stops
    /// the page earlier when memory runs short.
    pub fn set_max_objects(&mut self, n: u32) {
        self.vm.max_objs = n;
        // a frame's realm gets half (the page is what the user came for)
        self.cfg.max_objs = n / 2;
    }

    fn report(vm: &mut Vm, e: &Value) {
        let m = vm.error_to_string(e);
        console_sink(vm, 3, &m);
    }

    /// Runs a classic script (inline or loaded) for `<script>` element `node`.
    pub fn run_script(&mut self, doc: &mut Document, ctx: &PageCtx, src: &str, file: &str, node: NodeId) -> bool {
        let mut ok = true;
        self.with(doc, ctx, |vm| {
            host(vm).current_script = node;
            vm.begin_task(SCRIPT_BUDGET);
            if let Err(e) = vm.eval_script_collecting(src, file) {
                Self::report(vm, &e);
                ok = false;
            }
            host(vm).current_script = NONE;
            vm.run_jobs_collecting();
            long_script_diag(vm, file);
        });
        if !ok {
            self.errors += 1;
        }
        self.after_call(doc, ctx);
        ok
    }

    /// Calls a global prelude function `name(args...)` as a task.
    pub fn call_global(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Value> {
        let k = vm.key_str(name);
        let g = vm.global;
        let f = vm.get(g, k).ok()?;
        if !vm.is_callable(&f) {
            return None;
        }
        // nested calls (from inside a running script) keep the outer budget
        if vm.frames.is_empty() {
            vm.begin_task(task_budget(vm));
        }
        match vm.call(&f, Value::Undefined, args) {
            Ok(v) => Some(v),
            Err(e) => {
                Self::report(vm, &e);
                None
            }
        }
    }

    /// `call_global` for a task the host holds nothing across (its arguments are pinned):
    /// a long script in it is collected at its safe points (`Vm::call_collecting`), not only
    /// after it - a worker or a page that makes much garbage in one task runs to its end.
    pub fn call_global_collecting(vm: &mut Vm, name: &str, args: &[Value]) -> Option<Value> {
        let k = vm.key_str(name);
        let g = vm.global;
        let f = vm.get(g, k).ok()?;
        if !vm.is_callable(&f) {
            return None;
        }
        if vm.frames.is_empty() {
            vm.begin_task(task_budget(vm));
        }
        match vm.call_collecting(&f, Value::Undefined, args) {
            Ok(v) => Some(v),
            Err(e) => {
                Self::report(vm, &e);
                None
            }
        }
    }

    /// Timers, animation frames and microtasks. Call about every frame.
    pub fn tick(&mut self, doc: &mut Document, ctx: &PageCtx) {
        // frame documents with scripts get a realm of their own, gone ones lose it (before the
        // frames' `load`: a frame whose scripts still run holds its iframe's `load` back)
        self.sync_kids(doc, ctx);
        let me = self.realm();
        let budget = Value::Number(self.tick_budget_ms);
        // a new layout moved things: IntersectionObserver / ResizeObserver look again (a
        // browser checks them after every layout, not only on scroll)
        let list = ctx.layout.map(|l| l.list.serial).unwrap_or(0);
        let relaid = list != self.last_list;
        self.last_list = list;
        let worker = host_ref(&self.vm).is_worker;
        let relaid = relaid && !worker;
        let now_ms = (self.cfg.now_fn)();
        self.ticked_at = now_ms;
        // W4a: kids with due work go first, and this realm's own timers wait for the next
        // tick (at most DEFER_MAX_MS in a row)
        if self.defer_for_kids(now_ms) {
            self.tick_kids(doc, ctx);
            self.tick_more = true;
            self.tick_wait_ms = 0.0;
            self.after_call(doc, ctx);
            return;
        }
        let wait = self.with(doc, ctx, |vm| {
            // frames whose document finished loading: `load` at the frame's window and its iframe
            let loads = if worker { Vec::new() } else { crate::frames::take_load_events_in(&mut host(vm).doc, Some(me)) };
            for ifr in loads {
                if host(vm).doc.is_connected(ifr) {
                    // FRAMEDIAG (temporary): which realm fires a frame's `load` (once a frame)
                    let label = alloc::format!("the frame's load event fires (in realm {})", me);
                    frame_diag(vm, ifr, 9, &label);
                    let w = wrap(vm, ifr);
                    Self::call_global(vm, "__frameLoaded", &[w]);
                    vm.run_jobs();
                }
            }
            if relaid {
                Self::call_global(vm, "__layoutChanged", &[]);
            }
            let now = Value::Number(vm.now());
            let wait = match Self::call_global_collecting(vm, "__tick", &[now, budget]) {
                Some(Value::Number(n)) => n,
                _ => -1.0,
            };
            vm.run_jobs_collecting();
            Self::report_unhandled(vm);
            vm.maybe_gc();
            wait
        });
        self.tick_more = wait == 0.0;
        self.tick_wait_ms = wait;
        // the frames' realms (their scripts, timers, the realms inside them)
        if !self.kids.is_empty() || !self.away.is_empty() {
            self.tick_kids(doc, ctx);
        }
        // a worker on another core (MC2): look for its return soon
        if !self.away.is_empty() && (self.tick_wait_ms < 0.0 || self.tick_wait_ms > 50.0) {
            self.tick_wait_ms = 50.0;
        }
        self.after_call(doc, ctx);
    }

    /// Promise rejections nobody handled: "Uncaught (in promise)".
    fn report_unhandled(vm: &mut Vm) {
        let list = core::mem::take(&mut vm.unhandled);
        for p in list {
            let Value::Object(o) = p else { continue };
            let v = match &vm.obj(o).kind {
                ObjKind::Promise(d) if !d.handled => d.value.clone(),
                _ => continue,
            };
            let m = vm.error_to_string(&v);
            console_sink(vm, 3, &alloc::format!("Uncaught (in promise) {}", m));
        }
    }

    /// Starts a `<script type=module>` (external `url` or inline `src`).
    pub fn start_module(&mut self, doc: &mut Document, ctx: &PageCtx, node: NodeId, url: Option<&str>, src: Option<&str>) {
        self.with(doc, ctx, |vm| {
            match (url, src) {
                (Some(u), _) => {
                    modules::entry(vm, u, node);
                }
                (None, Some(s)) => {
                    modules::inline(vm, s, node);
                }
                _ => {}
            }
            vm.run_jobs();
        });
        self.after_call(doc, ctx);
    }

    /// `<script type=importmap>`.
    pub fn import_map(&mut self, doc: &mut Document, ctx: &PageCtx, text: &str) {
        self.with(doc, ctx, |vm| modules::add_import_map(vm, text));
    }

    /// Modules still loading / not yet evaluated.
    pub fn modules_pending(&self) -> usize {
        modules::pending(&self.vm)
    }

    /// Document parsed + scripts ran: DOMContentLoaded, then load.
    pub fn fire_loaded(&mut self, doc: &mut Document, ctx: &PageCtx) {
        self.with(doc, ctx, |vm| {
            host(vm).ready_state = "interactive";
            Self::call_global(vm, "__fireReady", &[str_val("DOMContentLoaded")]);
            vm.run_jobs();
            host(vm).ready_state = "complete";
            Self::call_global(vm, "__fireReady", &[str_val("load")]);
            vm.run_jobs();
        });
        self.after_call(doc, ctx);
    }

    /// PAGESTATE (temporary): one line on what the page's scripts are waiting for.
    pub fn page_state(&mut self, doc: &mut Document, ctx: &PageCtx) -> String {
        self.with(doc, ctx, |vm| match Self::call_global(vm, "__pageState", &[]) {
            Some(v) => vm.to_string_lossy(&v),
            None => String::new(),
        })
    }

    /// Fires a plain event that does not bubble (`load` / `error` of a stylesheet link).
    pub fn fire_simple(&mut self, doc: &mut Document, ctx: &PageCtx, target: NodeId, kind: &str) {
        let r = crate::frames::realm_of_node(doc, target);
        if r != self.realm() && self.holds(r) {
            self.in_realm(doc, ctx, r, |s, d, c| s.fire_simple(d, c, target, kind));
            self.after_call(doc, ctx);
            return;
        }
        self.with(doc, ctx, |vm| {
            let t = wrap(vm, target);
            Self::call_global(vm, "__fireSimple", &[t, str_val(kind)]);
            vm.run_jobs();
        });
        self.after_call(doc, ctx);
    }

    /// Dispatches a trusted event from the user. Returns false if a handler called
    /// preventDefault().
    pub fn dispatch(&mut self, doc: &mut Document, ctx: &PageCtx, target: NodeId, kind: &str, init: &[(&str, Value)]) -> bool {
        // a target in a frame that runs its own scripts: that frame's realm gets it
        if let Some(ok) = self.dispatch_down(doc, ctx, target, kind, init) {
            self.after_call(doc, ctx);
            return ok;
        }
        let ok = self.with(doc, ctx, |vm| {
            let t = if target == NONE { Value::Object(vm.global) } else { wrap(vm, target) };
            let o = vm.new_object();
            for (k, v) in init {
                let key = vm.key_str(k);
                vm.define_data(o, key, v.clone(), smiley_js::object::DEFAULT_FLAGS);
            }
            let r = Self::call_global(vm, "__dispatchTrusted", &[t, str_val(kind), Value::Object(o)]);
            vm.run_jobs();
            !matches!(r, Some(Value::Bool(false)))
        });
        self.after_call(doc, ctx);
        ok
    }

    /// A network request finished.
    pub fn complete(&mut self, doc: &mut Document, ctx: &PageCtx, req: &NetRequest, resp: NetResponse) {
        // a request of a frame's realm: answered there
        if self.routes.contains_key(&req.id) {
            self.complete_kid(doc, ctx, req, resp);
            self.after_call(doc, ctx);
            return;
        }
        self.with(doc, ctx, |vm| {
            match req.kind {
                ReqKind::Script(node) => {
                    let ok = resp.error.is_none() && (200..300).contains(&resp.status);
                    if ok {
                        let src = crate::encoding::decode(&resp.body, "");
                        host(vm).current_script = node;
                        vm.begin_task(SCRIPT_BUDGET);
                        if let Err(e) = vm.eval_script(&src, &req.url) {
                            Self::report(vm, &e);
                        }
                        host(vm).current_script = NONE;
                        vm.run_jobs();
                        long_script_diag(vm, &req.url);
                    }
                    let t = wrap(vm, node);
                    Self::call_global(vm, "__fireSimple", &[t, str_val(if ok { "load" } else { "error" })]);
                }
                ReqKind::Module(idx) => {
                    let ok = resp.error.is_none() && (200..300).contains(&resp.status);
                    if ok {
                        let src = crate::encoding::decode(&resp.body, "");
                        modules::source(vm, idx, &src);
                    } else {
                        let why = resp.error.clone().unwrap_or_else(|| alloc::format!("HTTP {}", resp.status));
                        let m = alloc::format!("Failed to load module {}: {}", req.url, why);
                        host(vm).out.console.push((3, m));
                        modules::fail(vm, idx, &why);
                    }
                }
                ReqKind::Style(node) => {
                    let t = wrap(vm, node);
                    Self::call_global(vm, "__fireSimple", &[t, str_val("load")]);
                }
                ReqKind::Data => {
                    let hdrs = vm.new_array(Vec::new());
                    for (k, v) in &resp.headers {
                        let pair = vm.new_array(alloc::vec![Value::str(k), Value::str(v)]);
                        if let ObjKind::Array(a) = &mut vm.obj_mut(hdrs).kind {
                            a.push(Value::Object(pair));
                        }
                    }
                    let body = vm.new_array_buffer(resp.body);
                    let args = [
                        Value::Number(req.id as f64),
                        Value::Number(resp.status as f64),
                        Value::string(resp.status_text.clone()),
                        Value::string(resp.url.clone()),
                        Value::Object(hdrs),
                        Value::Object(body),
                        match &resp.error {
                            Some(e) => Value::string(e.clone()),
                            None => Value::Null,
                        },
                    ];
                    Self::call_global(vm, "__netDone", &args);
                }
                // (a frame realm's own script file, a worker's import: `complete_kid`)
                ReqKind::Parser(_) | ReqKind::Import(_) => {}
            }
            vm.run_jobs();
        });
        self.after_call(doc, ctx);
    }

    /// The user submits `form` (Enter in a field / a submit button): fires `submit`;
    /// if not cancelled the page's outbox gets `form_submit`.
    pub fn submit(&mut self, doc: &mut Document, ctx: &PageCtx, form: NodeId, submitter: NodeId) {
        let r = crate::frames::realm_of_node(doc, form);
        if r != self.realm() && self.holds(r) {
            self.in_realm(doc, ctx, r, |s, d, c| s.submit(d, c, form, submitter));
            self.after_call(doc, ctx);
            return;
        }
        self.with(doc, ctx, |vm| {
            let f = wrap(vm, form);
            let s = wrap(vm, submitter);
            Self::call_global(vm, "__formSubmit", &[f, s]);
            vm.run_jobs();
        });
        self.after_call(doc, ctx);
    }

    /// Focus moved from `old` to `new` (either may be NONE): blur/focusout, focus/focusin
    /// (each in the realm whose document the element is in).
    pub fn focus_moved(&mut self, doc: &mut Document, ctx: &PageCtx, old: NodeId, new: NodeId) {
        let me = self.realm();
        let ro = if old != NONE { crate::frames::realm_of_node(doc, old) } else { me };
        let rn = if new != NONE { crate::frames::realm_of_node(doc, new) } else { me };
        if ro != me && ro == rn && self.holds(ro) {
            self.in_realm(doc, ctx, ro, |s, d, c| s.focus_moved(d, c, old, new));
        } else {
            if ro != me && self.holds(ro) {
                self.in_realm(doc, ctx, ro, |s, d, c| s.focus_moved(d, c, old, NONE));
            }
            if rn != me && self.holds(rn) {
                self.in_realm(doc, ctx, rn, |s, d, c| s.focus_moved(d, c, NONE, new));
            }
        }
        let old_here = if ro == me { old } else { NONE };
        let new_here = if rn == me { new } else { NONE };
        self.with(doc, ctx, |vm| {
            host(vm).focus = new;
            if old_here != NONE {
                let t = wrap(vm, old_here);
                Self::call_global(vm, "__fireFocus", &[t, str_val("blur")]);
            }
            if new_here != NONE {
                let t = wrap(vm, new_here);
                Self::call_global(vm, "__fireFocus", &[t, str_val("focus")]);
            }
            vm.run_jobs();
        });
        self.after_call(doc, ctx);
    }

    /// Runs a `javascript:` URL.
    pub fn run_url(&mut self, doc: &mut Document, ctx: &PageCtx, code: &str) {
        self.run_script(doc, ctx, code, "javascript:", NONE);
    }

    /// Host check for low memory (the running script is stopped when it says so).
    pub fn set_mem_low(&mut self, f: fn(usize) -> bool) {
        self.vm.mem_low = Some(f);
        self.cfg.mem_low = Some(f);
    }

    /// Where frame realms get their `document.cookie` from (the browser's jar, by address).
    pub fn set_cookie_source(&mut self, f: fn(&str) -> Vec<(String, String)>) {
        self.cfg.cookies = Some(f);
    }

    /// A script was stopped because memory ran low.
    /// MEMDIAG (temporary): what fills the page realm's object table - kinds, DOM nodes with a
    /// wrapper (and how many of those are no longer in a document), roots, WeakMap / WeakSet
    /// entries. Walks every object and node: only when the page is stopped for memory. `doc` =
    /// the page's document (it lives with the host between calls, not in the realm).
    pub fn mem_report(&self, doc: &Document) -> Vec<String> {
        let vm = &self.vm;
        let kinds: Vec<String> = vm.kind_counts().iter().take(12).map(|(k, n)| alloc::format!("{} {}", k, n)).collect();
        let (mut wrapped, mut detached) = (0u32, 0u32);
        for i in 0..doc.nodes.len() {
            if doc.nodes[i].js != 0 {
                wrapped += 1;
                if !doc.is_connected(i as NodeId) {
                    detached += 1;
                }
            }
        }
        let (wt, we) = vm.weak_counts();
        let half = kinds.len().min(6);
        alloc::vec![
            alloc::format!("objects by kind: {}", kinds[..half].join(", ")),
            alloc::format!("objects by kind (more): {}", kinds[half..].join(", ")),
            alloc::format!("DOM {} nodes, {} with a wrapper, {} of those not in a document | roots {}", doc.nodes.len(), wrapped, detached, vm.roots.len()),
            alloc::format!("WeakMap / WeakSet: {} tables, {} entries", wt, we),
        ]
    }

    pub fn out_of_memory(&self) -> bool {
        self.vm.oom
    }

    /// Where the last stopped script was (out of memory / took too long), once.
    pub fn take_stop_trace(&mut self) -> Option<String> {
        self.vm.stop_trace.take()
    }

    /// What the page asked for since the last call. Messages between realms stay inside
    /// (the page's `Script` delivers them at its next call).
    pub fn take_outbox(&mut self) -> Outbox {
        let h = host(&mut self.vm);
        let mut ob = core::mem::take(&mut h.out);
        h.out.posts = core::mem::take(&mut ob.posts);
        h.out.nav_ctx = core::mem::take(&mut ob.nav_ctx);
        h.out.port_homes = core::mem::take(&mut ob.port_homes);
        ob
    }

    /// The whole outbox, messages between realms too (`realms::absorb`).
    pub(crate) fn take_outbox_all(&mut self) -> Outbox {
        core::mem::take(&mut host(&mut self.vm).out)
    }

    pub fn set_focus(&mut self, n: NodeId) {
        host(&mut self.vm).focus = n;
    }

    pub fn set_storage(&mut self, items: BTreeMap<String, String>) {
        host(&mut self.vm).local_storage = items;
    }

    pub fn storage(&self) -> &BTreeMap<String, String> {
        &host_ref(&self.vm).local_storage
    }

    /// TICKDIAG (temporary): where `__diag` lines go.
    /// The page's current rule index (after stylesheets / viewport changed).
    pub fn set_rules(&mut self, idx: alloc::sync::Arc<crate::css::RuleIndex>, env: crate::css::MediaEnv) {
        host(&mut self.vm).rules = Some((idx, env));
    }

    /// The host's synchronous load, for `importScripts` of a script that was not loaded
    /// before the worker's script ran (the workers of this realm and of its frames get it).
    /// MC2: the host runs worker turns on another core through `f` (false = cannot now; the
    /// host must then have dropped nothing - it returns false only when it did not take it).
    pub fn set_offload(&mut self, f: realms::Offload) {
        self.cfg.offload = Some(f);
    }

    pub fn set_sync_fetch(&mut self, f: SyncFetch) {
        host(&mut self.vm).sync_fetch = Some(f);
        self.cfg.sync_fetch = Some(f);
    }

    pub fn set_diag(&mut self, f: fn(u8, &str)) {
        host(&mut self.vm).diag = Some(f);
        self.cfg.diag = Some(f);
    }

    /// The page's cookies (`document.cookie`); the frame realms read theirs again from the
    /// cookie source (the jar changed).
    pub fn set_cookies(&mut self, c: Vec<(String, String)>) {
        host(&mut self.vm).cookies = c;
        self.refresh_kid_cookies();
    }

    fn refresh_kid_cookies(&mut self) {
        let Some(cf) = self.cfg.cookies else { return };
        for k in self.kids.iter_mut() {
            let c = cf(&k.origin_url);
            host(&mut k.script.vm).cookies = c;
            k.script.refresh_kid_cookies();
        }
    }

    pub fn cookies(&self) -> &[(String, String)] {
        &host_ref(&self.vm).cookies
    }

    pub fn ready_state(&self) -> &'static str {
        host_ref(&self.vm).ready_state
    }

    pub fn mark_ran(&mut self, n: NodeId) {
        host(&mut self.vm).ran_scripts.push(n);
    }

    /// JS heap statistics (objects, envs).
    pub fn heap_stats(&self) -> (u32, usize) {
        (self.vm.live_objs, self.vm.envs.len())
    }
}

/// Defines a native method on `target`.
pub fn def_method(vm: &mut Vm, target: ObjId, name: &str, len: u32, f: smiley_js::NativeFn, data: u32) -> ObjId {
    let fo = vm.new_native(name, len, f, data, false);
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::data(Value::Object(fo), HIDDEN));
    fo
}

/// Defines a native getter (and optional setter) on `target`.
pub fn def_accessor(vm: &mut Vm, target: ObjId, name: &str, g: smiley_js::NativeFn, s: Option<smiley_js::NativeFn>, data: u32) {
    let go = vm.new_native(name, 0, g, data, false);
    let so = s.map(|s| vm.new_native(name, 1, s, data, false));
    let k = vm.key_str(name);
    vm.obj_mut(target).props.insert(k, Prop::accessor(Some(go), so, smiley_js::object::CONFIGURABLE | smiley_js::object::ENUMERABLE));
}

pub fn this_node(vm: &mut Vm, info: &CallInfo) -> Result<NodeId, Value> {
    match node_of(vm, &info.this) {
        Some(n) => Ok(n),
        None => {
            // name the DOM method/getter: far easier to see what a site tripped over
            let nk = vm.key_str("name");
            let name = match vm.obj(info.callee).props.get(&nk) {
                Some(smiley_js::object::PropRef { val: smiley_js::object::PropVal::Data(Value::String(s)), .. }) => String::from(s.as_str()),
                _ => String::new(),
            };
            Err(vm.type_error(&alloc::format!("Illegal invocation ({})", name)))
        }
    }
}

pub fn to_str(vm: &mut Vm, v: &Value) -> Result<String, Value> {
    vm.to_rust_string(v)
}
