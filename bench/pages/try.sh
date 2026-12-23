#!/bin/bash
# Temporary: what a page fault costs here, and the kernels with different page setups.
set -u
cat /sys/kernel/mm/transparent_hugepage/enabled; uname -r; lscpu | grep -E "Model name|Hypervisor|L2|L3"
gcc -O2 -o /tmp/fault bench/pages/fault.c && /tmp/fault
mkdir -p /tmp/k; F=${F:-$PWD/target/release/fennec}
N="struct_keys dicts id_maps k_nucleotide json deltablue data_pipeline log_crunch binary_trees strings"
if [ "$(uname -m)" = x86_64 ]; then C="-C target-cpu=x86-64-v3"; else C=""; fi
O="-C opt-level=3 -C codegen-units=1 -C panic=abort $C"
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 $C" cargo build --release --locked --quiet --manifest-path bench/twin-alloc/Cargo.toml --target-dir /tmp/k/ta
D=/tmp/k/ta/release/deps; M=$(ls $D/libmimalloc-*.rlib | head -1)
printf 'def main(stdout: Stdout):\n    stdout.print("hi")\n' > /tmp/k/hello.fen; $F build --release /tmp/k/hello.fen -o /tmp/k/hello >/dev/null
echo 'fn main(){println!("hi")}' > /tmp/k/hello.rs; rustc $O /tmp/k/hello.rs -o /tmp/k/hello.r
for n in $N; do
  $F build --release bench/kernels/$n.fen -o /tmp/k/$n >/dev/null || echo FAIL $n
  rustc --edition 2024 -C lto=fat $O -C overflow-checks=on --extern mimalloc=$M -L dependency=$D --check-cfg "cfg(system_allocator)" --crate-name $n -o /tmp/k/$n.r bench/kernels/$n.rs 2>/dev/null || echo FAIL $n.rs
done
python3 bench/pages/race.py ${RUNS:-25} hello $N
