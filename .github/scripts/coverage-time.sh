#!/usr/bin/env bash
# coverage-time.sh MINUTES SECONDS PASSED_OVER SAID OUTPUT: holds CI's coverage step to MINUTES,
# and says what it passed over and where its time went, on the run's summary page as well as here.
#
# SECONDS is a file holding how long the step took. PASSED_OVER is the file `FENNEC_COVERAGE`
# named, a line for each native build a test made only where LLVM is here and passed over,
# `PROCESS WHAT`, WHAT being the test that asked or the command; it's said how many, and for
# what, the most first. SAID is Cargo's own lines, each after the second it came, `EPOCH LINE`:
# from when each `Running` line came to the next, it says how long each test binary took, the
# slowest first. OUTPUT is what the tests printed, whose tests that ran a minute or more are named
# when the step took longer than MINUTES, with its slowest binaries.
#
# The step's limit cuts it off saying nothing, and its cache isn't kept, so the next run starts
# cold: from 2026-11-25 to 12-02 it was cut off on all but one run, as tests that build programs
# natively came to build them under coverage too. Held to a time below that limit, what makes it
# slower is a red run naming where its time went instead.
set -uo pipefail
if [ $# -ne 5 ]; then
  echo "usage: coverage-time.sh MINUTES SECONDS PASSED_OVER SAID OUTPUT" >&2
  exit 2
fi
minutes=$1 seconds=$2 passed=$3 said=$4 output=$5
summary=${GITHUB_STEP_SUMMARY:-/dev/null}
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

{
  echo "## What coverage passed over"
  echo
  if [ -s "$passed" ]; then
    builds=$(wc -l < "$passed")
    echo "${builds// /} native builds, which the test jobs make, by what asked, the most first:"
    echo
    echo '```'
    cut -d ' ' -f 2- "$passed" | LC_ALL=C sort | uniq -c | sort -k1,1nr -k2 | sed -E 's/^ *([0-9]+) /\1 /'
    echo '```'
  else
    echo "No native build."
  fi
} | tee -a "$summary"

# Each test binary, `SECONDS<TAB>NAME`, NAME being its package's name and its source, as
# `fennec tests/main.rs`, the slowest first. The last runs until Cargo's last line. CI has Cargo
# color its lines, and the codes that do it are taken out first.
awk '
  BEGIN { color = sprintf("%c", 27) "\\[[0-9;]*m" }
  { gsub(color, ""); at = $1; line = $0; sub(/^[0-9]+ /, "", line) }
  line ~ /^ *Running / {
    if (name != "") print at - started "\t" name
    started = at
    name = line
    sub(/^ *Running /, "", name)
  }
  { last = at }
  END { if (name != "") print last - started "\t" name }
' "$said" | sed -E 's#^([0-9]+)\t(.+) \(.*/deps/(.+)-[0-9a-f]{16}(\.exe)?\)$#\1\t\3 \2#' \
  | LC_ALL=C sort -t "$(printf '\t')" -k1,1nr -k2 > "$work/binaries"
{
  echo
  echo "## Where coverage's time went"
  echo
  echo "The slowest test binaries, minutes and seconds:"
  echo
  echo '```'
  head -n 10 "$work/binaries" | awk -F '\t' '{ printf "%3d:%02d  %s\n", $1 / 60, $1 % 60, $2 }'
  echo '```'
} | tee -a "$summary"

if ! [ -s "$seconds" ]; then
  echo "::error::how long coverage took isn't in $seconds"
  exit 1
fi
took=$(cat "$seconds")
echo "Coverage took $((took / 60)) min $((took % 60)) s, of the $minutes it's held to." | tee -a "$summary"
if [ "$took" -gt $((minutes * 60)) ]; then
  slowest=$(head -n 3 "$work/binaries" | awk -F '\t' '{ printf "%s%s (%d min)", (NR > 1 ? ", " : ""), $2, $1 / 60 }')
  echo "::error::coverage took $((took / 60)) minutes, past the $minutes it's held to: find what made it slower, starting from its slowest test binaries, $slowest"
  {
    echo
    echo "Its tests that ran a minute or more:"
    echo
    echo '```'
    grep -E 'has been running for over 60 seconds' "$output" | sed -E 's/ has been running for over 60 seconds$//'
    echo '```'
  } | tee -a "$summary"
  exit 1
fi
