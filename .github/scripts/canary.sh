#!/usr/bin/env bash
# canary.sh NAME SAYS KEPT -- COMMAND...: runs one of the nightly's steps with a failure planted in
# it, and passes only if the step failed as it should: it exits other than 0, what it printed, or
# KEPT when that's a file, says SAYS (a fixed string), and it kept KEPT, a file or a folder with
# something in it, for the job to upload. A canary that stays green fails, so a step that stopped seeing its kind of failure is
# found the week it happens, not when a real one goes by. See `.github/workflows/canaries.yml`.
set -u
[ $# -ge 5 ] && [ "$4" = -- ] || { echo "usage: canary.sh NAME SAYS KEPT -- COMMAND..." >&2; exit 2; }
name=$1 says=$2 kept=$3
shift 4
said=$(mktemp)
trap 'rm -f "$said"' EXIT
status=0
"$@" > "$said" 2>&1 || status=$?
tail -40 "$said"
failed=0
if [ "$status" -eq 0 ]; then
  echo "::error::the $name canary stayed green: the step passed with its failure planted"
  failed=1
fi
if ! grep -qF -- "$says" "$said" && ! { [ -f "$kept" ] && grep -qF -- "$says" "$kept"; }; then
  echo "::error::the $name canary didn't say \`$says\`: the step failed, but not for the planted failure"
  failed=1
fi
if ! { [ -d "$kept" ] && [ -n "$(ls -A "$kept" 2> /dev/null)" ]; } && ! { [ -f "$kept" ] && [ -s "$kept" ]; }; then
  echo "::error::the $name canary kept nothing at $kept, so its job would upload nothing"
  failed=1
fi
[ "$failed" -eq 0 ] && echo "canary: $name went red (exit $status), said \`$says\`, and kept $kept"
exit "$failed"
