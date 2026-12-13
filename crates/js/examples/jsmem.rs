//! Where does the heap go per script? `cargo run --release --example jsmem -- a.js [b.js]`
//! Prints per file: source KB, peak + kept heap after parse, after compile (tree dropped),
//! after run, and a census of the compiled code (functions, ops, consts, line entries).
use smiley_js::bytecode::{Const, FuncCode};
use smiley_js::Vm;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Instant;

struct Counting;
static CUR: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = System.alloc(l);
        if !p.is_null() {
            let c = CUR.fetch_add(l.size(), Relaxed) + l.size();
            PEAK.fetch_max(c, Relaxed);
        }
        p
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        System.dealloc(p, l);
        CUR.fetch_sub(l.size(), Relaxed);
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let q = System.realloc(p, l, n);
        if !q.is_null() {
            if n >= l.size() {
                let c = CUR.fetch_add(n - l.size(), Relaxed) + (n - l.size());
                PEAK.fetch_max(c, Relaxed);
            } else {
                CUR.fetch_sub(l.size() - n, Relaxed);
            }
        }
        q
    }
}

#[global_allocator]
static A: Counting = Counting;

fn cur() -> usize {
    CUR.load(Relaxed)
}
fn reset_peak() {
    PEAK.store(cur(), Relaxed);
}
fn peak() -> usize {
    PEAK.load(Relaxed)
}
fn mb(b: usize) -> String {
    format!("{:.1}", b as f64 / 1048576.0)
}

#[derive(Default)]
struct Census {
    funcs: usize,
    ops: usize,
    ops_cap: usize,
    consts: usize,
    lines: usize,
    lazy: usize,
}

fn walk(c: &FuncCode, s: &mut Census) {
    s.funcs += 1;
    s.ops += c.ops.len();
    s.ops_cap += c.ops.capacity();
    s.consts += c.consts.len();
    s.lines += c.lines.len();
    for k in &c.consts {
        if let Const::Func(f) = k {
            if f.lazy.is_some() {
                s.lazy += 1;
            }
            walk(f, s);
        }
    }
}

fn console(_vm: &mut Vm, _lvl: u8, _msg: &str) {}
fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() * 1000.0
}

fn main() {
    if std::env::var("LAZY").map(|v| v == "0").unwrap_or(false) {
        smiley_js::lazy::set_lazy_compile(false);
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let run = std::env::var("NORUN").is_err();
    println!("{:<34} {:>7} | {:>7} {:>7} | {:>7} {:>7} | {:>7} | {:>6} {:>8} {:>6} {:>7} | {:>6} {:>6} {:>6}", "file", "src KB", "parse^", "tree", "comp^", "code", "run", "funcs", "ops", "consts", "lines", "p ms", "c ms", "r ms");
    for f in &args {
        let src = std::fs::read_to_string(f).expect("read");
        let mut vm = Vm::new();
        vm.console = Some(console);
        vm.now_ms = Some(now);
        let base = cur();
        reset_peak();
        let t0 = Instant::now();
        let prog = match smiley_js::parser::parse_program_opts(&src, false, smiley_js::lazy::lazy_compile()) {
            Ok(p) => p,
            Err(e) => {
                println!("{}: parse error {} line {}", f, e.msg, e.line);
                continue;
            }
        };
        let t1 = Instant::now();
        let parse_peak = peak() - base;
        let tree = cur() - base;
        drop(prog);
        // compile through the VM (parse + compile), as the browser does
        reset_peak();
        let t2 = Instant::now();
        let code = match vm.compile(&src, f, false, false) {
            Ok(c) => c,
            Err(e) => {
                println!("{}: {}", f, vm.error_to_string(&e));
                continue;
            }
        };
        let t3 = Instant::now();
        let comp_peak = peak() - base;
        let kept = cur() - base;
        let mut cs = Census::default();
        walk(&code, &mut cs);
        let mut ran = 0;
        let mut rms = 0;
        if run {
            let t4 = Instant::now();
            vm.begin_task(0);
            let r = vm.run_code(code.clone(), smiley_js::Value::Undefined);
            vm.run_jobs();
            if let Err(e) = r {
                let m = vm.error_to_string(&e);
                eprintln!("{}: run error: {}", f, m.chars().take(160).collect::<String>());
            }
            vm.gc();
            rms = t4.elapsed().as_millis();
            ran = cur() - base;
        }
        let _ = Arc::strong_count(&code);
        let name = std::path::Path::new(f).file_name().unwrap().to_string_lossy().to_string();
        println!(
            "{:<34} {:>7} | {:>7} {:>7} | {:>7} {:>7} | {:>7} | {:>6} {:>8} {:>6} {:>7} | {:>6} {:>6} {:>6}",
            name.chars().take(34).collect::<String>(),
            src.len() / 1024,
            mb(parse_peak),
            mb(tree),
            mb(comp_peak),
            mb(kept),
            mb(ran),
            cs.funcs,
            cs.ops,
            cs.consts,
            cs.lines,
            (t1 - t0).as_millis(),
            (t3 - t2).as_millis(),
            rms
        );
        let kb = src.len() as f64 / 1048576.0;
        println!(
            "    x source: parse peak {:.1}x, tree {:.1}x, compile peak {:.1}x, code kept {:.1}x, after run {:.1}x | ops cap {} ({} MB) stubs {}",
            parse_peak as f64 / 1048576.0 / kb,
            tree as f64 / 1048576.0 / kb,
            comp_peak as f64 / 1048576.0 / kb,
            kept as f64 / 1048576.0 / kb,
            ran as f64 / 1048576.0 / kb,
            cs.ops_cap,
            mb(cs.ops_cap * std::mem::size_of::<smiley_js::bytecode::Op>()),
            cs.lazy
        );
    }
    println!("size_of Op = {}, Expr = {}, Stmt = {}", std::mem::size_of::<smiley_js::bytecode::Op>(), std::mem::size_of::<smiley_js::ast::Expr>(), std::mem::size_of::<smiley_js::ast::Stmt>());
}
