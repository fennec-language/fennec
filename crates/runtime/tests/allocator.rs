//! The allocator's settings fixed when it's built, read back from a process that uses it.

/// Does nothing but use the runtime, whose allocator mimalloc is: a process to start, for mimalloc to
/// say its settings.
#[test]
fn starts() {
    assert_ne!(fennec_runtime::SYMBOLS.len(), 0);
}

/// Whether this process runs the test called `name` and no other. If not, one that does is started,
/// and has to pass. The tests of a process run at once and share its memory, so where one's blocks
/// lie depends on what the others have taken between them.
#[cfg(not(feature = "sanitize"))]
fn alone(name: &str) -> std::io::Result<bool> {
    const ALONE: &str = "FENNEC_TEST_ALONE";
    if std::env::var_os(ALONE).is_some() {
        return Ok(true);
    }
    let ran = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", name, "--test-threads=1"])
        .env(ALONE, "1")
        .output()?;
    let said = String::from_utf8_lossy(&ran.stdout);
    assert!(ran.status.success() && said.contains("1 passed"), "{said}");
    Ok(false)
}

/// mimalloc reserves its arenas 64 MiB at a time, as `.cargo/config.toml` builds it to.
#[test]
#[cfg(not(feature = "sanitize"))]
fn the_allocator_reserves_its_arenas_64_mib_at_a_time() -> std::io::Result<()> {
    let said = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "starts", "--test-threads=1"])
        .env("MIMALLOC_VERBOSE", "1")
        .output()?;
    let said = String::from_utf8_lossy(&said.stderr);
    assert!(said.contains("option 'arena_reserve': 65536 KiB"), "{said}");
    Ok(())
}

/// Blocks of 100 to 550 KB take the room they need, as `.cargo/config.toml` builds mimalloc to
/// give them: ten of ten sizes lie within 8 MB. Otherwise each size has a 4 MB page of its own, so
/// a list growing past them all, once, holds ten.
#[test]
#[cfg(not(feature = "sanitize"))]
fn blocks_of_many_sizes_lie_close_together() -> std::io::Result<()> {
    if !alone("blocks_of_many_sizes_lie_close_together")? {
        return Ok(());
    }
    let blocks: Vec<Vec<u8>> = (1..=10).map(|size| Vec::with_capacity(50_000 + size * 50_000)).collect();
    let addresses = || blocks.iter().map(|block| block.as_ptr().addr());
    let (first, last) = (addresses().min().unwrap(), addresses().max().unwrap());
    assert!(last - first < 8 * 1024 * 1024, "ten blocks were spread over {} KB", (last - first) / 1024);
    Ok(())
}

/// Big zeroed blocks, which a program's long lists and dicts are, each start at another place in a
/// page, a whole number of cache lines in: 64 KB is the smallest that does. Each is all its own,
/// from its first word to its last, and grows and goes back as any other.
#[test]
#[cfg(not(feature = "sanitize"))]
fn big_blocks_start_at_different_places_in_a_page() {
    const WORDS: usize = (64 << 10) / size_of::<u64>();
    let mut blocks: Vec<Vec<u64>> = (0..32).map(|more| vec![0; WORDS + more]).collect();
    let places: Vec<usize> = blocks.iter().map(|block| block.as_ptr().addr() % 4096).collect();
    assert!(places.iter().all(|place| place.is_multiple_of(64)), "{places:?}");
    assert_eq!(places.iter().collect::<std::collections::BTreeSet<_>>().len(), blocks.len(), "{places:?}");
    for (at, block) in (1..).zip(&mut blocks) {
        assert!(block.iter().all(|word| *word == 0));
        block.fill(at);
    }
    for (at, block) in (1..).zip(&mut blocks) {
        let long = block.len();
        block.resize(long * 3, at);
        assert!(block.iter().all(|word| *word == at), "block {at}");
    }
}

/// Small zeroed blocks lie together, wherever in a page that puts them.
#[test]
#[cfg(not(feature = "sanitize"))]
fn small_blocks_are_not_spread() -> std::io::Result<()> {
    if !alone("small_blocks_are_not_spread")? {
        return Ok(());
    }
    let blocks: Vec<Vec<u64>> = (0..1000).map(|_| vec![0; 8]).collect();
    let addresses = || blocks.iter().map(|block| block.as_ptr().addr());
    let (first, last) = (addresses().min().unwrap(), addresses().max().unwrap());
    assert!(last - first < 1024 * 1024, "1000 blocks of 64 bytes lie {} KB apart", (last - first) / 1024);
    Ok(())
}

/// A program's first 4 MB of memory come from Linux in small pages and the rest of its first arena
/// in huge ones, as Linux itself says of the memory: `nh` is where it was told not to give huge
/// pages, and `hg` where it was asked to. Linux built without huge pages has neither to say.
#[test]
#[cfg(all(target_os = "linux", not(feature = "sanitize")))]
fn a_program_starts_in_small_pages() -> std::io::Result<()> {
    if !std::path::Path::new("/sys/kernel/mm/transparent_hugepage").exists() {
        return Ok(());
    }
    fennec_runtime::fennec_aot_start();
    let said = std::fs::read_to_string("/proc/self/smaps")?;
    // Each stretch of memory: where it starts and ends, and what was said of its pages.
    let mut stretches: Vec<(usize, usize, bool, bool)> = Vec::new();
    for line in said.lines() {
        let Some((first, rest)) = line.split_once(' ') else { continue };
        if first == "VmFlags:" {
            if let Some((_, _, small, huge)) = stretches.last_mut() {
                (*small, *huge) =
                    (rest.split(' ').any(|flag| flag == "nh"), rest.split(' ').any(|flag| flag == "hg"));
            }
        } else if let Some((start, end)) = first.split_once('-')
            && let (Ok(start), Ok(end)) = (usize::from_str_radix(start, 16), usize::from_str_radix(end, 16))
        {
            stretches.push((start, end, false, false));
        }
    }
    let small_then_huge = stretches.windows(2).any(|pair| {
        let [(start, end, small, _), (next, _, _, huge)] = pair else { return false };
        *small && *huge && end - start == 4 << 20 && next == end
    });
    assert!(small_then_huge, "no 4 MB in small pages with huge ones after: {stretches:x?}");
    Ok(())
}
