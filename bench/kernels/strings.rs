//! Building a long string piece by piece, then scanning it: the twin of `strings.fen`.

// The allocator Fennec's programs use, so the two sides differ only in their own code (#2934).
// `fennec-bench` builds it with `--cfg system_allocator` too, on the system's, for reference.
#[cfg(not(system_allocator))]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    let started = std::time::Instant::now();
    let mut text = String::new();
    for i in 0..std::hint::black_box(2_000_000) {
        text += if i % 3 == 0 { "fennec " } else { "fox " };
    }
    let spaces = text.chars().filter(|&c| c == ' ').count();
    println!("{} {}", text.len(), spaces);
    if std::env::args().len() > 1 {
        println!("kernel-ns {}", started.elapsed().as_nanos());
    }
}
