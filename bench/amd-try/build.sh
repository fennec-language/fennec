#!/bin/bash
set -e
X=$1; mkdir -p "$X"
O="-C opt-level=3 -C codegen-units=1 -C panic=abort -C debug-assertions=no -C target-cpu=x86-64-v3"
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 -C target-cpu=x86-64-v3" cargo build --release --locked --quiet --manifest-path bench/twin-alloc/Cargo.toml --target-dir "$X/twin-alloc"
D=$X/twin-alloc/release/deps; M=$(ls "$D"/libmimalloc-*.rlib | head -1)
cp bench/kernels/sieve.fen bench/kernels/sieve.rs "$X"; cp bench/amd-try/*.fen bench/amd-try/*.rs "$X"
for n in sieve sieve8 make; do
  rustc --edition 2024 -C lto=fat $O -C overflow-checks=on --extern mimalloc="$M" -L dependency="$D" --check-cfg "cfg(system_allocator)" -o "$X/$n.r" "$X/$n.rs"
  ./target/release/fennec build --release "$X/$n.fen" -o "$X/$n.n"
done
./target/release/fennec build --release bench/realworld/graph.fen -o "$X/graph.n"
(cd bench/realworld/twin && cargo build --release --quiet --target-dir "$X/twin" --bin graph) && cp "$X/twin/release/graph" "$X/graph.r"
