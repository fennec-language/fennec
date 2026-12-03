#!/usr/bin/env bash
# Runs the programs that use threads under ThreadSanitizer, so a data race in the runtime, or in
# what it does for a program, fails the run. CI, the nightly and a run in Fennec's Linux VM all use
# it, on Linux:
#
#   .github/scripts/tsan-programs.sh <fennec> <seconds of fuzzing>
#
# `<fennec>` has to sit beside runtime libraries built with `-Zsanitizer=thread`, plain and with
# threads, as the CI job builds them. Every program here is built with `FENNEC_SANITIZE=thread`:
# - each example that runs `parallel`, launches a task, or uses `shared` or a lock, but not the
#   network, which needs a client, and the runtime's server tests have under ThreadSanitizer;
# - the workers' fixtures;
# - the scoreboard's real programs in `bench/kernels`, `game_tick` and `chat_server` above all,
#   which are threaded: heavy `parallel`, and a hub and shards over channels;
# - `bench/realworld`'s programs.
#
# Each runs at 4 and 16 threads, and with every call forced onto the pool, and has to print what
# its `.out` says, sorted, where it has one, and end with no report. Then random programs from the
# fuzzer, which launch tasks and lock and roll back across threads, run under it for as long as
# asked, each compared with the reference evaluator. A report, or any random program that fails,
# fails the run: there's no list of ones known to fail.
#
# Reports are only ever suppressed by `.github/tsan-suppressions.txt`, which
# `tsan-suppressions-check.sh` holds to its rules: a runtime function by its exact name, with why.
set -uo pipefail
fennec=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
seconds=$2
root=$(git rev-parse --show-toplevel)
cd "$root" || exit 1
.github/scripts/tsan-suppressions-check.sh || exit 1
export FENNEC_SANITIZE=thread
export TSAN_OPTIONS="halt_on_error=0:exitcode=86:report_signal_unsafe=0:suppressions=$root/.github/tsan-suppressions.txt"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
failed=0
runs=0

# What a program prints, sorted, since output from tasks comes in the order they finish: from its
# `.out`, or the hash a fixture pins instead. Nothing when there's neither.
wanted() {
  if [ -f "${1%.fen}.out" ]; then
    LC_ALL=C sort "${1%.fen}.out" | sha256sum
  elif [ -f "${1%.fen}.sorted.sha256" ]; then
    cat "${1%.fen}.sorted.sha256"
  fi
}

# How a run of a program, `$1`, said as `$2`, went, from its exit `$3`, `$work/said.txt` and
# `$work/printed.txt`: a report from ThreadSanitizer, an exit but 0 or something printed other than
# its `.out` fails the run.
judge() {
  if grep -q "ThreadSanitizer" "$work/said.txt"; then
    echo "::error::$1 at $2: ThreadSanitizer reported"
    cat "$work/said.txt"
    failed=1
  elif [ "$3" -ne 0 ]; then
    echo "::error::$1 at $2 ended with $3"
    tail -20 "$work/said.txt"
    failed=1
  elif [ -s "$work/wanted.txt" ] && [ "$(LC_ALL=C sort "$work/printed.txt" | sha256sum)" != "$(cat "$work/wanted.txt")" ]; then
    echo "::error::$1 at $2 printed something different"
    failed=1
  fi
}

programs=$(grep -lE 'parallel\(|launch\(|Inbox\[|\bshared\b|\block\(' examples/*.fen | xargs grep -LE '\bNet\b')
real=""
for name in game_tick chat_server api_handler log_crunch pathfind physics grep_tool data_pipeline; do
  real="$real bench/kernels/$name.fen"
done
real="$real bench/realworld/*.fen"
# shellcheck disable=SC2086 # the globs in `$real` are meant to spread
for program in $programs crates/fennec/tests/fixtures/workers/*.fen $real; do
  # A fixture with neither an `.out` nor a pinned hash is driven by its own test.
  case "$program" in
    crates/*) [ -f "${program%.fen}.out" ] || [ -f "${program%.fen}.sorted.sha256" ] || continue ;;
  esac
  if ! .github/scripts/within.sh 300 "$fennec" build "$program" -o "$work/checked" > /dev/null 2> "$work/built.txt"; then
    echo "::error::$program didn't build under ThreadSanitizer"
    cat "$work/built.txt"
    failed=1
    continue
  fi
  # Into a file first: `grep -q` stops reading at its first match, and with `pipefail` the
  # pipe's `nm`, cut short, would fail the check.
  nm "$work/checked" > "$work/symbols.txt" 2> /dev/null || true
  if ! grep -q __tsan_read "$work/symbols.txt"; then
    echo "::error::$program was built without ThreadSanitizer"
    failed=1
    continue
  fi
  wanted "$program" > "$work/wanted.txt"
  # A program reads the files beside it, as grep_tool does, from its own folder.
  folder=$(dirname "$program")
  # Not at 1 thread (#2866). A parked task runs on a stack of its own, and nothing tells TSan when
  # a thread switches stacks: the crate that switches them, corosensei, has fiber calls only for
  # ASan, and TSan's would be `unsafe` of our own. Each switch leaves TSan's shadow call stack out
  # of step, and at 1 thread every task switches on the one thread until it overflows: a crash
  # with no report, not a race. Read what a run here says with that in mind:
  # - a race it reports between threads is real, as each thread's accesses are its own, and a
  #   task's hand-offs go through atomics TSan sees (`crossbeam_sanitize_thread`);
  # - tasks on one thread never run at once, so TSan taking them for one thread is right;
  # - the stack a report shows for a task's code is a hint, not proof, as that shadow stack can
  #   be out of step.
  for threads in 4 16 stress; do
    stress=()
    count=$threads
    if [ "$threads" = stress ]; then
      stress=(FENNEC_PARALLEL_STRESS=1)
      count=4
    fi
    status=0
    (cd "$folder" && env "${stress[@]}" FENNEC_THREADS="$count" "$root/.github/scripts/within.sh" 120 "$work/checked") \
      < /dev/null > "$work/printed.txt" 2> "$work/said.txt" || status=$?
    runs=$((runs + 1))
    judge "$program" "$threads threads" "$status"
  done
done
echo "$runs runs under ThreadSanitizer"

# The weekly canaries' planted race, `TSAN_CANARY`, a C program two of whose threads add to one
# counter with no lock: built with ThreadSanitizer and judged as every program here is, so a race
# has to fail this run. Test-only C, never linked into fennec or its runtime.
if [ -n "${TSAN_CANARY:-}" ]; then
  : > "$work/wanted.txt"
  if ! cc -fsanitize=thread -g -O1 -pthread "$TSAN_CANARY" -o "$work/canary" 2> "$work/said.txt"; then
    echo "::error::the planted race $TSAN_CANARY didn't build"
    cat "$work/said.txt"
    failed=1
  else
    status=0
    "$root/.github/scripts/within.sh" 120 "$work/canary" < /dev/null > "$work/printed.txt" 2> "$work/said.txt" || status=$?
    judge "$TSAN_CANARY" "its two threads" "$status"
  fi
fi

# Random programs, with the threads runtime there for those that launch tasks. The fuzzer fails
# when any input does, and says how it failed and where it kept the input.
if [ "$seconds" -gt 0 ]; then
  fuzzer=$(dirname "$fennec")/fennec-fuzz
  status=0
  FENNEC="$fennec" "$fuzzer" run programs --seed "${FUZZ_SEED:-1}" --seconds "$seconds" --stuck 120 \
    --found "$root/found" > "$work/fuzz.txt" 2>&1 || status=$?
  tail -5 "$work/fuzz.txt"
  if [ "$status" -ne 0 ]; then
    echo "::error::random programs failed under ThreadSanitizer"
    failed=1
  fi
  # The fuzzer's whole output, kept with what it found, since `$work` goes when this ends.
  mkdir -p "$root/found" && cp "$work/fuzz.txt" "$root/found/tsan-fuzz.txt"
  "$(dirname "$0")/floor.sh" --fuzz "${FLOOR_PREFIX:-tsan}-programs" "$work/fuzz.txt" || failed=1
fi
"$(dirname "$0")/floor.sh" "${FLOOR_PREFIX:-tsan}/runs" "$runs" || failed=1

exit "$failed"
