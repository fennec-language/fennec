#!/usr/bin/env bash
# Tests shrink-only.sh on a repository of its own: a list that shrinks or holds passes, one that
# grows fails, unless a commit on the branch names its issue in a `Grows <path>: #N` line, a count
# going up fails a `lines,sum` list, and a list taken off the manifest while its file is still
# there fails.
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
mkdir .github
printf '# lists\ndebt.txt\tlines\ncounts.txt\tlines,sum\n' > .github/shrink-only.txt
printf '# what is left\none\ntwo\n' > debt.txt
printf 'a 3\nb 0\n' > counts.txt
git add -A && git commit --quiet -m base
base=$(git rev-parse HEAD)
git checkout --quiet -b branch

# What the check says of the branch as it is now, by its exit.
outcome() {
  "$here/shrink-only.sh" "$base" > /dev/null 2>&1
  echo $?
}

check "nothing changed passes" 0 "$(outcome)"
printf '# what is left\none\n' > debt.txt
git commit --quiet -am "one fixed"
check "a list that shrank passes" 0 "$(outcome)"
printf '# what is left\none\nthree\nfour\n' > debt.txt
git commit --quiet -am "two more"
check "a list that grew fails" 1 "$(outcome)"
git commit --quiet --allow-empty -m "names it" -m "Grows debt.txt: three and four, until #12 lands"
check "one a commit names an issue for passes" 0 "$(outcome)"
git commit --quiet --allow-empty -m "Grows other.txt: #13"
printf 'a 4\nb 0\n' > counts.txt
git commit --quiet -am "a count up"
check "a count up fails, as naming another list's issue doesn't cover it" 1 "$(outcome)"
printf 'a 3\nb 0\n' > counts.txt
git commit --quiet -am "the count back"
printf '# lists\ncounts.txt\tlines,sum\n' > .github/shrink-only.txt
git commit --quiet -am "debt.txt off the list"
check "a list taken off while its file is there fails" 1 "$(outcome)"
git rm --quiet debt.txt
git commit --quiet -m "debt.txt gone"
check "a list taken off with its file passes" 0 "$(outcome)"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "all passed"
