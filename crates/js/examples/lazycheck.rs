//! Lazy compile must give exactly the code an eager compile gives:
//! `cargo run --release --example lazycheck -- a.js [b.js ...]`
//! Compiles each script eagerly and lazily in one VM (same atom ids), then compiles every
//! stub of the lazy tree and compares function by function (ops, consts, locals, lines).
use smiley_js::bytecode::{Const, FuncCode};
use smiley_js::Vm;
use std::sync::Arc;

struct Cmp {
    funcs: usize,
    stubs: usize,
    diffs: usize,
}

fn same_const(a: &Const, b: &Const) -> bool {
    match (a, b) {
        (Const::Str(x), Const::Str(y)) => x.as_str() == y.as_str(),
        (Const::Num(x), Const::Num(y)) => x.to_bits() == y.to_bits(),
        (Const::Regex(p, f), Const::Regex(q, g)) => p.as_str() == q.as_str() && f.as_str() == g.as_str(),
        (Const::With(a1, t1), Const::With(a2, t2)) => a1 == a2 && t1 == t2,
        (Const::BigInt(_), Const::BigInt(_)) => true,
        (Const::Template(c1, r1), Const::Template(c2, r2)) => c1.len() == c2.len() && r1.len() == r2.len(),
        (Const::Func(_), Const::Func(_)) => true,
        _ => false,
    }
}

fn walk(vm: &mut Vm, e: &Arc<FuncCode>, l: &Arc<FuncCode>, c: &mut Cmp, path: &str) {
    c.funcs += 1;
    let l = if l.lazy.is_some() {
        c.stubs += 1;
        match vm.compile_stub(l) {
            Ok(x) => x,
            Err(err) => {
                c.diffs += 1;
                println!("  {}: stub compile failed: {}", path, vm.error_to_string(&err));
                return;
            }
        }
    } else {
        l.clone()
    };
    let mut why = Vec::new();
    if e.ops != l.ops {
        let i = e.ops.iter().zip(l.ops.iter()).position(|(a, b)| a != b).unwrap_or(e.ops.len().min(l.ops.len()));
        why.push(format!("ops differ at {} (eager {:?} / lazy {:?}, len {} / {})", i, e.ops.get(i), l.ops.get(i), e.ops.len(), l.ops.len()));
    }
    if e.consts.len() != l.consts.len() || e.consts.iter().zip(l.consts.iter()).any(|(a, b)| !same_const(a, b)) {
        why.push(format!("consts differ ({} / {})", e.consts.len(), l.consts.len()));
    }
    if e.nlocals != l.nlocals {
        why.push(format!("nlocals {} / {}", e.nlocals, l.nlocals));
    }
    if e.lines != l.lines {
        why.push(format!("lines differ ({} / {}) first {:?} / {:?}", e.lines.len(), l.lines.len(), e.lines.first(), l.lines.first()));
    }
    if e.name.as_str() != l.name.as_str() || e.nparams != l.nparams || e.kind != l.kind || e.strict != l.strict || e.src_range != l.src_range {
        why.push(format!("header: name {:?}/{:?} nparams {}/{} kind {:?}/{:?} strict {}/{} range {:?}/{:?}", e.name.as_str(), l.name.as_str(), e.nparams, l.nparams, e.kind, l.kind, e.strict, l.strict, e.src_range, l.src_range));
    }
    if !why.is_empty() {
        c.diffs += 1;
        if c.diffs <= 12 {
            println!("  {} ({}@{}): {}", path, e.name.as_str(), e.src_range.0, why.join("; "));
        }
        return;
    }
    for (i, (a, b)) in e.consts.iter().zip(l.consts.iter()).enumerate() {
        if let (Const::Func(fa), Const::Func(fb)) = (a, b) {
            walk(vm, fa, fb, c, &format!("{}/{}", path, i));
        }
    }
}

fn main() {
    let mut bad = false;
    for f in std::env::args().skip(1) {
        let src = std::fs::read_to_string(&f).expect("read");
        let mut vm = Vm::new();
        smiley_js::lazy::set_lazy_compile(false);
        let eager = match vm.compile(&src, &f, false, false) {
            Ok(c) => c,
            Err(e) => {
                println!("{}: eager compile failed: {}", f, vm.error_to_string(&e));
                continue;
            }
        };
        smiley_js::lazy::set_lazy_compile(true);
        let lazy = match vm.compile(&src, &format!("{}", f), false, false) {
            Ok(c) => c,
            Err(e) => {
                println!("{}: lazy compile failed: {}", f, vm.error_to_string(&e));
                bad = true;
                continue;
            }
        };
        let mut c = Cmp { funcs: 0, stubs: 0, diffs: 0 };
        walk(&mut vm, &eager, &lazy, &mut c, "top");
        println!("{}: {} functions, {} were stubs, {} differ", f, c.funcs, c.stubs, c.diffs);
        if c.diffs > 0 {
            bad = true;
        }
    }
    if bad {
        std::process::exit(1);
    }
}
