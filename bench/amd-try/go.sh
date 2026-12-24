#!/bin/bash
set -e
X=$1; mkdir -p "$X"
O="-C opt-level=3 -C codegen-units=1 -C panic=abort -C debug-assertions=no -C overflow-checks=on -C target-cpu=x86-64-v3"
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 -C target-cpu=x86-64-v3" cargo build --release --locked --quiet --manifest-path bench/twin-alloc/Cargo.toml --target-dir "$X/twin-alloc"
D=$X/twin-alloc/release/deps; M=$(ls "$D"/libmimalloc-*.rlib | head -1)
rustc --edition 2024 -C lto=fat $O --extern mimalloc="$M" -L dependency="$D" -o "$X/s.r" bench/amd-try/sieve_t.rs
./target/release/fennec build --release bench/amd-try/sieve_t.fen -o "$X/s.n"
lscpu | grep -E 'Model name|L2|L3'
python3 - "$X" <<'P'
import subprocess, sys, re
x = sys.argv[1]
runs = {"fennec": [x+"/s.n"], "rust": [x+"/s.r"], "rust, 6 words in": [x+"/s.r", "x", "6"], "rust, thread": [x+"/s.r", "thread"], "rust, thread, 6 words in": [x+"/s.r", "thread", "6"]}
got = {k: [] for k in runs}
for _ in range(15):
    for k, c in runs.items():
        got[k].append([int(n) for n in re.findall(r"\d+", subprocess.run(c, capture_output=True, text=True).stdout)[1:]])
for k, rows in got.items():
    cols = list(zip(*rows))
    print(f"{k:26} best {[min(c) for c in cols]} middle {[sorted(c)[len(c)//2] for c in cols]}")
P
