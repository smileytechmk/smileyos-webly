//! Runs JS files: `cargo run --example run -- file.js [more.js]` (prints console output).
use smiley_js::Vm;
use std::time::Instant;

fn console(_vm: &mut Vm, _lvl: u8, msg: &str) {
    println!("{}", msg);
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() * 1000.0
}

fn main() {
    if std::env::var("LAZY").map(|v| v == "0").unwrap_or(false) {
        smiley_js::lazy::set_lazy_compile(false);
    }
    let mut vm = Vm::new();
    vm.console = Some(console);
    vm.now_ms = Some(now);
    // GC_STRESS=n: a collection at the next safe point every n allocations (tests the rooting
    // of collections inside running scripts)
    if let Some(n) = std::env::var("GC_STRESS").ok().and_then(|v| v.parse().ok()) {
        vm.gc_stress = n;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut failed = false;
    for f in &args {
        let src = std::fs::read_to_string(f).expect("read");
        let t = Instant::now();
        if std::env::var("PARSE").is_ok() {
            // syntax check: script, else module
            if vm.compile(&src, f, false, false).is_err() {
                if let Err(e) = vm.compile(&src, f, true, false) {
                    println!("{}", vm.error_to_string(&e));
                    failed = true;
                }
            }
            continue;
        }
        vm.begin_task(0);
        let r = vm.eval_script_collecting(&src, f);
        if let Err(e) = r {
            let m = vm.error_to_string(&e);
            println!("{}", m);
            failed = true;
        }
        vm.run_jobs_collecting();
        if std::env::var("TIME").is_ok() {
            eprintln!("{}: {:?}", f, t.elapsed());
        }
    }
    if std::env::var("GC_STRESS").is_ok() {
        eprintln!("[gc] {} collections inside running scripts, {} in all", vm.gc_in_task, vm.gc_runs);
    }
    for u in std::mem::take(&mut vm.unhandled) {
        if let smiley_js::Value::Object(_) = u {
            println!("Unhandled promise rejection");
        }
    }
    if failed {
        std::process::exit(1);
    }
}
