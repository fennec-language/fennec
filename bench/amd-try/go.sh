#!/bin/bash
set -e
X=$1; mkdir -p "$X"
O="-C opt-level=3 -C codegen-units=1 -C panic=abort -C debug-assertions=no -C overflow-checks=on -C target-cpu=x86-64-v3"
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 -C target-cpu=x86-64-v3" cargo build --release --locked --quiet --manifest-path bench/twin-alloc/Cargo.toml --target-dir "$X/twin-alloc"
D=$X/twin-alloc/release/deps; M=$(ls "$D"/libmimalloc-*.rlib | head -1)
rustc --edition 2024 -C lto=fat $O --extern mimalloc="$M" -L dependency="$D" -o "$X/first" bench/amd-try/first.rs
lscpu | grep -E 'Model name|L2|L3|Thread'; uname -r
python3 bench/amd-try/first.py "$X/first" 16
TMPDIR="$RUNNER_TEMP" ./target/release/fennec-bench realworld --runs 10 --markdown real.md
cat real.md
