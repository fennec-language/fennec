//! The sieve of Eratosthenes, the twin of `sieve.fen`.

fn count_primes(limit: usize) -> i64 {
    let mut composite = vec![0_i64; limit + 1];
    let mut count = 0;
    for n in 2..=limit {
        if composite[n] == 0 {
            count += 1;
            let mut multiple = n * n;
            while multiple <= limit {
                composite[multiple] = 1;
                multiple += n;
            }
        }
    }
    count
}

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
// `fennec-bench` builds it with `--cfg system_allocator` too, on the system's, for reference.
#[cfg(not(system_allocator))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let started = std::time::Instant::now();
    for _ in 0..8 { println!("{}", count_primes(std::hint::black_box(5_000_000))); }
    if std::env::args().len() > 1 {
        println!("kernel-ns {}", started.elapsed().as_nanos());
    }
}
