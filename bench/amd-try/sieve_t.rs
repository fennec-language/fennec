#[inline(never)]
fn count_primes(limit: usize, head: usize) -> i64 {
    let mut whole = vec![0_i64; limit + 1 + head];
    let composite = &mut whole[head..];
    let mut count = 0;
    for n in 2..=limit {
        if composite[n] == 0 {
            count += 1;
            let mut multiple = n * n;
            while multiple <= limit { composite[multiple] = 1; multiple += n; }
        }
    }
    count
}
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
fn run(head: usize) {
    let (mut total, mut times) = (0, vec![]);
    for _ in 0..6 {
        let started = std::time::Instant::now();
        total += count_primes(std::hint::black_box(5_000_000), std::hint::black_box(head));
        times.push(started.elapsed().as_micros());
    }
    println!("{total} {times:?}");
}
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let head = args.get(2).map_or(0, |n| n.parse().unwrap());
    match args.get(1).map(String::as_str) {
        Some("thread") => std::thread::Builder::new().stack_size(1 << 30).spawn(move || run(head)).unwrap().join().unwrap(),
        _ => run(head),
    }
}
