//! The twin of `concat.fen`, done the idiomatic way: `head + body`, joining a 20-byte and a 30-byte str.

use std::hint::black_box;

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
// `fennec-bench` builds it with `--cfg system_allocator` too, on the system's, for reference.
#[cfg(not(system_allocator))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let ops = black_box(20_000_i64);
    let shift = black_box(0_i64);
    let heads: Vec<String> = (shift..shift + 16).map(|i| format!("HTTP/1.1 {} OK\r\n", 200 + i)).collect();
    let bodies: Vec<String> = (shift..shift + 16).map(|i| format!("{{\"id\": {i}, \"name\": \"fox-{i}\"}}")).collect();
    let mut total: i64 = 0;
    for at in 0..ops {
        let joined = [heads[((at + shift) % 16) as usize].as_str(), bodies[((at + shift + 3) % 16) as usize].as_str()].concat();
        total += joined.len() as i64;
    }
    println!("{total}");
}
