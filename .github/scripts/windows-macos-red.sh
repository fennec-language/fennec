#!/usr/bin/env bash
# Files an issue when a job of main's nightly `CI Windows and macOS` run failed, naming each that did,
# or says so on the issue already open for it. Most pull requests are tested on Linux alone, so this
# run is the first to test a change on either, and nobody is looking at it when it ends.
#
# A job GitHub never gave a runner, as `no-runner.sh` tells, tested nothing, so it's no failure
# here: `rerun-no-runner.yml` runs it again.
#
#   RUN_ID=... RUN_ATTEMPT=1 COMMIT=<sha> GITHUB_REPOSITORY=owner/name .github/scripts/windows-macos-red.sh
#
# `ci-windows-macos.yml` runs it. It needs `gh`, with a token that reads the run's jobs and checks and
# writes issues.
set -euo pipefail
: "${RUN_ID:?}" "${RUN_ATTEMPT:?}" "${COMMIT:?}" "${GITHUB_REPOSITORY:?}"
title="Windows or macOS tests failed on main"

# shellcheck source=.github/scripts/no-runner.sh
source "$(dirname "$0")/no-runner.sh"

jobs=$(gh api --paginate "repos/$GITHUB_REPOSITORY/actions/runs/$RUN_ID/attempts/$RUN_ATTEMPT/jobs" \
  --jq '.jobs[] | [(.id | tostring), .name, (.conclusion // "unfinished"), (.runner_name // ""), (.steps | length | tostring)] | join("|")')
failed=()
while IFS='|' read -r id name conclusion runner steps; do
  # This job itself is the one unfinished.
  case "$conclusion" in success | skipped | neutral | unfinished) continue ;; esac
  # It only sums the others up.
  [[ "$name" =~ (^|/\ )CI\ passed$ ]] && continue
  never_ran "$id" "$conclusion" "$runner" "$steps" && continue
  failed+=("$name: $conclusion")
done <<< "$jobs"

if [ "${#failed[@]}" = 0 ]; then
  echo "no job failed: what's missing never got a runner, and runs again by itself"
  exit 0
fi

body=$(
  echo "These failed on main at $COMMIT, in the night's run on Windows and macOS:"
  echo
  printf -- '- %s\n' "${failed[@]}"
  echo
  echo "Fix them, or revert the change that broke them, before new work lands: \`docs/landing.md\` says how. The run covers every commit since the last night's."
  echo
  echo "${GITHUB_SERVER_URL:-https://github.com}/$GITHUB_REPOSITORY/actions/runs/$RUN_ID"
)
open=$(gh issue list --repo "$GITHUB_REPOSITORY" --state open --label bug --limit 500 --json number,title \
  --jq "[.[] | select(.title == \"$title\") | .number][0] // empty")
if [ -n "$open" ]; then
  gh issue comment "$open" --repo "$GITHUB_REPOSITORY" --body "$body"
else
  gh issue create --repo "$GITHUB_REPOSITORY" --title "$title" --body "$body" --label "bug" --label "priority: now"
fi
