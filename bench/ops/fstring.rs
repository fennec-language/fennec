//! The twin of `fstring.fen`, done the idiomatic way: `f"user-{at}"`, an f-string with one int.

use std::hint::black_box;

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
// `fennec-bench` builds it with `--cfg system_allocator` too, on the system's, for reference.
#[cfg(not(system_allocator))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let ops = black_box(20_000_i64);
    let shift = black_box(0_i64);
    let mut total: i64 = 0;
    for at in 0..ops {
        let text = format!("user-{}", at + shift);
        total += text.len() as i64;
    }
    println!("{total}");
}
