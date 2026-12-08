#!/usr/bin/env bash
# shrink-only.sh [BASE]: holds the lists `.github/shrink-only.txt` names to what they hold at BASE,
# by default where this branch and `origin/main` meet. Each is counted as that file says: its lines
# that aren't blank or a comment, and for some the sum of the number each line ends with. One
# that's grown fails, unless a commit message on the branch since BASE has a line
# `Grows <path>: #N ...`, naming the issue for what it adds. A list taken off `.github/shrink-only.txt`
# while its file is still there fails too, so a list can't leave the check to grow. A list whose
# file is gone has shrunk to nothing, and one that wasn't there at BASE starts at what it holds.
set -uo pipefail

manifest=.github/shrink-only.txt
base=${1:-$(git merge-base HEAD origin/main)} || { echo "shrink-only: no base to compare with" >&2; exit 2; }
[ -f "$manifest" ] || { echo "shrink-only: there's no $manifest" >&2; exit 2; }

# The entries of the text on standard input, and with `sum`, the sum of each one's last number.
counted() {
  local entries
  entries=$(grep -vE '^[[:space:]]*(#|$)' || true)
  if [ -z "$entries" ]; then
    echo "0 0"
    return
  fi
  printf '%s\n' "$entries" | awk '{ lines++; if ($NF ~ /^[0-9]+$/) total += $NF } END { print lines + 0, total + 0 }'
}

# The paths a manifest's text names, one a line.
listed() {
  grep -vE '^[[:space:]]*(#|$)' | cut -f1 || true
}

# Whether a commit message on the branch has a line `Grows <path>: ...#N...`.
named() {
  local line
  while IFS= read -r line; do
    case $line in
      "Grows $1: "*) [[ $line =~ \#[0-9]+ ]] && return 0 ;;
    esac
  done <<< "$messages"
  return 1
}

work=$(mktemp -d)
trap '/bin/rm -rf "$work"' EXIT
entries="$work/entries" listed_before="$work/listed-before"
grep -vE '^[[:space:]]*(#|$)' "$manifest" > "$entries" || true
git show "$base:$manifest" > "$work/manifest-before" 2> /dev/null || true
listed < "$work/manifest-before" > "$listed_before"
listed < "$manifest" > "$work/listed-now"
messages=$(git log --format=%B "$base..HEAD" 2> /dev/null || true)
failed=0
while IFS=$'\t' read -r path how; do
  [ -f "$path" ] || continue
  git cat-file -e "$base:$path" 2> /dev/null || continue
  read -r lines total <<< "$(counted < "$path")"
  git show "$base:$path" > "$work/before"
  read -r lines_before total_before <<< "$(counted < "$work/before")"
  grown=""
  [ "$lines" -gt "$lines_before" ] && grown="$lines_before entries to $lines"
  if [ "$how" = lines,sum ] && [ "$total" -gt "$total_before" ]; then
    grown="${grown:+$grown, and }its counts from $total_before to $total"
  fi
  [ -n "$grown" ] || continue
  if named "$path"; then
    echo "shrink-only: $path grew, $grown, and a commit names the issue"
    continue
  fi
  echo "shrink-only: $path may only shrink, and grew, $grown: fix what was added, or name its issue in a commit's message on this branch, in a line \`Grows $path: #N, what and why\`" >&2
  failed=1
done < "$entries"

while read -r path; do
  [ -f "$path" ] || continue
  if ! grep -qxF "$path" "$work/listed-now"; then
    echo "shrink-only: $path was taken off $manifest, but it's still there: a list leaves the check when its file goes" >&2
    failed=1
  fi
done < "$listed_before"

exit "$failed"
