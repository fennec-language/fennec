#!/usr/bin/env bash
# renames-refused.sh FILE: holds the editor's refused renames tonight to the night before's.
#
# `sweep::every_examples_names_rename_to_a_program_that_checks`, run with `--nocapture`, prints
# `renames: T tried, R refused` to FILE, then each refusal as `refused: <example> `<name>`: <why>`.
# A broken rename fails that test. A refused one is the editor keeping a program whole, and a new
# example can bring one, so a fixed ceiling would go red on a good example. A jump of more than a
# tenth in one night is rename getting worse: that fails, naming the refusals that are new.
#
# Tonight's line and refusals go in `renames-refused.txt`, which the nightly keeps as the
# `renames-refused` artifact. The night before's is the latest earlier run of `proofs.yml` on main that
# kept one, which `gh` downloads, so the job needs `actions: read`. With none found, tonight's
# count is said and nothing is held. The count goes in the step's summary and in
# `renames-seen.txt`, which the night's report lists.
set -uo pipefail

file=${1:?usage: renames-refused.sh FILE}

counts() {
  sed -n 's/^renames: \([0-9][0-9]*\) tried, \([0-9][0-9]*\) refused$/\1 \2/p' "$1" 2> /dev/null | tail -n 1
}

said() {
  echo "$1"
  [ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "- $1" >> "$GITHUB_STEP_SUMMARY"
  echo "- $1" >> renames-seen.txt
}

tonight=$(counts "$file")
if [ -z "$tonight" ]; then
  echo "::error::$file has no \`renames: T tried, R refused\` line, so the refusals weren't counted"
  said "The editor's renames: not counted, as the sweep printed no count"
  exit 1
fi
read -r tried refused <<< "$tonight"
grep -E '^(renames|refused): ' "$file" > renames-refused.txt

earlier=""
runs=$(gh run list --repo "$GITHUB_REPOSITORY" --workflow proofs.yml --branch main --status completed --limit 10 \
  --json databaseId --jq '.[].databaseId' 2> /dev/null)
for run in $runs; do
  rm -rf last-night
  if gh run download "$run" --repo "$GITHUB_REPOSITORY" --name renames-refused --dir last-night > /dev/null 2>&1 \
    && [ -n "$(counts last-night/renames-refused.txt)" ]; then
    earlier="last-night/renames-refused.txt"
    break
  fi
done

if [ -z "$earlier" ]; then
  said "The editor's renames: $refused of $tried refused, with no earlier night's count to hold it to"
  exit 0
fi
read -r _ before <<< "$(counts "$earlier")"
most=$((before + before / 10))
if [ "$refused" -gt "$most" ]; then
  echo "::error::$refused of $tried renames were refused, up from $before the night before: more than a tenth more, at most $most"
  said "The editor's renames: $refused of $tried refused, up from $before, more than the $most a night allows"
  sed -n 's/^refused: //p' "$earlier" | sort > refused-before.txt
  sed -n 's/^refused: //p' renames-refused.txt | sort > refused-tonight.txt
  echo "Refused tonight and not the night before:"
  comm -13 refused-before.txt refused-tonight.txt
  exit 1
fi
said "The editor's renames: $refused of $tried refused, $before the night before, at most $most"
