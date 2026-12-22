#!/usr/bin/env bash
# The runtime's tests under Miri, which runs Rust a step at a time and stops on undefined
# behavior: a read of memory that isn't there or isn't set, a borrow broken, a data race. Our own
# crates have almost no `unsafe`, but the crates under the runtime have plenty, and Miri checks
# theirs along every path our tests take.
#
#   .github/scripts/miri.sh report.md [shard/shards]
#
# Each test runs on its own, since Miri stops a whole test binary at the first thing it can't do,
# like calling into C. So each one gets an outcome: passed, undefined behavior, deadlock, can't
# run under Miri (and why), slower than its limit, or failed. With a shard, like `3/8`, it runs
# every eighth test from the third. It writes what didn't pass to the report and exits 1 for
# undefined behavior, a deadlock, a test that failed, or one too slow to run to its end: a test
# Miri lists and doesn't check is a silent skip. A test that can't pass under Miri is ignored there
# with its reason, `#[cfg_attr(miri, ignore = "...")]`, and one too slow is made smaller under
# `cfg(miri)`, keeping what it checks. What Miri can't run at all, a call into C or the system it
# doesn't have, is reported and doesn't fail it yet (#3105).
#
# What Miri can't run, and what checks it instead:
# - `fennec-parked`, whose one `unsafe` follows a task's yielder pointer. corosensei, which it's
#   built on, maps a guard page and switches stacks in assembly, neither of which Miri can do.
#   CI's `parked-sanitizers` job runs its tests under AddressSanitizer, told of each switch, and
#   ThreadSanitizer, on every pull request that changes it.
# - The runtime library's own `unsafe`: its exports by name, which the linker checks, and two
#   calls into the system, `exit` and Windows' `timeBeginPeriod`, that pass a number.
# - C: SQLite, mimalloc (so the runtime is built with `sanitize`, for the system's allocator), and
#   the cryptography under TLS. Running another process, and UDP.
# - On macOS only: kqueue, which the network and task tests wait on, and a few calls that Miri has
#   for Linux only. Run on Linux, as the nightly does, those tests run.
# - Floats: Miri gives a slightly different answer for a float function whose precision Rust
#   doesn't promise, like `powi`, so a test of exact bits that relies on one fails here.
#
# A test that spends its CPU time is slow: it runs again, once, with four times as much
# (MIRI_SLOW_SECONDS), so one near the limit, or one run again under Tree Borrows, which takes
# about twice as long (see below), still runs to its end. One that passes then counts as passed,
# and is named in the report. One still over is slow: it didn't run to its end, so nothing of it
# was checked, and it fails the shard as a failed test does. The limits stay: a slow test is made
# smaller under `cfg(miri)`, not given more time.
#
# MIRI_TOOLCHAIN names the nightly (the sanitizers' unless set), MIRI_SECONDS the CPU time each
# test gets (240 unless set), MIRI_SLOW_SECONDS what a slow one gets the second time (four times
# that unless set), MIRI_SEED a seed for Miri's choices of thread order and addresses, and
# MIRI_ONLY a pattern a test's name must match, as `grep -E` reads it, to try a few.
set -u
report=$1
shard=${2:-1/1}
toolchain=${MIRI_TOOLCHAIN:-nightly-2026-10-15}
seconds=${MIRI_SECONDS:-240}
slow_seconds=${MIRI_SLOW_SECONDS:-$((seconds * 4))}
only=${MIRI_ONLY:-}
first=${shard%/*}
shards=${shard#*/}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Isolation off, for the tests that read files and the clock. Leaks aren't undefined behavior, and
# a test may leave a thread waiting forever, or leak on purpose, so Miri isn't told to stop on them.
#
# Borrows are checked by Stacked Borrows, Miri's default, which is the stricter of its two models
# and the one our own code is held to. One report of it isn't ours: crossbeam-epoch, under
# crossbeam-deque, which the pool's workers steal work through, finds each participant from the
# entry it holds in a list by the entry's address (`Local::element_of`), a reference to the field
# taken as one to the struct around it. Stacked Borrows refuses that, as a tag made for the field's
# 8 bytes used for all of it (crossbeam-rs/crossbeam#545). Tree Borrows allows it, and the crossbeam
# maintainers hold that epoch is sound under Tree Borrows and check it that way. Once idle workers
# looked for work longer before they slept (#2401), epoch collected often enough under Miri that
# the pool's tests stopped there every night, with nothing of ours to fix.
#
# So a test whose every report of undefined behavior is that one, at `element_of`, runs again under
# Tree Borrows, and counts as passed only if that run is clean. Its report names #545 and says it
# was run again. Any other undefined behavior, or that one beside another, is still a failure, and
# so is the run again if it finds any.
#
# Miri says a machine has one core unless told, so the pool started one worker and ran a loop's
# ranges where it was called: the tests of ranges on workers failed, and the pool's cross-thread
# code went unchecked. It's told four, as CI's runners have.
flags="-Zmiri-disable-isolation -Zmiri-ignore-leaks -Zmiri-num-cpus=4"
[ -n "${MIRI_SEED:-}" ] && flags="$flags -Zmiri-seed=$MIRI_SEED"
tree_flags="$flags -Zmiri-tree-borrows"
export MIRIFLAGS="$flags"
miri() { cargo "+$toolchain" miri "$@"; }

# What runs: each package and test target, with the runtime's features.
targets=(
  "fennec-rt --lib"
  "fennec-runtime --lib"
  "fennec-runtime --test allocator"
)
miri setup > /dev/null || exit 1
for target in "${targets[@]}"; do
  # One word a field, as cargo reads them.
  # shellcheck disable=SC2086
  miri test --locked -q -p $target --features sanitize --no-run > /dev/null 2>&1 \
    || { echo "::error::$target didn't build for Miri"; miri test --locked -p $target --features sanitize --no-run; exit 1; }
  # A test marked ignored stays ignored here too. Each listing under `pipefail`, so one that fails
  # stops this: through a pipe, a target whose tests couldn't be listed went unchecked, while the
  # others ran.
  set -o pipefail
  # shellcheck disable=SC2086
  miri test --locked -q -p $target --features sanitize -- --list --ignored 2> "$work/said" \
    | sed -n 's/: test$//p' | sort > "$work/ignored" \
    || { echo "::error::$target's ignored tests couldn't be listed under Miri"; cat "$work/said"; exit 1; }
  # shellcheck disable=SC2086
  miri test --locked -q -p $target --features sanitize -- --list 2> "$work/said" \
    | sed -n 's/: test$//p' | sort | comm -23 - "$work/ignored" \
    | sed "s/^/$target|/" >> "$work/all" \
    || { echo "::error::$target's tests couldn't be listed under Miri"; cat "$work/said"; exit 1; }
  set +o pipefail
done
[ -n "$only" ] && { grep -E -e "$only" "$work/all" > "$work/only"; mv "$work/only" "$work/all"; }
awk -v first="$first" -v shards="$shards" '(NR - 1) % shards == first - 1' "$work/all" > "$work/mine"
total=$(wc -l < "$work/mine" | tr -d ' ')
echo "Miri: $total tests in shard $shard, $seconds s of CPU each, $slow_seconds s for a slow one the second time, with $MIRIFLAGS"
# None means the tests weren't listed, or MIRI_ONLY matched none: either way nothing was checked.
[ "$total" -gt 0 ] || { echo "::error::no tests to run under Miri in shard $shard"; exit 1; }

# The first line of a test's log that says why, without its `error: `.
why() { grep -m1 -E "$1" "$log" | sed -E 's/^ *(error: )?//' | cut -c1-200; }
# What a run of Miri that wrote `$log`, given `$2` seconds of CPU, and exited with `$1` came to,
# in `outcome` and `reason`.
classify() {
  local code=$1 limit=$2
  # Past its CPU time, Miri is stopped by SIGXCPU, and cargo says so: by name on macOS, but on
  # Linux only by its number, `(signal: 24)`. Looking for the name alone called every test the
  # limit stopped on Linux failed, the nightly's every night. Past the clock, `within.sh` stops it
  # and exits 124.
  if [ "$code" -eq 124 ] || grep -qE 'SIGXCPU|\(signal: 24[,)]' "$log"; then
    outcome=slow reason="over $limit s of CPU"
  # An exception, until rustix is upgraded: rustix 1.1.6 calls `assume_init` on a `stat` whose
  # spare fields the system isn't bound to set, which Miri's `fstatat` for macOS leaves unset, as
  # https://github.com/rust-lang/miri/issues/5553 settled it should. A Mac's kernel does zero them,
  # so no real run reads garbage. https://github.com/bytecodealliance/rustix/pull/1737 fixes it in
  # rustix, not yet released; https://github.com/fennec-language/fennec/issues/1773 takes this out
  # once a release with it is in Cargo.lock. On Linux, Miri has no `fstatat64` at all.
  elif grep -q 'apple::stat: at .st_[lq]spare' "$log"; then
    outcome=unsupported reason="rustix 1.1.6 assumes stat's spare fields are set (fennec#1773)"
  elif grep -q 'Undefined Behavior' "$log"; then
    outcome=UB reason=$(why 'Undefined Behavior')
  elif grep -q 'deadlocked' "$log"; then
    outcome=deadlock reason=$(why 'deadlock')
  elif [ "$code" -eq 0 ] && grep -q 'test result: ok. 1 passed' "$log"; then
    outcome=passed reason=
  elif grep -q 'unsupported operation' "$log"; then
    outcome=unsupported reason=$(why 'unsupported operation' | sed 's/^unsupported operation: //')
  else
    # Where it panicked and the line after, which says how; or else the first error.
    reason=$(grep -m1 -A1 "panicked at" "$log" | sed -E "s/^thread .[^']*. \([0-9]+\) //" | paste -sd " " - | cut -c1-200)
    outcome=failed reason=${reason:-$(why "^error")}
  fi
}
log="$work/log"
# It checks itself first: a read of freed memory has to be found, and called undefined behavior.
mkdir -p "$work/check/src"
printf '[package]\nname = "check"\nversion = "0.0.0"\nedition = "2024"\n[workspace]\n' > "$work/check/Cargo.toml"
printf 'fn main() {\n    let freed = vec![1_u8];\n    let at = freed.as_ptr();\n    drop(freed);\n    println!("{}", unsafe { *at });\n}\n' > "$work/check/src/main.rs"
# In a target of its own, gone with `$work`: built in a target kept from one run to the next, it was
# found built already, and run from the folder of the run that built it, which was gone.
(cd "$work/check" && CARGO_TARGET_DIR="$work/check/target" cargo "+$toolchain" miri run -q) > "$log" 2>&1
classify $? "$seconds"
if [ "$outcome" != UB ]; then
  echo "::error::Miri didn't find a read of freed memory, or this script didn't see it: it said $outcome"
  cat "$log"
  exit 1
fi
# Runs test `$name` of `$target` with `$1` seconds of CPU and Miri's flags `$2`, `$flags` unless
# given, and says what it came to.
run_one() {
  if [ "$target" = canary ]; then
    MIRIFLAGS=${2:-$flags} WITHIN_WALL=$(($1 * 3)) CARGO_TARGET_DIR="$work/check/target" .github/scripts/within.sh "$1" \
      cargo "+$toolchain" miri run -q --manifest-path "$work/check/Cargo.toml" > "$log" 2>&1
  else
    # shellcheck disable=SC2086
    MIRIFLAGS=${2:-$flags} WITHIN_WALL=$(($1 * 3)) .github/scripts/within.sh "$1" \
      cargo "+$toolchain" miri test --locked -q -p $target --features sanitize -- --exact "$name" > "$log" 2>&1
  fi
  classify $? "$1"
}
# Runs the test with `$1` flags, and if it's slow, once more with `slow_seconds`.
run_with_room() {
  run_one "$seconds" "$1"
  if [ "$outcome" = slow ] && [ "$slow_seconds" -gt "$seconds" ]; then
    echo "slow $name: again with $slow_seconds s"
    run_one "$slow_seconds" "$1"
    [ "$outcome" = passed ] && { longer=$((longer + 1)); echo "longer|$target|$name|" >> "$work/outcomes"; }
  fi
}
# Whether every report of undefined behavior in `$log` is crossbeam-epoch's at `Local::element_of`
# (crossbeam-rs/crossbeam#545), its first frame, with at least one.
only_epochs_element_of() {
  local reports at_element_of
  reports=$(grep -c 'error: Undefined Behavior' "$log")
  at_element_of=$(grep -cE '^ *0: <crossbeam_epoch::internal::Local as crossbeam_epoch::sync::list::IsElement<crossbeam_epoch::internal::Local>>::element_of *$' "$log")
  [ "$reports" -gt 0 ] && [ "$reports" -eq "$at_element_of" ]
}
passed=0 bad=0 longer=0 slow=0 epoch=0
: > "$work/outcomes"
# What test `$name` of `$target` came to, run as every test is: with room if it's slow, and under
# Tree Borrows if its only undefined behavior is crossbeam-epoch's. Kept for the report, counted,
# and for UB or a deadlock, said with all Miri said of it.
judge() {
  run_with_room "$flags"
  if [ "$outcome" = UB ] && only_epochs_element_of; then
    echo "UB $name: only crossbeam-epoch's element_of (crossbeam-rs/crossbeam#545), again under Tree Borrows"
    run_with_room "$tree_flags"
    [ "$outcome" = passed ] && { epoch=$((epoch + 1)); echo "epoch|$target|$name|" >> "$work/outcomes"; }
    [ "$outcome" = passed ] || reason="under Tree Borrows, after crossbeam-epoch's element_of (crossbeam-rs/crossbeam#545) under Stacked Borrows: $reason"
  fi
  [ "$outcome" = slow ] && slow=$((slow + 1))
  echo "$outcome|$target|$name|$reason" >> "$work/outcomes"
  case "$outcome" in
    passed) passed=$((passed + 1)) ;;
    UB | deadlock)
      bad=$((bad + 1))
      echo "::error::$name: $reason"
      # The whole of what Miri said, with where it happened, for a repro.
      sed -E -n '/Undefined Behavior|deadlock/,/^error: aborting/p' "$log" | head -80
      ;;
    failed)
      bad=$((bad + 1))
      echo "::error::$name failed under Miri: $reason"
      ;;
    slow)
      bad=$((bad + 1))
      echo "::error::$name didn't run to its end under Miri, $reason: make it smaller under \`cfg(miri)\`"
      ;;
  esac
  echo "$outcome $name"
}
while IFS='|' read -r target name; do
  judge
done < "$work/mine"
# The weekly canaries plant one test more, `MIRI_CANARY`: the self-check's read of freed memory,
# judged as the shard's tests are, Tree Borrows rerun and all, so the shard has to fail with it in
# its report. `run_one` runs it for the target `canary`.
if [ -n "${MIRI_CANARY:-}" ]; then
  target=canary name="the planted read of freed memory"
  judge
fi

{
  echo "## Miri, shard $shard"
  echo
  echo "$passed of $total tests passed, with \`$flags\`: $longer of them with $slow_seconds s of CPU, past $seconds s, and $epoch of them again with \`-Zmiri-tree-borrows\`, as their only undefined behavior under Stacked Borrows was crossbeam-epoch's \`Local::element_of\` (crossbeam-rs/crossbeam#545). $slow slow, not run to their end."
  for outcome in UB deadlock failed slow unsupported longer epoch; do
    count=$(grep -c "^$outcome|" "$work/outcomes")
    [ "$count" -eq 0 ] && continue
    echo
    case "$outcome" in
      longer) echo "### passed with $slow_seconds s: $count" ;;
      epoch) echo "### passed under Tree Borrows, run again after crossbeam-epoch's element_of (crossbeam-rs/crossbeam#545): $count" ;;
      *) echo "### $outcome: $count" ;;
    esac
    echo
    grep "^$outcome|" "$work/outcomes" | while IFS='|' read -r _ target name reason; do
      echo "- \`${target%% *}\` \`$name\`${reason:+: $reason}"
    done
  done
} >> "$report"
# Listed isn't checked: a shard whose tests all failed, ran out of time or weren't supported by
# Miri checked nothing, so it's held to the tests that passed. MIRI_ONLY, a try by hand, isn't.
held=0
[ -n "$only" ] || "$(dirname "$0")/floor.sh" miri/passed "$passed" || held=1
[ "$bad" -eq 0 ] && [ "$held" -eq 0 ]
