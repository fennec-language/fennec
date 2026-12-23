#!/usr/bin/env bash
# Tries `own-systems.sh` on a throwaway repository: a change to one system's own code names it,
# and a change beside it, or that only looks like one, doesn't.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
cd "$work" || exit 1
git init -q .
git config user.name test
git config user.email test@example.com
mkdir -p crates/rt/src .github/scripts docs
cat > crates/rt/src/lib.rs << 'EOF'
/// Says how many. On Windows it's one more.
pub fn shared(n: usize) -> usize {
    let a = n + 1;
    a
}

#[cfg(windows)]
pub fn opened(n: usize) -> usize {
    let first = n;

    let second = first + 1;

    let third = second + 1;

    let fourth = third + 1;
    fourth
}

#[cfg(target_os = "macos")]
pub fn waited(n: usize) -> usize {
    let first = n;

    let second = first + 1;

    let third = second + 1;

    let fourth = third + 1;
    fourth
}

pub fn pairs(list: &[u8]) -> usize {
    list.windows(2).count()
}
EOF
printf '[dependencies]\nlibc = "1"\n' > crates/rt/Cargo.toml
echo '#!/bin/sh' > .github/scripts/windows.sh
echo 'Windows and macOS.' > docs/guide.md
git add -A
git commit -qm base

# Checks a change made by the sed script `$3` to the file `$2` names `$4`.
names() {
  sed -i.bak -e "$3" "$2" && rm "$2.bak"
  git diff --quiet && { echo "FAILED: $1: the change changed nothing"; failures=$((failures + 1)); }
  git commit -qam "$1"
  local said
  said=$("$here/own-systems.sh" 2>&1)
  said=${said//$'\n'/ }
  if [ "$said" != "$4" ]; then
    echo "FAILED: $1: expected '$4', got '$said'"
    failures=$((failures + 1))
  fi
  git reset -q --hard HEAD^
}
names "a shared function" crates/rt/src/lib.rs 's/let a = n + 1/let a = n + 2/' ""
names "a comment naming Windows" crates/rt/src/lib.rs "s/On Windows it's one more/On Windows it's two more/" ""
names "a slice's windows" crates/rt/src/lib.rs 's/windows(2)/windows(3)/' ""
names "the last line of a Windows function, far from its attribute" crates/rt/src/lib.rs '/cfg(windows)/,/^}/s/fourth = third + 1/fourth = third + 2/' "windows"
names "the last line of a macOS function" crates/rt/src/lib.rs '/macos/,/^}/s/fourth = third + 1/fourth = third + 2/' "macos"
names "both" crates/rt/src/lib.rs 's/fourth = third + 1/fourth = third + 2/' "windows macos"
names "a dependency only Windows has" crates/rt/Cargo.toml "\$a windows-sys = \"1\"" "windows"
names "any other dependency" crates/rt/Cargo.toml 's/"1"/"2"/' ""
names "Windows' own script" .github/scripts/windows.sh "\$a true" "windows"
names "a page naming both" docs/guide.md 's/and/or/' ""

# With nothing to compare with, it fails rather than naming nothing.
"$here/own-systems.sh" missing > /dev/null 2>&1 && { echo "FAILED: it passed with no base"; failures=$((failures + 1)); }

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "own-systems.sh: every case as it should be"
