#!/usr/bin/env bash
# Tries `mutants-ranked.sh` and `mutants-verdict.sh` on lists like those cargo-mutants writes: the
# counts are each said, a timeout counts as neither caught nor missed, and a run where most mutants
# that built timed out fails, since it checked next to nothing. And `mutants-equivalent.sh`: a
# missed mutant the list names, by its file, what it does and its line's whole text, isn't missed.
# And `mutants-fits.sh`: a run that can't end in the job's time has no verdict, and fails saying so.
# And `mutants-tests.sh`: a mutant in `fennec-fuzz` runs only its own file's tests, those of the files
# that name it, and the kept inputs', and no `fennec` tests; one in `fennec-check` runs the test
# modules of its changed files and a sample, and the kit tests only for `holds.rs`.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap '/bin/rm -rf "$work"' EXIT
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok: $1"
  else
    echo "FAILED: $1: expected '$2', got '$3'"
    failures=$((failures + 1))
  fi
}

# A run's lists, each `<list>=<count>`, as `crates/ir/src/lower.rs:<n>:9: ...` lines.
lists() {
  local out=$work/$1
  shift
  /bin/rm -rf "$out"
  mkdir -p "$out"
  for list in "$@"; do
    local name=${list%=*} n=${list#*=}
    : > "$out/$name.txt"
    local i=0
    while [ "$i" -lt "$n" ]; do
      i=$((i + 1))
      echo "crates/ir/src/lower.rs:$((900 + i)):9: replace && with || in Lowering::assign" >> "$out/$name.txt"
    done
  done
}
verdict() {
  "$here/mutants-verdict.sh" "$work/$1" > "$work/said" 2>&1
  echo $?
}
said() {
  if grep -qF -- "$1" "$work/said"; then echo yes; else echo no; fi
}
ranked() {
  "$here/mutants-ranked.sh" "$work/$1" fennec-ir 14/60 > "$work/said" 2>&1
}

lists mixed caught=3 missed=2 timeout=1 unviable=4
check "a run with few timeouts passes" 0 "$(verdict mixed)"
check "it says each count" yes "$(said "3 caught, 2 missed, 0 equivalent, 1 timed out, 4 didn't build")"
ranked mixed
check "the slice says each count, a timeout apart from caught" yes "$(said "10 mutants tried: 3 caught, 2 missed, 0 equivalent, 1 timed out, 4 didn't build.")"
check "it lists what was missed by file" yes "$(said "- \`crates/ir/src/lower.rs\`: 2")"
check "it doesn't say most timed out" no "$(said "Most of those that built timed out")"

# A slice of 15, of which the time allowed 10.
echo '[{}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}, {}]' > "$work/mixed/mutants.json"
ranked mixed
check "a slice says how many of its mutants were tried" yes "$(said "10 of 15 mutants tried: 3 caught, 2 missed, 0 equivalent, 1 timed out, 4 didn't build.")"
check "and how many its time didn't reach" yes "$(said "5 weren't tried before the slice's time ran out.")"

lists hung caught=1 missed=1 timeout=3 unviable=5
check "a run where most that built timed out fails" 1 "$(verdict hung)"
check "it says why" yes "$(said "3 of the 5 mutants that built timed out")"
ranked hung
check "the slice says most timed out" yes "$(said "Most of those that built timed out")"

lists empty caught=0 missed=0 timeout=0 unviable=0
check "empty lists pass" 0 "$(verdict empty)"
check "empty lists count as none, once each" yes "$(said "0 caught, 0 missed, 0 equivalent, 0 timed out, 0 didn't build")"
ranked empty
check "the slice says empty lists count as none" yes "$(said "0 mutants tried: 0 caught, 0 missed, 0 equivalent, 0 timed out, 0 didn't build.")"

lists none
check "a run that wrote no lists passes" 0 "$(verdict none)"
check "it counts none of each" yes "$(said "0 caught, 0 missed, 0 equivalent, 0 timed out, 0 didn't build")"

# Equivalent mutants: a source file, a list naming two lines' mutants, and three missed.
mkdir -p "$work/source/crates/ir/src" "$work/same"
printf 'fn assign() {\n    let a = b && c;\n    let d = e && f;\n}\n' > "$work/source/crates/ir/src/lower.rs"
cat > "$work/equivalent-list.txt" << 'LIST'
# A comment, then two entries.

crates/ir/src/lower.rs
replace && with || in Lowering::assign
let a = b && c;
Why it changes nothing.

crates/ir/src/lower.rs
replace && with || in Lowering::other
let d = e && f;
Another function's, so not this one.
LIST
equivalent() {
  MUTANTS_EQUIVALENT="$work/equivalent-list.txt" MUTANTS_SOURCE="$work/source" "$here/mutants-equivalent.sh" "$work/$1"
}
{
  echo "crates/ir/src/lower.rs:2:15: replace && with || in Lowering::assign"
  echo "crates/ir/src/lower.rs:3:15: replace && with || in Lowering::assign"
  echo "crates/ir/src/lower.rs:2:15: replace && with == in Lowering::assign"
} > "$work/same/missed.txt"
equivalent same
check "a mutant the list names by its line's text is equivalent" \
  "crates/ir/src/lower.rs:2:15: replace && with || in Lowering::assign" "$(cat "$work/same/equivalent.txt")"
check "one on a line it doesn't name, or doing something else, is still missed" 2 "$(grep -c . "$work/same/missed.txt")"
check "the verdict counts it apart" 0 "$(verdict same)"
check "and says so" yes "$(said "0 caught, 2 missed, 1 equivalent, 0 timed out")"
ranked same
check "the slice counts it apart" yes "$(said "3 mutants tried: 0 caught, 2 missed, 1 equivalent")"

# The line moved down by one: matched by its text, not its number.
printf '// moved\nfn assign() {\n    let a = b && c;\n}\n' > "$work/source/crates/ir/src/lower.rs"
echo "crates/ir/src/lower.rs:3:15: replace && with || in Lowering::assign" > "$work/same/missed.txt"
equivalent same
check "a line that moved is matched by its text" 1 "$(grep -c . "$work/same/equivalent.txt")"
check "and isn't missed" 0 "$(grep -c . "$work/same/missed.txt")"

# The line changed only past what the entry names, as a comment added: still a changed line, so
# missed again. A skip is the whole line or nothing.
printf 'fn assign() {\n    let a = b && c; // now with a note\n}\n' > "$work/source/crates/ir/src/lower.rs"
echo "crates/ir/src/lower.rs:2:15: replace && with || in Lowering::assign" > "$work/same/missed.txt"
equivalent same
check "a line changed anywhere on it is missed again" 1 "$(grep -c . "$work/same/missed.txt")"

# The line changed: missed again, to be looked at afresh.
printf 'fn assign() {\n    let a = b && g;\n}\n' > "$work/source/crates/ir/src/lower.rs"
echo "crates/ir/src/lower.rs:2:15: replace && with || in Lowering::assign" > "$work/same/missed.txt"
equivalent same
check "a line that changed is missed again" 1 "$(grep -c . "$work/same/missed.txt")"

# The same line twice in one function, told apart by the line above it: only the one the entry
# gives is equivalent, and only while the line above is as it says.
printf 'fn twice() {\n    for a in b {\n        if c {\n            go(a + 1);\n        }\n    }\n    for a in d {\n        go(a + 1);\n    }\n}\n' > "$work/source/crates/ir/src/lower.rs"
cat > "$work/twice-list.txt" << 'LIST'
crates/ir/src/lower.rs
replace + with * in twice
for a in d {
go(a + 1);
Why the second changes nothing.
LIST
twice() {
  MUTANTS_EQUIVALENT="$work/twice-list.txt" MUTANTS_SOURCE="$work/source" "$here/mutants-equivalent.sh" "$work/$1"
}
{
  echo "crates/ir/src/lower.rs:4:18: replace + with * in twice"
  echo "crates/ir/src/lower.rs:8:14: replace + with * in twice"
} > "$work/same/missed.txt"
twice same
check "of a line written twice, the one the entry's lines above name is equivalent" \
  "crates/ir/src/lower.rs:8:14: replace + with * in twice" "$(cat "$work/same/equivalent.txt")"
check "and its twin is still missed" \
  "crates/ir/src/lower.rs:4:18: replace + with * in twice" "$(cat "$work/same/missed.txt")"
sed -i.bak 's/for a in d {/for a in e {/' "$work/source/crates/ir/src/lower.rs"
echo "crates/ir/src/lower.rs:8:14: replace + with * in twice" > "$work/same/missed.txt"
twice same
check "a changed line above it makes it missed again" 1 "$(grep -c . "$work/same/missed.txt")"
echo "crates/ir/src/lower.rs:1:1: replace + with * in twice" > "$work/same/missed.txt"
twice same
check "an entry with more lines than are above the mutant's matches nothing" 1 "$(grep -c . "$work/same/missed.txt")"

mkdir -p "$work/nothing"
check "a run that listed nothing missed is left alone" 0 "$(equivalent nothing; echo $?)"
check "and gets no equivalent list" no "$([ -e "$work/nothing/equivalent.txt" ] && echo yes || echo no)"

fits() {
  "$here/mutants-fits.sh" "$@" > "$work/said" 2>&1
  echo $?
}
# #2771's: fennec-fuzz's whole set, about 8 minutes, for each of 91 mutants, with 115 minutes left.
check "a run that can't end in the job's time fails" 1 "$(fits 91 480 2 6900)"
check "saying it has no verdict, and why, in one line" \
  "No verdict: 91 mutants, 2 at a time, each running tests that took 480 seconds unmutated, need 368 minutes of tests at the least, and the job has 115 minutes left. Nothing was mutated. Give the mutated files' tests a set that fits, in \`.github/scripts/mutants-tests.sh\`." \
  "$(cat "$work/said")"
check "a run that can passes" 0 "$(fits 12 40 2 6900)"
check "saying what it reckoned" yes "$(said "12 mutants, 2 at a time, each running tests that took 40 seconds unmutated: 4 minutes of tests at the least, of the 115 minutes the job has left.")"
check "an odd count takes a round of its own" 1 "$(fits 3 60 2 119)"
check "and fits with that round's time" 0 "$(fits 3 60 2 120)"
check "a part of a minute needed counts as a whole one" 1 "$(fits 1 61 2 119)"
check "saying so in the minutes it was judged in" yes "$(said "need 2 minutes of tests at the least, and the job has 1 minute left")"
check "a run with nothing to mutate fits" 0 "$(fits 0 40 2 0)"

tests_for() {
  printf '+++ b/%s\n' "$@" > "$work/changes.diff"
  "$here/mutants-tests.sh" --diff "$work/changes.diff"
}
check "a mutant in fennec-fuzz builds only fennec-fuzz's tests" fennec-fuzz "$(tests_for crates/fuzz/src/http_rules.rs | head -n 1)"
check "and runs its file's tests, those of the files that name it, and the kept inputs'" \
  "(package(fennec-fuzz) & (binary(kept) | test(/^(http_rules|http_sessions|llvm|targets)::/)))" \
  "$(tests_for crates/fuzz/src/http_rules.rs | tail -n 1)"
check "a file in a folder is its folder's module" yes \
  "$(tests_for crates/fuzz/src/programs/ast.rs | tail -n 1 | grep -qE '[(|]programs[|)]' && echo yes || echo no)"
check "a change to main.rs runs all of fennec-fuzz's tests" "package(fennec-fuzz)" "$(tests_for crates/fuzz/src/main.rs | tail -n 1)"
check "a change beside it in another package still gets fennec's set" "fennec-fuzz,fennec-ir,fennec" \
  "$(tests_for crates/fuzz/src/http_rules.rs crates/ir/src/lower.rs | head -n 1)"
check "and only its own package's tests for fennec-fuzz" yes \
  "$(tests_for crates/fuzz/src/http_rules.rs crates/ir/src/lower.rs | tail -n 1 | grep -qF '(package(fennec-fuzz) & (binary(kept) | test(/^(http_rules|' && echo yes || echo no)"
check "a package named alone gets its whole set and fennec's" "fennec-ir,fennec" "$("$here/mutants-tests.sh" fennec-ir | head -n 1)"
check "a mutant in fennec-check runs its tests for the changed files and the sample" yes \
  "$(tests_for crates/check/src/call.rs crates/check/src/lib.rs | tail -n 1 | grep -qF '(package(fennec-check) & (kind(lib) | test(/^(call)[a-z_]*::/) | test(/[ghnowx]$/)))' && echo yes || echo no)"
check "and a third of llvm's sample, with no kit tests" yes \
  "$(tests_for crates/check/src/call.rs | tail -n 1 | grep -F 'test(/^llvm::.*[gx]$/)' | grep -vqF 'cli::' && echo yes || echo no)"
check "a change to holds.rs runs the kit tests" yes \
  "$(tests_for crates/check/src/holds.rs | tail -n 1 | grep -qF 'test(=cli::a_kits_grants_belong_to_its_source_not_its_name)' && echo yes || echo no)"
check "a change to what builds programs keeps llvm's whole sample" yes \
  "$(tests_for crates/check/src/call.rs crates/ir/src/lower.rs | tail -n 1 | grep -qF 'test(/^llvm::.*[ghnowx]$/)' && echo yes || echo no)"
check "a mutant in fennec-llvm runs its tests for the changed files and a sample" yes \
  "$(tests_for crates/llvm/src/text.rs crates/rt/src/embed/dicts.rs crates/rt/src/embed/dicts/tests.rs | tail -n 1 | grep -qF '(package(fennec-llvm) & (test(/^(dicts|text)::/) | test(/[gx]$/)))' && echo yes || echo no)"
check "and in fennec-rt too" yes \
  "$(tests_for crates/llvm/src/text.rs crates/rt/src/embed/dicts.rs | tail -n 1 | grep -qF '(package(fennec-rt) & (test(/(^|::)(dicts|text)::/) | test(/[gx]$/)))' && echo yes || echo no)"
check "and every one of llvm::text's but the one that builds every example" yes \
  "$(tests_for crates/llvm/src/text.rs | tail -n 1 | grep -qF '(test(/^llvm::(text)::/) - test(=llvm::text::the_examples_it_takes_print_what_they_should))' && echo yes || echo no)"
check "and llvm's modules named for them, a third of its sample, and nothing the checker says" yes \
  "$(tests_for crates/llvm/src/text.rs crates/rt/src/embed/dicts.rs | tail -n 1 | grep -F 'test(/^llvm::(dicts|text)::/)' | grep -F 'test(/^llvm::.*[gx]$/)' | grep -vqF 'newcomers' && echo yes || echo no)"
check "a change to the commands too keeps the narrow set, and what they say but the error examples" yes \
  "$(tests_for crates/llvm/src/text.rs crates/fennec/src/run.rs crates/build/src/lib.rs | tail -n 1 | grep -F 'test(/^llvm::.*[gx]$/)' | grep -F 'newcomers' | grep -vqF 'error_examples' && echo yes || echo no)"
check "and one to the commands alone does" yes \
  "$(tests_for crates/fennec/src/run.rs | tail -n 1 | grep -F 'test(/^llvm::.*[gx]$/)' | grep -F 'newcomers' | grep -vqF 'error_examples' && echo yes || echo no)"
check "but its whole set when what comes before it changed too" yes \
  "$(tests_for crates/llvm/src/text.rs crates/ir/src/lower.rs | tail -n 1 | grep -F 'package(fennec-llvm) |' | grep -F 'newcomers' | grep -qF 'test(/^llvm::.*[ghnowx]$/)' && echo yes || echo no)"
check "the nightly's fennec-llvm runs all of its tests" yes \
  "$("$here/mutants-tests.sh" fennec-llvm | tail -n 1 | grep -F 'package(fennec-llvm) |' | grep -qF 'newcomers' && echo yes || echo no)"
check "the nightly's fennec-rt runs all of its tests" "package(fennec-rt)" \
  "$("$here/mutants-tests.sh" fennec-rt | tail -n 1 | sed 's/ | .*//')"
check "the nightly's fennec-check runs all of its tests and the kit tests" yes \
  "$("$here/mutants-tests.sh" fennec-check | tail -n 1 | grep -F 'package(fennec-check) |' | grep -qF 'cli::a_kits_grants' && echo yes || echo no)"

if [ "$failures" -ne 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "every check passed"
