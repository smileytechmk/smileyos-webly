//! Promise + the job queue plumbing used by async functions.

use alloc::boxed::Box;
use alloc::vec::Vec;

use super::*;
use crate::vm::{sym, Job};

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let pp = vm.new_object_with_proto(Some(op));
    vm.intr.promise_proto = pp.0;
    let c = ctor(vm, "Promise", 1, promise_ctor, pp);
    vm.intr.promise_ctor = c.0;
    method(vm, pp, "then", 2, then);
    method(vm, pp, "catch", 1, catch);
    method(vm, pp, "finally", 1, finally);
    vm.obj_mut(pp).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("Promise"), CONFIGURABLE));
    method(vm, c, "resolve", 1, resolve_static);
    method(vm, c, "reject", 1, reject_static);
    method_data(vm, c, "all", 1, combinator, 0);
    method_data(vm, c, "allSettled", 1, combinator, 1);
    method_data(vm, c, "any", 1, combinator, 2);
    method(vm, c, "race", 1, race);
    method(vm, c, "withResolvers", 0, with_resolvers);
    let sg = vm.new_native("get [Symbol.species]", 0, super::iterator::return_this, 0, false);
    vm.obj_mut(c).props.insert(PropKey::Sym(sym::SPECIES), Prop::accessor(Some(sg), None, CONFIGURABLE));
}

const K_P: &str = "@p";
const K_STATE: &str = "@s";

impl Vm {
    pub fn new_promise(&mut self) -> ObjId {
        let p = ObjId(self.intr.promise_proto);
        self.new_promise_with_proto(p)
    }

    pub fn new_promise_with_proto(&mut self, proto: ObjId) -> ObjId {
        let d = PromiseData { state: PromiseState::Pending, value: Value::Undefined, reactions: Vec::new(), handled: false };
        self.alloc(Obj::new(ObjKind::Promise(Box::new(d)), Some(proto)))
    }

    pub fn promise_state(&self, p: ObjId) -> Option<(PromiseState, Value)> {
        match &self.obj(p).kind {
            ObjKind::Promise(d) => Some((d.state, d.value.clone())),
            _ => None,
        }
    }

    fn settle(&mut self, p: ObjId, v: Value, ok: bool) {
        let reactions = match &mut self.obj_mut(p).kind {
            ObjKind::Promise(d) => {
                if d.state != PromiseState::Pending {
                    return;
                }
                d.state = if ok { PromiseState::Fulfilled } else { PromiseState::Rejected };
                d.value = v.clone();
                core::mem::take(&mut d.reactions)
            }
            _ => return,
        };
        if !ok && reactions.is_empty() {
            let handled = matches!(&self.obj(p).kind, ObjKind::Promise(d) if d.handled);
            if !handled {
                self.unhandled.push(Value::Object(p));
            }
        }
        for r in reactions {
            self.enqueue(Job::Reaction { reaction: r, arg: v.clone(), ok });
        }
    }

    pub fn reject_promise(&mut self, p: ObjId, e: Value) {
        self.settle(p, e, false);
    }

    pub fn fulfill_promise(&mut self, p: ObjId, v: Value) {
        self.settle(p, v, true);
    }

    /// Promise resolve function semantics (thenables are adopted).
    pub fn resolve_promise(&mut self, p: ObjId, v: Value) -> JsResult<()> {
        if let Value::Object(o) = &v {
            if *o == p {
                let e = self.type_error("Chaining cycle detected for promise");
                self.reject_promise(p, e);
                return Ok(());
            }
            // fast path: native promise with the default then
            let native_then = if let ObjKind::Promise(_) = &self.obj(*o).kind {
                self.obj(*o).proto == Some(ObjId(self.intr.promise_proto)) && !self.obj(*o).props.contains(&PropKey::Atom(a::THEN))
            } else {
                false
            };
            if native_then {
                self.add_reaction(*o, Reaction { on_ok: Value::Undefined, on_err: Value::Undefined, target: Value::Object(p), resume: None });
                return Ok(());
            }
            let then = match self.get(*o, PropKey::Atom(a::THEN)) {
                Ok(t) => t,
                Err(e) => {
                    self.reject_promise(p, e);
                    return Ok(());
                }
            };
            if self.is_callable(&then) {
                self.enqueue(Job::Thenable { promise: p, thenable: v.clone(), then });
                return Ok(());
            }
        }
        self.fulfill_promise(p, v);
        Ok(())
    }

    pub fn add_reaction(&mut self, p: ObjId, r: Reaction) {
        let (state, value) = match &mut self.obj_mut(p).kind {
            ObjKind::Promise(d) => {
                d.handled = true;
                if d.state == PromiseState::Pending {
                    d.reactions.push(r);
                    return;
                }
                (d.state, d.value.clone())
            }
            _ => return,
        };
        if state == PromiseState::Rejected {
            // it was reported as unhandled; now handled
            self.unhandled.retain(|u| !matches!(u, Value::Object(x) if *x == p));
        }
        self.enqueue(Job::Reaction { reaction: r, arg: value, ok: state == PromiseState::Fulfilled });
    }

    /// PromiseResolve(%Promise%, v)
    pub fn promise_resolve_value(&mut self, v: Value) -> JsResult<ObjId> {
        if let Value::Object(o) = &v {
            if let ObjKind::Promise(_) = &self.obj(*o).kind {
                return Ok(*o);
            }
        }
        let p = self.new_promise();
        self.resolve_promise(p, v)?;
        Ok(p)
    }

    pub fn run_reaction(&mut self, r: Reaction, arg: Value, ok: bool) -> JsResult<()> {
        // inside `run_jobs_collecting` the handler's / resumed function's run is clean (the
        // job is pinned); what runs after it (a `then` getter) is not
        if let Some(holder) = r.resume {
            if let Some(frame) = self.take_holder_frame(holder) {
                self.next_run_clean = self.collect_jobs;
                let res = self.resume_frame(frame, arg, if ok { 0 } else { 1 }, false);
                self.next_run_clean = false;
                self.async_step(holder, res);
            }
            return Ok(());
        }
        let handler = if ok { &r.on_ok } else { &r.on_err };
        let target = r.target.as_object();
        if self.is_callable(handler) {
            let h = handler.clone();
            self.next_run_clean = self.collect_jobs;
            let res = self.call(&h, Value::Undefined, &[arg]);
            self.next_run_clean = false;
            match res {
                Ok(v) => {
                    if let Some(t) = target {
                        self.resolve_promise(t, v)?;
                    }
                }
                Err(e) => {
                    if let Some(t) = target {
                        self.reject_promise(t, e);
                    } else {
                        return Err(e);
                    }
                }
            }
        } else if let Some(t) = target {
            if ok {
                self.resolve_promise(t, arg)?;
            } else {
                self.reject_promise(t, arg);
            }
        }
        Ok(())
    }

    pub fn run_thenable_job(&mut self, p: ObjId, thenable: Value, then: Value) -> JsResult<()> {
        let (res, rej) = self.resolving_functions(p);
        self.next_run_clean = self.collect_jobs;
        let r = self.call(&then, thenable, &[Value::Object(res), Value::Object(rej)]);
        self.next_run_clean = false;
        if let Err(e) = r {
            self.reject_promise(p, e);
        }
        Ok(())
    }

    pub fn resolving_functions(&mut self, p: ObjId) -> (ObjId, ObjId) {
        let res = self.new_native("", 1, resolve_fn, 0, false);
        let rej = self.new_native("", 1, resolve_fn, 1, false);
        let k = self.key_str(K_P);
        self.obj_mut(res).props.insert(k, Prop::data(Value::Object(p), 0));
        self.obj_mut(rej).props.insert(k, Prop::data(Value::Object(p), 0));
        // shared "already resolved" flag lives on a record object
        let rec = self.new_object();
        let ks = self.key_str(K_STATE);
        self.obj_mut(res).props.insert(ks, Prop::data(Value::Object(rec), 0));
        self.obj_mut(rej).props.insert(ks, Prop::data(Value::Object(rec), 0));
        (res, rej)
    }

    /// then() with callbacks, returns the derived promise.
    pub fn promise_then(&mut self, p: ObjId, on_ok: Value, on_err: Value) -> ObjId {
        let d = self.new_promise();
        let on_ok = if self.is_callable(&on_ok) { on_ok } else { Value::Undefined };
        let on_err = if self.is_callable(&on_err) { on_err } else { Value::Undefined };
        self.add_reaction(p, Reaction { on_ok, on_err, target: Value::Object(d), resume: None });
        d
    }
}

fn resolve_fn(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = vm.key_str(K_P);
    let ks = vm.key_str(K_STATE);
    let Some(Prop { val: PropVal::Data(Value::Object(p)), .. }) = vm.obj(info.callee).props.get(&k).map(|p| p.cloned()) else { return Ok(Value::Undefined) };
    if let Some(Prop { val: PropVal::Data(Value::Object(rec)), .. }) = vm.obj(info.callee).props.get(&ks).map(|p| p.cloned()) {
        let done = vm.key_str("done");
        if vm.obj(rec).props.contains(&done) {
            return Ok(Value::Undefined);
        }
        vm.obj_mut(rec).props.insert(done, Prop::data(Value::Bool(true), DEFAULT_FLAGS));
    }
    let v = arg(args, 0);
    if info.data == 0 {
        vm.resolve_promise(p, v)?;
    } else {
        vm.reject_promise(p, v);
    }
    Ok(Value::Undefined)
}

fn promise_ctor(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    if info.new_target.is_undefined() {
        return vm.throw_type("Promise constructor cannot be invoked without 'new'");
    }
    let exec = arg(args, 0);
    if !vm.is_callable(&exec) {
        return vm.throw_type("Promise resolver is not a function");
    }
    let proto = vm.proto_from_ctor(&info.new_target, vm.intr.promise_proto)?;
    let p = vm.new_promise_with_proto(proto);
    let (res, rej) = vm.resolving_functions(p);
    // (the executor's run is collected like the code that made the promise: p pinned)
    if let Err(e) = vm.call_back(&exec, Value::Undefined, &[Value::Object(res), Value::Object(rej)], &[Value::Object(p)]) {
        let r = Value::Object(rej);
        vm.call(&r, Value::Undefined, &[e])?;
    }
    Ok(Value::Object(p))
}

fn this_promise(vm: &mut Vm, v: &Value) -> JsResult<ObjId> {
    if let Value::Object(o) = v {
        if let ObjKind::Promise(_) = vm.obj(*o).kind {
            return Ok(*o);
        }
    }
    vm.throw_type("Method Promise.prototype.then called on incompatible receiver")
}

fn then(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let p = this_promise(vm, &info.this)?;
    let d = vm.promise_then(p, arg(args, 0), arg(args, 1));
    Ok(Value::Object(d))
}

fn catch(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let then = vm.get_value_prop(&info.this, PropKey::Atom(a::THEN))?;
    vm.call(&then, info.this.clone(), &[Value::Undefined, arg(args, 0)])
}

fn finally(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let f = arg(args, 0);
    if !vm.is_callable(&f) {
        let then = vm.get_value_prop(&info.this, PropKey::Atom(a::THEN))?;
        return vm.call(&then, info.this.clone(), &[f.clone(), f]);
    }
    let ok = vm.new_native("", 1, finally_step, 0, false);
    let err = vm.new_native("", 1, finally_step, 1, false);
    let k = vm.key_str("@f");
    vm.obj_mut(ok).props.insert(k, Prop::data(f.clone(), 0));
    vm.obj_mut(err).props.insert(k, Prop::data(f, 0));
    let then = vm.get_value_prop(&info.this, PropKey::Atom(a::THEN))?;
    vm.call(&then, info.this.clone(), &[Value::Object(ok), Value::Object(err)])
}

fn finally_step(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let k = vm.key_str("@f");
    let f = vm.get(info.callee, k)?;
    let r = vm.call(&f, Value::Undefined, &[])?;
    let p = vm.promise_resolve_value(r)?;
    let v = arg(args, 0);
    // pass through the original value / rethrow the original reason
    let thunk = vm.new_native("", 0, finally_thunk, info.data, false);
    let kv = vm.key_str("@v");
    vm.obj_mut(thunk).props.insert(kv, Prop::data(v, 0));
    let d = vm.promise_then(p, Value::Object(thunk), Value::Undefined);
    Ok(Value::Object(d))
}

fn finally_thunk(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let kv = vm.key_str("@v");
    let v = vm.get(info.callee, kv)?;
    if info.data == 1 {
        Err(v)
    } else {
        Ok(v)
    }
}

fn resolve_static(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    Ok(Value::Object(vm.promise_resolve_value(arg(args, 0))?))
}

fn reject_static(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let p = vm.new_promise();
    vm.reject_promise(p, arg(args, 0));
    Ok(Value::Object(p))
}

fn with_resolvers(vm: &mut Vm, _i: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let p = vm.new_promise();
    let (res, rej) = vm.resolving_functions(p);
    let o = vm.new_object();
    vm.define_data(o, PropKey::Atom(a::PROMISE), Value::Object(p), DEFAULT_FLAGS);
    vm.define_data(o, PropKey::Atom(a::RESOLVE), Value::Object(res), DEFAULT_FLAGS);
    vm.define_data(o, PropKey::Atom(a::REJECT), Value::Object(rej), DEFAULT_FLAGS);
    Ok(Value::Object(o))
}

/// all (0) / allSettled (1) / any (2)
fn combinator(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let result = vm.new_promise();
    let items = match vm.iterate_to_vec(&arg(args, 0)) {
        Ok(v) => v,
        Err(e) => {
            vm.reject_promise(result, e);
            return Ok(Value::Object(result));
        }
    };
    let n = items.len();
    let values = vm.new_array(alloc::vec![Value::Undefined; n]);
    let state = vm.new_object();
    let kr = vm.key_str("remaining");
    let kv = vm.key_str("values");
    let kp = vm.key_str("promise");
    vm.define_data(state, kr, Value::Number(n as f64), DEFAULT_FLAGS);
    vm.define_data(state, kv, Value::Object(values), DEFAULT_FLAGS);
    vm.define_data(state, kp, Value::Object(result), DEFAULT_FLAGS);
    if n == 0 {
        if info.data == 2 {
            let e = aggregate(vm, values);
            vm.reject_promise(result, e);
        } else {
            vm.fulfill_promise(result, Value::Object(values));
        }
        return Ok(Value::Object(result));
    }
    let ks = vm.key_str(K_STATE);
    for (i, it) in items.into_iter().enumerate() {
        let p = vm.promise_resolve_value(it)?;
        // element callbacks: data = index; kind in the high bits
        let mk = |vm: &mut Vm, kind: u32| -> ObjId {
            let f = vm.new_native("", 1, element_fn, ((kind) << 28) | i as u32, false);
            vm.obj_mut(f).props.insert(ks, Prop::data(Value::Object(state), 0));
            f
        };
        let (on_ok, on_err) = match info.data {
            0 => (Value::Object(mk(vm, 0)), Value::Undefined),
            1 => (Value::Object(mk(vm, 1)), Value::Object(mk(vm, 2))),
            _ => (Value::Undefined, Value::Object(mk(vm, 3))),
        };
        // all: rejection goes straight to the result
        let on_err = if info.data == 0 {
            let (_, rej) = vm.resolving_functions(result);
            Value::Object(rej)
        } else {
            on_err
        };
        let on_ok = if info.data == 2 {
            let (res, _) = vm.resolving_functions(result);
            Value::Object(res)
        } else {
            on_ok
        };
        vm.promise_then(p, on_ok, on_err);
    }
    Ok(Value::Object(result))
}

fn aggregate(vm: &mut Vm, errors: ObjId) -> Value {
    let p = vm.intr.aggregate_error_proto;
    let e = vm.make_error(p, "All promises were rejected");
    if let Value::Object(eo) = &e {
        vm.obj_mut(*eo).props.insert(PropKey::Atom(a::ERRORS), Prop::data(Value::Object(errors), HIDDEN));
    }
    e
}

fn element_fn(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let ks = vm.key_str(K_STATE);
    let state = match vm.obj(info.callee).props.get(&ks) {
        Some(PropRef { val: PropVal::Data(Value::Object(s)), .. }) => *s,
        _ => return Ok(Value::Undefined),
    };
    let kind = info.data >> 28;
    let idx = info.data & 0x0fff_ffff;
    // each element callback fires once
    let fired = vm.key_str("@fired");
    if vm.obj(info.callee).props.contains(&fired) {
        return Ok(Value::Undefined);
    }
    vm.obj_mut(info.callee).props.insert(fired, Prop::data(Value::Bool(true), 0));
    let kr = vm.key_str("remaining");
    let kv = vm.key_str("values");
    let kp = vm.key_str("promise");
    let values = vm.get(state, kv)?.as_object().unwrap();
    let result = vm.get(state, kp)?.as_object().unwrap();
    let v = arg(args, 0);
    let stored = match kind {
        0 | 3 => v,
        1 | 2 => {
            let o = vm.new_object();
            let (st, key) = if kind == 1 { (a::FULFILLED, a::VALUE) } else { (a::REJECTED, a::REASON) };
            let sv = vm.atom_str(st);
            vm.define_data(o, PropKey::Atom(a::STATUS), Value::String(sv), DEFAULT_FLAGS);
            vm.define_data(o, PropKey::Atom(key), v, DEFAULT_FLAGS);
            Value::Object(o)
        }
        _ => v,
    };
    vm.define_data(values, PropKey::Index(idx), stored, DEFAULT_FLAGS);
    let rem = vm.get(state, kr)?;
    let rem = vm.to_number(&rem)? - 1.0;
    vm.define_data(state, kr, Value::Number(rem), DEFAULT_FLAGS);
    if rem <= 0.0 {
        if kind == 3 {
            let e = aggregate(vm, values);
            vm.reject_promise(result, e);
        } else {
            vm.fulfill_promise(result, Value::Object(values));
        }
    }
    Ok(Value::Undefined)
}

fn race(vm: &mut Vm, _i: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let result = vm.new_promise();
    let items = match vm.iterate_to_vec(&arg(args, 0)) {
        Ok(v) => v,
        Err(e) => {
            vm.reject_promise(result, e);
            return Ok(Value::Object(result));
        }
    };
    for it in items {
        let p = vm.promise_resolve_value(it)?;
        let (res, rej) = vm.resolving_functions(result);
        vm.promise_then(p, Value::Object(res), Value::Object(rej));
    }
    Ok(Value::Object(result))
}
