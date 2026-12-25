#!/bin/bash
# run.sh KERNEL...: times each kernel and its Rust twin on this machine, then says which instructions each waits at
W=/tmp/tr; mkdir -p $W/twin; lscpu | grep -E "Model name|L1d|L2|L3"; nproc
C=""; [ "$(uname -m)" = x86_64 ] && C="-C target-cpu=x86-64-v3"
if [ -z "$SKIP_BUILD" ]; then
 cargo --version
 cargo build --release --locked -p fennec -p fennec-runtime -q || exit 1
 cargo rustc -q --release --locked -p fennec-runtime --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1
 cp "$(ls -t target/release/deps/fennec_runtime-*.bc | head -1)" target/release/libfennec_runtime.bc
fi
F=${FENNEC:-./target/release/fennec}
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 $C" cargo build --release --locked --quiet --manifest-path bench/twin-alloc/Cargo.toml --target-dir $W/twin
D=$W/twin/release/deps; M=$(ls $D/libmimalloc-*.rlib | head -1)
for k in "$@"; do
 rustc --edition 2024 -C lto=fat -C opt-level=3 -C codegen-units=1 -C panic=abort -C debug-assertions=no $C -C overflow-checks=on --extern mimalloc=$M -L dependency=$D --check-cfg "cfg(system_allocator)" --crate-name $k -o $W/$k.r bench/kernels/$k.rs 2>&1 | grep -A5 ^error
 $F build --release --symbols bench/kernels/$k.fen -o $W/$k.n </dev/null 2>&1 | grep -v built
done
gcc -O2 -shared -fPIC -o $W/prof.so trial/prof.c -ldl -lpthread -lrt
python3 trial/where.py $W "$@"
