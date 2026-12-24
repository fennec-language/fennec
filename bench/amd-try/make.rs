fn made(limit: usize) -> i64 {
    let composite = vec![0_i64; limit + 1];
    let mut total = 0;
    let mut at = 0;
    while at <= limit {
        total += std::hint::black_box(&composite)[at];
        at += 512;
    }
    total
}
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
fn main() {
    println!("{}", made(std::hint::black_box(5_000_000)));
}
