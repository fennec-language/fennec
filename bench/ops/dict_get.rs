//! The twin of `dict_get.fen`, done the idiomatic way: `counts.get(key)` on a dict of 16 str keys.

use std::collections::HashMap;
use std::hint::black_box;

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
// `fennec-bench` builds it with `--cfg system_allocator` too, on the system's, for reference.
#[cfg(not(system_allocator))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let ops = black_box(20_000_i64);
    let shift = black_box(0_i64);
    let keys: Vec<String> = (shift..shift + 16).map(|i| format!("key-{i}")).collect();
    let counts: HashMap<String, i64> = keys.iter().cloned().zip(shift..).collect();
    let mut total: i64 = 0;
    for at in 0..ops {
        total += counts.get(&keys[((at + shift) * 7 % 16) as usize]).copied().unwrap_or(0);
    }
    println!("{total}");
}
