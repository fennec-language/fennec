#!/bin/bash
# grep_tool's parts on a Mac against Rust's.
set -e
cargo --version # alone, so one process installs the toolchain
x=; [ "$RUNNER_OS" = Windows ] && x=.exe
cpu=(-C target-cpu=x86-64-v3); [ "$(uname -m)" = arm64 ] && cpu=()
cargo build --release --locked -p fennec -p fennec-runtime & a=$!
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 ${cpu[*]}" cargo build --release --locked --manifest-path bench/twin-alloc/Cargo.toml --target-dir target/twin-alloc & b=$!
wait $a; wait $b
runtimes() {
cargo rustc --release --locked -p fennec-runtime --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1 & a=$!
cargo rustc --release --locked -p fennec-runtime --features threads --target-dir target/threads --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1 & b=$!
wait $a; wait $b
cp "$(find target/release/deps -name 'fennec_runtime-*.bc' -print -quit)" target/release/libfennec_runtime.bc
cp target/threads/release/libfennec_runtime.a target/release/libfennec_runtime_threads.a
cp "$(find target/threads/release/deps -name 'fennec_runtime-*.bc' -print -quit)" target/release/libfennec_runtime_threads.bc
}
runtimes
o=target/t; mkdir -p $o
d=target/twin-alloc/release/deps; m=$(ls $d/libmimalloc-*.rlib | head -1)
twin() { rustc --edition 2024 -C lto=fat -C opt-level=3 -C codegen-units=1 -C panic=abort -C overflow-checks=on "${cpu[@]}" --extern mimalloc=$m -L dependency=$d "${@:3}" $1 -o $2; }
# grep_tool by part: making the tree, walking it, opening its files, and the rest, with the folder narrowed and with the whole disk.
rustc --edition 2024 --crate-type rlib --crate-name fennec_re -C opt-level=3 -C codegen-units=1 -C panic=abort "${cpu[@]}" -o target/libfennec_re.rlib crates/re/src/lib.rs
twin trial/phase.rs $o/phase_rust$x --extern fennec_re=target/libfennec_re.rlib
./target/release/fennec build --release trial/phase.fen -o $o/phase$x </dev/null
# The same program with the runtime as it was before the change.
git apply trial/before.patch
cargo build --release --locked -p fennec -p fennec-runtime
runtimes
./target/release/fennec build --release trial/phase.fen -o $o/before$x </dev/null
cmp $o/phase$x $o/before$x && { echo "the two are the same"; exit 1; }
mkdir -p target; for turn in 1 2 3; do $(command -v python3 || command -v python) trial/phases.py 20 $o/phase$x $o/phase_rust$x $o/before$x | sed 's/^/PHASE /'; done
if [ "$RUNNER_OS" = macOS ]; then python3 - <<'K'
import os,time,ctypes
c=ctypes.CDLL(None); root=os.path.abspath('target/bench-grep-tool'); os.makedirs(root+'/a/b',exist_ok=True); open(root+'/a/b/f','w').write('x'*2300)
def go(label,f,n=5000):
    f(); b=1e9
    for _ in range(5):
        a=time.perf_counter()
        for _ in range(n//5): f()
        b=min(b,(time.perf_counter()-a)/(n//5)*1e6)
    print(f'MICRO {label}: {b:.2f} us')
go('nothing (getpid)',os.getpid); go('getcwd',os.getcwd); go('stat a file',lambda: os.stat(root+'/a/b/f')); go('open and close the root',lambda: os.close(os.open(root,os.O_RDONLY|os.O_DIRECTORY)))
d=os.open(root,os.O_RDONLY|os.O_DIRECTORY); e=os.open(root+'/a/b',os.O_RDONLY|os.O_DIRECTORY)
go('fstat',lambda: os.fstat(d)); go('open and close a/b beneath the root',lambda: os.close(os.open('a/b',os.O_RDONLY|os.O_DIRECTORY,dir_fd=d))); go('open and close a file beneath it',lambda: os.close(os.open('f',os.O_RDONLY,dir_fd=e))); go('open and close it by its whole path',lambda: os.close(os.open(root+'/a/b/f',os.O_RDONLY)))
def whole():
    f=os.open(root+'/a/b/g.partial',os.O_WRONLY|os.O_CREAT|os.O_EXCL,0o600); os.write(f,b'x'*2300); os.close(f); os.rename(root+'/a/b/g.partial',root+'/a/b/g')
go('write beside and rename',whole,1000)
K
fi
