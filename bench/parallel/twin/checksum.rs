//! The twin of `checksum.fen`: the same stirring, added up by rayon.

use rayon::prelude::*;

#[expect(dead_code, reason = "each twin uses only its own kernel's part of what they share")]
mod kernels;

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    println!("{}", (0..2_000_000).into_par_iter().map(kernels::stirred).sum::<i64>());
}
