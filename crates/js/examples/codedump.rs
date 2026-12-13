//! Writes the eager code of each script as text into a folder (one file per script: every
//! function's steps, constants, lines), so the code of two builds can be compared with
//! `diff -r`: a parser / compiler change that should not change the code must give the same
//! files (web-speed-2 R3: 91 big scripts, 132K functions, all the same).
//! `cargo run --release --example codedump -- outdir a.js b.js ...`
use smiley_js::bytecode::{Const, FuncCode};
use smiley_js::Vm;
use std::fmt::Write;
use std::sync::Arc;

fn dump(c: &Arc<FuncCode>, out: &mut String, path: &str) {
    let _ = writeln!(
        out,
        "fn {} [{}] locals {} params {} kind {:?} async {} gen {} strict {} range {:?} intrinsic {} deps {:?}",
        path,
        c.name.as_str(),
        c.nlocals,
        c.nparams,
        c.kind,
        c.is_async,
        c.is_generator,
        c.strict,
        c.src_range,
        c.intrinsic,
        c.deps
    );
    for (i, op) in c.ops.iter().enumerate() {
        let _ = writeln!(out, "  {:5} {:?}", i, op);
    }
    let _ = writeln!(out, "  lines {:?}", c.lines);
    let mut kids = Vec::new();
    for (i, k) in c.consts.iter().enumerate() {
        let t = match k {
            Const::Str(s) => format!("str {:?}", s.as_str()),
            Const::Num(n) => format!("num {:x}", n.to_bits()),
            Const::Regex(p, f) => format!("re /{}/{}", p.as_str(), f.as_str()),
            Const::With(a, t) => format!("with {} {}", a, t),
            Const::BigInt(_) => String::from("bigint"),
            Const::Template(cooked, raw) => format!(
                "tpl {:?} {:?}",
                cooked.iter().map(|x| x.as_ref().map(|s| s.as_str().to_string())).collect::<Vec<_>>(),
                raw.iter().map(|s| s.as_str().to_string()).collect::<Vec<_>>()
            ),
            Const::Func(f) => {
                kids.push((i, f.clone()));
                format!("func #{}", i)
            }
        };
        let _ = writeln!(out, "  k{} {}", i, t);
    }
    for (i, f) in kids {
        dump(&f, out, &format!("{}/{}", path, i));
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let dir = args.next().expect("outdir");
    std::fs::create_dir_all(&dir).unwrap();
    smiley_js::lazy::set_lazy_compile(false);
    for f in args {
        let src = std::fs::read_to_string(&f).expect("read");
        let mut vm = Vm::new();
        let mut out = String::new();
        match vm.compile(&src, &f, false, false) {
            Ok(c) => dump(&c, &mut out, "top"),
            Err(e) => {
                let _ = writeln!(out, "error {}", vm.error_to_string(&e));
            }
        }
        let name = std::path::Path::new(&f).file_name().unwrap().to_string_lossy().to_string();
        std::fs::write(format!("{}/{}.txt", dir, name), out).unwrap();
    }
}
