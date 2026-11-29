#!/usr/bin/env bash
# asan-reports.sh: what AddressSanitizer reported in a job, from every program the job ran, kept in
# files rather than on the programs' standard error, so a report is seen whatever the test that ran
# the program checks. A test that only checks a program failed passes one the sanitizer stopped, and
# `fennec test` counts a test whose program it stopped as one that failed; a report in a file
# fails the job either way. A `main` that failed read freed memory in every program like it
# (#2752), and the job whose runtime could have seen it ran only programs that ended with 0.
#
# The job's ASAN_OPTIONS name the files, with `log_path=<folder>/report`: each program the sanitizer
# stops writes `report.<its process>` there.
#
#   asan-reports.sh start   before the tests: runs `.github/canaries/use-after-free.c` under the
#                           job's ASAN_OPTIONS, and passes only if its report is in the folder, so
#                           a job whose sanitizer isn't on, or whose reports go elsewhere, fails
#                           here; the canary's report is then moved out of the folder
#   asan-reports.sh check   after them, run even when they failed: fails if any program left a
#                           report, showing each, and if `start` didn't pass in this job
set -u
root=$(cd "$(dirname "$0")/../.." && pwd)

# The folder ASAN_OPTIONS's `log_path` names, or nothing.
folder=""
IFS=: read -r -a options <<< "${ASAN_OPTIONS:-}"
for option in "${options[@]}"; do
  case "$option" in
    log_path=*/report) folder=${option#log_path=}; folder=${folder%/report} ;;
  esac
done
if [ -z "$folder" ]; then
  echo "::error::ASAN_OPTIONS ($ASAN_OPTIONS) don't send reports to files: they need log_path=<a folder>/report"
  exit 1
fi
canary="$folder.canary"

# Each report in the folder, one a line.
reports() {
  local report
  for report in "$folder"/report.*; do
    [ -f "$report" ] && echo "$report"
  done
}

case "${1:-}" in
  start)
    mkdir -p "$folder" "$canary" || exit 1
    left=$(reports)
    if [ -n "$left" ]; then
      echo "::error::reports were in $folder before anything ran:"
      echo "$left"
      exit 1
    fi
    work=$(mktemp -d) || exit 1
    trap 'rm -rf "$work"' EXIT
    if ! cc -fsanitize=address -g -O1 "$root/.github/canaries/use-after-free.c" -o "$work/freed" 2> "$work/built.txt"; then
      echo "::error::the planted read of freed memory didn't build"
      cat "$work/built.txt"
      exit 1
    fi
    status=0
    "$work/freed" > /dev/null 2> "$work/said.txt" || status=$?
    found=$(reports)
    if [ "$status" -eq 0 ] || [ -z "$found" ] || ! grep -q heap-use-after-free $found; then
      echo "::error::the planted read of freed memory left no report in $folder (it exited $status), so AddressSanitizer isn't on here or its reports go elsewhere"
      cat "$work/said.txt"
      exit 1
    fi
    if [ -s "$work/said.txt" ]; then
      echo "::error::the planted read of freed memory was reported on standard error too, so a test reading it would see a report it then passes over"
      cat "$work/said.txt"
      exit 1
    fi
    mv $found "$canary/" || exit 1
    echo "AddressSanitizer writes its reports to $folder: the planted read of freed memory left one there, and exited $status"
    ;;
  check)
    if ! ls "$canary"/report.* > /dev/null 2>&1; then
      echo "::error::no planted report in $canary: \`asan-reports.sh start\` didn't pass in this job, so nothing shows reports would have been seen"
      exit 1
    fi
    found=$(reports)
    if [ -z "$found" ]; then
      echo "No program reported anything to AddressSanitizer's files in $folder"
      exit 0
    fi
    stopped=0
    for report in $found; do
      stopped=$((stopped + 1))
      # A report's first lines name what was done, and its stack the program, as `(name:arch+...)`.
      what=$(grep -m1 'ERROR: AddressSanitizer' "$report")
      echo "::error::AddressSanitizer: ${what#*AddressSanitizer: } ($(basename "$report"))"
      cat "$report"
      echo
    done
    echo "$stopped programs were stopped by AddressSanitizer"
    exit 1
    ;;
  *)
    echo "usage: asan-reports.sh start|check" >&2
    exit 2
    ;;
esac
