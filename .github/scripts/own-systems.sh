#!/usr/bin/env bash
# Which of Windows and macOS have code of their own that a change touches, a line each: `windows`,
# `macos`, both or nothing. A pull request is tested on Linux, and also on each of these, since no
# Linux test runs that code; every other change is first tested on them by the night's run on main
# (`ci-windows-macos.yml`).
#
#   .github/scripts/own-systems.sh [BASE [HEAD]]
#
# BASE is `HEAD^1` and HEAD `HEAD` unless given: a pull request's checkout is it merged into main,
# whose first parent is main, so the diff between them is the pull request's change alone.
#
# Changed Rust and C is read with the whole function around each change, and its attributes: a line
# inside a `#[cfg(windows)]` function needn't say so itself. That takes in a function where any
# line names the system, which is a little too much rather than too little. Comments don't count,
# and nor does a slice's `.windows(n)`. A module of one system's own whose `cfg` is on the `mod`
# line and whose name doesn't say isn't seen, but fails the night's run if it breaks. Of the 53
# changes on main before 2026-12-23, this named Windows for 3 and macOS for none.
set -euo pipefail
base=${1:-HEAD^1}
head=${2:-HEAD}
git rev-parse -q --verify "$base^{commit}" > /dev/null || { echo "::error::there's no $base to compare with" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
printf '*.rs diff=rust\n*.c diff=cpp\n*.h diff=cpp\n' > "$work/attributes"

# The files' names, both of a moved one's, which count when one says the system.
git diff --name-only --no-renames "$base" "$head" -- crates .github/scripts/windows.sh .github/scripts/windows-check.sh > "$work/names"
# Code with what's around it, and what Cargo's files say, where a line stands alone.
git -c core.attributesFile="$work/attributes" diff --no-color --no-ext-diff -U0 -W "$base" "$head" -- \
  'crates/*.rs' 'crates/*.c' 'crates/*.h' > "$work/code"
git diff --no-color --no-ext-diff -U0 "$base" "$head" -- '*Cargo.toml' Cargo.lock .cargo/config.toml > "$work/cargo"
# Lines of the files alone, less the diff's own first column, comments and `.windows(n)`. A function
# ends for git where the next one's first line is, so the next one's attributes and comments come
# with it: unchanged ones at the end of a hunk are held back, and dropped with it.
awk '
  /^(diff --git|index |--- |\+\+\+ |@@ )/ { held = ""; next }
  /^ *(#\[|\/\/)/ && /^ / { held = held $0 "\n"; next }
  /^[-+ ]/ { printf "%s%s\n", held, $0; held = "" }
' "$work/code" \
  | sed -E 's/^.//; s,//.*,,; s,^ *(/\*|\*).*,,; s/\.windows\(//g' > "$work/lines"
sed -E -n '/^(diff --git|index |--- |\+\+\+ |@@ )/d; /^[-+]/{ s/^.//; s/#.*//; p; }' "$work/cargo" >> "$work/lines"
cat "$work/names" >> "$work/lines"

if grep -qiE 'windows|_WIN32|mingw|gnullvm' "$work/lines"; then echo windows; fi
if grep -qiE 'macos|darwin|__APPLE__|"apple"|kqueue' "$work/lines"; then echo macos; fi
