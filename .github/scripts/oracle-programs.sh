#!/usr/bin/env bash
# oracle-programs.sh FENNEC ORACLE OUT: holds the tests' fixtures and the programs written inside
# the tests' Rust files to the oracle, with `fennec-oracle compare`, as the examples are held in
# CI. The fixtures and those programs are otherwise held only to outputs pinned from the compiled
# program itself, so a wrong answer both sides share, or one only the compiled side gives, passes
# them. The oracle's audit of 2026-11-30 found four of its own bugs and one of the compiler's the
# first time they were run this way.
#
# Each program's verdict, from `compare --verdict`, is a line of OUT/verdicts.txt, `NAME: VERDICT`,
# NAME being `fixtures/PATH` or `tests/FILE` (`test-programs.py` names those). It fails, saying
# which, for:
#   - a program that differs, unless `oracle-differs.txt` beside this names it and why;
#   - the oracle stopping, which is a bug in the oracle, wherever it is;
#   - a program that gave no verdict at all, stopped by its guard or crashed.
# A program `oracle-differs.txt` says is `held back: WHY` isn't compared at all, and is counted.
# The rest, what the oracle doesn't model, a run past its budget and a program the checker
# refuses, are tallied by kind in OUT/summary.txt, which the night's report gives. Many of the
# tests' programs are meant to be refused, and a fixture's pinned output can be a refusal or what
# `fennec fix` makes of it, so a refusal alone fails nothing: the oracle and the compiler share the
# checker, so a refused program can't hide a wrong answer, and the floors below catch a checker
# that comes to refuse what it ran. Each set's count compared and agreeing is held to its floor in
# `.github/floors.txt`, as `oracle-programs/fixtures` and `oracle-programs/tests`, so a night that
# compared next to nothing can't pass. OUT/oracle-programs.md says it all for the morning report.
#
# `ORACLE_JOBS` compares that many at once (1 by default). `ORACLE_GUARD` is a command each compare
# runs under, `timeout 1800` by default; on a Mac, with no `timeout`, give a watchdog.
# `ORACLE_ROOT` and `ORACLE_DIFFERS` name another checkout and list, for this script's test.
set -uo pipefail
if [ $# -ne 3 ]; then
  echo "usage: oracle-programs.sh FENNEC ORACLE OUT" >&2
  exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "${ORACLE_ROOT:-$here/../..}" && pwd)
fennec=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
oracle=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
out=$3
jobs=${ORACLE_JOBS:-1}
guard=${ORACLE_GUARD:-timeout 1800}
listed=${ORACLE_DIFFERS:-$here/oracle-differs.txt}
[ -x "$fennec" ] && [ -x "$oracle" ] || { echo "oracle-programs.sh: no fennec or oracle at $1, $2" >&2; exit 2; }

/bin/rm -rf "$out"
mkdir -p "$out/programs/tests" "$out/verdicts" "$out/said"
python3 -I "$here/test-programs.py" "$out/programs/tests" "$root" > "$out/extracted.txt" || {
  echo "::error::the tests' programs couldn't be taken out of their Rust files"
  exit 1
}
tail -n 1 "$out/extracted.txt"

# Why `oracle-differs.txt` gives for a name, `name | why`, or nothing.
listed_why() {
  awk -F ' [|] ' -v name="$1" '$1 == name { print $2; exit }' "$listed"
}

# Every program, a line each: its name, then its path, leaving out those held back.
{
  (cd "$root/crates/fennec/tests" && find fixtures -name '*.fen' | LC_ALL=C sort) \
    | awk -v base="$root/crates/fennec/tests" '{ print $0 "\t" base "/" $0 }'
  (cd "$out/programs" && find tests -name '*.fen' | LC_ALL=C sort) \
    | awk -v base="$out/programs" '{ print $0 "\t" base "/" $0 }'
} | while IFS=$'\t' read -r name path; do
  case "$(listed_why "$name")" in
    "held back: "*) echo "$name" >> "$out/held-back.txt" ;;
    *) printf '%s\t%s\n' "$name" "$path" ;;
  esac
done > "$out/list.txt"
touch "$out/held-back.txt"

# One compare, its verdict kept under its name with `/` as `__`, and what compare said kept for
# one that differs.
# shellcheck disable=SC2329 # xargs calls it, through `bash -c`
compare_one() {
  local name=$1 path=$2 key
  key=${name//\//__}
  # shellcheck disable=SC2086
  (cd "$root" && $guard "$oracle" compare --verdict "$out/verdicts/$key" --fennec "$fennec" "$path") \
    > "$out/said/$key" 2>&1 < /dev/null
  if [ "$(cat "$out/verdicts/$key" 2> /dev/null)" = agrees ]; then
    /bin/rm -f "$out/said/$key"
  fi
}
export -f compare_one
export root oracle fennec out guard
# shellcheck disable=SC2016 # the name and path are the inner shell's
tr '\t\n' '\0\0' < "$out/list.txt" | xargs -0 -n 2 -P "$jobs" bash -c 'compare_one "$0" "$1"'

# Each verdict, a line each, in the list's order; no verdict is said so.
while IFS=$'\t' read -r name _; do
  key=${name//\//__}
  if [ -s "$out/verdicts/$key" ]; then
    echo "$name: $(head -n 1 "$out/verdicts/$key")"
  else
    echo "$name: no verdict"
  fi
done < "$out/list.txt" > "$out/verdicts.txt"

status=0
failed() {
  echo "::error::$1"
  echo "$1" >> "$out/failed.txt"
  status=1
}
: > "$out/failed.txt"
agreed_fixtures=0 agreed_tests=0
fixtures=0 tests=0
while IFS= read -r line; do
  name=${line%%: *}
  verdict=${line#*: }
  case "$name" in
    fixtures/*) fixtures=$((fixtures + 1)) ;;
    *) tests=$((tests + 1)) ;;
  esac
  case "$verdict" in
    agrees)
      case "$name" in
        fixtures/*) agreed_fixtures=$((agreed_fixtures + 1)) ;;
        *) agreed_tests=$((agreed_tests + 1)) ;;
      esac
      [ -z "$(listed_why "$name")" ] || echo "$name agrees now: take it off oracle-differs.txt"
      ;;
    differs)
      [ -n "$(listed_why "$name")" ] || failed "$name: the compiled program and the oracle differ, and oracle-differs.txt doesn't say why"
      ;;
    "the oracle stopped"*)
      failed "$name: the oracle itself stopped, which is a bug in the oracle (${verdict})"
      ;;
    "no verdict")
      failed "$name: compare gave no verdict, so it was stopped by its guard or crashed"
      ;;
  esac
done < "$out/verdicts.txt"

held=$(wc -l < "$out/held-back.txt")
{
  echo "fixtures: compared $fixtures, agreeing $agreed_fixtures"
  echo "the tests' programs: compared $tests, agreeing $agreed_tests"
  echo "held back, as oracle-differs.txt says: ${held// /}"
  # Each kind of verdict, with how many, the most first: what the oracle doesn't model, by why.
  sed 's/^[^:]*: //' "$out/verdicts.txt" | sed -E 's/^(doesn.t check): .*/\1/' | LC_ALL=C sort | uniq -c \
    | sort -k1,1nr -k2 | sed -E 's/^ *([0-9]+) /\1 /'
} > "$out/summary.txt"
cat "$out/summary.txt"
{
  echo "## The tests' programs against the oracle"
  echo
  echo "Each fixture and each program inside the tests, compiled and run by the oracle (\`oracle-programs.sh\`): how many of each verdict, the most first."
  echo
  sed 's/^/- /' "$out/summary.txt"
  if [ -s "$out/failed.txt" ]; then
    echo
    echo "What failed:"
    echo
    sed 's/^/- /' "$out/failed.txt"
  fi
} > "$out/oracle-programs.md"
"$here/floor.sh" oracle-programs/fixtures "$agreed_fixtures" || status=1
"$here/floor.sh" oracle-programs/tests "$agreed_tests" || status=1
exit "$status"
