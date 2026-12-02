#!/usr/bin/env bash
# Tries `site/public/install.sh` against launcher releases in a folder, named by
# FENNEC_LAUNCHER_DIST as a `file://` address, whose `fennec` is a script that says its version and
# makes a toolchain when asked to install one. It installs a launcher and then Fennec; run again
# when `latest` names an older launcher, it keeps the newer one there; what a stopped install or
# remove left in `toolchains` isn't taken for Fennec installed; and cut short at any byte before
# its last line, as a dropped download leaves it, it runs nothing.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
script="$here/../../site/public/install.sh"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}

case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) target=aarch64-apple-darwin ;;
  Darwin-x86_64) target=x86_64-apple-darwin ;;
  Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
  Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
  *) echo "no release for this machine to test with" >&2; exit 1 ;;
esac

# A launcher release of version $1 in the folder `$work/dist`, with its SHA256SUMS.
release() {
  local version=$1 top="fennec-launcher-v$1-$target"
  local folder="$work/dist/v$version"
  mkdir -p "$work/build/$top" "$folder"
  cat > "$work/build/$top/fennec" << EOF
#!/bin/sh
case "\$1 \$2" in
  "self version") echo $version ;;
  "toolchain install") mkdir -p "\$FENNEC_HOME/toolchains/0.9.0" && : > "\$FENNEC_HOME/toolchains/0.9.0/manifest" && echo 0.9.0 ;;
  *) exit 3 ;;
esac
EOF
  printf '#!/bin/sh\n' > "$work/build/$top/fennec-setup"
  printf '#!/bin/sh\n' > "$work/build/$top/fennec-fetch"
  chmod 755 "$work/build/$top"/*
  tar -czf "$folder/$top.tar.gz" -C "$work/build" "$top"
  (cd "$folder" && { sha256sum "$top.tar.gz" 2> /dev/null || shasum -a 256 "$top.tar.gz"; } > SHA256SUMS)
}

# Runs the script, as `sh` reads it from a pipe, with `latest` naming $1, into the home $2.
install() {
  echo "$1" > "$work/dist/latest"
  env HOME="$work/user" FENNEC_HOME="$2" FENNEC_LAUNCHER_DIST="file://$work/dist" sh < "$script" > /dev/null 2> "$work/said"
}

mkdir -p "$work/user"
release 0.1.0
release 0.2.0

home="$work/home"
install 0.2.0 "$home" || fail "a first install failed: $(cat "$work/said")"
[ "$("$home/bin/fennec" self version)" = 0.2.0 ] || fail "a first install didn't install the launcher 0.2.0"
[ -f "$home/toolchains/0.9.0/manifest" ] || fail "a first install didn't install Fennec"
grep -qF "installed Fennec 0.9.0" "$work/said" || fail "a first install didn't say it installed Fennec: $(cat "$work/said")"

install 0.1.0 "$home" || fail "an install with an older latest failed: $(cat "$work/said")"
[ "$("$home/bin/fennec" self version)" = 0.2.0 ] || fail "an older launcher was put over a newer one"
grep -qF "the launcher installed, 0.2.0, is newer than 0.1.0, so it's kept" "$work/said" ||
  fail "keeping the newer launcher wasn't said: $(cat "$work/said")"
grep -qF "Fennec is installed already" "$work/said" || fail "a toolchain installed was taken for none: $(cat "$work/said")"

# What a stopped install and a stopped remove leave: neither is Fennec installed.
left="$work/left"
mkdir -p "$left/toolchains/.0.4.2.123" "$left/toolchains/0.4.3/lib"
: > "$left/toolchains/.0.4.2.123/manifest"
install 0.2.0 "$left" || fail "an install beside leftovers failed: $(cat "$work/said")"
[ -f "$left/toolchains/0.9.0/manifest" ] || fail "leftovers in toolchains were taken for Fennec installed: $(cat "$work/said")"

# Cut short before `main` on the last line, at the end of each line and at every 13th byte: nothing
# is made.
size=$(wc -c < "$script")
last=$(tail -n 1 "$script" | wc -c)
cuts=0
ends=$(awk '{ at += length($0) + 1; print at }' "$script")
for at in $(seq 1 13 "$((size - last + 3))") $ends; do
  [ "$at" -lt "$((size - last + 4))" ] || continue
  head -c "$at" "$script" | env HOME="$work/user" FENNEC_HOME="$work/cut" FENNEC_LAUNCHER_DIST="file://$work/dist" sh > /dev/null 2>&1
  if [ -e "$work/cut" ]; then
    fail "cut at byte $at of $size, the script made $work/cut"
    rm -rf "$work/cut"
    break
  fi
  cuts=$((cuts + 1))
done
[ "$cuts" -gt 300 ] || fail "only $cuts cuts were tried"

if [ "$failures" -ne 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "every check passed: $cuts cuts ran nothing"
