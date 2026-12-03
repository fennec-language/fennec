#!/usr/bin/env bash
# coverage-time.sh MINUTES SECONDS PASSED_OVER OUTPUT: holds CI's coverage step to MINUTES, and
# says what it passed over, on the run's summary page as well as here.
#
# SECONDS is a file holding how long the step took. PASSED_OVER is the file `FENNEC_COVERAGE`
# named, a line for each native build a test made only where LLVM is here and passed over,
# `PROCESS WHAT`, WHAT being the test that asked or the command; it's said how many, and for
# what, the most first. OUTPUT is what the tests printed, whose tests that ran a minute or more
# are named when the step took longer than MINUTES.
#
# The step's limit cuts it off saying nothing, and its cache isn't kept, so the next run starts
# cold: from 2026-11-25 to 12-02 it was cut off on all but one run, as tests that build programs
# natively came to build them under coverage too. Held to a time below that limit, what makes it
# slower is a red run naming its slowest tests instead.
set -uo pipefail
if [ $# -ne 4 ]; then
  echo "usage: coverage-time.sh MINUTES SECONDS PASSED_OVER OUTPUT" >&2
  exit 2
fi
minutes=$1 seconds=$2 passed=$3 output=$4
summary=${GITHUB_STEP_SUMMARY:-/dev/null}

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

if ! [ -s "$seconds" ]; then
  echo "::error::how long coverage took isn't in $seconds"
  exit 1
fi
took=$(cat "$seconds")
echo "Coverage took $((took / 60)) min $((took % 60)) s, of the $minutes it's held to." | tee -a "$summary"
if [ "$took" -gt $((minutes * 60)) ]; then
  echo "::error::coverage took $((took / 60)) minutes, past the $minutes it's held to: find what made it slower, as its tests that ran a minute or more show"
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
