#!/usr/bin/env bash
# asan-selfcheck.sh: builds `.github/canaries/use-after-free.c` with AddressSanitizer and runs it
# under this job's ASAN_OPTIONS, and passes only if the sanitizer reported the read of freed memory.
# Each ASan job runs it first, so a job whose sanitizer was never on, or whose options swallow its
# reports, fails at the start rather than passing all night having checked nothing. It proves the
# sanitizer is there; the weekly canaries prove a report turns the step red.
#
#   .github/scripts/asan-selfcheck.sh [the compiler, `cc` unless given]
set -u
compiler=${1:-cc}
root=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
if ! "$compiler" -fsanitize=address -g -O1 "$root/.github/canaries/use-after-free.c" -o "$work/freed" 2> "$work/built.txt"; then
  echo "::error::the AddressSanitizer self-check didn't build with $compiler"
  cat "$work/built.txt"
  exit 1
fi
status=0
"$work/freed" > /dev/null 2> "$work/said.txt" || status=$?
if [ "$status" -eq 0 ] || ! grep -q "heap-use-after-free" "$work/said.txt"; then
  echo "::error::AddressSanitizer didn't report a read of freed memory here (it exited $status), so it isn't on in this job, or ASAN_OPTIONS hide its reports"
  cat "$work/said.txt"
  exit 1
fi
echo "AddressSanitizer is on: it reported the planted read of freed memory, and exited $status"
