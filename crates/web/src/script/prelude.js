// Webly - web platform prelude (runs before page scripts).
// Natives it relies on start with "__" (see script/host_fns.rs).
(function () {
"use strict";
const g = globalThis;
const hide = (o, name, v) => Object.defineProperty(o, name, { value: v, writable: true, configurable: true, enumerable: false });
const report = (e) => { console.error(e); };
hide(g, "__report", report);

// ------------------------------------------------------------------ window basics
// this window: the page (key 0) or a frame whose document runs its own scripts (key = its
// iframe); `top` / `parent` of a frame are the other realms' windows (`winFor`)
const myKey = __ctxSelf();
// `window` / `self` (and the page's `top` / `parent`) are plain values, not getters: page code
// reads them all the time (web-speed-3 J1.3); not writable, like a browser's (an assignment is
// ignored, `var window` at the top level changes nothing)
for (const n of ["window", "self"]) Object.defineProperty(g, n, { value: g, writable: false, configurable: true });
Object.defineProperty(g, "frames", { get() { return g; }, configurable: true });
if (myKey === 0) {
  for (const n of ["top", "parent"]) Object.defineProperty(g, n, { value: g, writable: false, configurable: true });
} else {
  Object.defineProperty(g, "top", { get() { return winFor(0); }, configurable: true });
  Object.defineProperty(g, "parent", { get() { const p = __ctxParent(myKey); return p < 0 ? g : winFor(p); }, configurable: true });
}
hide(g, "name", myKey ? __ctxName(myKey) : "");
hide(g, "closed", false);
hide(g, "opener", null);
hide(g, "frameElement", null);
hide(g, "length", 0);
hide(g, "status", "");
hide(g, "event", undefined);
hide(g, "devicePixelRatio", 1);
hide(g, "screenX", 0); hide(g, "screenY", 0); hide(g, "screenLeft", 0); hide(g, "screenTop", 0);
Object.defineProperty(g, "innerWidth", { get() { return __viewport()[0]; }, configurable: true });
Object.defineProperty(g, "innerHeight", { get() { return __viewport()[1]; }, configurable: true });
Object.defineProperty(g, "outerWidth", { get() { return __viewport()[0]; }, configurable: true });
Object.defineProperty(g, "outerHeight", { get() { return __viewport()[1]; }, configurable: true });
for (const n of ["scrollX", "pageXOffset"]) Object.defineProperty(g, n, { get() { return __scrollPos()[0]; }, configurable: true });
for (const n of ["scrollY", "pageYOffset"]) Object.defineProperty(g, n, { get() { return __scrollPos()[1]; }, configurable: true });
const scrollFn = function (x, y) {
  if (x && typeof x === "object") { y = x.top; x = x.left; }
  __scrollTo(x === undefined ? NaN : +x, y === undefined ? NaN : +y);
};
hide(g, "scrollTo", scrollFn);
hide(g, "scroll", scrollFn);
hide(g, "scrollBy", function (x, y) {
  if (x && typeof x === "object") { y = x.top; x = x.left; }
  const p = __scrollPos();
  __scrollTo(p[0] + (+x || 0), p[1] + (+y || 0));
});
hide(g, "alert", (m) => { __alert(m === undefined ? "" : String(m)); });
hide(g, "confirm", (m) => { __alert(m === undefined ? "" : String(m)); return true; });
hide(g, "prompt", (m, d) => { __alert(m === undefined ? "" : String(m)); return d === undefined ? null : String(d); });
hide(g, "print", () => {});
hide(g, "focus", () => {});
hide(g, "blur", () => {});
hide(g, "stop", () => {});
hide(g, "close", () => {});
hide(g, "moveTo", () => {}); hide(g, "resizeTo", () => {});
hide(g, "open", (u) => { if (u) __navigate(String(u)); return null; });
hide(g, "getComputedStyle", (el, pseudo) => {
  // ::before / ::after: only `content` is real (Elementor reads its device mode from
  // #elementor-device-mode::after); other properties read as empty
  const pm = typeof pseudo === "string" && /^::?(before|after)$/i.exec(pseudo);
  if (pm) {
    const content = __pseudoContent(el, pm[1].toLowerCase() === "after");
    return { content, display: content === "none" ? "none" : "inline", getPropertyValue(p) { return p === "content" ? content : p === "display" ? this.display : ""; } };
  }
  return __computedStyle(el);
});
hide(g, "isSecureContext", true);

// ------------------------------------------------------------------ DOMException / errors
class DOMException extends Error {
  constructor(message = "", name = "Error") { super(message); this.name = name; this.code = 0; }
}
hide(g, "DOMException", DOMException);

// ------------------------------------------------------------------ events
class Event {
  constructor(type, init) {
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Event': 1 argument required, but only 0 present.");
    init = init || {};
    this.type = String(type);
    this.bubbles = !!init.bubbles;
    this.cancelable = !!init.cancelable;
    this.composed = !!init.composed;
    this.defaultPrevented = false;
    this.isTrusted = false;
    this.timeStamp = __now();
    this.target = null;
    this.currentTarget = null;
    this.eventPhase = 0;
    __hide(this, "_stop", false, "_stopImm", false, "_path", []);
  }
  preventDefault() { if (this.cancelable) this.defaultPrevented = true; }
  stopPropagation() { this._stop = true; }
  stopImmediatePropagation() { this._stop = true; this._stopImm = true; }
  composedPath() { return this._path.slice(); }
  get srcElement() { return this.target; }
  get returnValue() { return !this.defaultPrevented; }
  set returnValue(v) { if (!v) this.preventDefault(); }
  get cancelBubble() { return this._stop; }
  set cancelBubble(v) { if (v) this._stop = true; }
  initEvent(type, bubbles, cancelable) { this.type = String(type); this.bubbles = !!bubbles; this.cancelable = !!cancelable; }
}
Object.assign(Event, { NONE: 0, CAPTURING_PHASE: 1, AT_TARGET: 2, BUBBLING_PHASE: 3 });
const copyInit = (ev, init, keys) => { for (const k in keys) ev[k] = init && init[k] !== undefined ? init[k] : keys[k]; };
class UIEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { view: null, detail: 0, which: 0 }); } }
const mouseKeys = { screenX: 0, screenY: 0, clientX: 0, clientY: 0, pageX: 0, pageY: 0, offsetX: 0, offsetY: 0, x: 0, y: 0, movementX: 0, movementY: 0, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, button: 0, buttons: 0, relatedTarget: null, which: 1 };
class MouseEvent extends UIEvent {
  constructor(t, i) { super(t, i); copyInit(this, i, mouseKeys); if (!i || i.pageX === undefined) { this.pageX = this.clientX + (g.scrollX || 0); this.pageY = this.clientY + (g.scrollY || 0); } this.x = this.clientX; this.y = this.clientY; }
  getModifierState(k) { return k === "Shift" ? this.shiftKey : k === "Control" ? this.ctrlKey : k === "Alt" ? this.altKey : k === "Meta" ? this.metaKey : false; }
}
class PointerEvent extends MouseEvent { constructor(t, i) { super(t, i); copyInit(this, i, { pointerId: 1, pointerType: "mouse", isPrimary: true, width: 1, height: 1, pressure: 0, tiltX: 0, tiltY: 0 }); } }
class WheelEvent extends MouseEvent { constructor(t, i) { super(t, i); copyInit(this, i, { deltaX: 0, deltaY: 0, deltaZ: 0, deltaMode: 0 }); } }
class KeyboardEvent extends UIEvent {
  constructor(t, i) { super(t, i); copyInit(this, i, { key: "", code: "", keyCode: 0, charCode: 0, which: 0, location: 0, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, repeat: false, isComposing: false }); }
  getModifierState(k) { return k === "Shift" ? this.shiftKey : k === "Control" ? this.ctrlKey : false; }
}
class FocusEvent extends UIEvent { constructor(t, i) { super(t, i); copyInit(this, i, { relatedTarget: null }); } }
class InputEvent extends UIEvent { constructor(t, i) { super(t, i); copyInit(this, i, { data: null, inputType: "", isComposing: false, dataTransfer: null }); } }
class CompositionEvent extends UIEvent { constructor(t, i) { super(t, i); copyInit(this, i, { data: "" }); } }
class TouchEvent extends UIEvent { constructor(t, i) { super(t, i); copyInit(this, i, { touches: [], targetTouches: [], changedTouches: [], ctrlKey: false, shiftKey: false, altKey: false, metaKey: false }); } }
class CustomEvent extends Event {
  constructor(t, i) { super(t, i); this.detail = i && i.detail !== undefined ? i.detail : null; }
  initCustomEvent(t, b, c, d) { this.initEvent(t, b, c); this.detail = d; }
}
class ProgressEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { lengthComputable: false, loaded: 0, total: 0 }); } }
class ErrorEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { message: "", filename: "", lineno: 0, colno: 0, error: null }); } }
class MessageEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { data: null, origin: "", lastEventId: "", source: null, ports: [] }); } }
class HashChangeEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { oldURL: "", newURL: "" }); } }
class PopStateEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { state: null }); } }
class PageTransitionEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { persisted: false }); } }
class SubmitEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { submitter: null }); } }
class StorageEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { key: null, oldValue: null, newValue: null, url: "", storageArea: null }); } }
class AnimationEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { animationName: "", elapsedTime: 0, pseudoElement: "" }); } }
class TransitionEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { propertyName: "", elapsedTime: 0, pseudoElement: "" }); } }
class CloseEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { code: 0, reason: "", wasClean: false }); } }
class ClipboardEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { clipboardData: null }); } }
class DragEvent extends MouseEvent { constructor(t, i) { super(t, i); copyInit(this, i, { dataTransfer: null }); } }
class SecurityPolicyViolationEvent extends Event {}
class PromiseRejectionEvent extends Event { constructor(t, i) { super(t, i); copyInit(this, i, { promise: null, reason: undefined }); } }
for (const C of [Event, UIEvent, MouseEvent, PointerEvent, WheelEvent, KeyboardEvent, FocusEvent, InputEvent, CompositionEvent, TouchEvent, CustomEvent, ProgressEvent, ErrorEvent, MessageEvent, HashChangeEvent, PopStateEvent, PageTransitionEvent, SubmitEvent, StorageEvent, AnimationEvent, TransitionEvent, CloseEvent, ClipboardEvent, DragEvent, SecurityPolicyViolationEvent, PromiseRejectionEvent]) hide(g, C.name, C);

// listeners: target -> { type: [ {cb, capture, once, passive} ] }; a list of 8 or more carries a
// hidden `ix` (Map cb -> 1 bubble | 2 capture), so adding one more does not walk it (bbc.com's
// analytics adds thousands to one element: n^2, seconds; web-speed-2 R2c). Short lists (most)
// are searched and get no Map.
const L = new WeakMap();
function listIndex(list) {
  let ix = list.ix;
  if (!ix) {
    ix = new Map();
    for (let i = 0; i < list.length; i++) { const l = list[i]; ix.set(l.cb, (ix.get(l.cb) | 0) | (l.capture ? 2 : 1)); }
    Object.defineProperty(list, "ix", { value: ix, writable: true, configurable: true });
  }
  return ix;
}
const ET = EventTarget.prototype;
// unbound calls (`const on = addEventListener; on("load", f)`, Netlify RUM) target window
hide(ET, "addEventListener", function (type, cb, opts) {
  if (this == null) return g.addEventListener(type, cb, opts);
  if (!cb) return;
  const capture = typeof opts === "boolean" ? opts : !!(opts && opts.capture);
  const once = !!(opts && typeof opts === "object" && opts.once);
  const passive = !!(opts && typeof opts === "object" && opts.passive);
  const signal = opts && typeof opts === "object" ? opts.signal : undefined;
  if (signal && signal.aborted) return;
  let m = L.get(this);
  if (!m) { m = Object.create(null); L.set(this, m); }
  const list = m[type] || (m[type] = []);
  const ix = list.ix || (list.length >= 8 ? listIndex(list) : null);
  if (ix) {
    const bit = capture ? 2 : 1, had = ix.get(cb) | 0;
    if (had & bit) return;
    ix.set(cb, had | bit);
  } else {
    for (let i = 0; i < list.length; i++) { const l = list[i]; if (l.cb === cb && l.capture === capture) return; }
  }
  list.push({ cb, capture, once, passive, removed: false });
  if (signal) signal.addEventListener("abort", () => this.removeEventListener(type, cb, capture));
});
hide(ET, "removeEventListener", function (type, cb, opts) {
  if (this == null) return g.removeEventListener(type, cb, opts);
  const m = L.get(this);
  if (!m || !m[type]) return;
  const capture = typeof opts === "boolean" ? opts : !!(opts && opts.capture);
  const old = m[type];
  const next = old.filter((l) => { const hit = l.cb === cb && l.capture === capture; if (hit) l.removed = true; return !hit; });
  // the index goes with the new list, without the one taken out
  const ix = old.ix;
  if (ix) {
    const left = (ix.get(cb) | 0) & ~(capture ? 2 : 1);
    if (left) ix.set(cb, left); else ix.delete(cb);
    Object.defineProperty(next, "ix", { value: ix, writable: true, configurable: true });
  }
  m[type] = next;
});
hide(ET, "dispatchEvent", function (ev) {
  if (!(ev instanceof Event)) throw new TypeError("Failed to execute 'dispatchEvent' on 'EventTarget': parameter 1 is not of type 'Event'.");
  return dispatch(this, ev);
});

const handlerCache = new WeakMap();
const onProps = new WeakMap();
function attrHandler(t, type) {
  if (__isNode(t) && t.getAttribute) {
    const src = t.getAttribute("on" + type);
    if (src) {
      let c = handlerCache.get(t);
      if (!c) { c = Object.create(null); handlerCache.set(t, c); }
      const key = type + "\u0000" + src;
      if (!c[key]) { try { c[key] = new Function("event", src); } catch (e) { report(e); c[key] = () => {}; } }
      return c[key];
    }
  }
  return null;
}
function onHandler(t, type) {
  if (t == null || (typeof t !== "object" && typeof t !== "function")) return null;
  const m = onProps.get(t);
  if (m && ("on" + type) in m) return typeof m["on" + type] === "function" ? m["on" + type] : null;
  const own = Object.getOwnPropertyDescriptor(t, "on" + type);
  if (own && typeof own.value === "function") return own.value;
  return attrHandler(t, type);
}
// on<event> properties ("onclick" in el must be true: Preact/React feature-detect this)
const ON_EVENTS = ("abort,animationend,animationiteration,animationstart,auxclick,beforeinput,beforeunload,blur,cancel,canplay,canplaythrough,change,click,close,contextmenu,copy,cut,dblclick,drag,dragend,dragenter,dragleave,dragover,dragstart,drop,durationchange,ended,error,focus,focusin,focusout,formdata,hashchange,input,invalid,keydown,keypress,keyup,load,loadeddata,loadedmetadata,loadstart,message,mousedown,mouseenter,mouseleave,mousemove,mouseout,mouseover,mouseup,paste,pause,play,playing,pointercancel,pointerdown,pointerenter,pointerleave,pointermove,pointerout,pointerover,pointerup,popstate,progress,ratechange,reset,resize,scroll,scrollend,search,seeked,seeking,select,selectionchange,selectstart,storage,submit,suspend,timeupdate,toggle,touchcancel,touchend,touchmove,touchstart,transitionend,transitionrun,transitionstart,unload,volumechange,waiting,wheel").split(",");
function defineOnProps(target) {
  for (const ev of ON_EVENTS) {
    const name = "on" + ev;
    if (Object.getOwnPropertyDescriptor(target, name)) continue;
    Object.defineProperty(target, name, {
      configurable: true, enumerable: true,
      get() { const m = onProps.get(this); if (m && name in m) return m[name]; return attrHandler(this, ev); },
      set(v) { let m = onProps.get(this); if (!m) { m = Object.create(null); onProps.set(this, m); } m[name] = typeof v === "function" ? v : null; },
    });
  }
}
function invoke(t, ev, phase) {
  ev.currentTarget = t;
  ev.eventPhase = phase;
  const m = L.get(t);
  const list = m && m[ev.type];
  if (list && list.length) {
    for (const l of list.slice()) {
      if (l.removed) continue;
      if (phase === 1 && !l.capture) continue;
      if (phase === 3 && l.capture) continue;
      if (l.once) t.removeEventListener(ev.type, l.cb, l.capture);
      const prev = g.event;
      g.event = ev;
      const e0 = __now();
      try {
        if (typeof l.cb === "function") l.cb.call(t, ev);
        else if (l.cb && typeof l.cb.handleEvent === "function") l.cb.handleEvent(ev);
      } catch (e) { report(e); }
      evNote(ev.type, l.cb, __now() - e0);
      g.event = prev;
      if (ev._stopImm) return;
    }
  }
  if (phase !== 1) {
    const h = onHandler(t, ev.type);
    if (h) {
      try {
        const e0 = __now();
        const r = h.call(t, ev);
        evNote(ev.type, h, __now() - e0);
        if (r === false && ev.type !== "mouseover") ev.preventDefault();
      } catch (e) { report(e); }
    }
  }
}

function eventPath(t) {
  const p = [];
  let c = t;
  let k = 0;
  while (c && k++ < 5000) {
    p.push(c);
    if (c === document) { p.push(g); break; }
    if (!__isNode(c)) break;
    const up = c.parentNode;
    if (!up) {
      // the top of a frame's document: the frame's window comes next (events reach it)
      if (c.nodeType === 9) { const ifr = __frameOwner(c); if (ifr) p.push(frameWin(ifr)); }
      break;
    }
    c = up;
  }
  return p;
}

function dispatch(t, ev) {
  ev.target = t;
  ev._stop = false;
  ev._stopImm = false;
  const path = eventPath(t);
  ev._path = path;
  for (let i = path.length - 1; i > 0; i--) { invoke(path[i], ev, 1); if (ev._stop) break; }
  if (!ev._stop) invoke(t, ev, 2);
  if (ev.bubbles && !ev._stop) for (let i = 1; i < path.length; i++) { invoke(path[i], ev, 3); if (ev._stop) break; }
  ev.currentTarget = null;
  ev.eventPhase = 0;
  return !ev.defaultPrevented;
}

const mouseTypes = new Set(["click", "dblclick", "mousedown", "mouseup", "mousemove", "mouseover", "mouseout", "mouseenter", "mouseleave", "contextmenu", "auxclick"]);
const pointerTypes = new Set(["pointerdown", "pointerup", "pointermove", "pointerover", "pointerout", "pointerenter", "pointerleave", "pointercancel"]);
const keyTypes = new Set(["keydown", "keyup", "keypress"]);
const noBubble = new Set(["focus", "blur", "mouseenter", "mouseleave", "pointerenter", "pointerleave", "load", "unload", "scroll", "resize", "error", "abort", "loadstart", "loadend", "progress", "toggle", "invalid", "change_nobubble"]);
const cancelableTypes = new Set(["click", "dblclick", "mousedown", "mouseup", "contextmenu", "keydown", "keypress", "keyup", "submit", "wheel", "touchstart", "touchmove", "touchend", "pointerdown", "pointerup", "pointermove", "beforeinput", "dragstart", "drop", "dragover", "auxclick", "beforeunload", "invalid"]);

function makeEvent(type, init) {
  init = Object.assign({ bubbles: !noBubble.has(type), cancelable: cancelableTypes.has(type), view: g }, init || {});
  let ev;
  if (pointerTypes.has(type)) ev = new PointerEvent(type, init);
  else if (mouseTypes.has(type)) ev = new MouseEvent(type, init);
  else if (keyTypes.has(type)) ev = new KeyboardEvent(type, init);
  else if (type === "wheel") ev = new WheelEvent(type, init);
  else if (type === "focus" || type === "blur" || type === "focusin" || type === "focusout") ev = new FocusEvent(type, init);
  else if (type === "input" || type === "beforeinput") ev = new InputEvent(type, init);
  else if (type === "submit") ev = new SubmitEvent(type, init);
  else if (type === "hashchange") ev = new HashChangeEvent(type, init);
  else if (type === "popstate") ev = new PopStateEvent(type, init);
  else if (type.startsWith("animation")) ev = new AnimationEvent(type, init);
  else if (type.startsWith("transition")) ev = new TransitionEvent(type, init);
  else ev = new Event(type, init);
  ev.isTrusted = true;
  return ev;
}

let gestureAt = -1e9;
hide(g, "__dispatchTrusted", function (t, type, init) {
  if (type === "click" || type === "keydown" || type === "mouseup" || type === "pointerup" || type === "touchend") gestureAt = __now();
  if (type === "click") {
    const down = Object.assign({}, init, { buttons: 1 });
    dispatch(t, makeEvent("pointerdown", down));
    dispatch(t, makeEvent("mousedown", down));
    const focusable = __isNode(t) && t.closest && t.closest("input,textarea,select,button,a[href],[tabindex]");
    if (focusable && focusable !== document.activeElement && typeof focusable.focus === "function") focusable.focus();
    dispatch(t, makeEvent("pointerup", init));
    dispatch(t, makeEvent("mouseup", init));
  }
  if (type === "keydown") {
    const ok = dispatch(t, makeEvent("keydown", init));
    if (ok && init && init.key && init.key.length === 1) dispatch(t, makeEvent("keypress", init));
    return ok;
  }
  if (type === "mousemove") {
    const prev = hoverTarget;
    if (prev !== t) {
      if (prev && prev.isConnected) { dispatch(prev, makeEvent("mouseout", Object.assign({ relatedTarget: t }, init))); dispatch(prev, makeEvent("mouseleave", init)); }
      dispatch(t, makeEvent("mouseover", Object.assign({ relatedTarget: prev }, init)));
      dispatch(t, makeEvent("mouseenter", init));
      dispatch(t, makeEvent("pointerover", init));
      hoverTarget = t;
    }
  }
  if (type === "scroll" && t === g) {
    dispatch(document, makeEvent("scroll", { bubbles: true }));
    return dispatch(g, makeEvent("scroll", { bubbles: false }));
  }
  if (type === "change" || type === "input") {
    return dispatch(t, makeEvent(type, Object.assign({ bubbles: true }, init)));
  }
  if (type === "submit") return formSubmitEvent(t, null);
  return dispatch(t, makeEvent(type, init));
});
let hoverTarget = null;

hide(g, "__fireReady", function (type) {
  if (type === "DOMContentLoaded") {
    dispatch(document, makeEvent("readystatechange", { bubbles: false }));
    dispatch(document, makeEvent("DOMContentLoaded", { bubbles: true }));
  } else {
    dispatch(document, makeEvent("readystatechange", { bubbles: false }));
    const ev = makeEvent("load", { bubbles: false });
    ev.target = document;
    // load fires on window with target document
    ev._stop = false;
    ev._path = [g];
    invoke(g, ev, 2);
    dispatch(g, makeEvent("pageshow", { bubbles: false }));
  }
});
hide(g, "__fireSimple", (t, type) => { dispatch(t, makeEvent(type, { bubbles: false })); });
hide(g, "__fireFocus", (t, type) => {
  dispatch(t, makeEvent(type, { bubbles: false }));
  dispatch(t, makeEvent(type === "focus" ? "focusin" : "focusout", { bubbles: true }));
});
function formSubmitEvent(form, submitter) {
  const ev = makeEvent("submit", { bubbles: true, cancelable: true, submitter });
  const ok = dispatch(form, ev);
  if (ok) __submitForm(form, submitter);
  return false; // the browser must not submit again
}
hide(g, "__formSubmit", (form, submitter) => { formSubmitEvent(form, submitter || null); });
hide(g, "__synthClick", (el) => {
  if (el.disabled) return;
  const ok = dispatch(el, makeEvent("click", { bubbles: true, cancelable: true, detail: 1 }));
  if (!ok) return;
  const tag = el.localName;
  if (tag === "input" && (el.type === "checkbox" || el.type === "radio")) {
    el.checked = el.type === "radio" ? true : !el.checked;
    dispatch(el, makeEvent("input", { bubbles: true }));
    dispatch(el, makeEvent("change", { bubbles: true }));
  } else if ((tag === "button" && (el.type === "submit" || !el.getAttribute("type"))) || (tag === "input" && (el.type === "submit" || el.type === "image"))) {
    if (el.form) formSubmitEvent(el.form, el);
  } else {
    const a = el.closest && el.closest("a[href]");
    if (a) {
      const href = a.getAttribute("href");
      if (href && !/^\s*javascript:/i.test(href)) {
        // a link aimed at a frame (target=name, or a link inside a frame) navigates that frame
        const fr = __navTarget(a, null);
        if (fr) __frameNavigate(fr, a.href, false);
        else location.href = a.href;
      }
    }
  }
});

// ------------------------------------------------------------------ timers
const timers = new Map();
let timerSeq = 1;
let timerDepth = 0;
function addTimer(fn, delay, args, repeat, kind, src) {
  const id = timerSeq++;
  delay = +delay || 0;
  if (delay < 0) delay = 0;
  const depth = kind ? 0 : timerDepth + 1;
  if (depth > 5 && delay < 4) delay = 4;
  timers.set(id, { fn, args, at: __now() + delay, interval: repeat ? Math.max(delay, 4) : null, depth, once: kind === "idle", kind: kind || (repeat ? "interval(" + delay + ")" : "timeout(" + delay + ")"), src: src || fn });
  return id;
}
hide(g, "setTimeout", (fn, delay, ...args) => addTimer(fn, delay, args, false));
hide(g, "setInterval", (fn, delay, ...args) => addTimer(fn, delay, args, true));
hide(g, "clearTimeout", (id) => { timers.delete(id); });
hide(g, "clearInterval", (id) => { timers.delete(id); });
hide(g, "setImmediate", (fn, ...args) => addTimer(fn, 0, args, false, "immediate"));
hide(g, "clearImmediate", (id) => { timers.delete(id); });
const rafs = new Map();
// PAGESTATE (temporary): what a page that shows nothing is waiting for - counts and event
// names only (asked by the host a few seconds after the page's scripts ran)
hide(g, "__pageState", () => {
  const types = (t) => { const m = L.get(t); return m ? Object.keys(m).filter((k) => m[k].length).map((k) => k + ":" + m[k].length).join(" ") : ""; };
  let scripts = 0, json = 0, tags = 0;
  for (const el of document.getElementsByTagName("script")) {
    scripts++;
    if (/json/i.test(el.getAttribute("type") || "")) json++;
    if (el.getAttribute("data-bootloader-hash")) tags++;
  }
  const marked = g._btldr && typeof g._btldr === "object" ? Object.keys(g._btldr).length : -1;
  return "ready " + document.readyState + " | timers " + timers.size + ", rAF " + rafs.size + " | window [" + types(g) + "] document [" + types(document) + "] | scripts " + scripts + " (" + json + " data blocks, " + tags + " with a loader hash, " + marked + " marked loaded)";
});
let rafSeq = 1;
hide(g, "requestAnimationFrame", (cb) => { const id = rafSeq++; rafs.set(id, cb); return id; });
hide(g, "cancelAnimationFrame", (id) => { rafs.delete(id); });
hide(g, "requestIdleCallback", (cb, opts) => addTimer(() => cb({ didTimeout: false, timeRemaining: () => 20 }), 1, [], false, "idle", cb));
hide(g, "cancelIdleCallback", (id) => { timers.delete(id); });
let lastFrame = 0;
// TICKDIAG (temporary): time per timer / rAF / message callback, reported every 3 s
const tickStats = new Map();
let tickStatsAt = 0, tickCount = 0, tickBusy = 0;
function tickRun(kind, src, call) {
  const label = kind + " " + __fnWhere(src);
  __diag(0, label);
  // each callback is a task of its own (its own step budget), as in a browser: one tick
  // used to share one budget among all the callbacks it ran
  __task();
  const s0 = __now();
  try { call(); } catch (e) { report(e); }
  __runJobs();
  const dt = __now() - s0;
  const steps = __steps();
  let st = tickStats.get(label);
  if (!st) { st = { n: 0, ms: 0, max: 0, steps: 0 }; tickStats.set(label, st); }
  st.n++; st.ms += dt; if (dt > st.max) st.max = dt; if (steps > st.steps) st.steps = steps;
}
// TICKDIAG (temporary): time per event listener, keyed by the function (named at report time)
const evStats = new Map();
function evNote(type, cb, dt) {
  let st = evStats.get(cb);
  if (!st) { st = { type, n: 0, ms: 0, max: 0 }; evStats.set(cb, st); }
  st.n++; st.ms += dt; if (dt > st.max) st.max = dt;
  // EVSRC (temporary): the source of a slow listener, once
  if (dt >= 8 && !st.src) {
    st.src = true;
    const f = typeof cb === "function" ? cb : cb && cb.handleEvent;
    if (typeof f === "function") {
      let t = "";
      try { t = String(f); } catch (e) {}
      __diag(1, "EVSRC ev:" + type + " " + Math.round(dt) + " ms " + __fnWhere(f) + ": " + t.slice(0, 700).replace(/\s+/g, " "));
    }
  }
}
function tickReport(now) {
  if (!tickStatsAt) tickStatsAt = now;
  if (now - tickStatsAt < 3000) return;
  const span = now - tickStatsAt;
  tickStatsAt = now;
  if (tickStats.size) {
    let calls = 0, ms = 0;
    const all = [...tickStats.entries()];
    for (const [, st] of all) { calls += st.n; ms += st.ms; }
    all.sort((a, b) => b[1].ms - a[1].ms);
    __diag(1, "last " + Math.round(span) + " ms: " + tickCount + " ticks (" + tickBusy + " with callbacks), " + calls + " callbacks, " + Math.round(ms) + " ms in callbacks | waiting: " + timers.size + " timers, " + rafs.size + " rAF");
    for (const [label, st] of all.slice(0, 6)) {
      __diag(1, "  " + st.n + "x " + Math.round(st.ms) + " ms (max " + Math.round(st.max) + (st.steps >= 1e6 ? ", " + (st.steps / 1e6).toFixed(1) + " M steps" : "") + ") " + label);
    }
  }
  if (evStats.size) {
    const all = [...evStats.entries()].filter((e) => e[1].ms >= 1);
    all.sort((a, b) => b[1].ms - a[1].ms);
    if (all.length) {
      let calls = 0, ms = 0;
      for (const [, st] of evStats) { calls += st.n; ms += st.ms; }
      __diag(1, "events: " + calls + " listener calls, " + Math.round(ms) + " ms");
      for (const [cb, st] of all.slice(0, 6)) {
        const f = typeof cb === "function" ? cb : cb && cb.handleEvent;
        __diag(1, "  " + st.n + "x " + Math.round(st.ms) + " ms (max " + Math.round(st.max) + ") ev:" + st.type + " " + (typeof f === "function" ? __fnWhere(f) : "?"));
      }
    }
  }
  evStats.clear();
  tickStats.clear();
  tickCount = 0; tickBusy = 0;
}
hide(g, "__tick", function (now, budget) {
  tickCount++;
  // window[name] / window[i] of the page follow its iframes (a frame added by a script,
  // before any `frames` read or `load`); `typeof document` false in a worker
  if (typeof document !== "undefined") syncFrameIndex(g, document);
  let busy = false;
  let more = false;
  let soon = -1;
  const until = __now() + (budget > 0 ? budget : 0);
  let limit = now;
  for (let round = 0; timers.size && !more; round++) {
    const due = [];
    for (const [id, t] of timers) {
      if (t.at <= limit && !(round && t.once)) due.push([id, t]);
      else if (soon < 0 || t.at < soon) soon = t.at;
    }
    if (!due.length) break;
    due.sort((a, b) => a[1].at - b[1].at);
    for (const [id, t] of due) {
      if (!timers.has(id)) continue;
      if (round && __now() >= until) { more = true; break; }
      if (t.interval !== null) { t.at = limit + t.interval; t.depth++; } else timers.delete(id);
      busy = true;
      timerDepth = t.depth;
      tickRun(t.kind, t.src, () => {
        if (typeof t.fn === "function") t.fn.apply(g, t.args);
        else (0, eval)(String(t.fn));
      });
      timerDepth = 0;
    }
    limit = __now();
    if ((limit >= until || round >= 999) && !more) {
      for (const [, t] of timers) if (t.at <= limit && !t.once) { more = true; break; }
      break;
    }
  }
  if (rafs.size && now - lastFrame >= 30) {
    lastFrame = now;
    const cbs = [...rafs.values()];
    rafs.clear();
    busy = true;
    for (const cb of cbs) tickRun("raf", cb, () => cb(now));
  }
  if (busy) tickBusy++;
  tickReport(now);
  if (more) return 0;
  if (busy || soon < 0) return -1;
  return Math.max(0, soon - __now());
});

// ------------------------------------------------------------------ MessageChannel / postMessage
// A port whose other end went to another realm (transferred with postMessage) has `_peer` =
// that end's id: its messages are cloned and routed there (`__portPost`). Ports that crossed
// realms are kept by id (`portsById`).
const portsById = new Map();
class MessagePort extends EventTarget {
  constructor() { super(); this._other = null; this.onmessage = null; this._pid = 0; this._peer = 0; }
  postMessage(data, transfer) {
    if (this._peer) { const t = prepTransfer(transfer); __portPost(this._peer, data, t[0], t[1]); return; }
    const o = this._other; if (o) addTimer(() => { dispatch(o, new MessageEvent("message", { data })); }, 0, [], false, "port-message", typeof o.onmessage === "function" ? o.onmessage : null);
  }
  start() {} close() { this._other = null; this._peer = 0; }
}
// the MessagePorts of a transfer list, ready for another realm: [[port, id, id of its other
// end], ...] and the ids of the other ends that stay here (they now talk across realms)
function prepTransfer(transfer) {
  const list = Array.isArray(transfer) ? transfer : transfer && Array.isArray(transfer.transfer) ? transfer.transfer : [];
  const out = [], kept = [];
  for (const p of list) {
    if (!(p instanceof MessagePort)) continue;
    if (!p._pid) p._pid = __portNew();
    let peer = p._peer;
    if (!peer && p._other) {
      const o = p._other;
      if (!o._pid) o._pid = __portNew();
      peer = o._pid;
      o._peer = p._pid; o._other = null;
      portsById.set(o._pid, o);
      kept.push(o._pid);
    }
    out.push([p, p._pid, peer]);
    // the port now lives in the other realm: this object is dead
    p._other = null; p._peer = 0; portsById.delete(p._pid);
  }
  return [out, kept];
}
hide(g, "__portFor", (pid, peer) => {
  let p = portsById.get(pid);
  if (!p) { p = new MessagePort(); p._pid = pid; portsById.set(pid, p); }
  if (peer) p._peer = peer;
  return p;
});
// FRAMEDIAG (temporary): how many `message` listeners a delivery finds (-1: no such port)
function msgListeners(t) {
  const m = L.get(t), l = m && m.message;
  return (l ? l.filter((x) => !x.removed).length : 0) + (onHandler(t, "message") ? 1 : 0);
}
hide(g, "__onPortMessage", (pid, data, ports) => {
  const p = portsById.get(pid);
  if (!p) return -1;
  const n = msgListeners(p);
  dispatch(p, Object.assign(new MessageEvent("message", { data, ports: ports || [] }), { isTrusted: true }));
  return n;
});
// a message from another realm's window (routed by the page's Script): at this window
hide(g, "__onMessage", (data, origin, srcKey, ports) => {
  if (typeof document !== "undefined") syncFrameIndex(g, document);
  const n = msgListeners(g);
  dispatch(g, Object.assign(new MessageEvent("message", { data, origin, source: winFor(srcKey), ports: ports || [] }), { isTrusted: true }));
  return n;
});
// ... to a frame of this realm that runs no scripts of its own: at its window object
hide(g, "__onFrameMessage", (ifr, data, origin, srcKey, ports) => {
  const w = frameWin(ifr), n = msgListeners(w);
  dispatch(w, Object.assign(new MessageEvent("message", { data, origin, source: winFor(srcKey), ports: ports || [] }), { isTrusted: true }));
  return n;
});
// postMessage(data, targetOrigin | {targetOrigin, transfer}, transfer) to window `key` of another realm
function postTo(key, data, opts, transfer) {
  let to = opts && typeof opts === "object" ? opts.targetOrigin : opts;
  if (opts && typeof opts === "object" && opts.transfer) transfer = opts.transfer;
  if (to === undefined) to = "/";
  to = String(to);
  if (to !== "*" && to !== "/") { try { to = new URL(to).origin; } catch (e) { throw new DOMException("Invalid target origin '" + to + "' in a call to 'postMessage'.", "SyntaxError"); } }
  const t = prepTransfer(transfer);
  try { __post(key, data, to, t[0], t[1]); } catch (e) { if (e && /DataCloneError/.test(String(e.message))) throw new DOMException(String(e.message).replace(/^DataCloneError: /, ""), "DataCloneError"); throw e; }
}
class MessageChannel { constructor() { this.port1 = new MessagePort(); this.port2 = new MessagePort(); this.port1._other = this.port2; this.port2._other = this.port1; } }
class BroadcastChannel extends EventTarget { constructor(name) { super(); this.name = name; } postMessage() {} close() {} }
hide(g, "MessagePort", MessagePort);
hide(g, "MessageChannel", MessageChannel);
hide(g, "BroadcastChannel", BroadcastChannel);
hide(g, "postMessage", (data, origin) => { addTimer(() => { dispatch(g, Object.assign(new MessageEvent("message", { data, origin: location.origin, source: g }), { isTrusted: true })); }, 0, [], false, "window-message", typeof g.onmessage === "function" ? g.onmessage : null); });

// ------------------------------------------------------------------ base64
// native, one pass (`__b64enc` also takes bytes); a loop here built the answer with `+=`: n^2,
// seconds for Facebook's compressed log batches (web-speed-2 R2c)
hide(g, "btoa", (s) => {
  const r = __b64enc(String(s));
  if (r === null) throw new DOMException("The string to be encoded contains characters outside of the Latin1 range.", "InvalidCharacterError");
  return r;
});
hide(g, "atob", (s) => {
  const r = __b64dec(String(s));
  if (r === null) throw new DOMException("The string to be decoded is not correctly encoded.", "InvalidCharacterError");
  return r;
});

// ------------------------------------------------------------------ URL
const URL_RE = /^([a-zA-Z][a-zA-Z0-9+.-]*:)(?:\/\/(?:([^:@\/?#]*)(?::([^@\/?#]*))?@)?(\[[^\]]*\]|[^:\/?#]*)(?::(\d*))?)?([^?#]*)(\?[^#]*)?(#[\s\S]*)?$/;
const defaultPorts = { "http:": "80", "https:": "443", "ws:": "80", "wss:": "443", "ftp:": "21" };
class URLSearchParams {
  constructor(init) {
    __hide(this, "_list", [], "_url", null);
    if (init === undefined || init === null) return;
    if (typeof init === "object") {
      if (init instanceof URLSearchParams) { this._list = init._list.map((p) => p.slice()); return; }
      if (typeof init[Symbol.iterator] === "function") { for (const p of init) this._list.push([String(p[0]), String(p[1])]); return; }
      for (const k of Object.keys(init)) this._list.push([k, String(init[k])]);
      return;
    }
    this._parse(String(init));
  }
  _parse(s) {
    this._list = [];
    if (s.startsWith("?")) s = s.slice(1);
    for (const part of s.split("&")) {
      if (!part) continue;
      const i = part.indexOf("=");
      const k = i < 0 ? part : part.slice(0, i), v = i < 0 ? "" : part.slice(i + 1);
      const dec = (x) => { try { return decodeURIComponent(x.replace(/\+/g, " ")); } catch (e) { return x; } };
      this._list.push([dec(k), dec(v)]);
    }
  }
  _update() { if (this._url) { const s = this.toString(); this._url._search = s ? "?" + s : ""; } }
  append(k, v) { this._list.push([String(k), String(v)]); this._update(); }
  delete(k) { k = String(k); this._list = this._list.filter((p) => p[0] !== k); this._update(); }
  get(k) { k = String(k); const p = this._list.find((p) => p[0] === k); return p ? p[1] : null; }
  getAll(k) { k = String(k); return this._list.filter((p) => p[0] === k).map((p) => p[1]); }
  has(k) { k = String(k); return this._list.some((p) => p[0] === k); }
  set(k, v) { k = String(k); v = String(v); const i = this._list.findIndex((p) => p[0] === k); if (i < 0) this._list.push([k, v]); else { this._list[i][1] = v; this._list = this._list.filter((p, j) => j <= i || p[0] !== k); } this._update(); }
  sort() { this._list.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this._update(); }
  forEach(cb, thisArg) { for (const [k, v] of this._list) cb.call(thisArg, v, k, this); }
  keys() { return this._list.map((p) => p[0])[Symbol.iterator](); }
  values() { return this._list.map((p) => p[1])[Symbol.iterator](); }
  entries() { return this._list.map((p) => [p[0], p[1]])[Symbol.iterator](); }
  [Symbol.iterator]() { return this.entries(); }
  get size() { return this._list.length; }
  toString() {
    const enc = (x) => encodeURIComponent(x).replace(/%20/g, "+").replace(/[!'()~]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());
    return this._list.map((p) => enc(p[0]) + "=" + enc(p[1])).join("&");
  }
}
const blobStore = new Map();
let blobSeq = 1;
class URL {
  constructor(u, base) {
    let s = String(u);
    if (base !== undefined && base !== null) {
      const b = String(base instanceof URL ? base.href : base);
      if (!URL_RE.test(b)) throw new TypeError("Failed to construct 'URL': Invalid base URL");
      s = __resolve(s, b);
    } else s = s.trim();
    const m = URL_RE.exec(s);
    if (!m || (/^(https?|wss?|ftp):$/i.test(m[1]) && !m[4] && m[4] !== "")) throw new TypeError("Failed to construct 'URL': Invalid URL");
    // one native call; searchParams is made on first use (location.* and Elementor build
    // URLs by the thousand: URL + hide were the top JS functions, JSPROF 10-01)
    __hide(this, "_protocol", m[1].toLowerCase(), "_username", m[2] || "", "_password", m[3] || "",
      "_hostname", (m[4] || "").toLowerCase(), "_port", m[5] && m[5] !== defaultPorts[m[1].toLowerCase()] ? m[5] : "",
      "_pathname", m[6] || (m[4] !== undefined ? "/" : ""), "_search", m[7] && m[7].length > 1 ? m[7] : "",
      "_hash", m[8] && m[8].length > 1 ? m[8] : "", "_hasAuthority", m[4] !== undefined, "_sp", null);
  }
  get protocol() { return this._protocol; } set protocol(v) { v = String(v); this._protocol = v.endsWith(":") ? v : v + ":"; }
  get username() { return this._username; } set username(v) { this._username = String(v); }
  get password() { return this._password; } set password(v) { this._password = String(v); }
  get hostname() { return this._hostname; } set hostname(v) { this._hostname = String(v); }
  get port() { return this._port; } set port(v) { this._port = String(v); }
  get host() { return this._hostname + (this._port ? ":" + this._port : ""); }
  set host(v) { const [h, p] = String(v).split(":"); this._hostname = h; this._port = p || ""; }
  get origin() {
    // blob:https://a.org/uuid has the origin of the address inside
    if (this._protocol === "blob:") { try { return new URL(this._pathname).origin; } catch (e) { return "null"; } }
    return this._hasAuthority ? this._protocol + "//" + this.host : "null";
  }
  get pathname() { return this._pathname; } set pathname(v) { v = String(v); this._pathname = v.startsWith("/") || !this._hasAuthority ? v : "/" + v; }
  get search() { return this._search; }
  set search(v) { v = String(v); this._search = v === "" || v === "?" ? "" : v.startsWith("?") ? v : "?" + v; if (this._sp) this._sp._parse(this._search); }
  get searchParams() { if (!this._sp) { const sp = new URLSearchParams(this._search); sp._url = this; this._sp = sp; } return this._sp; }
  get hash() { return this._hash; } set hash(v) { v = String(v); this._hash = v === "" || v === "#" ? "" : v.startsWith("#") ? v : "#" + v; }
  get href() {
    const auth = this._username ? this._username + (this._password ? ":" + this._password : "") + "@" : "";
    return this._protocol + (this._hasAuthority ? "//" + auth + this.host : "") + this._pathname + this._search + this._hash;
  }
  set href(v) { const n = new URL(v); for (const k of ["_protocol", "_username", "_password", "_hostname", "_port", "_pathname", "_search", "_hash", "_hasAuthority"]) this[k] = n[k]; if (this._sp) this._sp._parse(this._search); }
  toString() { return this.href; }
  toJSON() { return this.href; }
  static canParse(u, b) { try { new URL(u, b); return true; } catch (e) { return false; } }
  static parse(u, b) { try { return new URL(u, b); } catch (e) { return null; } }
  // unique across realms (a worker gets the page's blob: addresses)
  static createObjectURL(blob) { const id = "blob:" + location.origin + "/" + crypto.randomUUID(); blobSeq++; blobStore.set(id, blob); return id; }
  static revokeObjectURL(u) { blobStore.delete(u); }
}
hide(g, "URL", URL);
hide(g, "webkitURL", URL);
hide(g, "URLSearchParams", URLSearchParams);

// ------------------------------------------------------------------ location / history
// location.pathname / .search / ... parse the URL once per distinct location string
let locStr = null, locObj = null;
const locURL = () => { const s = __location(); if (s !== locStr) { locObj = new URL(s); locStr = s; } return locObj; };
const location = {};
const locParts = ["protocol", "host", "hostname", "port", "pathname", "search", "hash", "origin"];
Object.defineProperties(location, {
  href: { get() { return __location(); }, set(v) { __navigate(String(v)); }, enumerable: true },
  toString: { value() { return __location(); } },
  valueOf: { value() { return location; } },
  assign: { value(u) { __navigate(String(u)); } },
  replace: { value(u) { __navigate(String(u), true); } },
  reload: { value() { __navigate(__location(), true); } },
  ancestorOrigins: { value: [] },
});
for (const p of locParts) {
  Object.defineProperty(location, p, {
    enumerable: true,
    get() { return locURL()[p]; },
    set(v) {
      const u = new URL(__location());
      if (p === "hash") {
        const old = u.href;
        u.hash = v;
        __history("push", u.href);
        const id = decodeURIComponent(u.hash.slice(1));
        const el = id && (document.getElementById(id) || document.querySelector('a[name="' + id.replace(/"/g, '\\"') + '"]'));
        if (el) el.scrollIntoView();
        addTimer(() => dispatch(g, makeEvent("hashchange", { bubbles: false, oldURL: old, newURL: u.href })), 0, [], false);
        return;
      }
      u[p] = v;
      __navigate(u.href);
    },
  });
}
Object.defineProperty(g, "location", { get() { return location; }, set(v) { __navigate(String(v)); }, configurable: true });
Object.defineProperty(Document.prototype, "location", {
  get() { if (this === document) return location; const w = winOfDoc(this); return w ? w.location : null; },
  set(v) { if (this === document) { __navigate(String(v)); return; } const ifr = __frameOwner(this); if (ifr) __frameNavigate(ifr, String(v), false); },
  configurable: true,
});
// interface objects of the window's singletons: pages patch `History.prototype.pushState`
// (Facebook's hyperion did, and its whole app stopped on "History is not defined"), test
// `x instanceof Location` and so on - so the singletons are instances with their methods on
// the prototypes, as in browsers
class Location {}
Object.setPrototypeOf(location, Location.prototype);
hide(g, "Location", Location);
let histState = null;
class History {
  get length() { return 1; }
  get state() { return histState; }
  pushState(state, title, url) { histState = state === undefined ? null : state; __history("push", url === undefined ? null : String(url)); }
  replaceState(state, title, url) { histState = state === undefined ? null : state; __history("replace", url === undefined ? null : String(url)); }
  back() { __history("go", -1); }
  forward() { __history("go", 1); }
  go(n) { if (n) __history("go", n); else location.reload(); }
}
const history = new History();
history.scrollRestoration = "auto";
hide(g, "History", History);
hide(g, "history", history);
hide(g, "__popState", (state) => { histState = state; dispatch(g, makeEvent("popstate", { bubbles: false, state })); });

// ------------------------------------------------------------------ frames (iframe windows)
// An iframe's window: one object per iframe element (contentWindow answers the same one every
// time). It inherits the page's globals (constructors, timers, JSON...: a frame's own scripts
// do not run, code that reaches into a frame runs as the page anyway) and has its own
// document, location, history, parent / top, events and postMessage. A cross-origin frame's
// document throws a SecurityError, as in browsers.
const frameWins = new WeakMap();
const frameLocs = new WeakMap();
const frameCounts = new WeakMap();
function frameDocOf(ifr) {
  const d = __frameDoc(ifr);
  if (d === undefined) throw new DOMException("Blocked a frame with origin \"" + location.origin + "\" from accessing a cross-origin frame.", "SecurityError");
  return d;
}
// the window of a document: the page's, or a frame's (null: a document of no window)
function winOfDoc(d) {
  if (!d || d === document) return g;
  const ifr = __frameOwner(d);
  return ifr ? frameWin(ifr) : null;
}
// window[i] / window.length: the iframes of the window's document
function syncFrameIndex(w, d) {
  const list = d ? d.getElementsByTagName("iframe") : [];
  const n = list.length, had = frameCounts.get(w) | 0;
  const names = [];
  for (let i = 0; i < n; i++) { const f = list[i]; Object.defineProperty(w, i, { get() { return frameWin(f); }, configurable: true, enumerable: false }); names.push([f.getAttribute("name") || "", () => frameWin(f)]); }
  for (let i = n; i < had; i++) delete w[i];
  frameCounts.set(w, n);
  syncFrameNames(w, names);
  return n;
}
// window[name] / frames[name]: a frame of the window's document by its name (named access on a
// Window object: also across origins; a property of the window itself wins, the first frame of
// that name wins)
const frameNames = new WeakMap();
function syncFrameNames(w, names) {
  const old = frameNames.get(w) || [];
  for (const k of old) { const p = Object.getOwnPropertyDescriptor(w, k); if (p && p.get && p.get.__frameName) delete w[k]; }
  const mine = [];
  for (const [k, get] of names) {
    if (!k || /^\d+$/.test(k) || mine.includes(k)) continue;
    if (k in w) continue;
    get.__frameName = true;
    Object.defineProperty(w, k, { get, configurable: true, enumerable: false });
    mine.push(k);
  }
  frameNames.set(w, mine);
}
Object.defineProperty(g, "length", { get() { return syncFrameIndex(g, document); }, configurable: true });
Object.defineProperty(g, "frames", { get() { syncFrameIndex(g, document); return g; }, configurable: true });
function frameLocation(ifr) {
  let loc = frameLocs.get(ifr);
  if (loc) return loc;
  loc = {};
  const cur = () => __frameUrl(ifr);
  const go = (u, rep) => { __frameNavigate(ifr, String(u), !!rep); };
  Object.defineProperties(loc, {
    href: { get: cur, set(v) { go(v); }, enumerable: true },
    toString: { value() { return cur(); } },
    valueOf: { value() { return loc; } },
    assign: { value(u) { go(u); } },
    replace: { value(u) { go(u, true); } },
    reload: { value() { go(cur(), true); } },
    ancestorOrigins: { value: [] },
  });
  for (const p of locParts) {
    Object.defineProperty(loc, p, {
      enumerable: true,
      get() {
        const s = cur();
        // about:blank / about:srcdoc have the origin of the page they are in
        if (/^about:/i.test(s)) return p === "origin" ? location.origin : p === "protocol" ? "about:" : p === "pathname" ? s.slice(6) : "";
        try { return new URL(s)[p]; } catch (e) { return ""; }
      },
      set(v) {
        let u; try { u = new URL(cur()); } catch (e) { return; }
        if (p === "hash") { u.hash = v; __frameUrl(ifr, u.href); return; }
        u[p] = v; go(u.href);
      },
    });
  }
  frameLocs.set(ifr, loc);
  return loc;
}
let localPosts = 0;
function frameWin(ifr) {
  let w = frameWins.get(ifr);
  if (w) return w;
  w = Object.create(g);
  const acc = (k, get, set) => Object.defineProperty(w, k, { get, set, configurable: true, enumerable: true });
  const val = (k, v) => Object.defineProperty(w, k, { value: v, writable: true, configurable: true, enumerable: false });
  const reachable = () => __frameDoc(ifr) !== undefined;
  for (const k of ["window", "self", "globalThis"]) acc(k, () => w);
  // its frames: also of a cross-origin frame (window[i] / length work across origins)
  acc("frames", () => { syncCtxFrames(w, __ctxFrames(__nodeKey(ifr))); return w; });
  acc("length", () => syncCtxFrames(w, __ctxFrames(__nodeKey(ifr))));
  acc("document", () => frameDocOf(ifr));
  acc("location", () => frameLocation(ifr), (v) => { __frameNavigate(ifr, String(v), false); });
  acc("parent", () => winOfDoc(ifr.ownerDocument) || g);
  acc("top", () => (myKey === 0 ? g : winFor(0)));
  acc("frameElement", () => (reachable() ? ifr : null));
  acc("name", () => ifr.getAttribute("name") || "", (v) => { ifr.setAttribute("name", String(v)); });
  acc("closed", () => !ifr.isConnected);
  acc("innerWidth", () => ifr.clientWidth || 300);
  acc("innerHeight", () => ifr.clientHeight || 150);
  acc("outerWidth", () => ifr.offsetWidth || 300);
  acc("outerHeight", () => ifr.offsetHeight || 150);
  for (const k of ["scrollX", "scrollY", "pageXOffset", "pageYOffset"]) acc(k, () => 0);
  for (const k of ["scrollTo", "scroll", "scrollBy", "close", "focus", "blur", "stop", "print"]) val(k, () => {});
  val("opener", null);
  val("event", undefined);
  let state = null;
  val("history", Object.setPrototypeOf({
    get length() { return 1; }, get state() { return state; }, scrollRestoration: "auto",
    pushState(s, t, u) { state = s === undefined ? null : s; if (u != null) __frameUrl(ifr, String(u)); },
    replaceState(s, t, u) { state = s === undefined ? null : s; if (u != null) __frameUrl(ifr, String(u)); },
    back() {}, forward() {}, go() {},
  }, History.prototype));
  // a message to the frame: a frame that runs its own scripts gets it in its realm (cloned,
  // routed by the page's Script); one that runs none, at this window object
  val("postMessage", function (data, opts, transfer) {
    if (__frameRealm(ifr)) { postTo(__nodeKey(ifr), data, opts, transfer); return; }
    // FRAMEDIAG (temporary): a message that stays in this realm (the frame runs no scripts of
    // its own, or they did not start yet: a frame's realm is made at the next tick)
    if (localPosts < 12) { localPosts++; __diag(1, "FRAMEDIAG [" + location.host + "] message to a frame window that runs no scripts of its own (" + (__frameDoc(ifr) !== undefined ? "same origin" : "other origin") + ", " + (ifr.isConnected ? "in the page" : "not in the page") + "): " + (typeof data) + " | stays in this realm"); }
    const to = opts && typeof opts === "object" ? opts.targetOrigin : opts;
    if (to !== undefined && to !== "*" && to !== "/") {
      let want; try { want = new URL(String(to)).origin; } catch (e) { throw new DOMException("Invalid target origin '" + to + "' in a call to 'postMessage'.", "SyntaxError"); }
      if (want !== frameLocation(ifr).origin) return;
    }
    const origin = location.origin;
    addTimer(() => { dispatch(w, Object.assign(new MessageEvent("message", { data, origin, source: g }), { isTrusted: true })); }, 0, [], false, "frame-message", null);
  });
  frameWins.set(ifr, w);
  return w;
}
hide(g, "__frameWin", frameWin);
// window[i] / length from a list of window keys
function syncCtxFrames(w, keys) {
  const n = keys.length, had = frameCounts.get(w) | 0;
  const names = [];
  for (let i = 0; i < n; i++) { const k = keys[i]; Object.defineProperty(w, i, { get() { return winFor(k); }, configurable: true, enumerable: false }); names.push([__ctxName(k), () => winFor(k)]); }
  for (let i = n; i < had; i++) delete w[i];
  frameCounts.set(w, n);
  syncFrameNames(w, names);
  return n;
}
// The window of browsing context `key` as this realm sees it: itself, the window object of a
// frame in its documents (`frameWin`: the same object as that iframe's contentWindow), or a
// proxy for a window of another realm (the page around a frame, a frame's frames...): its
// `postMessage`, `location` (to send it somewhere), `frames` / `length`, `parent` / `top`,
// `closed`; its `document` only when it has this realm's origin (else a SecurityError).
const remoteWins = new Map();
function winFor(key) {
  if (key === myKey) return g;
  if (key !== 0) { const ifr = __ctxNode(key); if (ifr) return frameWin(ifr); }
  let w = remoteWins.get(key);
  if (!w) { w = remoteWin(key); remoteWins.set(key, w); }
  return w;
}
function remoteWin(key) {
  const w = {};
  const acc = (k, get, set) => Object.defineProperty(w, k, { get, set, configurable: true, enumerable: true });
  const val = (k, v) => Object.defineProperty(w, k, { value: v, writable: true, configurable: true, enumerable: false });
  const blocked = (what) => new DOMException("Blocked a frame with origin \"" + location.origin + "\" from accessing a cross-origin frame (" + what + ").", "SecurityError");
  for (const k of ["window", "self", "globalThis"]) acc(k, () => w);
  acc("frames", () => { syncCtxFrames(w, __ctxFrames(key)); return w; });
  acc("length", () => syncCtxFrames(w, __ctxFrames(key)));
  acc("parent", () => { const p = __ctxParent(key); return p < 0 ? w : winFor(p); });
  acc("top", () => winFor(0));
  acc("closed", () => __ctxClosed(key));
  acc("opener", () => null);
  acc("document", () => { const d = __ctxDoc(key); if (d === undefined) throw blocked("document"); return d; });
  acc("name", () => { if (__ctxDoc(key) === undefined) throw blocked("name"); return __ctxName(key); });
  syncCtxFrames(w, __ctxFrames(key));
  const loc = {};
  Object.defineProperties(loc, {
    href: { get() { const u = __ctxUrl(key); if (u === undefined) throw blocked("location.href"); return u; }, set(v) { __ctxNavigate(key, String(v), false); }, enumerable: true },
    replace: { value(u) { __ctxNavigate(key, String(u), true); } },
    assign: { value(u) { __ctxNavigate(key, String(u), false); } },
    reload: { value() { const u = __ctxUrl(key); if (u !== undefined) __ctxNavigate(key, u, true); } },
    toString: { value() { const u = __ctxUrl(key); if (u === undefined) throw blocked("location"); return u; } },
  });
  acc("location", () => loc, (v) => { __ctxNavigate(key, String(v), false); });
  val("postMessage", function (data, opts, transfer) { postTo(key, data, opts, transfer); });
  for (const k of ["close", "focus", "blur"]) val(k, () => {});
  return w;
}
// the frame's document finished loading: its DOMContentLoaded, `load` at its window, then
// `load` at the iframe element (a cross-origin frame: only the iframe's). A frame that runs
// its own scripts fired them in its own realm first; these reach this realm's listeners.
hide(g, "__frameLoaded", (ifr) => {
  const w = frameWin(ifr);
  // the window around it now has this frame by index and by name (window[name] without `frames`)
  { const pw = winOfDoc(ifr.ownerDocument); if (pw === g) syncFrameIndex(g, document); else if (pw) void pw.length; }
  const d = __frameDoc(ifr) || null;
  if (d) {
    dispatch(d, makeEvent("readystatechange", { bubbles: false }));
    dispatch(d, makeEvent("DOMContentLoaded", { bubbles: true }));
    const ev = makeEvent("load", { bubbles: false });
    ev.target = d;
    ev._stop = false;
    ev._path = [w];
    invoke(w, ev, 2);
  }
  syncFrameIndex(g, document);
  dispatch(ifr, makeEvent("load", { bubbles: false }));
});

// ------------------------------------------------------------------ navigator / screen / performance / crypto
const navigator = {
  userAgent: __userAgent(),
  appName: "Netscape", appVersion: "5.0 (X11)", appCodeName: "Mozilla", product: "Gecko", productSub: "20030107",
  platform: "Linux i686", vendor: "Google Inc.", vendorSub: "", language: "en-US", languages: ["en-US", "en"],
  onLine: true, cookieEnabled: true, hardwareConcurrency: 1, maxTouchPoints: 0, deviceMemory: 1, doNotTrack: null, webdriver: false, pdfViewerEnabled: false,
  plugins: [], mimeTypes: [],
  javaEnabled() { return false; },
  sendBeacon() { return true; },
  vibrate() { return false; },
  registerProtocolHandler() {},
  clipboard: {
    writeText: (text) => {
      if (__now() - gestureAt > 5000) return Promise.reject(new DOMException("Copying needs a click or a key press first", "NotAllowedError"));
      return __clipWrite(String(text)) ? Promise.resolve() : Promise.reject(new DOMException("The text is too long to copy", "DataError"));
    },
    readText: () => Promise.resolve(""), write: () => Promise.resolve(), read: () => Promise.resolve([]),
  },
  geolocation: { getCurrentPosition(ok, err) { if (err) addTimer(() => err({ code: 1, message: "User denied Geolocation" }), 0, [], false); }, watchPosition() { return 0; }, clearWatch() {} },
  permissions: { query: () => Promise.resolve({ state: "denied", onchange: null, addEventListener() {}, removeEventListener() {} }) },
  connection: { effectiveType: "4g", downlink: 10, rtt: 50, saveData: false, type: "ethernet", addEventListener() {}, removeEventListener() {} },
  storage: { estimate: () => Promise.resolve({ usage: 0, quota: 5242880 }), persist: () => Promise.resolve(false), persisted: () => Promise.resolve(false) },
  locks: { request: (name, opts, cb) => Promise.resolve((typeof opts === "function" ? opts : cb)({ name })) },
};
// User-Agent Client Hints: a browser whose userAgent says Chrome has them (scripts read
// `navigator.userAgentData.brands` without a check)
{
  const ver = (/Chrome\/(\d+)/.exec(navigator.userAgent) || [0, "120"])[1];
  const brands = [{ brand: "Chromium", version: ver }, { brand: "Not_A Brand", version: "8" }, { brand: "Webly", version: "1" }];
  const low = { brands, mobile: false, platform: "Linux" };
  const high = { architecture: "x86", bitness: "32", model: "", platformVersion: "", uaFullVersion: ver + ".0.0.0", wow64: false, formFactors: ["Desktop"], fullVersionList: brands.map((b) => ({ brand: b.brand, version: b.version + ".0.0.0" })) };
  navigator.userAgentData = {
    get brands() { return brands.slice(); }, mobile: false, platform: "Linux",
    getHighEntropyValues(hints) { const out = Object.assign({}, low); for (const h of hints || []) if (h in high) out[h] = high[h]; return Promise.resolve(out); },
    toJSON() { return Object.assign({}, low); },
  };
}
class Navigator {}
Object.setPrototypeOf(navigator, Navigator.prototype);
hide(g, "Navigator", Navigator);
hide(g, "navigator", navigator);
hide(g, "clientInformation", navigator);
const screen = {};
Object.defineProperties(screen, {
  width: { get: () => innerWidth, enumerable: true }, height: { get: () => innerHeight, enumerable: true },
  availWidth: { get: () => innerWidth, enumerable: true }, availHeight: { get: () => innerHeight, enumerable: true },
  availLeft: { value: 0 }, availTop: { value: 0 }, colorDepth: { value: 24 }, pixelDepth: { value: 24 },
  orientation: { value: { type: "landscape-primary", angle: 0, addEventListener() {}, removeEventListener() {}, onchange: null } },
});
class Screen {}
Object.setPrototypeOf(screen, Screen.prototype);
hide(g, "Screen", Screen);
hide(g, "screen", screen);
const t0 = __now();
const performance = {
  timeOrigin: t0,
  now() { return __now() - t0; },
  timing: { navigationStart: t0, fetchStart: t0, domLoading: t0, domInteractive: t0, domContentLoadedEventStart: t0, domContentLoadedEventEnd: t0, domComplete: t0, loadEventStart: t0, loadEventEnd: t0, responseStart: t0, responseEnd: t0, requestStart: t0, connectStart: t0, connectEnd: t0 },
  navigation: { type: 0, redirectCount: 0 },
  mark() {}, measure() {}, clearMarks() {}, clearMeasures() {}, clearResourceTimings() {}, setResourceTimingBufferSize() {},
  getEntries() { return []; }, getEntriesByType() { return []; }, getEntriesByName() { return []; },
  toJSON() { return {}; },
  addEventListener() {}, removeEventListener() {},
};
class Performance extends EventTarget {}
Object.setPrototypeOf(performance, Performance.prototype);
hide(g, "Performance", Performance);
hide(g, "performance", performance);
class PerformanceObserver { constructor(cb) { this.cb = cb; } observe() {} disconnect() {} takeRecords() { return []; } static get supportedEntryTypes() { return []; } }
hide(g, "PerformanceObserver", PerformanceObserver);
// crypto: the math is native (webcrypto.rs: __random, __digest, __hmac, __kdf, __aes); keys,
// promises and parameter checks are here. Public-key algorithms answer NotSupportedError.
// Nothing here may log a key or the data it is given.
const cryptoKeys = new WeakMap();   // CryptoKey -> { type, extractable, algorithm, usages, raw }
let cryptoMaking = false;
class CryptoKey {
  constructor() { if (!cryptoMaking) throw new TypeError("Illegal constructor"); }
  get type() { return cryptoKeys.get(this).type; }
  get extractable() { return cryptoKeys.get(this).extractable; }
  get algorithm() { return cryptoKeys.get(this).algorithm; }
  get usages() { return cryptoKeys.get(this).usages.slice(); }
}
const cErr = (name, msg) => new DOMException(msg, name);
const cNames = ["AES-GCM", "AES-CBC", "AES-CTR", "AES-KW", "HMAC", "PBKDF2", "HKDF", "SHA-1", "SHA-256", "SHA-384", "SHA-512"];
const cAlg = (a) => {
  const o = typeof a === "string" ? { name: a } : Object.assign({}, a);
  if (typeof o.name !== "string") throw new TypeError("Algorithm: name: Missing or not a string");
  const up = o.name.toUpperCase();
  const known = cNames.find((n) => n === up);
  if (!known) throw cErr("NotSupportedError", "Algorithm '" + o.name + "' is not supported");
  o.name = known;
  return o;
};
const cHash = (h) => {
  const n = cAlg(h === undefined ? "" : h).name;
  if (n.slice(0, 4) !== "SHA-") throw cErr("NotSupportedError", "Unrecognized hash '" + n + "'");
  return n;
};
const cHashBlockBits = (n) => (n === "SHA-384" || n === "SHA-512" ? 1024 : 512);
const cBytes = (d) => {
  if (d instanceof ArrayBuffer) return new Uint8Array(d.slice(0));
  if (ArrayBuffer.isView(d)) return new Uint8Array(d.buffer.slice(d.byteOffset, d.byteOffset + d.byteLength));
  throw new TypeError("The provided value is not of type '(ArrayBuffer or ArrayBufferView)'");
};
const cKey = (type, extractable, algorithm, usages, raw) => {
  cryptoMaking = true;
  let k;
  try { k = new CryptoKey(); } finally { cryptoMaking = false; }
  cryptoKeys.set(k, { type, extractable: !!extractable, algorithm, usages, raw });
  return k;
};
const cUsages = (usages, allowed) => {
  const list = Array.from(usages || []);
  for (const u of list) if (allowed.indexOf(u) < 0) throw cErr("SyntaxError", "Cannot create a key using the specified key usages.");
  return list;
};
const cAllowed = (name) => name === "HMAC" ? ["sign", "verify"] : name === "AES-KW" ? ["wrapKey", "unwrapKey"] : (name === "PBKDF2" || name === "HKDF") ? ["deriveKey", "deriveBits"] : ["encrypt", "decrypt", "wrapKey", "unwrapKey"];
const cUse = (key, alg, usage) => {
  const k = key instanceof CryptoKey ? cryptoKeys.get(key) : undefined;
  if (!k) throw new TypeError("parameter is not of type 'CryptoKey'");
  if (alg && k.algorithm.name !== alg.name) throw cErr("InvalidAccessError", "key.algorithm does not match that of operation");
  if (k.usages.indexOf(usage) < 0) throw cErr("InvalidAccessError", "key.usages does not permit this operation");
  return k;
};
const cB64u = (bytes) => { return __b64enc(bytes).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, ""); };
const cUnB64u = (str) => { let b = String(str).replace(/-/g, "+").replace(/_/g, "/"); while (b.length % 4) b += "="; const t = atob(b); const out = new Uint8Array(t.length); for (let i = 0; i < t.length; i++) out[i] = t.charCodeAt(i); return out; };
const cOut = (u8, what) => { if (u8 === null) throw cErr("OperationError", what || "The operation failed for an operation-specific reason"); return u8.buffer; };
const cImport = (format, keyData, alg, extractable, usages) => {
  let raw;
  if (format === "raw") raw = cBytes(keyData);
  else if (format === "jwk") {
    if (!keyData || keyData.kty !== "oct" || typeof keyData.k !== "string") throw cErr("DataError", "The JWK is not a symmetric key");
    raw = cUnB64u(keyData.k);
  } else throw cErr("NotSupportedError", "Unsupported key format '" + format + "'");
  const use = cUsages(usages, cAllowed(alg.name));
  if (alg.name.slice(0, 4) === "AES-") {
    if (raw.length !== 16 && raw.length !== 24 && raw.length !== 32) throw cErr("DataError", "AES key data must be 128, 192 or 256 bits");
    return cKey("secret", extractable, { name: alg.name, length: raw.length * 8 }, use, raw);
  }
  if (alg.name === "HMAC") {
    if (raw.length === 0) throw cErr("DataError", "HMAC key data must not be empty");
    const hash = cHash(alg.hash);
    let length = raw.length * 8;
    if (alg.length !== undefined) {
      if (alg.length > length || alg.length <= length - 8) throw cErr("DataError", "Invalid key length");
      length = alg.length;
    }
    return cKey("secret", extractable, { name: "HMAC", hash: { name: hash }, length }, use, raw);
  }
  if (alg.name === "PBKDF2" || alg.name === "HKDF") {
    if (format !== "raw") throw cErr("NotSupportedError", "Unsupported key format");
    if (extractable) throw cErr("SyntaxError", "KDF keys must set extractable=false");
    return cKey("secret", false, { name: alg.name }, use, raw);
  }
  throw cErr("NotSupportedError", "Cannot import a key for '" + alg.name + "'");
};
const cExport = (format, key) => {
  const k = key instanceof CryptoKey ? cryptoKeys.get(key) : undefined;
  if (!k) throw new TypeError("parameter 2 is not of type 'CryptoKey'");
  if (!k.extractable) throw cErr("InvalidAccessError", "key is not extractable");
  if (k.algorithm.name === "PBKDF2" || k.algorithm.name === "HKDF") throw cErr("NotSupportedError", "This key cannot be exported");
  if (format === "raw") return k.raw.slice().buffer;
  if (format === "jwk") {
    const n = k.algorithm.name;
    const alg = n === "HMAC" ? "HS" + k.algorithm.hash.name.slice(4) : "A" + k.algorithm.length + n.slice(4);
    return { kty: "oct", k: cB64u(k.raw), alg: alg === "HS1" ? "HS1" : alg, ext: true, key_ops: k.usages.slice() };
  }
  throw cErr("NotSupportedError", "Unsupported key format '" + format + "'");
};
const cCipher = (encrypt, alg, k, data) => {
  const none = new Uint8Array(0);
  if (alg.name === "AES-GCM") {
    const iv = cBytes(alg.iv);
    const tag = alg.tagLength === undefined ? 128 : alg.tagLength;
    if ([32, 64, 96, 104, 112, 120, 128].indexOf(tag) < 0) throw cErr("OperationError", "The tag length is invalid: Must be 32, 64, 96, 104, 112, 120, or 128 bits");
    if (iv.length === 0) throw cErr("OperationError", "The iv must not be empty");
    return cOut(__aes("GCM", encrypt, k.raw, iv, data, alg.additionalData === undefined ? none : cBytes(alg.additionalData), tag / 8));
  }
  if (alg.name === "AES-CBC") {
    const iv = cBytes(alg.iv);
    if (iv.length !== 16) throw cErr("OperationError", "The iv must be 16 bytes");
    return cOut(__aes("CBC", encrypt, k.raw, iv, data, none, 0));
  }
  if (alg.name === "AES-CTR") {
    const c = cBytes(alg.counter);
    if (c.length !== 16) throw cErr("OperationError", "The counter must be 16 bytes");
    if (!(alg.length >= 1 && alg.length <= 128)) throw cErr("OperationError", "The counter length must be between 1 and 128 bits");
    return cOut(__aes("CTR", encrypt, k.raw, c, data, none, alg.length));
  }
  if (alg.name === "AES-KW") return cOut(__aes("KW", encrypt, k.raw, none, data, none, 0));
  throw cErr("NotSupportedError", "'" + alg.name + "' cannot encrypt");
};
const cDerive = (alg, k, bits) => {
  if (bits === null || bits === undefined || bits % 8 !== 0) throw cErr("OperationError", "The length must be a multiple of 8 bits");
  const hash = cHash(alg.hash);
  if (alg.name === "PBKDF2") {
    if (!(alg.iterations > 0)) throw cErr("OperationError", "PBKDF2 needs at least one iteration");
    return cOut(__kdf("PBKDF2", hash, k.raw, cBytes(alg.salt), alg.iterations, bits / 8));
  }
  if (alg.name === "HKDF") return cOut(__kdf("HKDF", hash, k.raw, cBytes(alg.salt), cBytes(alg.info), bits / 8), "The length is too large for HKDF");
  throw cErr("NotSupportedError", "'" + alg.name + "' cannot derive bits");
};
const cKeyBits = (alg) => {
  if (alg.name.slice(0, 4) === "AES-") {
    if (alg.length !== 128 && alg.length !== 192 && alg.length !== 256) throw cErr("OperationError", "AES key length must be 128, 192 or 256 bits");
    return alg.length;
  }
  if (alg.name === "HMAC") return alg.length === undefined ? cHashBlockBits(cHash(alg.hash)) : alg.length;
  if (alg.name === "PBKDF2" || alg.name === "HKDF") return null;
  throw cErr("NotSupportedError", "Cannot make a key for '" + alg.name + "'");
};
// CRYPTODIAG (temporary): which operation ran and how it ended - never keys or data
let cDiagLeft = 40;
const cDiag = (what, alg, how) => {
  if (cDiagLeft <= 0) return;
  cDiagLeft--;
  let name = "?";
  try { name = typeof alg === "string" ? alg : String(alg && alg.name); } catch (e) {}
  __diag(1, "CRYPTODIAG subtle." + what + " " + name.slice(0, 24) + ": " + how);
};
const cRun = (what, alg, fn) => new Promise((resolve, reject) => {
  try { const r = fn(); cDiag(what, alg, "ok"); resolve(r); } catch (e) { cDiag(what, alg, "failed, " + (e && e.name)); reject(e); }
});
class SubtleCrypto {
  constructor() { if (!cryptoMaking) throw new TypeError("Illegal constructor"); }
  digest(algorithm, data) {
    return cRun("digest", algorithm, () => cOut(__digest(cHash(algorithm), cBytes(data))));
  }
  generateKey(algorithm, extractable, usages) {
    return cRun("generateKey", algorithm, () => {
      const alg = cAlg(algorithm);
      const bits = cKeyBits(alg);
      if (bits === null || !(bits > 0)) throw cErr("NotSupportedError", "Cannot generate a key for '" + alg.name + "'");
      const use = cUsages(usages, cAllowed(alg.name));
      if (use.length === 0) throw cErr("SyntaxError", "Usages cannot be empty when creating a key.");
      const raw = __random(Math.ceil(bits / 8));
      const a = alg.name === "HMAC" ? { name: "HMAC", hash: { name: cHash(alg.hash) }, length: bits } : { name: alg.name, length: bits };
      return cKey("secret", extractable, a, use, raw);
    });
  }
  importKey(format, keyData, algorithm, extractable, usages) {
    return cRun("importKey " + String(format).slice(0, 8), algorithm, () => cImport(format, keyData, cAlg(algorithm), extractable, usages));
  }
  exportKey(format, key) {
    return cRun("exportKey", String(format).slice(0, 8), () => cExport(format, key));
  }
  encrypt(algorithm, key, data) {
    return cRun("encrypt", algorithm, () => { const alg = cAlg(algorithm); if (alg.name === "AES-KW") throw cErr("NotSupportedError", "AES-KW only wraps keys"); return cCipher(true, alg, cUse(key, alg, "encrypt"), cBytes(data)); });
  }
  decrypt(algorithm, key, data) {
    return cRun("decrypt", algorithm, () => { const alg = cAlg(algorithm); if (alg.name === "AES-KW") throw cErr("NotSupportedError", "AES-KW only wraps keys"); return cCipher(false, alg, cUse(key, alg, "decrypt"), cBytes(data)); });
  }
  sign(algorithm, key, data) {
    return cRun("sign", algorithm, () => {
      const alg = cAlg(algorithm);
      if (alg.name !== "HMAC") throw cErr("NotSupportedError", "'" + alg.name + "' cannot sign");
      const k = cUse(key, alg, "sign");
      return cOut(__hmac(k.algorithm.hash.name, k.raw, cBytes(data)));
    });
  }
  verify(algorithm, key, signature, data) {
    return cRun("verify", algorithm, () => {
      const alg = cAlg(algorithm);
      if (alg.name !== "HMAC") throw cErr("NotSupportedError", "'" + alg.name + "' cannot verify");
      const k = cUse(key, alg, "verify");
      const want = __hmac(k.algorithm.hash.name, k.raw, cBytes(data));
      const got = cBytes(signature);
      let diff = want.length ^ got.length;
      for (let i = 0; i < want.length; i++) diff |= want[i] ^ got[i % (got.length || 1)];
      return diff === 0;
    });
  }
  deriveBits(algorithm, baseKey, length) {
    return cRun("deriveBits", algorithm, () => { const alg = cAlg(algorithm); return cDerive(alg, cUse(baseKey, alg, "deriveBits"), length); });
  }
  deriveKey(algorithm, baseKey, derivedKeyAlgorithm, extractable, usages) {
    return cRun("deriveKey", algorithm, () => {
      const alg = cAlg(algorithm);
      const k = cUse(baseKey, alg, "deriveKey");
      const to = cAlg(derivedKeyAlgorithm);
      let bits = cKeyBits(to);
      if (bits === null) throw cErr("NotSupportedError", "Cannot derive a '" + to.name + "' key");
      bits = Math.ceil(bits / 8) * 8;
      const key = cImport("raw", cDerive(alg, k, bits), to, extractable, usages);
      if (key.usages.length === 0) throw cErr("SyntaxError", "Usages cannot be empty when creating a key.");
      return key;
    });
  }
  wrapKey(format, key, wrappingKey, wrapAlgorithm) {
    return cRun("wrapKey", wrapAlgorithm, () => {
      const alg = cAlg(wrapAlgorithm);
      const w = cUse(wrappingKey, alg, "wrapKey");
      let data = cExport(format, key);
      if (format === "jwk") data = new TextEncoder().encode(JSON.stringify(data));
      return cCipher(true, alg, w, cBytes(data));
    });
  }
  unwrapKey(format, wrappedKey, unwrappingKey, unwrapAlgorithm, unwrappedKeyAlgorithm, extractable, usages) {
    return cRun("unwrapKey", unwrapAlgorithm, () => {
      const alg = cAlg(unwrapAlgorithm);
      const w = cUse(unwrappingKey, alg, "unwrapKey");
      let data = cCipher(false, alg, w, cBytes(wrappedKey));
      if (format === "jwk") data = JSON.parse(new TextDecoder().decode(data));
      const key = cImport(format, data, cAlg(unwrappedKeyAlgorithm), extractable, usages);
      if (key.usages.length === 0) throw cErr("SyntaxError", "Usages cannot be empty when creating a key.");
      return key;
    });
  }
}
cryptoMaking = true;
const cryptoSubtle = new SubtleCrypto();
cryptoMaking = false;
const cIntArrays = ["Int8Array", "Uint8Array", "Uint8ClampedArray", "Int16Array", "Uint16Array", "Int32Array", "Uint32Array", "BigInt64Array", "BigUint64Array"];
class Crypto {
  constructor() { if (!cryptoMaking) throw new TypeError("Illegal constructor"); }
  get subtle() { return cryptoSubtle; }
  getRandomValues(a) {
    if (!ArrayBuffer.isView(a) || cIntArrays.indexOf(a.constructor && a.constructor.name) < 0) throw cErr("TypeMismatchError", "The provided ArrayBufferView is not an integer array type");
    if (a.byteLength > 65536) throw cErr("QuotaExceededError", "The ArrayBufferView's byte length (" + a.byteLength + ") exceeds the number of bytes of entropy available via this API (65536)");
    new Uint8Array(a.buffer, a.byteOffset, a.byteLength).set(__random(a.byteLength));
    return a;
  }
  randomUUID() {
    const b = __random(16);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    const h = "0123456789abcdef";
    let s = "";
    for (let i = 0; i < 16; i++) {
      if (i === 4 || i === 6 || i === 8 || i === 10) s += "-";
      s += h[b[i] >> 4] + h[b[i] & 15];
    }
    return s;
  }
}
cryptoMaking = true;
const crypto = new Crypto();
cryptoMaking = false;
hide(g, "crypto", crypto);
hide(g, "Crypto", Crypto);
hide(g, "SubtleCrypto", SubtleCrypto);
hide(g, "CryptoKey", CryptoKey);

// ------------------------------------------------------------------ storage
function makeStorage(local) {
  const api = {
    getItem(k) { return __storage("get", local, String(k)); },
    setItem(k, v) { __storage("set", local, String(k), String(v)); },
    removeItem(k) { __storage("remove", local, String(k)); },
    clear() { __storage("clear", local); },
    key(i) { const k = __storage("keys", local)[i]; return k === undefined ? null : k; },
    get length() { return __storage("len", local); },
  };
  return new Proxy(api, {
    get(t, k) { if (typeof k === "symbol" || k in t) return t[k]; const v = __storage("get", local, k); return v === null ? undefined : v; },
    set(t, k, v) { if (typeof k === "symbol" || k in t) { return false; } __storage("set", local, k, String(v)); return true; },
    has(t, k) { return k in t || __storage("get", local, k) !== null; },
    deleteProperty(t, k) { __storage("remove", local, k); return true; },
    ownKeys() { return __storage("keys", local); },
    getOwnPropertyDescriptor(t, k) { const v = __storage("get", local, k); return v === null ? undefined : { value: v, enumerable: true, configurable: true, writable: true }; },
  });
}
hide(g, "localStorage", makeStorage(true));
hide(g, "sessionStorage", makeStorage(false));
class Storage {}
hide(g, "Storage", Storage);

// ------------------------------------------------------------------ media queries
class MediaQueryList extends EventTarget {
  constructor(q) { super(); this.media = String(q); this._m = __media(this.media); this.onchange = null; mqls.push(this); }
  get matches() { return __media(this.media); }
  addListener(cb) { this.addEventListener("change", cb); }
  removeListener(cb) { this.removeEventListener("change", cb); }
}
const mqls = [];
hide(g, "MediaQueryList", MediaQueryList);
hide(g, "matchMedia", (q) => new MediaQueryList(q));
g.addEventListener("resize", () => {
  for (const m of mqls) { const now = __media(m.media); if (now !== m._m) { m._m = now; const ev = new Event("change"); ev.matches = now; ev.media = m.media; dispatch(m, ev); } }
});

// ------------------------------------------------------------------ Blob / File / FormData / TextEncoder
class Blob {
  constructor(parts, opts) {
    // the bytes are joined natively (`__joinBytes`): one byte at a time here took 1.7 s for a
    // blob of bbc.com in QEMU (web-speed-2 R2c)
    const list = [];
    for (const p of parts || []) {
      if (typeof p === "string") list.push(p);
      else if (p instanceof Blob) list.push(p._bytes);
      else if (p instanceof ArrayBuffer || ArrayBuffer.isView(p)) list.push(p);
      else list.push(String(p));
    }
    hide(this, "_bytes", __joinBytes(list));
    this.type = opts && opts.type ? String(opts.type).toLowerCase() : "";
  }
  get size() { return this._bytes.length; }
  text() { return Promise.resolve(__textDecode(this._bytes)); }
  arrayBuffer() { return Promise.resolve(this._bytes.slice().buffer); }
  slice(a, b, type) { const r = new Blob([], { type }); r._bytes = this._bytes.slice(a, b); return r; }
  stream() { throw new TypeError("Blob streams are not supported"); }
}
class File extends Blob { constructor(parts, name, opts) { super(parts, opts); this.name = String(name); this.lastModified = (opts && opts.lastModified) || Date.now(); } }
class FileReader extends EventTarget {
  constructor() { super(); this.result = null; this.readyState = 0; this.error = null; }
  _read(blob, kind) {
    this.readyState = 1;
    addTimer(() => {
      const b = blob._bytes;
      if (kind === "text") this.result = __textDecode(b);
      else if (kind === "buffer") this.result = b.slice().buffer;
      else this.result = "data:" + (blob.type || "application/octet-stream") + ";base64," + __b64enc(b);
      this.readyState = 2;
      dispatch(this, new ProgressEvent("load"));
      dispatch(this, new ProgressEvent("loadend"));
    }, 0, [], false);
  }
  readAsText(b) { this._read(b, "text"); }
  readAsArrayBuffer(b) { this._read(b, "buffer"); }
  readAsDataURL(b) { this._read(b, "url"); }
  abort() {}
}
hide(g, "Blob", Blob);
hide(g, "File", File);
hide(g, "FileReader", FileReader);
class FormData {
  constructor(form) { hide(this, "_list", form ? __formData(form) : []); }
  append(k, v) { this._list.push([String(k), v instanceof Blob ? v : String(v)]); }
  delete(k) { this._list = this._list.filter((p) => p[0] !== k); }
  get(k) { const p = this._list.find((p) => p[0] === k); return p ? p[1] : null; }
  getAll(k) { return this._list.filter((p) => p[0] === k).map((p) => p[1]); }
  has(k) { return this._list.some((p) => p[0] === k); }
  set(k, v) { this.delete(k); this.append(k, v); }
  forEach(cb, t) { for (const [k, v] of this._list) cb.call(t, v, k, this); }
  keys() { return this._list.map((p) => p[0])[Symbol.iterator](); }
  values() { return this._list.map((p) => p[1])[Symbol.iterator](); }
  entries() { return this._list.map((p) => [p[0], p[1]])[Symbol.iterator](); }
  [Symbol.iterator]() { return this.entries(); }
}
hide(g, "FormData", FormData);
class TextEncoder { get encoding() { return "utf-8"; } encode(s) { return __textEncode(s === undefined ? "" : String(s)); } encodeInto(s, dest) { const e = __textEncode(String(s)); const n = Math.min(e.length, dest.length); for (let i = 0; i < n; i++) dest[i] = e[i]; return { read: s.length, written: n }; } }
class TextDecoder { constructor(label = "utf-8") { this.encoding = String(label).toLowerCase(); } decode(b) { return b === undefined ? "" : __textDecode(b, this.encoding); } }
hide(g, "TextEncoder", TextEncoder);
hide(g, "TextDecoder", TextDecoder);
// ------------------------------------------------------------------ Streams (minimal: default readers only, no BYOB)
// TanStack Start / seroval SSR payloads and fetch().body readers need these
class ReadableStreamDefaultController {
  constructor(s) { hide(this, "_s", s); }
  get desiredSize() { const s = this._s; return s._state === "errored" ? null : s._state === "closed" ? 0 : s._hwm - s._queue.length; }
  enqueue(c) {
    const s = this._s;
    if (s._state !== "readable" || s._closeReq) throw new TypeError("Failed to execute 'enqueue' on 'ReadableStreamDefaultController': Cannot enqueue a chunk into a closed readable stream.");
    if (s._reads.length) s._reads.shift().res({ value: c, done: false }); else s._queue.push(c);
    s._pullIfNeeded();
  }
  close() {
    const s = this._s;
    if (s._state !== "readable" || s._closeReq) throw new TypeError("Failed to execute 'close' on 'ReadableStreamDefaultController': Unable to close a closed stream.");
    s._closeReq = true;
    if (!s._queue.length) s._finish();
  }
  error(e) { this._s._fail(e); }
}
class ReadableStreamDefaultReader {
  constructor(s) {
    if (!(s instanceof ReadableStream)) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': parameter 1 is not of type 'ReadableStream'.");
    if (s._reader) throw new TypeError("Failed to construct 'ReadableStreamDefaultReader': ReadableStream is locked");
    s._reader = this;
    hide(this, "_s", s);
    let res, rej;
    hide(this, "closed", new Promise((a, b) => { res = a; rej = b; }));
    hide(this, "_cres", res); hide(this, "_crej", rej);
    this.closed.catch(() => {});
    if (s._state === "closed") res(); else if (s._state === "errored") rej(s._err);
  }
  read() {
    const s = this._s;
    if (!s) return Promise.reject(new TypeError("This readable stream reader has been released and cannot be used to read from its previous owner stream"));
    if (s._queue.length) {
      const v = s._queue.shift();
      if (s._closeReq && !s._queue.length) s._finish(); else s._pullIfNeeded();
      return Promise.resolve({ value: v, done: false });
    }
    if (s._state === "closed") return Promise.resolve({ value: undefined, done: true });
    if (s._state === "errored") return Promise.reject(s._err);
    return new Promise((res, rej) => { s._reads.push({ res, rej }); s._pullIfNeeded(); });
  }
  releaseLock() { const s = this._s; if (!s) return; for (const r of s._reads) r.rej(new TypeError("Releasing reader")); s._reads = []; s._reader = null; this._s = null; }
  cancel(r) { return this._s ? this._s._cancel(r) : Promise.reject(new TypeError("reader released")); }
}
class ReadableStream {
  constructor(src = {}, strategy = {}) {
    src = src || {};
    if (src.type === "bytes") { /* treated like a default stream */ }
    hide(this, "_src", src); hide(this, "_state", "readable"); hide(this, "_queue", []); hide(this, "_reads", []);
    hide(this, "_reader", null); hide(this, "_closeReq", false); hide(this, "_err", undefined);
    hide(this, "_hwm", strategy && strategy.highWaterMark !== undefined ? +strategy.highWaterMark : 1);
    hide(this, "_started", false); hide(this, "_pulling", false); hide(this, "_pullAgain", false);
    const ctl = new ReadableStreamDefaultController(this);
    hide(this, "_ctl", ctl);
    let r;
    try { r = src.start ? src.start(ctl) : undefined; } catch (e) { this._fail(e); return; }
    Promise.resolve(r).then(() => { this._started = true; this._pullIfNeeded(); }, (e) => this._fail(e));
  }
  get locked() { return !!this._reader; }
  getReader(o) { if (o && o.mode === "byob") throw new TypeError("BYOB readers are not supported"); return new ReadableStreamDefaultReader(this); }
  cancel(r) { if (this._reader) return Promise.reject(new TypeError("Cannot cancel a locked stream")); return this._cancel(r); }
  _cancel(r) {
    if (this._state === "closed") return Promise.resolve();
    if (this._state === "errored") return Promise.reject(this._err);
    this._queue = [];
    this._finish();
    try { return Promise.resolve(this._src.cancel ? this._src.cancel(r) : undefined).then(() => undefined); } catch (e) { return Promise.reject(e); }
  }
  _finish() {
    this._state = "closed";
    for (const r of this._reads) r.res({ value: undefined, done: true });
    this._reads = [];
    if (this._reader) this._reader._cres();
  }
  _fail(e) {
    if (this._state !== "readable") return;
    this._state = "errored"; this._err = e; this._queue = [];
    for (const r of this._reads) r.rej(e);
    this._reads = [];
    if (this._reader) this._reader._crej(e);
  }
  _pullIfNeeded() {
    if (!this._started || this._state !== "readable" || this._closeReq || !this._src.pull) return;
    if (!this._reads.length && this._queue.length >= this._hwm) return;
    if (this._pulling) { this._pullAgain = true; return; }
    this._pulling = true;
    let p;
    try { p = this._src.pull(this._ctl); } catch (e) { this._fail(e); return; }
    Promise.resolve(p).then(() => { this._pulling = false; if (this._pullAgain) { this._pullAgain = false; this._pullIfNeeded(); } }, (e) => this._fail(e));
  }
  tee() {
    const rd = this.getReader();
    let c1, c2;
    const pump = () => rd.read().then(({ value, done }) => {
      if (done) { try { c1.close(); } catch (e) {} try { c2.close(); } catch (e) {} return; }
      try { c1.enqueue(value); } catch (e) {} try { c2.enqueue(value); } catch (e) {}
      return pump();
    }, (e) => { c1.error(e); c2.error(e); });
    const a = new ReadableStream({ start(c) { c1 = c; } }), b = new ReadableStream({ start(c) { c2 = c; } });
    pump();
    return [a, b];
  }
  pipeTo(ws, opts = {}) {
    const rd = this.getReader(), w = ws.getWriter();
    const step = () => rd.read().then(({ value, done }) => {
      if (done) { rd.releaseLock(); w.releaseLock(); return opts.preventClose ? undefined : ws.close(); }
      return w.write(value).then(step);
    }, (e) => { rd.releaseLock(); w.releaseLock(); if (!opts.preventAbort) return ws.abort(e).then(() => { throw e; }); throw e; });
    return step();
  }
  pipeThrough(t, opts) { this.pipeTo(t.writable, opts).catch(() => {}); return t.readable; }
  values(opts = {}) {
    const rd = this.getReader();
    return {
      next() { return rd.read(); },
      return(v) { if (!opts.preventCancel) rd.cancel(v); rd.releaseLock(); return Promise.resolve({ value: v, done: true }); },
      [Symbol.asyncIterator]() { return this; },
    };
  }
  [Symbol.asyncIterator](opts) { return this.values(opts); }
  static from(it) {
    if (it instanceof ReadableStream) return it;
    const src = it[Symbol.asyncIterator] ? it[Symbol.asyncIterator]() : it[Symbol.iterator]();
    return new ReadableStream({ pull(c) { return Promise.resolve(src.next()).then(({ value, done }) => { if (done) c.close(); else c.enqueue(value); }); }, cancel(r) { if (src.return) return src.return(r); } }, { highWaterMark: 0 });
  }
}
class WritableStreamDefaultWriter {
  constructor(ws) {
    if (ws._writer) throw new TypeError("Failed to construct 'WritableStreamDefaultWriter': WritableStream is locked");
    ws._writer = this;
    hide(this, "_w", ws);
    this.ready = Promise.resolve();
    this.closed = ws._closed;
  }
  get desiredSize() { return this._w && this._w._state === "writable" ? 1 : 0; }
  write(c) { const w = this._w; if (!w) return Promise.reject(new TypeError("writer released")); return w._enqueue(() => w._sink.write ? w._sink.write(c, w._ctl) : undefined); }
  close() { const w = this._w; return w ? w.close() : Promise.reject(new TypeError("writer released")); }
  abort(r) { const w = this._w; return w ? w._abort(r) : Promise.reject(new TypeError("writer released")); }
  releaseLock() { if (this._w) { this._w._writer = null; this._w = null; } }
}
class WritableStream {
  constructor(sink = {}) {
    sink = sink || {};
    hide(this, "_sink", sink); hide(this, "_state", "writable"); hide(this, "_writer", null);
    let res, rej;
    hide(this, "_closed", new Promise((a, b) => { res = a; rej = b; }));
    this._closed.catch(() => {});
    hide(this, "_cres", res); hide(this, "_crej", rej);
    const self = this;
    hide(this, "_ctl", { error(e) { self._err(e); }, signal: new AbortController().signal });
    let r;
    try { r = sink.start ? sink.start(this._ctl) : undefined; } catch (e) { r = Promise.reject(e); }
    hide(this, "_chain", Promise.resolve(r));
    this._chain.catch((e) => this._err(e));
  }
  get locked() { return !!this._writer; }
  getWriter() { return new WritableStreamDefaultWriter(this); }
  _err(e) { if (this._state === "errored") return; this._state = "errored"; this._crej(e); }
  _enqueue(f) {
    if (this._state !== "writable") return Promise.reject(new TypeError("The stream is " + this._state));
    const p = this._chain.then(f);
    this._chain = p.catch((e) => { this._err(e); });
    return p;
  }
  close() {
    const p = this._enqueue(() => this._sink.close ? this._sink.close() : undefined);
    this._state = "closing";
    return p.then(() => { this._state = "closed"; this._cres(); });
  }
  abort(r) { if (this._writer) return Promise.reject(new TypeError("Cannot abort a locked stream")); return this._abort(r); }
  _abort(r) { this._state = "errored"; this._crej(r); try { return Promise.resolve(this._sink.abort ? this._sink.abort(r) : undefined).then(() => undefined); } catch (e) { return Promise.reject(e); } }
}
class TransformStream {
  constructor(tr = {}) {
    tr = tr || {};
    let rc;
    this.readable = new ReadableStream({ start(c) { rc = c; } }, { highWaterMark: Infinity });
    const tc = { enqueue(c) { rc.enqueue(c); }, error(e) { rc.error(e); }, terminate() { try { rc.close(); } catch (e) {} }, get desiredSize() { return rc.desiredSize; } };
    const started = Promise.resolve(tr.start ? tr.start(tc) : undefined);
    this.writable = new WritableStream({
      start() { return started; },
      write(c) { return tr.transform ? tr.transform(c, tc) : tc.enqueue(c); },
      close() { return Promise.resolve(tr.flush ? tr.flush(tc) : undefined).then(() => tc.terminate()); },
      abort(e) { rc.error(e); },
    });
  }
}
class TextEncoderStream extends TransformStream { constructor() { const e = new TextEncoder(); super({ transform(c, t) { t.enqueue(e.encode(c)); } }); } get encoding() { return "utf-8"; } }
class TextDecoderStream extends TransformStream { constructor(label = "utf-8") { const d = new TextDecoder(label); super({ transform(c, t) { const s = d.decode(c); if (s) t.enqueue(s); } }); this.encoding = d.encoding; } }
class CountQueuingStrategy { constructor(o = {}) { this.highWaterMark = o.highWaterMark; } size() { return 1; } }
class ByteLengthQueuingStrategy { constructor(o = {}) { this.highWaterMark = o.highWaterMark; } size(c) { return c.byteLength; } }
for (const C of [ReadableStream, ReadableStreamDefaultReader, ReadableStreamDefaultController, WritableStream, WritableStreamDefaultWriter, TransformStream, TextEncoderStream, TextDecoderStream, CountQueuingStrategy, ByteLengthQueuingStrategy]) hide(g, C.name, C);
// collects a stream's chunks (strings or bytes) into one ArrayBuffer
function streamBytes(st) {
  const rd = st.getReader(), parts = [];
  const step = () => rd.read().then(({ value, done }) => {
    if (!done) { parts.push(typeof value === "string" ? __textEncode(value) : value instanceof ArrayBuffer ? new Uint8Array(value) : new Uint8Array(value.buffer || value, value.byteOffset || 0, value.byteLength)); return step(); }
    let n = 0; for (const p of parts) n += p.length;
    const out = new Uint8Array(n); let o = 0; for (const p of parts) { out.set(p, o); o += p.length; }
    return out.buffer;
  });
  return step();
}

// ------------------------------------------------------------------ fetch / XHR
class Headers {
  constructor(init) {
    hide(this, "_h", []);
    if (!init) return;
    if (init instanceof Headers) { this._h = init._h.map((p) => p.slice()); return; }
    if (Array.isArray(init) || typeof init[Symbol.iterator] === "function") { for (const [k, v] of init) this.append(k, v); return; }
    for (const k of Object.keys(init)) this.append(k, init[k]);
  }
  append(k, v) { this._h.push([String(k).toLowerCase(), String(v)]); }
  set(k, v) { k = String(k).toLowerCase(); this._h = this._h.filter((p) => p[0] !== k); this._h.push([k, String(v)]); }
  get(k) { k = String(k).toLowerCase(); const vs = this._h.filter((p) => p[0] === k).map((p) => p[1]); return vs.length ? vs.join(", ") : null; }
  has(k) { k = String(k).toLowerCase(); return this._h.some((p) => p[0] === k); }
  delete(k) { k = String(k).toLowerCase(); this._h = this._h.filter((p) => p[0] !== k); }
  forEach(cb, t) { for (const [k, v] of this._h) cb.call(t, v, k, this); }
  keys() { return this._h.map((p) => p[0])[Symbol.iterator](); }
  values() { return this._h.map((p) => p[1])[Symbol.iterator](); }
  entries() { return this._h.map((p) => [p[0], p[1]])[Symbol.iterator](); }
  [Symbol.iterator]() { return this.entries(); }
  getSetCookie() { return this._h.filter((p) => p[0] === "set-cookie").map((p) => p[1]); }
}
function bodyBytes(body) {
  if (body === undefined || body === null) return null;
  if (typeof body === "string") return body;
  if (body instanceof URLSearchParams) return body.toString();
  if (body instanceof Blob) return body._bytes;
  if (body instanceof FormData) return new URLSearchParams(body._list.filter((p) => typeof p[1] === "string")).toString();
  if (body instanceof ArrayBuffer || ArrayBuffer.isView(body)) return body;
  return String(body);
}
function contentTypeFor(body) {
  if (typeof body === "string") return "text/plain;charset=UTF-8";
  if (body instanceof URLSearchParams || body instanceof FormData) return "application/x-www-form-urlencoded;charset=UTF-8";
  if (body instanceof Blob && body.type) return body.type;
  return null;
}
class Request {
  constructor(input, init = {}) {
    if (input instanceof Request) { this.url = input.url; this.method = input.method; this.headers = new Headers(input.headers); hide(this, "_body", input._body); }
    else { this.url = __resolve(String(input)); this.method = "GET"; this.headers = new Headers(); hide(this, "_body", null); }
    if (init.method) this.method = String(init.method).toUpperCase();
    if (init.headers) this.headers = new Headers(init.headers);
    if (init.body !== undefined && init.body !== null) { this._body = init.body; const ct = contentTypeFor(init.body); if (ct && !this.headers.has("content-type")) this.headers.set("content-type", ct); }
    this.credentials = init.credentials || "same-origin";
    this.mode = init.mode || "cors";
    this.cache = init.cache || "default";
    this.redirect = init.redirect || "follow";
    this.signal = init.signal || null;
    this.referrer = "about:client";
  }
  clone() { return new Request(this); }
}
class Response {
  constructor(body, init = {}) {
    let buf;
    if (body instanceof ArrayBuffer) buf = body;
    else if (body instanceof ReadableStream) { buf = null; hide(this, "_stream", body); }
    else if (body === undefined || body === null) buf = new ArrayBuffer(0);
    else { const b = bodyBytes(body); buf = typeof b === "string" ? __textEncode(b).buffer : b instanceof Uint8Array ? b.slice().buffer : b.buffer || b; }
    hide(this, "_buf", buf);
    this.status = init.status === undefined ? 200 : init.status;
    this.statusText = init.statusText || "";
    this.headers = init.headers instanceof Headers ? init.headers : new Headers(init.headers);
    this.url = init.url || "";
    this.redirected = false;
    this.type = "basic";
    this.bodyUsed = false;
  }
  get ok() { return this.status >= 200 && this.status < 300; }
  get body() {
    if (this._stream) return this._stream;
    const buf = this._buf;
    const st = new ReadableStream({ start(c) { if (buf.byteLength) c.enqueue(new Uint8Array(buf)); c.close(); } });
    hide(this, "_stream", st);
    return st;
  }
  _bytes() { this.bodyUsed = true; return this._stream ? streamBytes(this._stream) : Promise.resolve(this._buf); }
  text() { return this._bytes().then((b) => __textDecode(b)); }
  json() { return this.text().then((t) => JSON.parse(t)); }
  arrayBuffer() { return this._bytes(); }
  blob() { return this._bytes().then((b) => new Blob([b], { type: this.headers.get("content-type") || "" })); }
  formData() { return this.text().then((t) => { const f = new FormData(); for (const [k, v] of new URLSearchParams(t)) f.append(k, v); return f; }); }
  clone() { let b = this._buf ? this._buf.slice(0) : null; if (this._stream) { const [x, y] = this._stream.tee(); this._stream = x; b = y; } const r = new Response(b, { status: this.status, statusText: this.statusText, headers: new Headers(this.headers), url: this.url }); return r; }
  static json(d, init) { return new Response(JSON.stringify(d), Object.assign({ headers: { "content-type": "application/json" } }, init)); }
  static error() { const r = new Response(null, { status: 0 }); r.type = "error"; return r; }
  static redirect(u, s = 302) { return new Response(null, { status: s, headers: { location: String(u) } }); }
}
hide(g, "Headers", Headers);
hide(g, "Request", Request);
hide(g, "Response", Response);
class AbortSignal extends EventTarget {
  constructor() { super(); this.aborted = false; this.reason = undefined; this.onabort = null; }
  throwIfAborted() { if (this.aborted) throw this.reason; }
  static abort(r) { const c = new AbortController(); c.abort(r); return c.signal; }
  static timeout(ms) { const c = new AbortController(); addTimer(() => c.abort(new DOMException("The operation timed out.", "TimeoutError")), ms, [], false); return c.signal; }
  static any(list) { const c = new AbortController(); for (const s of list) { if (s.aborted) { c.abort(s.reason); break; } s.addEventListener("abort", () => c.abort(s.reason)); } return c.signal; }
}
class AbortController {
  constructor() { this.signal = new AbortSignal(); }
  abort(reason) {
    const s = this.signal;
    if (s.aborted) return;
    s.aborted = true;
    s.reason = reason === undefined ? new DOMException("signal is aborted without reason", "AbortError") : reason;
    dispatch(s, new Event("abort"));
  }
}
hide(g, "AbortSignal", AbortSignal);
hide(g, "AbortController", AbortController);

const reqs = new Map();
function dataURL(u) {
  const m = /^data:([^,]*?)(;base64)?,([\s\S]*)$/i.exec(u);
  if (!m) return null;
  let bytes;
  if (m[2]) {
    bytes = __b64dec(m[3], true);
    if (bytes === null) return null;
  } else {
    const body = decodeURIComponent(m[3]);
    bytes = new Uint8Array(body.length);
    for (let i = 0; i < body.length; i++) bytes[i] = body.charCodeAt(i) & 255;
  }
  return new Response(bytes.buffer, { status: 200, headers: { "content-type": m[1] || "text/plain" }, url: u });
}
hide(g, "fetch", function (input, init) {
  let req;
  try { req = new Request(input, init || {}); } catch (e) { return Promise.reject(e); }
  if (req.url.startsWith("data:")) { const r = dataURL(req.url); return r ? Promise.resolve(r) : Promise.reject(new TypeError("Failed to fetch")); }
  if (req.url.startsWith("blob:")) { const b = blobStore.get(req.url); return b ? Promise.resolve(new Response(b._bytes.slice().buffer, { status: 200, headers: { "content-type": b.type }, url: req.url })) : Promise.reject(new TypeError("Failed to fetch")); }
  if (req.signal && req.signal.aborted) return Promise.reject(req.signal.reason);
  const id = __net(req.method, req.url, [...req.headers], bodyBytes(req._body));
  return new Promise((res, rej) => {
    reqs.set(id, { kind: "fetch", res, rej, url: req.url });
    if (req.signal) req.signal.addEventListener("abort", () => { if (reqs.delete(id)) rej(req.signal.reason); });
  });
});
hide(g, "__netDone", function (id, status, statusText, url, headers, body, err) {
  const r = reqs.get(id);
  if (!r) return;
  reqs.delete(id);
  if (r.kind === "fetch") {
    if (err !== null) r.rej(new TypeError("Failed to fetch"));
    else r.res(new Response(body, { status, statusText, headers, url: url || r.url }));
  } else r.xhr._done(status, statusText, url, headers, body, err);
});

class XMLHttpRequestEventTarget extends EventTarget {}
class XMLHttpRequest extends XMLHttpRequestEventTarget {
  constructor() {
    super();
    this.readyState = 0; this.status = 0; this.statusText = ""; this.responseType = ""; this.responseURL = "";
    this.timeout = 0; this.withCredentials = false;
    this.upload = new XMLHttpRequestEventTarget();
    for (const k of ["onreadystatechange", "onload", "onerror", "onabort", "onloadend", "onloadstart", "onprogress", "ontimeout"]) this[k] = null;
    hide(this, "_hdr", []); hide(this, "_rh", []); hide(this, "_buf", null); hide(this, "_id", 0);
  }
  open(method, url, async) { this._method = String(method).toUpperCase(); this._url = __resolve(String(url)); this.readyState = 1; this._rh = []; this._buf = null; this.status = 0; this._fire("readystatechange"); }
  setRequestHeader(k, v) { this._hdr.push([String(k), String(v)]); }
  send(body) {
    if (this.readyState !== 1) throw new DOMException("The object's state must be OPENED.", "InvalidStateError");
    const b = bodyBytes(body);
    if (body !== undefined && body !== null && !this._hdr.some((h) => h[0].toLowerCase() === "content-type")) { const ct = contentTypeFor(body); if (ct) this._hdr.push(["Content-Type", ct]); }
    this._fire("loadstart", true);
    if (this._url.startsWith("data:")) { const r = dataURL(this._url); addTimer(() => this._done(200, "OK", this._url, [...r.headers], r._buf, null), 0, [], false); return; }
    this._id = __net(this._method, this._url, this._hdr, b);
    reqs.set(this._id, { kind: "xhr", xhr: this });
    if (this.timeout > 0) addTimer(() => { if (reqs.delete(this._id)) { this.readyState = 4; this._fire("readystatechange"); this._fire("timeout", true); this._fire("loadend", true); } }, this.timeout, [], false);
  }
  abort() { if (reqs.delete(this._id)) { this.readyState = 4; this.status = 0; this._fire("readystatechange"); this._fire("abort", true); this._fire("loadend", true); } this.readyState = 0; }
  getResponseHeader(k) { k = String(k).toLowerCase(); const vs = this._rh.filter((p) => p[0].toLowerCase() === k).map((p) => p[1]); return vs.length ? vs.join(", ") : null; }
  getAllResponseHeaders() { return this._rh.map((p) => p[0].toLowerCase() + ": " + p[1] + "\r\n").join(""); }
  overrideMimeType() {}
  get responseText() { if (this.responseType !== "" && this.responseType !== "text") throw new DOMException("responseText is only available if responseType is '' or 'text'.", "InvalidStateError"); return this._buf ? __textDecode(this._buf) : ""; }
  get response() {
    if (!this._buf || this.readyState !== 4) return this.responseType === "" || this.responseType === "text" ? "" : null;
    switch (this.responseType) {
      case "json": try { return JSON.parse(__textDecode(this._buf)); } catch (e) { return null; }
      case "arraybuffer": return this._buf;
      case "blob": return new Blob([this._buf], { type: this.getResponseHeader("content-type") || "" });
      case "document": return new DOMParser().parseFromString(__textDecode(this._buf), "text/html");
      default: return __textDecode(this._buf);
    }
  }
  get responseXML() { return null; }
  _fire(type, progress) { dispatch(this, progress ? new ProgressEvent(type) : new Event(type)); }
  _done(status, statusText, url, headers, body, err) {
    this._rh = headers || []; this._buf = body; this.responseURL = url || this._url;
    if (err !== null) { this.status = 0; this.readyState = 4; this._fire("readystatechange"); this._fire("error", true); this._fire("loadend", true); return; }
    this.status = status; this.statusText = statusText || "";
    this.readyState = 2; this._fire("readystatechange");
    this.readyState = 3; this._fire("readystatechange"); this._fire("progress", true);
    this.readyState = 4; this._fire("readystatechange");
    this._fire("load", true); this._fire("loadend", true);
  }
}
Object.assign(XMLHttpRequest, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 });
hide(g, "XMLHttpRequest", XMLHttpRequest);
hide(g, "XMLHttpRequestEventTarget", XMLHttpRequestEventTarget);
class WebSocket extends EventTarget {
  constructor(url) { super(); this.url = String(url); this.readyState = 0; this.protocol = ""; this.bufferedAmount = 0; this.binaryType = "blob"; this.onopen = this.onclose = this.onerror = this.onmessage = null;
    addTimer(() => { this.readyState = 3; dispatch(this, new Event("error")); dispatch(this, new CloseEvent("close", { code: 1006, reason: "WebSockets are not supported" })); }, 0, [], false); }
  send() { throw new DOMException("WebSocket is not open", "InvalidStateError"); }
  close() { this.readyState = 3; }
}
Object.assign(WebSocket, { CONNECTING: 0, OPEN: 1, CLOSING: 2, CLOSED: 3 });
hide(g, "WebSocket", WebSocket);
class EventSource extends EventTarget { constructor(url) { super(); this.url = url; this.readyState = 2; addTimer(() => dispatch(this, new Event("error")), 0, [], false); } close() {} }
hide(g, "EventSource", EventSource);

// ------------------------------------------------------------------ observers
const mos = [];
let moScheduled = false;
// the registrations, the matching and the records live in Rust (web-speed-3 J1.2: `__moObserve`
// / `__moTake`); a DOM change only reaches this side as one delivery microtask per batch
class MutationObserver {
  constructor(cb) { if (typeof cb !== "function") throw new TypeError("Failed to construct 'MutationObserver': parameter 1 is not of type 'Function'."); hide(this, "_cb", cb); hide(this, "_id", __moNew()); }
  observe(target, opts = {}) {
    if (opts.attributeOldValue || opts.attributeFilter) opts = Object.assign({ attributes: true }, opts);
    if (opts.characterDataOldValue) opts = Object.assign({ characterData: true }, opts);
    __moObserve(this._id, target, (opts.childList ? 1 : 0) | (opts.attributes ? 2 : 0) | (opts.characterData ? 4 : 0) | (opts.subtree ? 8 : 0), opts.attributeFilter ? Array.from(opts.attributeFilter, String) : null);
    if (!mos.includes(this)) mos.push(this);
  }
  disconnect() { const i = mos.indexOf(this); if (i >= 0) mos.splice(i, 1); __moDisconnect(this._id); }
  takeRecords() { return __moTake(this._id); }
}
function deliverMO() {
  moScheduled = false;
  __moDone();
  for (const mo of mos.slice()) { const r = mo.takeRecords(); if (r.length) { try { mo._cb(r, mo); } catch (e) { report(e); } } }
}
hide(g, "__moQueue", function () { if (!moScheduled) { moScheduled = true; queueMicrotask(deliverMO); } });
hide(g, "MutationObserver", MutationObserver);
hide(g, "WebKitMutationObserver", MutationObserver);

const ios = [];
// one pending check at a time: every observe()/scroll used to queue its own full pass
// (YouTube: ~40 passes over all observed elements per tick = ~1 s)
let ioPending = false;
// elements without a layout box yet (just inserted / display:none) are not intersecting;
// they are re-checked with a growing delay until they get one (no layout-done hook)
let ioRetry = 0;
let ioDue = 0;
function scheduleIO(delay) {
  const due = performance.now() + delay;
  if (ioPending && due >= ioDue) return;
  ioPending = true; ioDue = due;
  addTimer(runIO, delay, [], false);
}
function runIO() {
  if (!ioPending || performance.now() + 1 < ioDue) return; // superseded by a sooner pass
  ioPending = false;
  const noBox = checkIntersections();
  if (noBox) { ioRetry = ioRetry ? Math.min(ioRetry * 2, 4000) : 200; scheduleIO(ioRetry); } else ioRetry = 0;
}
// rootMargin like CSS margin: 1-4 lengths (top right bottom left), px or % of the root
function ioMargins(s) {
  const v = String(s == null || s === "" ? "0px" : s).trim().split(/\s+/).slice(0, 4);
  const t = v[0], r = v[1] ?? t, b = v[2] ?? t, l = v[3] ?? r;
  return [t, r, b, l];
}
function ioLen(x, base) { return x.endsWith("%") ? parseFloat(x) * base / 100 || 0 : parseFloat(x) || 0; }
function checkIntersections() {
  const vh = innerHeight, vw = innerWidth;
  let noBox = 0;
  for (const io of ios) {
    // the root: an element of the page, else the viewport; grown by rootMargin (Facebook
    // loads the next posts while the end of its list is still 2000+ px below the screen)
    let R;
    if (io.root && io.root.nodeType === 1) { const b = io.root.getBoundingClientRect(); R = [b.left, b.top, b.right, b.bottom]; } else R = [0, 0, vw, vh];
    const m = io._m, rw = R[2] - R[0], rh = R[3] - R[1];
    R = [R[0] - ioLen(m[3], rw), R[1] - ioLen(m[0], rh), R[2] + ioLen(m[1], rw), R[3] + ioLen(m[2], rh)];
    // the elements in Rust (web-speed-3 J1.1): their rectangles, the intersection, the state
    // per element; back come only the elements whose isIntersecting / crossed threshold
    // changed (the first check of a target always gives one)
    const res = __ioPass(io._id, io._els, R[0], R[1], R[2], R[3], io.thresholds);
    noBox += res[0];
    if (res.length < 2) continue;
    const entries = [];
    for (let i = 1; i < res.length; i++) {
      const [el, inter, ratio, r, x0, y0, x1, y1] = res[i];
      entries.push(new IntersectionObserverEntry({ target: el, isIntersecting: inter, intersectionRatio: ratio, boundingClientRect: r, intersectionRect: inter ? new DOMRect(x0, y0, x1 - x0, y1 - y0) : new DOMRect(), rootBounds: new DOMRect(R[0], R[1], R[2] - R[0], R[3] - R[1]), time: performance.now() }));
    }
    try { io._cb(entries, io); } catch (e) { report(e); }
  }
  return noBox;
}
// sites feature-test IntersectionObserverEntry.prototype.intersectionRatio: without it BBC
// installs the w3c polyfill over ours (MutationObserver + getBoundingClientRect every 100 ms)
class IntersectionObserverEntry { constructor(o) { Object.assign(this, o); } }
IntersectionObserverEntry.prototype.intersectionRatio = 0;
IntersectionObserverEntry.prototype.isIntersecting = false;
hide(g, "IntersectionObserverEntry", IntersectionObserverEntry);
class IntersectionObserver {
  constructor(cb, opts = {}) {
    hide(this, "_cb", cb); hide(this, "_els", []); hide(this, "_id", __ioNew()); hide(this, "_set", new Set());
    this.root = opts.root || null;
    this.rootMargin = opts.rootMargin || "0px";
    const th = [].concat(opts.threshold == null ? 0 : opts.threshold).map(Number).filter((x) => x >= 0 && x <= 1).sort((a, b) => a - b);
    this.thresholds = th.length ? th : [0];
    hide(this, "_m", ioMargins(this.rootMargin));
  }
  observe(el) { if (!this._set.has(el)) { this._set.add(el); this._els.push(el); } if (!ios.includes(this)) ios.push(this); ioRetry = 0; scheduleIO(0); }
  unobserve(el) { if (!this._set.has(el)) return; this._set.delete(el); this._els = this._els.filter((x) => x !== el); __ioForget(this._id, el); }
  // a target observed again after disconnect() gets its first entry again
  disconnect() { const i = ios.indexOf(this); if (i >= 0) ios.splice(i, 1); this._els = []; this._set.clear(); __ioForget(this._id); }
  takeRecords() { return []; }
}
hide(g, "IntersectionObserver", IntersectionObserver);
g.addEventListener("scroll", () => { if (ios.length) scheduleIO(50); });
g.addEventListener("load", () => { if (ios.length) scheduleIO(100); });
const ros = [];
class ResizeObserver {
  constructor(cb) { hide(this, "_cb", cb); hide(this, "_els", []); hide(this, "_last", new Map()); }
  observe(el) {
    this._els.push(el);
    this._last.delete(el);
    if (!ros.includes(this)) ros.push(this);
    addTimer(() => this._fire([el]), 0, [], false);
  }
  _fire(els) {
    // only elements whose size changed since the last delivery (like browsers): a callback
    // that dispatches "resize" must not loop (Apple: onTextZoomResize -> stack overflow)
    const entries = els.filter((e) => {
      if (!this._els.includes(e)) return false;
      const r = e.getBoundingClientRect(), k = r.width + "x" + r.height;
      if (this._last.get(e) === k) return false;
      this._last.set(e, k);
      return true;
    }).map((el) => { const r = el.getBoundingClientRect(); const cr = new DOMRect(0, 0, r.width, r.height); return { target: el, contentRect: cr, borderBoxSize: [{ inlineSize: r.width, blockSize: r.height }], contentBoxSize: [{ inlineSize: r.width, blockSize: r.height }], devicePixelContentBoxSize: [{ inlineSize: r.width, blockSize: r.height }] }; });
    if (entries.length) { try { this._cb(entries, this); } catch (e) { report(e); } }
  }
  unobserve(el) { this._els = this._els.filter((x) => x !== el); }
  disconnect() { this._els = []; const i = ros.indexOf(this); if (i >= 0) ros.splice(i, 1); }
}
hide(g, "ResizeObserver", ResizeObserver);
let roPending = false;
function scheduleRO() {
  // after the handlers that run now, once, not inside them
  if (roPending) return;
  roPending = true;
  addTimer(() => { roPending = false; for (const r of ros.slice()) r._fire(r._els.slice()); }, 0, [], false);
}
g.addEventListener("resize", scheduleRO);
// the host laid the page out again: observed elements may have moved or changed size
// (a dialog closed, posts arrived). Without this an infinite list whose end marker is
// already in view never hears that it still is (Facebook's timeline stopped after one post).
hide(g, "__layoutChanged", function () {
  if (ios.length) scheduleIO(0);
  if (ros.length) scheduleRO();
});

// ------------------------------------------------------------------ custom elements
const ceByName = new Map(), ceByClass = new Map(), ceWaiting = new Map();
const upgraded = new WeakSet();
const customElements = {
  define(name, cls, opts) {
    name = String(name);
    if (!/^[a-z][a-z0-9._-]*-[a-z0-9._-]*$/.test(name)) throw new DOMException("Failed to execute 'define' on 'CustomElementRegistry': \"" + name + "\" is not a valid custom element name", "SyntaxError");
    if (ceByName.has(name)) throw new DOMException("the name \"" + name + "\" has already been used with this registry", "NotSupportedError");
    ceByName.set(name, cls);
    ceByClass.set(cls, name);
    for (const el of document.querySelectorAll(name)) upgrade(el);
    const w = ceWaiting.get(name);
    if (w) { ceWaiting.delete(name); for (const r of w) r(cls); }
  },
  get(name) { return ceByName.get(String(name)); },
  getName(cls) { return ceByClass.get(cls) || null; },
  whenDefined(name) { name = String(name); if (ceByName.has(name)) return Promise.resolve(ceByName.get(name)); return new Promise((r) => { const l = ceWaiting.get(name) || []; l.push(r); ceWaiting.set(name, l); }); },
  upgrade(root) { for (const el of root.querySelectorAll("*")) if (el.localName.includes("-")) upgrade(el); },
};
hide(g, "customElements", customElements);
class CustomElementRegistry {}
hide(g, "CustomElementRegistry", CustomElementRegistry);
function upgrade(el) {
  const cls = ceByName.get(el.localName);
  if (!cls || upgraded.has(el)) return;
  upgraded.add(el);
  __setUpgrading(el);
  try { Reflect.construct(cls, [], cls); } catch (e) { report(e); }
  __setUpgrading(null);
  const obs = cls.observedAttributes;
  if (obs && typeof el.attributeChangedCallback === "function") for (const a of obs) if (el.hasAttribute(a)) { try { el.attributeChangedCallback(a, null, el.getAttribute(a)); } catch (e) { report(e); } }
  if (el.isConnected && typeof el.connectedCallback === "function") { try { el.connectedCallback(); } catch (e) { report(e); } }
}
hide(g, "__upgrade", (el) => { if (ceByName.has(el.localName)) { upgraded.add(el); Object.setPrototypeOf(el, ceByName.get(el.localName).prototype); __setUpgrading(el); try { Reflect.construct(ceByName.get(el.localName), [], ceByName.get(el.localName)); } catch (e) { report(e); } __setUpgrading(null); } });
hide(g, "__tagForClass", (cls) => { let c = cls; while (c) { const n = ceByClass.get(c); if (n) return n; c = Object.getPrototypeOf(c); } return undefined; });
hide(g, "__connected", (el) => {
  if (!upgraded.has(el)) { upgrade(el); return; }
  if (typeof el.connectedCallback === "function") { try { el.connectedCallback(); } catch (e) { report(e); } }
});
hide(g, "__disconnected", (el) => { if (upgraded.has(el) && typeof el.disconnectedCallback === "function") { try { el.disconnectedCallback(); } catch (e) { report(e); } } });
hide(g, "__attrChanged", (el, name, old) => {
  if (!upgraded.has(el)) return;
  const cls = ceByName.get(el.localName);
  const obs = cls && cls.observedAttributes;
  if (obs && obs.includes(name) && typeof el.attributeChangedCallback === "function") { try { el.attributeChangedCallback(name, old === undefined ? null : old, el.getAttribute(name)); } catch (e) { report(e); } }
});

// ------------------------------------------------------------------ DOM helpers
class DOMRectReadOnly {
  constructor(x = 0, y = 0, width = 0, height = 0) { this.x = x; this.y = y; this.width = width; this.height = height; this.top = y; this.left = x; this.right = x + width; this.bottom = y + height; }
  toJSON() { return { x: this.x, y: this.y, width: this.width, height: this.height, top: this.top, left: this.left, right: this.right, bottom: this.bottom }; }
  static fromRect(r = {}) { return new this(r.x, r.y, r.width, r.height); }
}
class DOMRect extends DOMRectReadOnly {}
hide(g, "DOMRectReadOnly", DOMRectReadOnly);
hide(g, "DOMRect", DOMRect);
class DOMPoint { constructor(x = 0, y = 0, z = 0, w = 1) { Object.assign(this, { x, y, z, w }); } }
hide(g, "DOMPoint", DOMPoint);
class DOMMatrix { constructor() { Object.assign(this, { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0, m41: 0, m42: 0, is2D: true, isIdentity: true }); } translate() { return this; } scale() { return this; } multiply() { return this; } inverse() { return this; } }
hide(g, "DOMMatrix", DOMMatrix);
hide(g, "WebKitCSSMatrix", DOMMatrix);
hide(g, "Image", function Image(w, h) { const i = document.createElement("img"); if (w !== undefined) i.width = w; if (h !== undefined) i.height = h; return i; });
hide(g, "Audio", function Audio(src) { const a = document.createElement("audio"); if (src) a.src = src; return a; });
hide(g, "Option", function Option(text, value, defSel, sel) { const o = document.createElement("option"); if (text !== undefined) o.textContent = text; if (value !== undefined) o.value = value; if (defSel) o.defaultSelected = true; if (sel) o.selected = true; return o; });
function lightDoc(html) {
  const head = html.firstElementChild, body = html.lastElementChild;
  const d = {
    documentElement: html, head, body, nodeType: 9, nodeName: "#document", readyState: "complete",
    get title() { const t = html.querySelector("title"); return t ? t.textContent : ""; },
    querySelector: (q) => html.querySelector(q), querySelectorAll: (q) => html.querySelectorAll(q),
    getElementById: (id) => html.querySelector("#" + CSS.escape(id)), getElementsByTagName: (t) => html.getElementsByTagName(t),
    getElementsByClassName: (c) => html.getElementsByClassName(c),
    createElement: (t) => document.createElement(t), createElementNS: (n, t) => document.createElementNS(n, t),
    createTextNode: (t) => document.createTextNode(t), createComment: (t) => document.createComment(t),
    createDocumentFragment: () => document.createDocumentFragment(), importNode: (n, deep) => n.cloneNode(deep),
    adoptNode: (n) => n, get childNodes() { return [html]; }, get firstChild() { return html; },
    addEventListener() {}, removeEventListener() {}, get defaultView() { return null; },
  };
  d.implementation = document.implementation;
  d.ownerDocument = null;
  return d;
}
class DOMParser {
  parseFromString(s, type) { return lightDoc(__parseHTML(String(s))); }
}
Object.defineProperty(document, "implementation", { configurable: true, value: {
  createHTMLDocument(title) {
    const d = lightDoc(__parseHTML(title !== undefined ? "<title>" + String(title).replace(/</g, "&lt;") + "</title>" : ""));
    return d;
  },
  createDocument() { return lightDoc(__parseHTML("")); },
  createDocumentType(n, p, s) { return { nodeType: 10, name: n, publicId: p, systemId: s }; },
  hasFeature() { return true; },
} });
hide(g, "DOMParser", DOMParser);
class XMLSerializer { serializeToString(n) { return n.outerHTML !== undefined ? n.outerHTML : n.textContent || ""; } }
hide(g, "XMLSerializer", XMLSerializer);
const CSS = {
  supports() { return true; },
  escape(s) { return String(s).replace(/([\0-\x1f\x7f]|^-?\d)|^-$|[^\0-\x1f\x7f-￿\w-]/g, (c, a) => (a ? "\\" + a.charCodeAt(0).toString(16) + " " : "\\" + c)); },
  registerProperty() {},
};
hide(g, "CSS", CSS);
class CSSStyleSheet { constructor() { this.cssRules = []; } insertRule() { return 0; } deleteRule() {} replace() { return Promise.resolve(this); } replaceSync() {} }
hide(g, "CSSStyleSheet", CSSStyleSheet);
class StyleSheetList {}
hide(g, "StyleSheetList", StyleSheetList);
// CSSOM for <style>: insertRule/deleteRule rewrite the element's text, which the
// browser re-reads (CSS-in-JS libraries like emotion / styled-components use this)
const sheets = new WeakMap();
class StyleSheetObj {
  constructor(el) { this.ownerNode = el; this._base = el.tagName === "STYLE" ? el.textContent : ""; this._rules = []; this.disabled = false; this.type = "text/css"; }
  get href() { return this.ownerNode.tagName === "LINK" ? this.ownerNode.href : null; }
  get media() { return { mediaText: this.ownerNode.getAttribute("media") || "" }; }
  get cssRules() { return this._rules.map((t) => ({ cssText: t, type: t.charAt(0) === "@" ? 4 : 1, selectorText: t.slice(0, t.indexOf("{")).trim() })); }
  get rules() { return this.cssRules; }
  _sync() { if (this.ownerNode.tagName === "STYLE") { __setSheetText(this.ownerNode, this._base + "\n" + this._rules.join("\n")); } }
  insertRule(rule, index) {
    rule = String(rule);
    if (index === undefined) index = 0;
    if (index < 0 || index > this._rules.length) throw new DOMException("Index out of range", "IndexSizeError");
    this._rules.splice(index, 0, rule); this._sync(); return index;
  }
  deleteRule(i) { this._rules.splice(i, 1); this._sync(); }
  addRule(sel, body, i) { return this.insertRule(sel + "{" + body + "}", i === undefined ? this._rules.length : i); }
  removeRule(i) { this.deleteRule(i); }
  replaceSync(t) { this._base = String(t); this._rules = []; this._sync(); }
  replace(t) { this.replaceSync(t); return Promise.resolve(this); }
}
function sheetOf(el) { let sh = sheets.get(el); if (!sh) { sh = new StyleSheetObj(el); sheets.set(el, sh); } return sh; }
// Live childNodes / children: the native getters return snapshots, but pages loop on the
// list itself (bing's sj_appHTML: `while (f.length) frag.appendChild(f[0])` - with a snapshot
// the length never reaches 0 and the same node is appended until memory runs out).
// Attr nodes (getAttributeNode & co). Live view over the element's attribute.
function attrNode(el, name) {
  const n = String(name).toLowerCase();
  return {
    nodeType: 2, name: n, localName: n, nodeName: n, namespaceURI: null, prefix: null, specified: true, ownerElement: el,
    get value() { const v = el.getAttribute(n); return v === null ? "" : v; },
    set value(v) { el.setAttribute(n, v); },
    get nodeValue() { return this.value; }, set nodeValue(v) { this.value = v; },
    get textContent() { return this.value; }, set textContent(v) { this.value = v; },
  };
}
Element.prototype.getAttributeNode = function (name) { return this.hasAttribute(name) ? attrNode(this, name) : null; };
Element.prototype.getAttributeNodeNS = function (ns, name) { return this.getAttributeNode(name); };
Element.prototype.setAttributeNode = function (a) { const old = this.getAttributeNode(a.name); this.setAttribute(a.name, a.value); return old; };
Element.prototype.setAttributeNodeNS = Element.prototype.setAttributeNode;
Element.prototype.removeAttributeNode = function (a) { this.removeAttribute(a.name); return a; };
if (!Document.prototype.createAttribute) Document.prototype.createAttribute = function (name) {
  let v = ""; const n = String(name).toLowerCase();
  return { nodeType: 2, name: n, localName: n, nodeName: n, namespaceURI: null, prefix: null, specified: true, ownerElement: null, get value() { return v; }, set value(x) { v = String(x); }, get nodeValue() { return v; }, set nodeValue(x) { v = String(x); } };
};

function liveList(node, snap) {
  const target = [];
  Object.setPrototypeOf(target, NodeList.prototype);
  return new Proxy(target, {
    get(t, k) {
      const a = snap.call(node);
      if (k === "length") return a.length;
      if (typeof k === "string" && k.length > 0 && k.charCodeAt(0) >= 48 && k.charCodeAt(0) <= 57) return a[k];
      const v = a[k];
      return typeof v === "function" ? v.bind(a) : v;
    },
    has(t, k) { return k in snap.call(node); },
    ownKeys() { return Reflect.ownKeys(snap.call(node)); },
  });
}
for (const [P, name] of [[Node.prototype, "childNodes"], [Element.prototype, "children"], [Document.prototype, "children"], [DocumentFragment.prototype, "children"]]) {
  const d = Object.getOwnPropertyDescriptor(P, name);
  if (d && d.get) { const snap = d.get; Object.defineProperty(P, name, { get() { return liveList(this, snap); }, configurable: true, enumerable: true }); }
}
Object.defineProperty(HTMLStyleElement.prototype, "sheet", { get() { return this.isConnected ? sheetOf(this) : null; }, configurable: true });
Object.defineProperty(HTMLLinkElement.prototype, "sheet", { get() { return this.isConnected && /stylesheet/i.test(this.rel) ? sheetOf(this) : null; }, configurable: true });
Object.defineProperty(Document.prototype, "styleSheets", { get() { const l = [...document.querySelectorAll("style, link[rel~=stylesheet]")].map(sheetOf); l.item = (i) => l[i] || null; return l; }, configurable: true });
Object.defineProperty(Document.prototype, "adoptedStyleSheets", { get() { return []; }, set(v) {}, configurable: true });
Object.defineProperty(Document.prototype, "fonts", { value: { ready: Promise.resolve(), status: "loaded", check: () => true, load: () => Promise.resolve([]), add() {}, delete() {}, forEach() {}, addEventListener() {}, removeEventListener() {} }, configurable: true });
class FontFace { constructor(family, src) { this.family = family; this.status = "loaded"; } load() { return Promise.resolve(this); } }
hide(g, "FontFace", FontFace);
hide(Document.prototype, "createEvent", function (type) { const t = String(type).toLowerCase(); const C = t.includes("mouse") ? MouseEvent : t.includes("keyboard") ? KeyboardEvent : t.includes("custom") ? CustomEvent : t.includes("ui") ? UIEvent : Event; return new C(""); });
const selection = { rangeCount: 0, isCollapsed: true, type: "None", anchorNode: null, focusNode: null, removeAllRanges() {}, addRange() {}, getRangeAt() { return document.createRange(); }, collapse() {}, collapseToEnd() {}, selectAllChildren() {}, toString() { return ""; }, empty() {}, deleteFromDocument() {} };
hide(g, "getSelection", () => selection);
hide(Document.prototype, "getSelection", () => selection);
class Range {
  constructor() { this.collapsed = true; this.startContainer = document; this.endContainer = document; this.startOffset = 0; this.endOffset = 0; this.commonAncestorContainer = document; }
  setStart(n, o) { this.startContainer = n; this.startOffset = o; } setEnd(n, o) { this.endContainer = n; this.endOffset = o; }
  setStartBefore() {} setStartAfter() {} setEndBefore() {} setEndAfter() {} selectNode() {} selectNodeContents(n) { this.startContainer = this.endContainer = n; }
  collapse() {} cloneRange() { return new Range(); } detach() {} deleteContents() {} insertNode(n) { if (this.startContainer && this.startContainer.appendChild) this.startContainer.appendChild(n); }
  getBoundingClientRect() { return new DOMRect(); } getClientRects() { return []; } toString() { return ""; }
  createContextualFragment(html) { const f = document.createDocumentFragment(); const d = document.createElement("div"); d.innerHTML = html; while (d.firstChild) f.appendChild(d.firstChild); return f; }
  compareBoundaryPoints() { return 0; } cloneContents() { return document.createDocumentFragment(); } extractContents() { return document.createDocumentFragment(); }
}
hide(g, "Range", Range);
hide(Document.prototype, "createRange", () => new Range());
const NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_ATTRIBUTE: 2, SHOW_TEXT: 4, SHOW_COMMENT: 128, SHOW_DOCUMENT: 256, SHOW_DOCUMENT_FRAGMENT: 1024 };
hide(g, "NodeFilter", NodeFilter);
class TreeWalker {
  constructor(root, what = 0xffffffff, filter = null) { this.root = root; this.whatToShow = what; this.filter = filter; this.currentNode = root; }
  _ok(n) {
    const bit = 1 << (n.nodeType - 1);
    if (!(this.whatToShow & bit)) return 3;
    if (!this.filter) return 1;
    return typeof this.filter === "function" ? this.filter(n) : this.filter.acceptNode(n);
  }
  nextNode() {
    let n = this.currentNode;
    for (;;) {
      if (n.firstChild) n = n.firstChild;
      else { while (n && n !== this.root && !n.nextSibling) n = n.parentNode; if (!n || n === this.root) return null; n = n.nextSibling; }
      if (this._ok(n) === 1) { this.currentNode = n; return n; }
    }
  }
  previousNode() { return null; }
  parentNode() { let n = this.currentNode; while (n && n !== this.root) { n = n.parentNode; if (n && this._ok(n) === 1) { this.currentNode = n; return n; } } return null; }
  firstChild() { const c = this.currentNode.firstChild; if (c) { this.currentNode = c; } return c; }
  lastChild() { const c = this.currentNode.lastChild; if (c) { this.currentNode = c; } return c; }
  nextSibling() { const c = this.currentNode.nextSibling; if (c) { this.currentNode = c; } return c; }
  previousSibling() { const c = this.currentNode.previousSibling; if (c) { this.currentNode = c; } return c; }
}
hide(Document.prototype, "createTreeWalker", (root, what, filter) => new TreeWalker(root, what, filter));
hide(Document.prototype, "createNodeIterator", (root, what, filter) => { const w = new TreeWalker(root, what, filter); return { nextNode: () => w.nextNode(), previousNode: () => null, detach() {} }; });
hide(Element.prototype, "animate", function () {
  const a = { finished: Promise.resolve(), ready: Promise.resolve(), playState: "finished", currentTime: 0, onfinish: null, oncancel: null, effect: null, cancel() {}, finish() {}, play() {}, pause() {}, reverse() {}, commitStyles() {}, persist() {}, addEventListener() {}, removeEventListener() {} };
  a.finished.then(() => { if (typeof a.onfinish === "function") a.onfinish({}); });
  return a;
});
hide(Element.prototype, "getAnimations", () => []);
hide(Element.prototype, "computedStyleMap", function () { const cs = getComputedStyle(this); return { get: (p) => ({ value: cs.getPropertyValue(p), toString() { return this.value; } }) }; });
hide(HTMLElement.prototype, "attachInternals", function () { return { setFormValue() {}, setValidity() {}, checkValidity: () => true, reportValidity: () => true, states: new Set(), form: null, labels: [] }; });
class Notification { constructor() { throw new TypeError("Notifications are not supported"); } static get permission() { return "denied"; } static requestPermission() { return Promise.resolve("denied"); } }
hide(g, "Notification", Notification);
// ------------------------------------------------------------------ Web Workers (script/workers.rs)
// A worker runs in a realm of its own (its own VM, no document), made by this realm's Script
// at its next tick. The Worker object and the worker's global are the two ends of a port pair
// (`__onPortMessage` dispatches at them); messages wait in the page's Script until the
// worker's script ran.
class Worker extends EventTarget {
  constructor(url, opts) {
    super();
    if (arguments.length < 1) throw new TypeError("Failed to construct 'Worker': 1 argument required, but only 0 present.");
    const o = opts && typeof opts === "object" ? opts : {};
    const module = o.type === "module";
    const name = o.name !== undefined ? String(o.name) : "";
    let abs;
    try { abs = new URL(String(url), typeof document === "object" && document ? document.baseURI : location.href).href; }
    catch (e) { throw new DOMException("Failed to construct 'Worker': The URL '" + url + "' is invalid.", "SyntaxError"); }
    // its script when this realm has it (blob: / data:); else the browser loads it
    let code = null;
    if (abs.startsWith("blob:")) { const b = blobStore.get(abs); code = b ? __textDecode(b._bytes) : ""; }
    else if (abs.startsWith("data:")) { const r = dataURL(abs); code = r ? __textDecode(r._buf) : ""; }
    else if (new URL(abs).origin !== location.origin) throw new DOMException("Failed to construct 'Worker': Script at '" + abs + "' cannot be accessed from origin '" + location.origin + "'.", "SecurityError");
    // this realm's blob: addresses go with it (its importScripts / fetch can use them)
    const blobs = [];
    let total = 0;
    for (const [u, b] of blobStore) { total += b._bytes.length; if (total > 4194304) break; blobs.push([u, b._bytes, b.type]); }
    const r = __workerNew(abs, code, module, name, blobs);
    hide(this, "_w", r);
    this.onmessage = null; this.onerror = null; this.onmessageerror = null;
    hide(this, "_pid", r[1]); hide(this, "_peer", r[2]);
    portsById.set(r[1], this);
  }
  postMessage(data, transfer) {
    if (!this._peer) return;
    const t = prepTransfer(transfer);
    __portPost(this._peer, data, t[0], t[1]);
  }
  terminate() {
    if (!this._peer) return;
    __workerEnd(this._w[0]);
    this._peer = 0;
    portsById.delete(this._pid);
  }
}
hide(g, "Worker", Worker);
class SharedWorker extends EventTarget {
  constructor(url) {
    super();
    __diag(1, "FRAMEDIAG [" + location.host + "] new SharedWorker(" + String(url).split("?")[0].slice(0, 120) + "): not supported");
    throw new Error("Shared workers are not supported yet");
  }
}
hide(g, "SharedWorker", SharedWorker);
// an error in a worker, or its script did not load: `error` at its Worker object
hide(g, "__onWorkerError", (pid, msg) => {
  const w = portsById.get(pid);
  if (w) dispatch(w, new ErrorEvent("error", { message: String(msg), cancelable: true }));
});
// This realm is a worker: its global becomes a DedicatedWorkerGlobalScope (no document, no
// window); `selfPid` = the port of this global, `ownerPid` = the Worker object's.
hide(g, "__workerScope", (selfPid, ownerPid, name, blobs) => {
  const none = { get() { return undefined; }, set() {}, configurable: true };
  for (const k of ["document", "window", "frames", "parent", "top", "opener", "frameElement", "localStorage", "sessionStorage", "customElements", "visualViewport", "history", "alert", "confirm", "prompt", "print", "open", "scrollTo", "scroll", "scrollBy", "getComputedStyle", "matchMedia", "innerWidth", "innerHeight", "outerWidth", "outerHeight", "scrollX", "scrollY", "pageXOffset", "pageYOffset", "screenX", "screenY", "screenLeft", "screenTop", "devicePixelRatio", "Window", "Image", "Audio", "Option"]) {
    try { Object.defineProperty(g, k, none); } catch (e) {}
  }
  function WorkerGlobalScope() { throw new TypeError("Illegal constructor"); }
  function DedicatedWorkerGlobalScope() { throw new TypeError("Illegal constructor"); }
  Object.setPrototypeOf(WorkerGlobalScope.prototype, EventTarget.prototype);
  Object.setPrototypeOf(DedicatedWorkerGlobalScope.prototype, WorkerGlobalScope.prototype);
  try { Object.setPrototypeOf(g, DedicatedWorkerGlobalScope.prototype); } catch (e) {}
  hide(g, "WorkerGlobalScope", WorkerGlobalScope);
  hide(g, "DedicatedWorkerGlobalScope", DedicatedWorkerGlobalScope);
  hide(g, "WorkerLocation", function WorkerLocation() { throw new TypeError("Illegal constructor"); });
  hide(g, "name", name);
  for (const [u, bytes, type] of blobs || []) blobStore.set(u, new Blob([bytes], { type }));
  portsById.set(selfPid, g);
  hide(g, "postMessage", function (data, transfer) { const t = prepTransfer(transfer); __portPost(ownerPid, data, t[0], t[1]); });
  hide(g, "close", () => { __workerClose(); });
  hide(g, "importScripts", function () {
    for (const u of arguments) {
      let abs;
      try { abs = new URL(String(u), location.href).href; }
      catch (e) { throw new DOMException("Failed to execute 'importScripts' on 'WorkerGlobalScope': The URL '" + u + "' is invalid.", "SyntaxError"); }
      let code = null;
      if (abs.startsWith("blob:")) { const b = blobStore.get(abs); if (b) code = __textDecode(b._bytes); }
      else if (abs.startsWith("data:")) { const r = dataURL(abs); if (r) code = __textDecode(r._buf); }
      else code = __importSync(abs);
      if (code === null || code === undefined) throw new DOMException("Failed to execute 'importScripts' on 'WorkerGlobalScope': The script at '" + abs + "' failed to load.", "NetworkError");
      __runScript(code, abs);
    }
  });
});
hide(g, "visualViewport", { get width() { return innerWidth; }, get height() { return innerHeight; }, scale: 1, offsetLeft: 0, offsetTop: 0, pageLeft: 0, pageTop: 0, addEventListener() {}, removeEventListener() {} });
hide(g, "speechSynthesis", undefined);

// ------------------------------------------------------------------ Intl (minimal)
const Intl = {
  NumberFormat: class NumberFormat {
    constructor(loc, o = {}) { this.o = o; }
    format(n) {
      const o = this.o;
      if (o.style === "percent") return Math.round(n * 100) + "%";
      let s = o.maximumFractionDigits !== undefined ? Number(n).toFixed(Math.min(o.maximumFractionDigits, 20)).replace(/\.?0+$/, (m) => (o.minimumFractionDigits ? m : "")) : Number(n).toLocaleString();
      if (o.minimumFractionDigits && !s.includes(".")) s += "." + "0".repeat(o.minimumFractionDigits);
      if (o.style === "currency") return (o.currency === "EUR" ? "€" : o.currency === "GBP" ? "£" : "$") + s;
      return s;
    }
    formatToParts(n) { return [{ type: "integer", value: this.format(n) }]; }
    resolvedOptions() { return Object.assign({ locale: "en-US", numberingSystem: "latn" }, this.o); }
    static supportedLocalesOf(l) { return [].concat(l || []); }
  },
  DateTimeFormat: class DateTimeFormat {
    constructor(loc, o = {}) { this.o = o; }
    format(d) { d = d === undefined ? new Date() : new Date(d); return this.o.timeStyle || this.o.hour ? d.toLocaleString() : d.toLocaleDateString(); }
    formatToParts(d) { return [{ type: "literal", value: this.format(d) }]; }
    formatRange(a, b) { return this.format(a) + " – " + this.format(b); }
    resolvedOptions() { return Object.assign({ locale: "en-US", calendar: "gregory", numberingSystem: "latn", timeZone: "UTC" }, this.o); }
    static supportedLocalesOf(l) { return [].concat(l || []); }
  },
  PluralRules: class PluralRules { constructor(loc, o = {}) { this.o = o; } select(n) { if (this.o.type === "ordinal") { const m10 = n % 10, m100 = n % 100; return m10 === 1 && m100 !== 11 ? "one" : m10 === 2 && m100 !== 12 ? "two" : m10 === 3 && m100 !== 13 ? "few" : "other"; } return n === 1 ? "one" : "other"; } resolvedOptions() { return { locale: "en-US", pluralCategories: ["one", "other"] }; } static supportedLocalesOf(l) { return [].concat(l || []); } },
  Collator: class Collator { constructor(loc, o = {}) { this.o = o; } compare(a, b) { return String(a).localeCompare(String(b)); } resolvedOptions() { return { locale: "en-US" }; } static supportedLocalesOf(l) { return [].concat(l || []); } },
  RelativeTimeFormat: class RelativeTimeFormat { constructor(loc, o = {}) { this.o = o; } format(v, u) { u = String(u).replace(/s$/, ""); const a = Math.abs(v); const s = a + " " + u + (a === 1 ? "" : "s"); return v < 0 ? s + " ago" : "in " + s; } static supportedLocalesOf(l) { return [].concat(l || []); } },
  ListFormat: class ListFormat { constructor(loc, o = {}) { this.o = o; } format(l) { l = [...l]; if (l.length < 2) return l.join(""); return l.slice(0, -1).join(", ") + (this.o.type === "disjunction" ? " or " : " and ") + l[l.length - 1]; } },
  Segmenter: class Segmenter { segment(s) { return [...String(s)].map((c, i) => ({ segment: c, index: i, input: s })); } },
  DisplayNames: class DisplayNames { constructor(l, o) { this.o = o; } of(c) { return c; } },
  Locale: class Locale { constructor(t) { this.baseName = String(t); this.language = String(t).split("-")[0]; } toString() { return this.baseName; } },
  getCanonicalLocales(l) { return [].concat(l || []); },
  supportedValuesOf() { return []; },
};
// NumberFormat / DateTimeFormat / Collator may be called without `new` (Bing rewards widget does).
for (const n of ["NumberFormat", "DateTimeFormat", "Collator"]) {
  const C = Intl[n];
  const F = function (l, o) { return new C(l, o); };
  F.prototype = C.prototype;
  Object.defineProperty(C.prototype, "constructor", { value: F, writable: true, configurable: true });
  F.supportedLocalesOf = C.supportedLocalesOf;
  Object.defineProperty(F, "name", { value: n, configurable: true });
  Intl[n] = F;
}
hide(g, "Intl", Intl);
hide(Date.prototype, "toLocaleDateString", Date.prototype.toLocaleDateString);

// ------------------------------------------------------------------ misc globals
hide(g, "onerror", null);
hide(g, "onunhandledrejection", null);
hide(g, "origin", undefined);
Object.defineProperty(g, "origin", { get() { return location.origin; }, configurable: true });
hide(g, "trustedTypes", undefined);
hide(g, "chrome", { runtime: undefined, app: { isInstalled: false } });
hide(g, "external", {});
// CacheStorage: an always-empty store. `undefined` here made `"caches" in window` true but
// every call throw (YouTube's startup promise died on `caches.keys()`).
{
  const P = (v) => Promise.resolve(v);
  class Cache { match() { return P(undefined); } matchAll() { return P([]); } add() { return P(); } addAll() { return P(); } put() { return P(); } delete() { return P(false); } keys() { return P([]); } }
  class CacheStorage { open() { return P(new Cache()); } has() { return P(false); } delete() { return P(false); } keys() { return P([]); } match() { return P(undefined); } }
  hide(g, "Cache", Cache);
  hide(g, "CacheStorage", CacheStorage);
  hide(g, "caches", new CacheStorage());
}
hide(g, "indexedDB", undefined);
hide(g, "reportError", (e) => report(e));
// Canvas 2D: a no-op context (nothing is drawn yet) so canvas scripts run instead of failing on
// `getContext("2d") === null` (revslider sr7 particles, charts). The canvas stays transparent.
{
  const CTX = new WeakMap();
  class ImageData_ {
    constructor(a, b, c) {
      if (a && typeof a === "object") { this.data = a; this.width = b; this.height = c || (a.length / 4 / b); }
      else { this.width = a >>> 0; this.height = b >>> 0; this.data = new Uint8ClampedArray(this.width * this.height * 4); }
    }
  }
  if (typeof g.ImageData !== "function") hide(g, "ImageData", ImageData_);
  const grad = () => ({ addColorStop() {} });
  const fontPx = (f) => { const m = /(\d+(?:\.\d+)?)px/.exec(f || ""); return m ? +m[1] : 10; };
  class CanvasRenderingContext2D {
    constructor(canvas) {
      this.canvas = canvas; this.fillStyle = "#000000"; this.strokeStyle = "#000000"; this.lineWidth = 1;
      this.lineCap = "butt"; this.lineJoin = "miter"; this.miterLimit = 10; this.lineDashOffset = 0;
      this.font = "10px sans-serif"; this.textAlign = "start"; this.textBaseline = "alphabetic"; this.direction = "ltr";
      this.globalAlpha = 1; this.globalCompositeOperation = "source-over"; this.imageSmoothingEnabled = true;
      this.imageSmoothingQuality = "low"; this.shadowBlur = 0; this.shadowColor = "rgba(0, 0, 0, 0)";
      this.shadowOffsetX = 0; this.shadowOffsetY = 0; this.filter = "none"; this._dash = [];
    }
    measureText(t) {
      const px = fontPx(this.font), w = String(t).length * px * 0.55;
      return { width: w, actualBoundingBoxLeft: 0, actualBoundingBoxRight: w, actualBoundingBoxAscent: px * 0.8, actualBoundingBoxDescent: px * 0.2, fontBoundingBoxAscent: px * 0.8, fontBoundingBoxDescent: px * 0.2 };
    }
    getImageData(x, y, w, h) { return new ImageData_(Math.abs(w) || 1, Math.abs(h) || 1); }
    createImageData(w, h) { return typeof w === "object" ? new ImageData_(w.width, w.height) : new ImageData_(Math.abs(w) || 1, Math.abs(h) || 1); }
    createLinearGradient() { return grad(); }
    createRadialGradient() { return grad(); }
    createConicGradient() { return grad(); }
    createPattern() { return { setTransform() {} }; }
    getLineDash() { return this._dash.slice(); }
    setLineDash(d) { this._dash = Array.from(d || []); }
    getTransform() { return { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0, is2D: true, isIdentity: true }; }
    isPointInPath() { return false; }
    isPointInStroke() { return false; }
    getContextAttributes() { return { alpha: true, desynchronized: false, colorSpace: "srgb", willReadFrequently: false }; }
    isContextLost() { return false; }
  }
  for (const m of ["clearRect", "fillRect", "strokeRect", "beginPath", "closePath", "moveTo", "lineTo", "arc", "arcTo", "bezierCurveTo",
    "quadraticCurveTo", "rect", "roundRect", "ellipse", "fill", "stroke", "clip", "save", "restore", "reset", "translate", "rotate", "scale",
    "transform", "setTransform", "resetTransform", "drawImage", "fillText", "strokeText", "putImageData", "drawFocusIfNeeded"]) {
    hide(CanvasRenderingContext2D.prototype, m, function () {});
  }
  hide(g, "CanvasRenderingContext2D", CanvasRenderingContext2D);
  if (typeof g.Path2D !== "function") hide(g, "Path2D", class Path2D { addPath() {} closePath() {} moveTo() {} lineTo() {} bezierCurveTo() {} quadraticCurveTo() {} arc() {} arcTo() {} ellipse() {} rect() {} roundRect() {} });
  if (typeof HTMLCanvasElement === "function") {
    hide(HTMLCanvasElement.prototype, "getContext", function (type) {
      if (!/^2d$/i.test(String(type))) return null;
      let c = CTX.get(this);
      if (!c) { c = new CanvasRenderingContext2D(this); CTX.set(this, c); }
      return c;
    });
  }
}
defineOnProps(HTMLElement.prototype);
if (typeof SVGElement === "function") defineOnProps(SVGElement.prototype);
defineOnProps(Object.getPrototypeOf(document));
defineOnProps(g);
})();
