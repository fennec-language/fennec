// first MODE WORK: times WORK four times, on main or on a thread started one way or another.
use std::hint::black_box;
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
unsafe extern "C" {
    fn sched_getcpu() -> i32;
    fn sched_setaffinity(pid: i32, size: usize, mask: *const u64) -> i32;
    fn sched_getaffinity(pid: i32, size: usize, mask: *mut u64) -> i32;
    fn getrusage(who: i32, out: *mut i64) -> i32;
}
fn cpu() -> i32 { unsafe { sched_getcpu() } }
#[inline(never)]
fn sieve(limit: usize) -> i64 {
    let mut composite = vec![0_i64; limit + 1];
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
#[inline(never)]
fn alu() -> i64 { let mut x = 7_u64; for _ in 0..8_000_000 { x = black_box(x.wrapping_mul(6364136223846793005).rotate_left(7) ^ 5); } x as i64 }
#[inline(never)]
fn small() -> i64 { let mut held = vec![0_i64; 20_001]; let mut t = 0; for r in 0..200 { for n in 2..160 { let mut m = n * n; while m <= 20_000 { held[m] += r; m += n; } } t += held[r as usize]; } t }
#[inline(never)]
fn touch() -> i64 { let mut held = vec![0_i64; 5_000_000]; for (i, h) in held.iter_mut().enumerate() { *h = black_box(i as i64); } held[77] }
#[inline(never)]
fn copies(from: &[i64]) -> i64 { let mut t = 0; for i in 0..from.len() { t += from[(i * 7919) % from.len()]; } t }
fn usage() -> [i64; 18] { let mut out = [0_i64; 18]; unsafe { getrusage(1, out.as_mut_ptr()) }; out }
fn run(work: &str) {
    let (mut times, mut total) = (vec![], 0);
    let (from, before) = (cpu(), usage());
    let mut after = before;
    for pass in 0..4 {
        let started = std::time::Instant::now();
        total ^= match work { "sieve" => sieve(black_box(5_000_000)), "alu" => alu(), "small" => small(), "touch" => touch(), _ => copies(&vec![1; 4_000_000]) };
        times.push(started.elapsed().as_micros() as i64);
        if pass == 0 { after = usage(); }
    }
    let us = |u: &[i64; 18], at: usize| u[at] * 1_000_000 + u[at + 1];
    // first pass's four times, then user, system, minor faults, waits, taken off, and where it ran
    println!("{times:?} {} {} {} {} {} {from} {}", us(&after, 0) - us(&before, 0), us(&after, 2) - us(&before, 2), after[8] - before[8], after[16] - before[16], after[17] - before[17], cpu());
    black_box(total);
}
fn pin(cpu: i32) { let mask = 1_u64 << cpu; unsafe { sched_setaffinity(0, 8, &mask) }; }
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let work = args[2].clone();
    let started = |stack: usize, before: Box<dyn FnOnce() + Send>| {
        let work = work.clone();
        std::thread::Builder::new().stack_size(stack).spawn(move || { before(); run(&work) }).unwrap()
    };
    let here = cpu();
    match args[1].as_str() {
        "main" => run(&work),
        "main-waits" => { std::thread::sleep(std::time::Duration::from_millis(3)); run(&work) }
        "main-moves" => { pin((here + 2) % 4); run(&work) }
        "main-and-idle" => { let t = std::thread::spawn(std::thread::park); run(&work); t.thread().unpark(); t.join().unwrap() }
        "thread" => started(1 << 30, Box::new(|| {})).join().unwrap(),
        "thread-2MB" => started(2 << 20, Box::new(|| {})).join().unwrap(),
        "thread-here" => { let mut all = 0_u64; unsafe { sched_getaffinity(0, 8, &mut all) }; pin(here); let t = started(1 << 30, Box::new(|| {})); t.join().unwrap() }
        "thread-after-one" => { std::thread::spawn(|| {}).join().unwrap(); run(&work) }
        _ => panic!(),
    }
}
