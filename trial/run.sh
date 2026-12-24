#!/bin/bash
# Times each part of grep_tool on Windows: Fennec with a narrowed folder, with the whole disk, and Rust.
set -e
cargo build --release --locked -p fennec -p fennec-runtime
cargo rustc --release --locked -p fennec-runtime --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1
cp "$(find target/release/deps -name 'fennec_runtime-*.bc' -print -quit)" target/release/libfennec_runtime.bc
O="-C opt-level=3 -C codegen-units=1 -C panic=abort -C debug-assertions=no -C target-cpu=x86-64-v3"
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 -C target-cpu=x86-64-v3" cargo build --release --locked --manifest-path bench/twin-alloc/Cargo.toml --target-dir target/twin
rustc --edition 2024 --crate-type rlib --crate-name fennec_re $O -o target/libfennec_re.rlib crates/re/src/lib.rs
D=target/twin/release/deps; M=$(ls $D/libmimalloc-*.rlib | head -1)
rustc --edition 2024 -C lto=fat $O -C overflow-checks=on --extern fennec_re=target/libfennec_re.rlib --extern mimalloc="$M" -L dependency=$D --check-cfg "cfg(system_allocator)" -o target/phase-rust.exe trial/phase.rs
./target/release/fennec build --release trial/phase.fen -o target/phase-fennec.exe
for turn in 1 2 3; do python trial/phases.py 15 target/phase-fennec.exe target/phase-rust.exe; done
cargo test --locked -p fennec-winfile 2>&1 | tail -20
cargo test --locked -p fennec-rt --lib -- limits:: stdlib::fs:: 2>&1 | grep -E "FAILED|failed|panicked|test result|error" | head -40
