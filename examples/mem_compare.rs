//! Compare heap usage of pickled and serde-pickle when unpickling to a value tree.
//!
//! For each file, both crates decode with default options. A counting global
//! allocator reports the heap peak during the decode and the heap the decoded
//! tree retains, both excluding the input buffer.
//!
//! Usage: cargo run --release --example mem_compare -- <pickle-file>...
//!
//! benches/data/genmemdata.py generates suitable inputs.

use std::alloc::GlobalAlloc;
use std::alloc::Layout;
use std::alloc::System;
use std::env;
use std::fs;
use std::path::Path;
use std::process;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

struct CountingAlloc;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

fn grow(by: usize) {
    let now = CURRENT.fetch_add(by, Ordering::Relaxed) + by;
    PEAK.fetch_max(now, Ordering::Relaxed);
}

fn shrink(by: usize) {
    CURRENT.fetch_sub(by, Ordering::Relaxed);
}

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            grow(layout.size());
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        shrink(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new = unsafe { System.realloc(ptr, layout, new_size) };
        if !new.is_null() {
            if new_size > layout.size() {
                grow(new_size - layout.size());
            } else {
                shrink(layout.size() - new_size);
            }
        }
        new
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

struct Measurement {
    peak: usize,
    retained: usize,
    elapsed: Duration,
}

/// Decode runs per crate and file. Heap figures are deterministic; the time
/// reported is the fastest run.
const RUNS: usize = 5;

/// Decode with `decode`, keeping each result alive until the heap is sampled.
fn measure<T, E: std::fmt::Display>(decode: impl Fn() -> Result<T, E>) -> Result<Measurement, String> {
    let mut best: Option<Measurement> = None;
    for _ in 0..RUNS {
        let base = CURRENT.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let start = Instant::now();
        let value = decode().map_err(|e| e.to_string())?;
        let elapsed = start.elapsed();
        let run = Measurement {
            peak: PEAK.load(Ordering::Relaxed) - base,
            retained: CURRENT.load(Ordering::Relaxed) - base,
            elapsed,
        };
        drop(value);
        best = Some(match best {
            Some(b) => Measurement {
                peak: b.peak.max(run.peak),
                retained: b.retained.max(run.retained),
                elapsed: b.elapsed.min(run.elapsed),
            },
            None => run,
        });
    }
    Ok(best.expect("RUNS is nonzero"))
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn cell(result: &Result<Measurement, String>) -> String {
    match result {
        Ok(m) => format!(
            "{:.1} | {:.1} | {}",
            mib(m.peak),
            mib(m.retained),
            m.elapsed.as_millis()
        ),
        Err(e) => format!("error: {e} | | "),
    }
}

fn main() {
    let paths: Vec<String> = env::args().skip(1).collect();
    if paths.is_empty() {
        eprintln!("usage: mem_compare <pickle-file>...");
        process::exit(1);
    }

    println!(
        "size_of::<Value>(): pickled {} B, serde-pickle {} B\n",
        std::mem::size_of::<pickled::Value>(),
        std::mem::size_of::<serde_pickle::Value>()
    );
    println!(
        "| Input | Size (MiB) | serde-pickle peak (MiB) | serde-pickle retained (MiB) | serde-pickle time (ms) \
         | pickled peak (MiB) | pickled retained (MiB) | pickled time (ms) |"
    );
    println!("|---|---|---|---|---|---|---|---|");
    for path in &paths {
        let data = fs::read(path).unwrap_or_else(|e| {
            eprintln!("{path}: {e}");
            process::exit(1);
        });
        let upstream =
            measure(|| serde_pickle::value_from_slice(&data, serde_pickle::DeOptions::new()));
        let fork = measure(|| pickled::value_from_slice(&data, pickled::DeOptions::new()));
        let name = Path::new(path)
            .file_stem()
            .map_or_else(|| path.clone(), |s| s.to_string_lossy().into_owned());
        println!(
            "| {name} | {:.1} | {} | {} |",
            mib(data.len()),
            cell(&upstream),
            cell(&fork)
        );
    }
}
