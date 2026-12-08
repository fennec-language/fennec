#!/usr/bin/env bash
# process-words.sh: refuses words that point at how the work was organized rather than at the
# code, in every file git tracks: a review's round, the coordinator, and a lane, by its name, as
# "coverage lane", "coverage-lane" or "runtime 2 lane", or as "a lane", "the lanes'" and the like.
# A reader can't open a review round or someone's notes, and a
# comment or a doc that points there tells them nothing. Say what was found and when instead, as
# "(found 2026-12-04)", or what the code does.
#
# Left out: where "lane" is the word for a part of a SIMD register or a hash's state (the crypto
# and BLAKE3 code), and this script and its test, which have to name the words.
set -uo pipefail

words='review(er)? rounds?|coordinator|\b(coverage|runtime|llvm|checker|tooling|stdlib|selfhost|design|docs|security|release|fuzz|perf)([- ]\d+)?[- ]lanes?\b|\b(a|another|one|each|every|other|their|the|this|that) lanes?\b'
found=$(git grep -n -I -i -P "$words" -- . \
  ':!crates/rt/src/stdlib/crypto' ':!crates/blake3' \
  ':!.github/scripts/process-words.sh' ':!.github/scripts/test-process-words.sh')
case $? in
  1) exit 0 ;;
  0) ;;
  *) echo "process-words: git grep couldn't search" >&2; exit 2 ;;
esac
echo "$found" >&2
echo "process-words: these point at a review round, the coordinator or a lane, which no reader can open: say what was found and when, or what the code does" >&2
exit 1
