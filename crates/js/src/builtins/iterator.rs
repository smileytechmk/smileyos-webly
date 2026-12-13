//! Iterator prototypes, generators, builtin iterators.

use super::*;
use crate::vm::sym;

pub fn init(vm: &mut Vm) {
    let op = ObjId(vm.intr.object_proto);
    let ip = vm.new_object_with_proto(Some(op));
    vm.intr.iterator_proto = ip.0;
    method_sym(vm, ip, sym::ITERATOR, "[Symbol.iterator]", 0, return_this);
    // Iterator helpers (subset)
    method(vm, ip, "toArray", 0, iter_to_array);
    method(vm, ip, "forEach", 1, iter_for_each);
    let aip = vm.new_object_with_proto(Some(op));
    vm.intr.async_iterator_proto = aip.0;
    method_sym(vm, aip, sym::ASYNC_ITERATOR, "[Symbol.asyncIterator]", 0, return_this);

    // %GeneratorPrototype%
    let gp = vm.new_object_with_proto(Some(ip));
    vm.intr.generator_proto = gp.0;
    method_data(vm, gp, "next", 1, gen_resume, 0);
    method_data(vm, gp, "throw", 1, gen_resume, 1);
    method_data(vm, gp, "return", 1, gen_resume, 2);
    vm.obj_mut(gp).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str("Generator"), CONFIGURABLE));
    let gfp = ObjId(vm.intr.generator_function_proto);
    vm.obj_mut(gfp).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(gp), CONFIGURABLE));
    vm.obj_mut(gp).props.insert(PropKey::Atom(a::CONSTRUCTOR), Prop::data(Value::Object(gfp), CONFIGURABLE));

    // %AsyncGeneratorPrototype%: generators whose results are promises
    let agp = vm.new_object_with_proto(Some(aip));
    vm.intr.async_generator_proto = agp.0;
    method_data(vm, agp, "next", 1, async_gen_resume, 0);
    method_data(vm, agp, "throw", 1, async_gen_resume, 1);
    method_data(vm, agp, "return", 1, async_gen_resume, 2);
    let agfp = ObjId(vm.intr.async_generator_function_proto);
    vm.obj_mut(agfp).props.insert(PropKey::Atom(a::PROTOTYPE), Prop::data(Value::Object(agp), CONFIGURABLE));

    // builtin iterators
    for (slot, tag) in [(0, "Array Iterator"), (1, "String Iterator"), (2, "Map Iterator"), (3, "Set Iterator"), (4, "RegExp String Iterator")] {
        let p = vm.new_object_with_proto(Some(ip));
        method(vm, p, "next", 0, builtin_next);
        vm.obj_mut(p).props.insert(PropKey::Sym(sym::TO_STRING_TAG), Prop::data(Value::str(tag), CONFIGURABLE));
        match slot {
            0 => vm.intr.array_iter_proto = p.0,
            1 => vm.intr.string_iter_proto = p.0,
            2 => vm.intr.map_iter_proto = p.0,
            3 => vm.intr.set_iter_proto = p.0,
            _ => vm.intr.regexp_string_iter_proto = p.0,
        }
    }
}

pub fn return_this(_vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    Ok(info.this.clone())
}

fn gen_resume(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let Value::Object(g) = &info.this else { return vm.throw_type("next method called on incompatible receiver") };
    if !matches!(vm.obj(*g).kind, ObjKind::Generator(_)) {
        return vm.throw_type("next method called on incompatible receiver");
    }
    vm.generator_resume(*g, arg(args, 0), info.data as u8)
}

/// Async generators: run the generator step synchronously up to the next yield and
/// wrap the result in a promise (awaits inside are resolved by blocking on jobs).
fn async_gen_resume(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let p = vm.new_promise();
    let Value::Object(g) = &info.this else {
        let e = vm.type_error("not an async generator");
        vm.reject_promise(p, e);
        return Ok(Value::Object(p));
    };
    let r = vm.async_generator_step(*g, arg(args, 0), info.data as u8);
    match r {
        Ok(v) => {
            // {value, done} with value possibly a promise: resolve value first
            let _ = vm.resolve_promise(p, v);
        }
        Err(e) => vm.reject_promise(p, e),
    }
    Ok(Value::Object(p))
}

fn builtin_next(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let Value::Object(it) = &info.this else { return vm.throw_type("next called on incompatible receiver") };
    let it = *it;
    enum Step {
        Arr(ObjId, u32, IterKind),
        Str(JsStr, u32),
        Map(ObjId, u32, IterKind),
        Re(ObjId, JsStr, bool, bool),
        Done,
        Bad,
    }
    let step = match &vm.obj(it).kind {
        ObjKind::ArrayIter { obj, idx, kind, done } => {
            if *done {
                Step::Done
            } else {
                Step::Arr(*obj, *idx, *kind)
            }
        }
        ObjKind::StringIter { s, idx } => Step::Str(s.clone(), *idx),
        ObjKind::MapIter { obj, idx, kind, done } => {
            if *done {
                Step::Done
            } else {
                Step::Map(*obj, *idx, *kind)
            }
        }
        ObjKind::RegExpStringIter { re, s, global, unicode, done } => {
            if *done {
                Step::Done
            } else {
                Step::Re(*re, s.clone(), *global, *unicode)
            }
        }
        _ => Step::Bad,
    };
    let done = |vm: &mut Vm| Ok(Value::Object(vm.iter_result(Value::Undefined, true)));
    match step {
        Step::Bad => vm.throw_type("next called on incompatible receiver"),
        Step::Done => done(vm),
        Step::Arr(obj, idx, kind) => {
            let len = match &vm.obj(obj).kind {
                ObjKind::Array(v) => v.len(),
                ObjKind::TypedArray { length, .. } => *length as usize,
                _ => {
                    let l = vm.get(obj, PropKey::Atom(a::LENGTH))?;
                    vm.to_length(&l)?
                }
            };
            if idx as usize >= len {
                if let ObjKind::ArrayIter { done, .. } = &mut vm.obj_mut(it).kind {
                    *done = true;
                }
                return done(vm);
            }
            if let ObjKind::ArrayIter { idx: i, .. } = &mut vm.obj_mut(it).kind {
                *i += 1;
            }
            let v = match kind {
                IterKind::Keys => Value::Number(idx as f64),
                IterKind::Values => vm.get(obj, PropKey::Index(idx))?,
                IterKind::Entries => {
                    let v = vm.get(obj, PropKey::Index(idx))?;
                    Value::Object(vm.new_array(alloc::vec![Value::Number(idx as f64), v]))
                }
            };
            Ok(Value::Object(vm.iter_result(v, false)))
        }
        Step::Str(s, idx) => {
            let i = idx as usize;
            if i >= s.len() {
                return done(vm);
            }
            let cu = s.code_unit(i).unwrap_or(0);
            let w = if (0xd800..0xdc00).contains(&cu) && s.code_unit(i + 1).map(|l| (0xdc00..0xe000).contains(&l)).unwrap_or(false) { 2 } else { 1 };
            let ch = s.substring(i, i + w);
            if let ObjKind::StringIter { idx, .. } = &mut vm.obj_mut(it).kind {
                *idx += w as u32;
            }
            Ok(Value::Object(vm.iter_result(Value::String(ch), false)))
        }
        Step::Map(obj, idx, kind) => {
            let entry = match &vm.obj(obj).kind {
                ObjKind::Map(m) | ObjKind::Set(m) => m.entry_from(idx).map(|(next, k, v)| (next, k.clone(), v.clone())),
                _ => None,
            };
            let Some((next, k, v)) = entry else {
                if let ObjKind::MapIter { done, .. } = &mut vm.obj_mut(it).kind {
                    *done = true;
                }
                return done(vm);
            };
            if let ObjKind::MapIter { idx: i, .. } = &mut vm.obj_mut(it).kind {
                *i = next;
            }
            let is_set = matches!(vm.obj(obj).kind, ObjKind::Set(_));
            let r = match kind {
                IterKind::Keys => k,
                IterKind::Values => {
                    if is_set {
                        k
                    } else {
                        v
                    }
                }
                IterKind::Entries => {
                    let v2 = if is_set { k.clone() } else { v };
                    Value::Object(vm.new_array(alloc::vec![k, v2]))
                }
            };
            Ok(Value::Object(vm.iter_result(r, false)))
        }
        Step::Re(re, s, global, unicode) => {
            let m = crate::builtins::regexp::regexp_exec(vm, re, &s)?;
            match m {
                Value::Null => {
                    if let ObjKind::RegExpStringIter { done, .. } = &mut vm.obj_mut(it).kind {
                        *done = true;
                    }
                    done(vm)
                }
                m => {
                    if !global {
                        if let ObjKind::RegExpStringIter { done, .. } = &mut vm.obj_mut(it).kind {
                            *done = true;
                        }
                    } else {
                        // empty match: advance lastIndex
                        let m0 = vm.get_elem(&m, &Value::Number(0.0))?;
                        let ms = vm.to_js_string(&m0)?;
                        if ms.is_empty() {
                            let li = vm.get(re, PropKey::Atom(a::LAST_INDEX))?;
                            let li = vm.to_length(&li)?;
                            let _ = unicode;
                            vm.set(re, PropKey::Atom(a::LAST_INDEX), Value::Number((li + 1) as f64), &Value::Object(re))?;
                        }
                    }
                    Ok(Value::Object(vm.iter_result(m, false)))
                }
            }
        }
    }
}

pub fn make_array_iter(vm: &mut Vm, obj: ObjId, kind: IterKind) -> Value {
    let p = ObjId(vm.intr.array_iter_proto);
    Value::Object(vm.alloc(Obj::new(ObjKind::ArrayIter { obj, idx: 0, kind, done: false }, Some(p))))
}

fn iter_to_array(vm: &mut Vm, info: &CallInfo, _args: &[Value]) -> JsResult<Value> {
    let v = vm.iterate_to_vec(&info.this)?;
    Ok(Value::Object(vm.new_array(v)))
}

fn iter_for_each(vm: &mut Vm, info: &CallInfo, args: &[Value]) -> JsResult<Value> {
    let v = vm.iterate_to_vec(&info.this)?;
    let f = arg(args, 0);
    for (i, x) in v.into_iter().enumerate() {
        vm.call(&f, Value::Undefined, &[x, Value::Number(i as f64)])?;
    }
    Ok(Value::Undefined)
}

impl Vm {
    /// One step of an async generator: runs until yield/return, blocking on awaits.
    pub fn async_generator_step(&mut self, g: ObjId, value: Value, mode: u8) -> JsResult<Value> {
        let (state, frame) = match &mut self.obj_mut(g).kind {
            ObjKind::Generator(gd) => (gd.state, gd.frame.take()),
            _ => return self.throw_type("not an async generator"),
        };
        if state == GenState::Done || frame.is_none() {
            return match mode {
                1 => Err(value),
                _ => Ok(Value::Object(self.iter_result(if mode == 2 { value } else { Value::Undefined }, true))),
            };
        }
        let mut frame = frame.unwrap();
        if state == GenState::SuspendedStart && mode != 0 {
            if let ObjKind::Generator(gd) = &mut self.obj_mut(g).kind {
                gd.state = GenState::Done;
            }
            return if mode == 1 { Err(value) } else { Ok(Value::Object(self.iter_result(value, true))) };
        }
        let mut first = state == GenState::SuspendedStart;
        let mut send = value;
        let mut send_mode = mode;
        if mode == 2 {
            if let ObjKind::Generator(gd) = &mut self.obj_mut(g).kind {
                gd.state = GenState::Done;
            }
            return Ok(Value::Object(self.iter_result(send, true)));
        }
        loop {
            let r = self.resume_frame(frame, send.clone(), send_mode, first);
            first = false;
            match r {
                Ok(crate::vm::Exit::Yield(v, f)) => {
                    // yielded values are awaited
                    let v = self.await_value_blocking(v)?;
                    if let ObjKind::Generator(gd) = &mut self.obj_mut(g).kind {
                        gd.frame = Some(f);
                        gd.state = GenState::SuspendedYield;
                    }
                    return Ok(Value::Object(self.iter_result(v, false)));
                }
                Ok(crate::vm::Exit::Await(v, f)) => {
                    frame = f;
                    match self.await_value_blocking(v) {
                        Ok(x) => {
                            send = x;
                            send_mode = 0;
                        }
                        Err(e) => {
                            send = e;
                            send_mode = 1;
                        }
                    }
                }
                Ok(crate::vm::Exit::Return(v)) => {
                    if let ObjKind::Generator(gd) = &mut self.obj_mut(g).kind {
                        gd.state = GenState::Done;
                    }
                    let v = self.await_value_blocking(v)?;
                    return Ok(Value::Object(self.iter_result(v, true)));
                }
                Err(e) => {
                    if let ObjKind::Generator(gd) = &mut self.obj_mut(g).kind {
                        gd.state = GenState::Done;
                    }
                    return Err(e);
                }
            }
        }
    }

    /// Resolves a (possibly thenable) value by draining microtasks.
    pub fn await_value_blocking(&mut self, v: Value) -> JsResult<Value> {
        let p = self.promise_resolve_value(v)?;
        for _ in 0..100000 {
            if let ObjKind::Promise(pd) = &self.obj(p).kind {
                match pd.state {
                    PromiseState::Fulfilled => return Ok(pd.value.clone()),
                    PromiseState::Rejected => return Err(pd.value.clone()),
                    PromiseState::Pending => {}
                }
            }
            if self.jobs.is_empty() {
                break;
            }
            if let Some(j) = self.jobs.pop_front() {
                let r = match j {
                    crate::vm::Job::Reaction { reaction, arg, ok } => self.run_reaction(reaction, arg, ok),
                    crate::vm::Job::Thenable { promise, thenable, then } => self.run_thenable_job(promise, thenable, then),
                    crate::vm::Job::Call(f, args) => self.call(&f, Value::Undefined, &args).map(|_| ()),
                };
                if let Err(e) = r {
                    let m = self.error_to_string(&e);
                    self.report_error(&m);
                }
            }
        }
        // still pending (waits on I/O): give up with undefined
        Ok(Value::Undefined)
    }
}
