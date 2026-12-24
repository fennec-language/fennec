// stack MODE: times the sieve twice and an empty loop's worth of sums, on a stack made one way or another.
use std::hint::black_box;
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;
type Start = extern "C" fn(*mut u8) -> *mut u8;
unsafe extern "C" {
    fn mmap(at: *mut u8, size: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut u8;
    fn madvise(at: *mut u8, size: usize, advice: i32) -> i32;
    fn pthread_attr_init(attr: *mut u64) -> i32;
    fn pthread_attr_setstack(attr: *mut u64, at: *mut u8, size: usize) -> i32;
    fn pthread_create(out: *mut u64, attr: *const u64, start: Start, arg: *mut u8) -> i32;
    fn pthread_join(thread: u64, out: *mut *mut u8) -> i32;
}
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
fn run() {
    let mut times = vec![];
    for _ in 0..3 {
        let started = std::time::Instant::now();
        black_box(sieve(black_box(5_000_000)));
        times.push(started.elapsed().as_micros());
    }
    println!("{times:?}");
}
extern "C" fn go(_: *mut u8) -> *mut u8 { run(); std::ptr::null_mut() }
const RW: i32 = 3;
const PLAIN: i32 = 0x22 | 0x4000; // private, anonymous, no reserve
const STACK: i32 = 0x20000;
fn map(size: usize, prot: i32, flags: i32) -> *mut u8 { unsafe { mmap(std::ptr::null_mut(), size, prot, flags, -1, 0) } }
fn on(stack: *mut u8, size: usize) {
    let (mut attr, mut thread) = ([0_u64; 16], 0_u64);
    unsafe {
        assert_eq!(pthread_attr_init(attr.as_mut_ptr()), 0);
        assert_eq!(pthread_attr_setstack(attr.as_mut_ptr(), stack, size), 0);
        assert_eq!(pthread_create(&mut thread, attr.as_ptr(), go, std::ptr::null_mut()), 0);
        pthread_join(thread, std::ptr::null_mut());
    }
}
fn main() {
    let mode = std::env::args().nth(1).unwrap();
    let giga = 1_usize << 30;
    if let Some(megabytes) = mode.strip_prefix("glibc-") {
        let size = megabytes.parse::<usize>().unwrap() << 20;
        std::thread::Builder::new().stack_size(size).spawn(run).unwrap().join().unwrap();
        return;
    }
    match mode.as_str() {
        "main" => run(),
        "main-map" => { black_box(map(giga, RW, PLAIN | STACK)); run() }
        "main-map-touched" => { let at = map(giga, RW, PLAIN | STACK); unsafe { at.add(giga - 64).write_volatile(1) }; run() }
        "own" => on(map(giga, RW, PLAIN), giga),
        "own-small-pages" => { let at = map(giga, RW, PLAIN | STACK); unsafe { madvise(at, giga, 15) }; on(at, giga) }
        "own-odd" => { let at = map(giga + (3 << 20), RW, PLAIN | STACK); on(unsafe { at.add(1 << 20) }, giga) }
        "own-2-of-1024" => { let at = map(giga, RW, PLAIN); on(unsafe { at.add(giga / 2) }, 2 << 20) }
        _ => panic!(),
    }
}
