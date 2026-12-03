//! Counting keys in a hash map with Rust's default hash, SipHash, which resists attacks that
//! Fennec's dicts don't try to. Shown beside `dicts`, and never enforced.

use std::collections::HashMap;

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
// `fennec-bench` builds it with `--cfg system_allocator` too, on the system's, for reference.
#[cfg(not(system_allocator))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let started = std::time::Instant::now();
    let mut counts: HashMap<i64, i64> = HashMap::new();
    for i in 0..std::hint::black_box(2_000_000_i64) {
        *counts.entry(i * 7919 % 10_007).or_insert(0) += 1;
    }
    println!("{} {} {}", counts.len(), counts[&0], counts[&10_006]);
    if std::env::args().len() > 1 {
        println!("kernel-ns {}", started.elapsed().as_nanos());
    }
}
