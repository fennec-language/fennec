#!/bin/bash
# Why the game server and the graph program are slow on a Mac: times by variant, then samples of where they are.
set -e
cargo --version # alone, so one process installs the toolchain
cargo build --release --locked -p fennec -p fennec-runtime &
RUSTFLAGS="-C target-cpu=native" cargo build --release --locked --manifest-path bench/realworld/twin/Cargo.toml --target-dir target/twin & wait %1; wait %2
cargo rustc --release --locked -p fennec-runtime --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1
cp "$(find target/release/deps -name 'fennec_runtime-*.bc' -print -quit)" target/release/libfennec_runtime.bc
cargo rustc --release --locked -p fennec-runtime --features threads --target-dir target/threads --crate-type staticlib -- --emit=llvm-bc,link -C lto=fat -C codegen-units=1
cp target/threads/release/libfennec_runtime.a target/release/libfennec_runtime_threads.a
cp "$(find target/threads/release/deps -name 'fennec_runtime-*.bc' -print -quit)" target/release/libfennec_runtime_threads.bc
o=target/t; mkdir -p $o; g=bench/realworld/game_server.fen
sed 's/^SAVE_EVERY = 30/SAVE_EVERY = 100000/' $g > $o/nosave.fen
python3 - <<'P'
s=open('bench/realworld/game_server.fen').read()
a=s.replace("for monster in parallel(\n            world.monsters,\n        )","for monster in world.monsters").replace("for avatar in parallel(world.avatars)]","for avatar in world.avatars]")
assert a.count("parallel(")==s.count("parallel(")-2, a.count("parallel(")
open('target/t/plain.fen','w').write(a)
open('target/t/long.fen','w').write(s.replace("TICKS = 240","TICKS = 2400"))
P
cp $g $o/game.fen; cp bench/realworld/graph.fen $o/
for p in game nosave plain long graph; do ./target/release/fennec build --release --symbols $o/$p.fen -o $o/$p </dev/null; done
R=target/twin/release; export TMPDIR=${RUNNER_TEMP:-/tmp}
sysctl -n hw.ncpu machdep.cpu.brand_string 2>/dev/null || true
for turn in 1 2; do python3 trial/time.py 12 game=$o/game nosave=$o/nosave plain=$o/plain "one=FENNEC_THREADS=1 $o/game" "two=FENNEC_THREADS=2 $o/game" "six=FENNEC_THREADS=6 $o/game" rust=$R/game_server graph=$o/graph graph-rust=$R/graph; done
if command -v sample >/dev/null; then
  $o/long >/dev/null & pid=$!; sleep 1; sample $pid 2 1 -file $o/s.txt >/dev/null 2>&1 || true; kill $pid 2>/dev/null || true
  sed -n '/Sort by top of stack/,/Binary Images/p' $o/s.txt | head -60 | sed 's/^/SAMPLE /'
  sed -n '/Call graph/,/Total number/p' $o/s.txt | cut -c1-170 | awk '{for(i=1;i<=NF;i++) if($i ~ /^[0-9]+$/){ if($i>=60) print "TREE " $0; break}}' | head -220
  for p in $o/graph $R/graph; do for i in 1 2 3 4 5 6; do $p >/dev/null & sample $! 1 1 -mayDie -file $o/g.txt >/dev/null 2>&1 || true; sed -n '/Sort by top of stack/,/Binary Images/p' $o/g.txt | head -8 | sed "s/^/GRAPH $(basename $(dirname $p)) /"; done; done
fi
