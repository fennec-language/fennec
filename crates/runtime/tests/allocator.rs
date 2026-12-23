//! The allocator's settings fixed when it's built, read back from a process that uses it.

/// Does nothing but use the runtime, whose allocator mimalloc is: a process to start, for mimalloc to
/// say its settings.
#[test]
fn starts() {
    assert_ne!(fennec_runtime::SYMBOLS.len(), 0);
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
fn blocks_of_many_sizes_lie_close_together() {
    let blocks: Vec<Vec<u8>> = (1..=10).map(|size| Vec::with_capacity(50_000 + size * 50_000)).collect();
    let addresses = || blocks.iter().map(|block| block.as_ptr().addr());
    let (first, last) = (addresses().min().unwrap(), addresses().max().unwrap());
    assert!(last - first < 8 * 1024 * 1024, "ten blocks were spread over {} KB", (last - first) / 1024);
}
