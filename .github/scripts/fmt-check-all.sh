#!/bin/bash
# Checks that every `.fen` file git tracks is formatted, as the gate's quick checks and CI's lint
# job run it: the examples, std and the benchmarks, and the test fixtures, selfhost and the
# scripts' programs too, so a change to the formatter can't leave a file behind.
#
# The files that don't parse, or aren't formatted, on purpose are kept out by
# `.github/fmt-unchecked.txt`, one a line, each with its reason after a tab and `# `. A listed file
# that git doesn't track, or that parses and is formatted, fails the check, as does a line with no
# reason, so no file stays listed past its reason.
#
#   fmt-check-all.sh FENNEC
set -euo pipefail
fennec=${1:?give the path of the fennec to check with}
[ -x "$fennec" ] || { echo "fmt-check-all: $fennec isn't a program to run" >&2; exit 1; }
fennec=$(cd "$(dirname "$fennec")" && pwd)/$(basename "$fennec")
cd "$(git rev-parse --show-toplevel)"
listed=.github/fmt-unchecked.txt
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail() {
  echo "fmt-check-all: $*" >&2
  exit 1
}

git ls-files -- '*.fen' > "$work/tracked"
[ -s "$work/tracked" ] || fail "git tracks no .fen file"
awk -F '\t' '!/^#/ && NF && $2 !~ /^# ./ { print }' "$listed" > "$work/unexplained"
[ ! -s "$work/unexplained" ] || fail "$listed has a line with no reason after a tab and \`# \`: $(head -n 1 "$work/unexplained")"
awk -F '\t' '!/^#/ && NF { print $1 }' "$listed" > "$work/kept"

# grep exits 1 when it selects nothing, which is fine here, and 2 on an error, which isn't.
status=0
grep -v -x -F -f "$work/tracked" "$work/kept" > "$work/untracked" || status=$?
[ "$status" -le 1 ] || fail "couldn't compare $listed with the tracked files"
[ ! -s "$work/untracked" ] || fail "$listed names a file git doesn't track: $(head -n 1 "$work/untracked")"

# A listed file passes the check only by being skipped, as one that doesn't parse is, or by
# failing it, as one that isn't formatted does.
while IFS= read -r kept; do
  status=0
  "$fennec" fmt --check "$kept" > /dev/null 2> "$work/said" || status=$?
  if [ "$status" -eq 0 ] && ! grep -q '^skipped' "$work/said"; then
    fail "$kept parses and is formatted, so it's checked: take it off $listed"
  fi
done < "$work/kept"

status=0
grep -v -x -F -f "$work/kept" "$work/tracked" > "$work/checked" || status=$?
[ "$status" -le 1 ] || fail "couldn't leave out what $listed lists"
[ -s "$work/checked" ] || fail "nothing is left to check"
tr '\n' '\0' < "$work/checked" > "$work/checked0"
xargs -0 "$fennec" fmt --check < "$work/checked0"
