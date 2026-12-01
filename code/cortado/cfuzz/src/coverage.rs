//! Coverage feedback without a fuzzing library. Built with
//! `-Cpasses=sancov-module` and
//! `-Cllvm-args=-sanitizer-coverage-inline-8bit-counters` (see
//! ch19-testing/build.sh), LLVM puts a one-byte counter on every edge
//! of the instrumented code and, before main, hands each module's array
//! of counters to `__sanitizer_cov_8bit_counters_init`. The fuzzer zeroes
//! the counters before each input and reads them after: an edge never
//! seen before, or seen a number of times in a new bucket (1, 2, 3, 4-7,
//! 8-15, 16-31, 32-127, 128+, as AFL does), makes the input interesting.
//! Built without those flags, nobody calls the function and the fuzzer
//! runs without feedback.
#![allow(unsafe_code)]
use std::sync::Mutex;

/// Each module's counters, as (address, length).
static REGIONS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// Called by the instrumented code's module constructors, before main.
///
/// # Safety
/// LLVM passes the bounds of a counter array that lives as long as the
/// program.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn __sanitizer_cov_8bit_counters_init(
    start: *mut u8,
    stop: *mut u8,
) {
    let len = (stop as usize).saturating_sub(start as usize);
    if len > 0
        && let Ok(mut r) = REGIONS.lock()
    {
        r.push((start as usize, len));
    }
}

/// The counters as one slice per module.
fn regions() -> Vec<&'static mut [u8]> {
    let r = REGIONS.lock().map(|r| r.clone()).unwrap_or_default();
    r.into_iter()
        .map(|(a, n)| {
            // SAFETY: (a, n) came from __sanitizer_cov_8bit_counters_init:
            // a static array of n counters. The instrumented code writes
            // them with plain increments from this same thread only (the
            // fuzzer runs its target on the main thread), so no other
            // reference reads or writes them while the slice is used.
            unsafe { std::slice::from_raw_parts_mut(a as *mut u8, n) }
        })
        .collect()
}

fn bucket(n: u8) -> u8 {
    match n {
        0 => 0,
        1 => 1,
        2 => 2,
        3 => 4,
        4..=7 => 8,
        8..=15 => 16,
        16..=31 => 32,
        32..=127 => 64,
        _ => 128,
    }
}

/// The buckets seen so far on every edge.
pub struct Map {
    counters: Vec<&'static mut [u8]>,
    seen: Vec<Vec<u8>>,
}

impl Map {
    pub fn new() -> Map {
        let counters = regions();
        let seen = counters.iter().map(|c| vec![0; c.len()]).collect();
        Map { counters, seen }
    }

    pub fn edges(&self) -> usize {
        self.counters.iter().map(|c| c.len()).sum()
    }

    /// Edges seen at least once.
    pub fn covered(&self) -> usize {
        self.seen.iter().flatten().filter(|&&b| b != 0).count()
    }

    pub fn reset(&mut self) {
        for c in &mut self.counters {
            c.fill(0);
        }
    }

    /// After an input ran: did it reach a new edge or a new bucket?
    pub fn novel(&mut self) -> bool {
        let mut new = false;
        for (c, s) in self.counters.iter().zip(&mut self.seen) {
            for (&n, b) in c.iter().zip(s.iter_mut()) {
                if n != 0 {
                    let k = bucket(n);
                    if *b & k == 0 {
                        *b |= k;
                        new = true;
                    }
                }
            }
        }
        new
    }
}
