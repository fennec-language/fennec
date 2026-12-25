#!/bin/bash
# vary.sh: times id_maps and others with other amounts of small pages, and physics compiled in other ways
W=/tmp/tr; mkdir -p $W/twin $W/llvm; lscpu | grep -E "Model name|L1d|L2|L3"; nproc; uname -r; cat /sys/kernel/mm/transparent_hugepage/enabled
grep . /sys/kernel/mm/transparent_hugepage/hugepages-*/enabled
C=""; [ "$(uname -m)" = x86_64 ] && C="-C target-cpu=x86-64-v3"
if [ -z "$SKIP_BUILD" ]; then
 python3 - <<'P'
p='crates/runtime/src/lib.rs'; s=open(p).read()
a='    const SMALL_PAGES: usize = 4 << 20;\n'; assert a in s
s=s.replace(a,'').replace('fn start_in_small_pages() {\n','fn start_in_small_pages() {\n    #[expect(non_snake_case)]\n    let SMALL_PAGES: usize = std::env::var("FN_SMALL").ok().and_then(|v| v.parse::<usize>().ok()).unwrap_or(4096) << 10;\n',1).replace('madvise(start, SMALL_PAGES, NOT_HUGE);','if SMALL_PAGES > 0 { madvise(start, SMALL_PAGES, NOT_HUGE); }')
open(p,'w').write(s)
P
 cargo --version
 cargo build --release --locked -p fennec -p fennec-runtime -q || exit 1
 cargo rustc -q --release --locked -p fennec-runtime --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1 || exit 1
 cp "$(ls -t target/release/deps/fennec_runtime-*.bc | head -1)" target/release/libfennec_runtime.bc
fi
F=${FENNEC:-./target/release/fennec}
RUSTFLAGS="-C embed-bitcode=yes -C codegen-units=1 $C" cargo build --release --locked --quiet --manifest-path bench/twin-alloc/Cargo.toml --target-dir $W/twin
D=$W/twin/release/deps; M=$(ls $D/libmimalloc-*.rlib | head -1)
printf 'def main(stdout: Stdout):\n    stdout.print("hello")\n' > $W/hello.fen
for k in id_maps struct_keys dicts json binary_trees physics; do
 rustc --edition 2024 -C lto=fat -C opt-level=3 -C codegen-units=1 -C panic=abort -C debug-assertions=no $C -C overflow-checks=on --extern mimalloc=$M -L dependency=$D --check-cfg "cfg(system_allocator)" --crate-name $k -o $W/$k.r bench/kernels/$k.rs 2>&1 | grep -A5 ^error
 $F build --release bench/kernels/$k.fen -o $W/$k.n </dev/null 2>&1 | grep -v built
done
$F build --release $W/hello.fen -o $W/hello.n </dev/null 2>&1 | grep -v built
B=$(dirname "$(find "$(rustc --print sysroot)" -name llc | head -1)")
for t in $B/*; do ln -sf $t $W/llvm/; done; rm $W/llvm/llc $W/llvm/opt
printf '#!/bin/bash\nexec %s/llc $LLC_EXTRA "$@"\n' $B > $W/llvm/llc
cat > $W/llvm/opt <<P
#!/bin/bash
$B/opt "\$@" || exit 1
o=""; p=""; for a in "\$@"; do [ "\$p" = -o ] && o="\$a"; p="\$a"; done
if [ -n "\$OEQ" ]; then $B/llvm-dis "\$o" -o "\$o.ll" && sed -i -E 's/fcmp ueq double (%[^ ]+), 0\.0+e\+00/fcmp oeq double \1, 0.000000e+00/' "\$o.ll" && $B/llvm-as "\$o.ll" -o "\$o"; fi
P
chmod +x $W/llvm/llc $W/llvm/opt
v() { n=$1; shift; env FENNEC_NO_DAEMON=1 FENNEC_LLVM_BIN=$W/llvm FENNEC_HOME=$(mktemp -d) "$@" $F build --release bench/kernels/physics.fen -o $W/physics.$n </dev/null 2>&1 | grep -v built; }
v same A=1; v nolsr LLC_EXTRA=-disable-lsr; v oeq OEQ=1; v oeqnolsr OEQ=1 LLC_EXTRA=-disable-lsr; v align LLC_EXTRA=-align-loops=64
if [ "$(uname -m)" = aarch64 ]; then v n2 LLC_EXTRA=-mcpu=neoverse-n2; else v n2 LLC_EXTRA=-mtune=znver3; fi
python3 trial/vary.py $W
