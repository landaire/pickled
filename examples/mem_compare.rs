//! Compare heap usage of pickled and serde-pickle when unpickling to a value tree.
//!
//! Each (crate, file) pair is decoded in a child process, so one crate can
//! crash, overflow its stack, or exhaust the heap cap without ending the run.
//! A counting global allocator reports the heap peak during the decode and the
//! heap the decoded tree retains, both excluding the input buffer. The cap
//! covers the whole child heap, input buffer included.
//!
//! Usage: cargo run --release --example mem_compare -- [--limit-mib N]
//! [--replace-globals] <pickle-file>...
//!
//! benches/data/genmemdata.py and benches/data/download_real_world_pickles.py
//! generate suitable inputs.

use std::alloc::GlobalAlloc;
use std::alloc::Layout;
use std::alloc::System;
use std::env;
use std::fmt;
use std::fs;
use std::path::Path;
use std::process;
use std::process::Command;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;
use std::time::Duration;
use std::time::Instant;

struct CountingAlloc;

unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if !reserve(layout.size()) {
            return std::ptr::null_mut();
        }

        let ptr = unsafe { System.alloc(layout) };
        if ptr.is_null() {
            shrink(layout.size());
        }

        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if !reserve(layout.size()) {
            return std::ptr::null_mut();
        }

        let ptr = unsafe { System.alloc_zeroed(layout) };
        if ptr.is_null() {
            shrink(layout.size());
        }

        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        shrink(layout.size());
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let old_size = layout.size();
        if new_size > old_size && !reserve(new_size - old_size) {
            return std::ptr::null_mut();
        }

        let new = unsafe { System.realloc(ptr, layout, new_size) };
        match (new.is_null(), new_size > old_size) {
            (true, true) => shrink(new_size - old_size),
            // The old block is untouched on failure, so nothing was released.
            (true, false) => {}
            (false, true) => {}
            (false, false) => shrink(old_size - new_size),
        }

        new
    }
}

#[global_allocator]
static ALLOC: CountingAlloc = CountingAlloc;

static CURRENT: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

#[derive(Clone, Copy)]
enum Crate {
    SerdePickle,
    Pickled,
}

impl Crate {
    fn parse(name: &str) -> Option<Self> {
        match name {
            "serde-pickle" => Some(Self::SerdePickle),
            "pickled" => Some(Self::Pickled),
            _ => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::SerdePickle => "serde-pickle",
            Self::Pickled => "pickled",
        }
    }
}

struct Options {
    limit_mib: usize,
    replace_globals: bool,
    child: Option<Crate>,
    paths: Vec<String>,
}

impl Options {
    fn parse() -> Result<Self, String> {
        let mut options = Self { limit_mib: 4096, replace_globals: false, child: None, paths: Vec::new() };

        let mut args = env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--limit-mib" => {
                    let value = args.next().ok_or("--limit-mib needs a value")?;
                    options.limit_mib = value.parse().map_err(|e| format!("--limit-mib {value}: {e}"))?;
                }
                "--replace-globals" => options.replace_globals = true,
                "--child" => {
                    let value = args.next().ok_or("--child needs a crate name")?;
                    let child = Crate::parse(&value).ok_or_else(|| format!("unknown crate {value}"))?;
                    options.child = Some(child);
                }
                _ => options.paths.push(arg),
            }
        }

        if options.paths.is_empty() {
            return Err("no input files".to_owned());
        }

        Ok(options)
    }
}

struct Measurement {
    peak: usize,
    retained: usize,
    elapsed: Duration,
}

impl Measurement {
    /// Parse the line a child writes on success.
    fn parse(line: &str) -> Option<Self> {
        let mut fields = line.split_whitespace().map(str::parse::<u64>);
        let peak = fields.next()?.ok()?;
        let retained = fields.next()?.ok()?;
        let nanos = fields.next()?.ok()?;

        Some(Self {
            peak: usize::try_from(peak).ok()?,
            retained: usize::try_from(retained).ok()?,
            elapsed: Duration::from_nanos(nanos),
        })
    }
}

enum Failure {
    OverLimit { limit_mib: usize },
    StackOverflow,
    Decode { message: String },
    Crashed,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OverLimit { limit_mib } => write!(f, "over {limit_mib} MiB"),
            Self::StackOverflow => f.write_str("stack overflow"),
            // Escape pipes and newlines so the message stays in one table cell.
            Self::Decode { message } => {
                let message = message.replace('|', "\\|").replace('\n', " ");
                write!(f, "error: {message}")
            }
            Self::Crashed => f.write_str("crashed"),
        }
    }
}

/// Prefix of the stderr line a child writes when the decoder returns an error.
const DECODE_ERROR: &str = "decode error: ";

/// Exit status of a child whose decoder returned an error.
const DECODE_ERROR_STATUS: i32 = 2;

/// Account for an allocation of `by` bytes, refusing it if it would exceed the cap.
fn reserve(by: usize) -> bool {
    let limit = LIMIT.load(Ordering::Relaxed);
    let previous = CURRENT.fetch_add(by, Ordering::Relaxed);
    let now = previous.saturating_add(by);
    if now > limit {
        CURRENT.fetch_sub(by, Ordering::Relaxed);
        return false;
    }

    PEAK.fetch_max(now, Ordering::Relaxed);

    true
}

fn shrink(by: usize) {
    CURRENT.fetch_sub(by, Ordering::Relaxed);
}

/// Decode with `decode` several times, keeping each result alive until the
/// heap is sampled. Heap figures are deterministic; the time reported is the
/// fastest run.
fn measure<T, E: fmt::Display>(decode: impl Fn() -> Result<T, E>) -> Result<Measurement, String> {
    const RUNS: usize = 5;

    let mut best: Option<Measurement> = None;
    for _ in 0..RUNS {
        let base = CURRENT.load(Ordering::Relaxed);
        PEAK.store(base, Ordering::Relaxed);
        let start = Instant::now();
        let value = decode().map_err(|e| e.to_string())?;
        let elapsed = start.elapsed();

        let run = Measurement {
            peak: PEAK.load(Ordering::Relaxed) - base,
            retained: CURRENT.load(Ordering::Relaxed).saturating_sub(base),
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

/// Decode one file with one crate and report on stdout, or exit with
/// `DECODE_ERROR_STATUS` after describing the error on stderr.
fn run_child(krate: Crate, path: &str, options: &Options) -> ! {
    LIMIT.store(options.limit_mib.saturating_mul(1024 * 1024), Ordering::Relaxed);

    let data = fs::read(path).unwrap_or_else(|e| {
        eprintln!("{path}: {e}");
        process::exit(1);
    });

    let result = match krate {
        Crate::SerdePickle => {
            let mut de_options = serde_pickle::DeOptions::new();
            if options.replace_globals {
                de_options = de_options.replace_unresolved_globals();
            }
            measure(|| serde_pickle::value_from_slice(&data, de_options.clone()))
        }
        Crate::Pickled => {
            let mut de_options = pickled::DeOptions::new();
            if options.replace_globals {
                de_options = de_options.replace_unresolved_globals();
            }
            measure(|| pickled::value_from_slice(&data, de_options.clone()))
        }
    };

    match result {
        Ok(m) => {
            println!("{} {} {}", m.peak, m.retained, m.elapsed.as_nanos());
            process::exit(0);
        }
        Err(message) => {
            eprintln!("{DECODE_ERROR}{message}");
            process::exit(DECODE_ERROR_STATUS);
        }
    }
}

/// Run one (crate, file) measurement in a child process and classify how it ended.
fn spawn_child(krate: Crate, path: &str, options: &Options) -> Result<Measurement, Failure> {
    let exe = env::current_exe().unwrap_or_else(|e| {
        eprintln!("current_exe: {e}");
        process::exit(1);
    });

    let mut command = Command::new(exe);
    command.arg("--child").arg(krate.name()).arg("--limit-mib").arg(options.limit_mib.to_string());
    if options.replace_globals {
        command.arg("--replace-globals");
    }
    command.arg(path);

    let output = command.output().unwrap_or_else(|e| {
        eprintln!("spawning child for {path}: {e}");
        process::exit(1);
    });

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        return Measurement::parse(&stdout).ok_or(Failure::Crashed);
    }

    if stderr.contains("memory allocation of") {
        return Err(Failure::OverLimit { limit_mib: options.limit_mib });
    }

    if stderr.contains("has overflowed its stack") {
        return Err(Failure::StackOverflow);
    }

    if output.status.code() == Some(DECODE_ERROR_STATUS)
        && let Some(message) = stderr.lines().find_map(|l| l.strip_prefix(DECODE_ERROR))
    {
        return Err(Failure::Decode { message: message.to_owned() });
    }

    eprintln!("{} on {path}: {}\n{}", krate.name(), output.status, stderr.trim_end());

    Err(Failure::Crashed)
}

fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

fn cell(result: &Result<Measurement, Failure>) -> String {
    match result {
        Ok(m) => format!("{:.1} | {:.1} | {}", mib(m.peak), mib(m.retained), m.elapsed.as_millis()),
        Err(failure) => format!("{failure} | | "),
    }
}

fn main() {
    let options = Options::parse().unwrap_or_else(|e| {
        eprintln!("{e}");
        eprintln!("usage: mem_compare [--limit-mib N] [--replace-globals] <pickle-file>...");
        process::exit(1);
    });

    if let Some(krate) = options.child {
        let [path] = options.paths.as_slice() else {
            eprintln!("--child takes exactly one file");
            process::exit(1);
        };
        run_child(krate, path, &options);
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
    for path in &options.paths {
        let size = fs::metadata(path).map(|m| m.len()).unwrap_or_else(|e| {
            eprintln!("{path}: {e}");
            process::exit(1);
        });

        let upstream = spawn_child(Crate::SerdePickle, path, &options);
        let fork = spawn_child(Crate::Pickled, path, &options);

        let name = Path::new(path).file_stem().map_or_else(|| path.clone(), |s| s.to_string_lossy().into_owned());
        println!("| {name} | {:.1} | {} | {} |", size as f64 / (1024.0 * 1024.0), cell(&upstream), cell(&fork));
    }
}
