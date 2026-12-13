//! Script profiler (diagnostics). Off by default; the host switches it on and
//! supplies a microsecond clock. Counts parse/compile time, time in native and
//! host (DOM) calls, allocations, and samples which JS function / opcode is
//! running every `SAMPLE_STEPS` interpreter steps (weighted by elapsed time).

use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

use crate::bytecode::FuncCode;
use crate::util::{fx_map, FxMap};

/// interpreter steps between samples / slice-hook calls (power of two - 1 mask)
pub const SAMPLE_MASK: u64 = 0x1FFF;

static LOAD_US: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

pub fn load_us() -> u32 {
    LOAD_US.load(core::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn add_load_us(us: u64) {
    LOAD_US.store(load_us().wrapping_add(us as u32), core::sync::atomic::Ordering::Relaxed);
}

pub struct FnSample {
    pub code: Arc<FuncCode>,
    pub us: u64,
    pub hits: u32,
    pub line: u32,
}

pub struct Prof {
    pub on: bool,
    pub clock_us: Option<fn() -> u64>,
    pub scripts: u32,
    /// scripts taken from the compiled-code cache (no parse/compile)
    pub cache_hits: u32,
    pub src_bytes: u64,
    pub parse_us: u64,
    pub compile_us: u64,
    pub drop_us: u64,
    /// functions compiled on their first call (lazy compile)
    pub lazy_fns: u32,
    pub native_calls: u64,
    pub native_us: u64,
    pub host_calls: u64,
    pub host_us: u64,
    pub objs: u64,
    pub envs: u64,
    pub steps: u64,
    /// garbage collections and the time they took (only counted while `on`)
    pub gcs: u32,
    pub gc_us: u64,
    pub natives: FxMap<u32, (u32, u64)>,
    pub funcs: FxMap<usize, FnSample>,
    pub ops: FxMap<String, u64>,
    pub last_sample_us: u64,
    #[cfg(feature = "opstats")]
    pub opstats: OpStats,
}

#[cfg(feature = "opstats")]
type Kind = core::mem::Discriminant<crate::bytecode::Op>;

/// Exact counts of every step, and of steps that follow each other in one function
/// (cargo feature `opstats`: host measurements only, never in the kernel).
#[cfg(feature = "opstats")]
#[derive(Default)]
pub struct OpStats {
    by_kind: FxMap<Kind, String>,
    ops: FxMap<Kind, u64>,
    pairs: FxMap<(Kind, Kind), u64>,
    triples: FxMap<(Kind, Kind, Kind), u64>,
    /// (code, pc, kind) of the step before
    last: Option<(usize, usize, Kind)>,
    /// the step before `last` when the two followed each other
    last2: Option<Kind>,
    total: u64,
}

#[cfg(feature = "opstats")]
impl OpStats {
    #[inline(never)]
    pub fn count(&mut self, code: usize, pc: usize, op: &crate::bytecode::Op) {
        let d = core::mem::discriminant(op);
        if !self.by_kind.contains_key(&d) {
            let mut name = format!("{:?}", op);
            if let Some(i) = name.find('(') {
                name.truncate(i);
            }
            self.by_kind.insert(d, name);
        }
        self.total += 1;
        *self.ops.entry(d).or_insert(0) += 1;
        match self.last {
            Some((c, p, a)) if c == code && p + 1 == pc => {
                *self.pairs.entry((a, d)).or_insert(0) += 1;
                if let Some(z) = self.last2 {
                    *self.triples.entry((z, a, d)).or_insert(0) += 1;
                }
                self.last2 = Some(a);
            }
            _ => self.last2 = None,
        }
        self.last = Some((code, pc, d));
    }

    pub fn report(&self, n: usize) -> Vec<String> {
        let name = |k: &Kind| self.by_kind.get(k).cloned().unwrap_or_default();
        let pct = |c: u64| c as f64 * 100.0 / self.total.max(1) as f64;
        let mut out = Vec::new();
        out.push(format!("opstats: {} steps", self.total));
        let mut v: Vec<(&Kind, &u64)> = self.ops.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        for (k, c) in v.iter().take(n) {
            out.push(format!("op {:>6.2}% {:>11} {}", pct(**c), c, name(k)));
        }
        let mut v: Vec<(&(Kind, Kind), &u64)> = self.pairs.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        for (k, c) in v.iter().take(n) {
            out.push(format!("pair {:>6.2}% {:>11} {} + {}", pct(**c), c, name(&k.0), name(&k.1)));
        }
        let mut v: Vec<(&(Kind, Kind, Kind), &u64)> = self.triples.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        for (k, c) in v.iter().take(n) {
            out.push(format!("triple {:>6.2}% {:>11} {} + {} + {}", pct(**c), c, name(&k.0), name(&k.1), name(&k.2)));
        }
        out
    }
}

impl Prof {
    pub fn new() -> Prof {
        Prof {
            on: false,
            clock_us: None,
            scripts: 0,
            cache_hits: 0,
            src_bytes: 0,
            parse_us: 0,
            compile_us: 0,
            drop_us: 0,
            lazy_fns: 0,
            native_calls: 0,
            native_us: 0,
            host_calls: 0,
            host_us: 0,
            objs: 0,
            envs: 0,
            steps: 0,
            gcs: 0,
            gc_us: 0,
            natives: fx_map(),
            funcs: fx_map(),
            ops: fx_map(),
            last_sample_us: 0,
            #[cfg(feature = "opstats")]
            opstats: OpStats::default(),
        }
    }

    #[inline]
    pub fn clock(&self) -> u64 {
        match self.clock_us {
            Some(f) => f(),
            None => 0,
        }
    }

    #[inline]
    pub fn now(&self) -> u64 {
        match self.clock_us {
            Some(f) if self.on => f(),
            _ => 0,
        }
    }

    pub fn reset(&mut self) {
        let (on, clock) = (self.on, self.clock_us);
        *self = Prof::new();
        self.on = on;
        self.clock_us = clock;
        self.last_sample_us = self.now();
    }

    /// Attributes the time since the last sample to `code` at `pc` running `op`.
    pub fn sample(&mut self, code: &Arc<FuncCode>, pc: usize, op: &crate::bytecode::Op) {
        let now = self.now();
        let dt = if self.last_sample_us == 0 { 0 } else { now.saturating_sub(self.last_sample_us) };
        self.last_sample_us = now;
        let key = Arc::as_ptr(code) as usize;
        let line = code.line_at(pc.saturating_sub(1));
        let e = self.funcs.entry(key).or_insert_with(|| FnSample { code: code.clone(), us: 0, hits: 0, line });
        e.us += dt;
        e.hits += 1;
        e.line = line;
        let mut name = format!("{:?}", op);
        if let Some(i) = name.find('(') {
            name.truncate(i);
        }
        *self.ops.entry(name).or_insert(0) += dt;
    }

    /// Top functions by sampled time: "name (file:line) ms".
    pub fn top_funcs(&self, n: usize) -> Vec<String> {
        let mut v: Vec<&FnSample> = self.funcs.values().collect();
        v.sort_by(|a, b| b.us.cmp(&a.us));
        v.iter()
            .take(n)
            .map(|s| {
                let name = s.code.name.as_str();
                let name = if name.is_empty() { "<anon>" } else { name };
                let file = &s.code.file;
                let mut i = file.len().saturating_sub(40);
                while !file.is_char_boundary(i) {
                    i += 1;
                }
                let file = &file[i..];
                format!("{} ({}:{} fn@{}) {} ms / {} samples", name, file, s.line, s.code.src_range.0, s.us / 1000, s.hits)
            })
            .collect()
    }

    /// Top opcodes by sampled time.
    pub fn top_ops(&self, n: usize) -> String {
        let mut v: Vec<(&String, &u64)> = self.ops.iter().collect();
        v.sort_by(|a, b| b.1.cmp(a.1));
        let mut s = String::new();
        for (k, us) in v.iter().take(n) {
            if !s.is_empty() {
                s.push_str(", ");
            }
            s.push_str(&format!("{}={}ms", k, **us / 1000));
        }
        s
    }
}
