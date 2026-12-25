#!/bin/bash
# lsr.sh: every kernel as it is (n) and with other choices for loop strength reduction (l, c, p, d), beside Rust (r)
W=/tmp/tr; mkdir -p $W/twin $W/llvm $W/n $W/s $W/bin; lscpu | grep -E "Model name|L2|L3"; nproc
C=""; [ "$(uname -m)" = x86_64 ] && C="-C target-cpu=x86-64-v3"
rt() { cargo rustc -q --release --locked -p fennec-runtime $2 --target-dir target/$3 --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1 || exit 1; cp target/$3/release/libfennec_runtime.a $W/$1/$4.a; cp "$(ls -t target/$3/release/deps/fennec_runtime-*.bc | head -1)" $W/$1/$4.bc; }
if [ -z "$SKIP_BUILD" ]; then
 cargo --version
 cargo build --release --locked -p fennec -q || exit 1; cp target/release/fennec $W/n/
 (rt n "" one libfennec_runtime) & (rt n "--features threads" thr libfennec_runtime_threads) & wait
else
 cp target/fast/release/fennec target/fast/release/libfennec_runtime* $W/n/
fi
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 $C" cargo build --release --locked --quiet --manifest-path bench/twin-alloc/Cargo.toml --target-dir $W/twin
D=$W/twin/release/deps; M=$(ls $D/libmimalloc-*.rlib | head -1)
B=$(dirname "$(find "$(rustc --print sysroot)" -name llc | head -1)")
for t in $B/*; do ln -sf $t $W/llvm/; done; rm $W/llvm/llc
printf '#!/bin/bash\nexec %s/llc $LLC_EXTRA "$@"\n' $B > $W/llvm/llc; chmod +x $W/llvm/llc
K="$(cd bench/kernels; ls *.fen | sed 's/.fen$//')"
one() { k=$1; export FENNEC_NO_DAEMON=1
 rustc --edition 2024 -C lto=fat -C opt-level=3 -C codegen-units=1 -C panic=abort -C debug-assertions=no $C -C overflow-checks=on --extern mimalloc=$M -L dependency=$D --check-cfg "cfg(system_allocator)" --crate-name $k -o $W/bin/$k.r bench/kernels/$k.rs 2>&1 | grep -A5 ^error
 for v in n; do FENNEC_HOME=$W/home.$v $W/$v/fennec build --release bench/kernels/$k.fen -o $W/bin/$k.$v </dev/null 2>&1 | grep -v built; done
 v() { FENNEC_HOME=$W/home.$1 LLC_EXTRA=$2 FENNEC_LLVM_BIN=$W/llvm $W/n/fennec build --release bench/kernels/$k.fen -o $W/bin/$k.$1 </dev/null 2>&1 | grep -v built; }
 v l -disable-lsr; v c -lsr-setupcost-depth-limit=0; v p -lsr-preferred-addressing-mode=postindexed; v d -lsr-drop-solution; }
export -f one; export W C D M; printf '%s\n' $K | xargs -P 4 -I{} bash -c 'one {}'
python3 trial/lsr.py $W/bin $K
