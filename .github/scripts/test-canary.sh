#!/usr/bin/env bash
# Tries `canary.sh` on steps of its own. A step that fails, says what was planted and keeps something
# passes; one that passes, one that fails for something else, and one that keeps nothing each fail
# the canary, as each would hide that the step can't see what it looks for.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}
cd "$work" || exit 1
canary() {
  "$here/canary.sh" "$@" > said.txt 2>&1
}
mkdir found && echo input > found/one

canary step "planted" found -- bash -c 'echo "the planted failure"; exit 1' || fail "a step that went red, said it and kept something failed: $(cat said.txt)"
grep -q 'went red (exit 1)' said.txt || fail "it didn't say the canary went red"
canary step "planted" found -- bash -c 'echo "the planted failure"; exit 0'
[ $? -eq 1 ] || fail "a step that stayed green passed"
grep -q 'stayed green' said.txt || fail "a step that stayed green wasn't said so"
canary step "planted" found -- bash -c 'echo "something else broke"; exit 1'
[ $? -eq 1 ] || fail "a step that failed for something else passed"
canary step "planted" nothing -- bash -c 'echo "the planted failure"; exit 1'
[ $? -eq 1 ] || fail "a step that kept nothing passed"
mkdir empty
canary step "planted" empty -- bash -c 'echo "the planted failure"; exit 1'
[ $? -eq 1 ] || fail "a step that kept an empty folder passed"
echo "it stopped in minute 1" > report.md
canary step "stopped in minute" report.md -- bash -c 'exit 1' || fail "what was planted, said only in the kept report, wasn't read there: $(cat said.txt)"
canary step "planted" found
[ $? -eq 2 ] || fail "no command didn't exit 2"

if [ "$failures" -ne 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "canary.sh: every case passed"
