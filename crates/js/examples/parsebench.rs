//! Parse + compile speed on real scripts (web-speed-2 R3):
//! `cargo run --release --example parsebench -- [--rounds=N] a.js b.js ...`
//! A round compiles every file as the browser does (lazy: stubs for the functions that are
//! not called right away), then compiles every stub once, as the first calls of a page do.
//! Prints the time of both parts and the parse / compile split; the same files give numbers
//! two builds can be compared by (also under `qemu-i386`).
//! Memory and byte compares work as in the kernel: small blocks come from size classes
//! (`kernel/src/memory/heap.rs`) and `memcmp` / `bcmp` compare byte by byte like
//! compiler_builtins, so a profile of this program weighs them as the device does.
#![no_builtins]
use smiley_js::bytecode::{Const, FuncCode};
use smiley_js::Vm;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

/// The kernel's small-block heap: power-of-two classes 16 .. 2048 B with free lists, refilled
/// by 64 KB slabs, behind a spin lock; bigger blocks from the system heap.
struct KernelLikeHeap;

const CLASSES: usize = 8;
const SLAB: usize = 64 * 1024;
static LOCK: AtomicBool = AtomicBool::new(false);
static mut HEADS: [usize; CLASSES] = [0; CLASSES];

fn class_of(size: usize, align: usize) -> Option<usize> {
    let need = size.max(align).max(16);
    if need > 2048 {
        return None;
    }
    Some((usize::BITS - (need - 1).leading_zeros() - 4) as usize)
}

unsafe impl GlobalAlloc for KernelLikeHeap {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some(i) = class_of(l.size(), l.align()) else { return unsafe { System.alloc(l) } };
        while LOCK.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {}
        let sz = 16usize << i;
        let heads = &raw mut HEADS;
        let head = unsafe { (*heads)[i] };
        let p = if head != 0 {
            unsafe { (*heads)[i] = *(head as *const usize) };
            head as *mut u8
        } else {
            let slab = unsafe { System.alloc(Layout::from_size_align_unchecked(SLAB, 4096)) };
            if !slab.is_null() {
                let base = slab as usize;
                let mut next = 0usize;
                let mut k = SLAB / sz;
                while k > 1 {
                    k -= 1;
                    let q = base + k * sz;
                    unsafe { *(q as *mut usize) = next };
                    next = q;
                }
                unsafe { (*heads)[i] = next };
            }
            slab
        };
        LOCK.store(false, Ordering::Release);
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let Some(i) = class_of(l.size(), l.align()) else { return unsafe { System.dealloc(p, l) } };
        while LOCK.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {}
        let heads = &raw mut HEADS;
        unsafe {
            *(p as *mut usize) = (*heads)[i];
            (*heads)[i] = p as usize;
        }
        LOCK.store(false, Ordering::Release);
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, new_size: usize) -> *mut u8 {
        let old = class_of(l.size(), l.align());
        if old.is_some() && old == class_of(new_size, l.align()) {
            return p;
        }
        // like the kernel: a new block and a copy, also for big blocks
        let n = unsafe { self.alloc(Layout::from_size_align_unchecked(new_size, l.align())) };
        if !n.is_null() {
            unsafe {
                core::ptr::copy_nonoverlapping(p, n, l.size().min(new_size));
                self.dealloc(p, l);
            }
        }
        n
    }
}

#[global_allocator]
static HEAP: KernelLikeHeap = KernelLikeHeap;

/// compiler_builtins' compare: one byte at a time
#[no_mangle]
pub unsafe extern "C" fn memcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    let mut i = 0;
    while i < n {
        let (x, y) = unsafe { (*a.add(i), *b.add(i)) };
        if x != y {
            return x as i32 - y as i32;
        }
        i += 1;
    }
    0
}

#[no_mangle]
pub unsafe extern "C" fn bcmp(a: *const u8, b: *const u8, n: usize) -> i32 {
    unsafe { memcmp(a, b, n) }
}

fn clock() -> u64 {
    static T0: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_micros() as u64
}

fn stubs(vm: &mut Vm, c: &Arc<FuncCode>, n: &mut usize) {
    let c = if c.lazy.is_some() {
        *n += 1;
        match vm.compile_stub(c) {
            Ok(x) => x,
            Err(_) => return,
        }
    } else {
        c.clone()
    };
    for k in &c.consts {
        if let Const::Func(f) = k {
            stubs(vm, f, n);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let rounds = args.iter().find_map(|a| a.strip_prefix("--rounds=")).and_then(|v| v.parse().ok()).unwrap_or(1usize);
    let files: Vec<(String, String)> = args
        .iter()
        .filter(|a| !a.starts_with("--"))
        .filter_map(|f| std::fs::read_to_string(f).ok().map(|s| (f.clone(), s)))
        .collect();
    let bytes: usize = files.iter().map(|f| f.1.len()).sum();
    let (mut load_us, mut stub_us, mut parse_us, mut compile_us, mut nstubs, mut failed) = (0u64, 0u64, 0u64, 0u64, 0usize, 0usize);
    for _ in 0..rounds {
        let mut vm = Vm::new();
        vm.prof.clock_us = Some(clock);
        vm.prof.on = true;
        let mut codes = Vec::new();
        let t0 = Instant::now();
        for (name, src) in &files {
            match vm.compile(src, name, false, false) {
                Ok(c) => codes.push(c),
                Err(_) => failed += 1,
            }
        }
        let t1 = Instant::now();
        for c in &codes {
            stubs(&mut vm, c, &mut nstubs);
        }
        let t2 = Instant::now();
        load_us += (t1 - t0).as_micros() as u64;
        stub_us += (t2 - t1).as_micros() as u64;
        parse_us += vm.prof.parse_us;
        compile_us += vm.prof.compile_us;
    }
    let r = rounds as u64;
    println!(
        "{} files, {} KB ({} did not compile), {} rounds: scripts {} ms + first calls {} ms ({} stubs) = {} ms per round | parse {} ms, compile {} ms | {:.1} MB/s",
        files.len(),
        bytes / 1024,
        failed / rounds,
        rounds,
        load_us / r / 1000,
        stub_us / r / 1000,
        nstubs / rounds,
        (load_us + stub_us) / r / 1000,
        parse_us / r / 1000,
        compile_us / r / 1000,
        bytes as f64 / 1048576.0 / ((load_us + stub_us) as f64 / r as f64 / 1e6)
    );
}
