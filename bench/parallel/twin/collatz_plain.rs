//! The twin of `collatz_plain.fen`: plain Rust on one thread, with no rayon.

#[expect(dead_code, reason = "each twin uses only its own kernel's part of what they share")]
mod kernels;

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let counts: Vec<i64> = (1..=1_000_000).map(kernels::steps).collect();
    println!("{}", kernels::collatz_line(&counts));
}
