#!/usr/bin/env bash
# Tries `coverage-time.sh` on a step's files made for it: a step within its time passes and says
# how many builds it passed over, by what, the most first, and how long each test binary took,
# the slowest first; one past its time fails, naming its slowest binaries and the tests that ran a
# minute or more; none passed over is said so; and a step whose time wasn't kept fails.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}
unset GITHUB_STEP_SUMMARY
cat > "$work/passed-over.txt" << 'EOF'
101 cli::every_tour_sample_not_marked_planned_compiles_and_runs
101 cli::every_tour_sample_not_marked_planned_compiles_and_runs
202 fennec-fuzz run
101 lint_fixes::every_program_fennec_fix_fixes
EOF
cat > "$work/coverage.txt" << 'EOF'
test cli::a_quick_one ... ok
test kept::every_kept_input_runs_clean has been running for over 60 seconds
test kept::every_kept_input_runs_clean ... ok
EOF
cat > "$work/coverage-said.txt" << 'EOF'
1000    Compiling fennec v0.0.1
1010      Running unittests src/lib.rs (target/llvm-cov-target/debug/deps/fennec-a22398df3ed2ca5a)
1020      Running tests/main.rs (target/llvm-cov-target/debug/deps/fennec-b929b86427d483a9)
2700      Running tests/kept.rs (target/llvm-cov-target/debug/deps/kept-699d43a91f9976dd)
2760      Running unittests src/main.rs (target/llvm-cov-target/debug/deps/fennec_fuzz-f532a771a3201443)
2900 info: writing the report
EOF
echo 1500 > "$work/seconds.txt"
timed() {
  "$here/coverage-time.sh" 60 "$work/seconds.txt" "$work/passed-over.txt" "$work/coverage-said.txt" "$work/coverage.txt" \
    > "$work/said" 2>&1
}

timed || fail "a step within its time failed: $(cat "$work/said")"
grep -qx '4 native builds, which the test jobs make, by what asked, the most first:' "$work/said" \
  || fail "the count passed over: $(cat "$work/said")"
grep -A1 -x '```' "$work/said" | grep -qx '2 cli::every_tour_sample_not_marked_planned_compiles_and_runs' \
  || fail "what asked most isn't first: $(cat "$work/said")"
grep -qx '1 fennec-fuzz run' "$work/said" || fail "a command that asked: $(cat "$work/said")"
grep -qx "Coverage took 25 min 0 s, of the 60 it's held to." "$work/said" || fail "the time: $(cat "$work/said")"
grep -qx ' 28:00  fennec tests/main.rs' "$work/said" || fail "a binary's time: $(cat "$work/said")"
grep -qx '  2:20  fennec_fuzz unittests src/main.rs' "$work/said" || fail "the last binary's time: $(cat "$work/said")"
grep -E '^ *[0-9]+:[0-9]{2}  ' "$work/said" | head -n 1 | grep -qx ' 28:00  fennec tests/main.rs' \
  || fail "the slowest binary isn't first: $(cat "$work/said")"

# Colored, as Cargo writes them in CI.
cp "$work/coverage-said.txt" "$work/plain-said.txt"
sed "s/     Running/$(printf '\033')[1m$(printf '\033')[92m     Running$(printf '\033')[0m/" "$work/plain-said.txt" > "$work/coverage-said.txt"
timed || fail "a step whose lines are colored failed: $(cat "$work/said")"
grep -E '^ *[0-9]+:[0-9]{2}  ' "$work/said" | head -n 1 | grep -qx ' 28:00  fennec tests/main.rs' \
  || fail "a colored line's binary: $(cat "$work/said")"
cp "$work/plain-said.txt" "$work/coverage-said.txt"

echo 3601 > "$work/seconds.txt"
timed
[ $? -eq 1 ] || fail "a step past its time passed: $(cat "$work/said")"
grep -q "^::error::coverage took 60 minutes, past the 60 it's held to" "$work/said" || fail "past its time wasn't said: $(cat "$work/said")"
grep -q 'its slowest test binaries, fennec tests/main.rs (28 min), fennec_fuzz unittests src/main.rs (2 min), kept tests/kept.rs (1 min)$' "$work/said" \
  || fail "its slowest binaries weren't named: $(cat "$work/said")"
grep -qx 'test kept::every_kept_input_runs_clean' "$work/said" || fail "its slow test wasn't named: $(cat "$work/said")"
grep -q 'a_quick_one' "$work/said" && fail "a quick test was named as slow"

: > "$work/passed-over.txt"
echo 60 > "$work/seconds.txt"
timed || fail "a step that passed nothing over failed: $(cat "$work/said")"
grep -qx 'No native build.' "$work/said" || fail "nothing passed over wasn't said: $(cat "$work/said")"

rm "$work/seconds.txt"
timed
[ $? -eq 1 ] || fail "a step whose time wasn't kept passed"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "coverage-time.sh: every case passed"
