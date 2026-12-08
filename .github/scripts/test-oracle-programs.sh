#!/usr/bin/env bash
# Tries `oracle-programs.sh` on a workspace of its own, with an oracle standing in that gives each
# program the verdict the test gives it. A program that agrees is counted against its floor;
# one that differs fails unless `oracle-differs.txt` names it, and one named that agrees is said
# so, and one held back isn't compared; the oracle stopping fails anywhere; a program the checker
# refuses is only tallied, a pinned output beside it or not; a program that gives no verdict
# fails. The programs inside a test file are named by the function they're in, and a template is
# left out.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}

root="$work/root"
fixtures="$root/crates/fennec/tests/fixtures"
mkdir -p "$fixtures/ranged" "$root/crates/thing/tests"
# The verdict the stand-in oracle gives each program, by its file's name, a line each.
want() {
  grep -v "^$1 " "$work/wants" > "$work/wants.new" 2> /dev/null
  echo "$1 $2" >> "$work/wants.new"
  mv "$work/wants.new" "$work/wants"
}
# A fixture, a copy of `greets.fen` (as no script holds Fennec inline), given its verdict.
fixture() {
  cp "$programs/greets.fen" "$fixtures/$1"
  want "$(basename "$1")" "$2"
}
programs="$here/../programs"
fixture agreeing.fen agrees
fixture ranged/agreeing_too.fen agrees
fixture refused.fen "doesn't check: a reason"
fixture network.fen "not modeled: the network"
fixture held.fen "the oracle stopped"
cp "$programs/oracle-programs/things.rs" "$root/crates/thing/tests/things.rs"
want thing__things__one_that_agrees.fen agrees
want thing__things__two_that_differ.fen differs
want thing__things__two_that_differ-2.fen differs
cat > "$work/differs.txt" << 'EOF'
# A comment.
tests/thing__things__two_that_differ.fen | it prints the time
tests/thing__things__two_that_differ-2.fen | it prints the time too
tests/thing__things__one_that_agrees.fen | it once printed the time
fixtures/held.fen | held back: it holds more than the oracle can
EOF
cat > "$work/floors.txt" << 'EOF'
oracle-programs/fixtures 2 programs
oracle-programs/tests    1 programs
EOF
# The stand-in oracle: `compare --verdict FILE --fennec FENNEC PATH`, writing the verdict
# `wants` gives PATH's file, or nothing for `none`.
cat > "$work/oracle" << EOF
#!/usr/bin/env bash
file=\$3 name=\$(basename "\$6")
verdict=\$(sed -n "s/^\$name //p" "$work/wants")
[ "\$verdict" = none ] || echo "\$verdict" > "\$file"
EOF
printf '#!/bin/sh\n' > "$work/fennec"
chmod +x "$work/oracle" "$work/fennec"
export FLOORS="$work/floors.txt" ORACLE_DIFFERS="$work/differs.txt" ORACLE_ROOT="$root" ORACLE_GUARD=env
unset NIGHTLY_ONLY GITHUB_STEP_SUMMARY FLOORS_SEEN
compare() {
  "$here/oracle-programs.sh" "$work/fennec" "$work/oracle" "$work/out" > "$work/said" 2>&1
}

compare
code=$?
[ "$code" -eq 0 ] || fail "a night with only listed differences and refusals failed ($code): $(cat "$work/said")"
grep -qx 'fixtures: compared 4, agreeing 2' "$work/said" || fail "the fixtures' count: $(cat "$work/said")"
grep -qx "the tests' programs: compared 3, agreeing 1" "$work/said" || fail "the tests' count: $(cat "$work/said")"
grep -qx "held back, as oracle-differs.txt says: 1" "$work/said" || fail "the count held back: $(cat "$work/said")"
grep -q 'held.fen' "$work/out/verdicts.txt" && fail "a program held back was compared"
grep -q "^- 3 agrees" "$work/out/oracle-programs.md" || fail "the report: $(cat "$work/out/oracle-programs.md")"
grep -qx 'floor: oracle-programs/fixtures did 2 programs (at least 2)' "$work/said" || fail "the fixtures' floor: $(cat "$work/said")"
grep -qx 'tests/thing__things__one_that_agrees.fen agrees now: take it off oracle-differs.txt' "$work/said" \
  || fail "a listed program that agrees wasn't said so: $(cat "$work/said")"
grep -qx 'tests/thing__things__two_that_differ-2.fen: differs' "$work/out/verdicts.txt" \
  || fail "a second program in one test isn't named by it: $(cat "$work/out/verdicts.txt")"
grep -q 'a_template' "$work/out/verdicts.txt" && fail "a format! template was compared as a program"
grep -qx '1 not modeled: the network' "$work/out/summary.txt" || fail "the refusals by kind: $(cat "$work/out/summary.txt")"
grep -qx "1 doesn't check" "$work/out/summary.txt" || fail "a fixture that doesn't check, by kind: $(cat "$work/out/summary.txt")"

# The first of the two programs in one test differs, unlisted though the second is listed.
sed -i.bak '/two_that_differ\.fen/d' "$work/differs.txt"
compare
[ $? -eq 1 ] || fail "an unlisted difference passed"
grep -q '^::error::tests/thing__things__two_that_differ.fen: the compiled program and the oracle differ' "$work/said" \
  || fail "an unlisted difference wasn't named: $(cat "$work/said")"
mv "$work/differs.txt.bak" "$work/differs.txt"

want refused.fen "doesn't check: a reason"
cp "$programs/greets.fen" "$fixtures/refused.out"
compare || fail "a fixture with a pinned output that doesn't check failed: $(cat "$work/said")"
rm "$fixtures/refused.out"

want network.fen "the oracle stopped"
compare
[ $? -eq 1 ] || fail "the oracle stopping passed"
grep -q '^::error::fixtures/network.fen: the oracle itself stopped' "$work/said" || fail "it wasn't named: $(cat "$work/said")"
grep -q '^- fixtures/network.fen: the oracle itself stopped' "$work/out/oracle-programs.md" \
  || fail "the report doesn't say what failed: $(cat "$work/out/oracle-programs.md")"

# The oracle losing track of its own is a bug in it, never a refusal passed over.
want network.fen "the oracle stopped: a task was lost"
compare
[ $? -eq 1 ] || fail "the oracle losing track passed"
grep -q '^::error::fixtures/network.fen: the oracle itself stopped, which is a bug in the oracle (the oracle stopped: a task was lost)' "$work/said" \
  || fail "what it lost wasn't named: $(cat "$work/said")"

want network.fen "none"
compare
[ $? -eq 1 ] || fail "a program with no verdict passed"
grep -qx 'fixtures/network.fen: no verdict' "$work/out/verdicts.txt" || fail "no verdict wasn't said: $(cat "$work/out/verdicts.txt")"
want network.fen "not modeled: the network"

want agreeing.fen "not modeled: the network"
compare
[ $? -eq 1 ] || fail "fixtures under their floor passed"
grep -q '^::error::oracle-programs/fixtures did 1 programs, under its floor of 2' "$work/said" \
  || fail "the floor wasn't said: $(cat "$work/said")"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "oracle-programs.sh: every case passed"
