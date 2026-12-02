#!/usr/bin/env bash
# Tries `newest-expiry.sh` on `newest` files in a folder, with today set: one good for longer than
# 30 days passes, one expiring within 30 days or expired fails saying which, one with no day fails,
# and none published yet passes.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}

# Writes a `newest` good until $1 and checks it on 2027-01-01, saying whether it passed.
check() {
  printf 'fennec newest 3\nexpires %s\ntoolchain 0.4.2\nlauncher 0.4.2\n' "$1" > "$work/newest"
  NEWEST_TODAY=2027-01-01 "$here/newest-expiry.sh" "file://$work/newest" > "$work/said" 2>&1
}

check 2027-03-01 || fail "59 days left failed: $(cat "$work/said")"
grep -qF "good until 2027-03-01, 59 days from now" "$work/said" || fail "it didn't say how long is left: $(cat "$work/said")"
check 2027-01-31 && fail "30 days left passed"
grep -qF "30 days from now: sign a new one" "$work/said" || fail "it didn't say to sign one: $(cat "$work/said")"
check 2026-12-25 && fail "an expired newest passed"
grep -qF "was good until 2026-12-25, 7 days ago" "$work/said" || fail "it didn't say it expired: $(cat "$work/said")"
printf 'fennec newest 3\ntoolchain 0.4.2\nlauncher 0.4.2\n' > "$work/newest"
"$here/newest-expiry.sh" "file://$work/newest" > "$work/said" 2>&1 && fail "a newest with no day passed"
grep -qF "says no day it's good until" "$work/said" || fail "it didn't say there's no day: $(cat "$work/said")"
"$here/newest-expiry.sh" "file://$work/none" > "$work/said" 2>&1 || fail "none published yet failed: $(cat "$work/said")"
grep -qF "isn't published yet" "$work/said" || fail "it didn't say none is published: $(cat "$work/said")"

if [ "$failures" -ne 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "newest-expiry.sh: every case as it should be"
