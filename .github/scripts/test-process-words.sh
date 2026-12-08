#!/usr/bin/env bash
# Tests process-words.sh on a repository of its own: a comment naming a review round, the
# coordinator or a lane fails, and the same file without them passes, as does "lane" in the crypto
# code, where it's the word for part of a hash's state.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap '/bin/rm -rf "$work"' EXIT
failures=0

check() {
  if [ "$2" = "$3" ]; then
    echo "ok: $1"
  else
    echo "FAILED: $1: expected '$2', got '$3'"
    failures=$((failures + 1))
  fi
}

export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
git init --quiet --initial-branch=main "$work/repo"
cd "$work/repo" || exit 1
mkdir -p src crates/rt/src/stdlib/crypto
printf '// Reads a line.\n' > src/lib.rs
printf '/// Fills one lane of the state.\n' > crates/rt/src/stdlib/crypto/argon2.rs
git add -A

outcome() {
  git add -A
  "$here/process-words.sh" > /dev/null 2>&1
  echo $?
}

check "plain comments, and a hash's lane, pass" 0 "$(outcome)"
for said in "found in reviewer round 3" "in the coordinator's notes" "the runtime lane's sweep" "the coverage-lane's rows" "the runtime 2 lane's fix" "as another lane's build may be"; do
  printf '// Reads a line (%s).\n' "$said" > src/lib.rs
  check "\"$said\" fails" 1 "$(outcome)"
done
printf '// Reads a line (found 2026-12-04).\n' > src/lib.rs
check "the date it was found passes" 0 "$(outcome)"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "all passed"
