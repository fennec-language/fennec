#!/usr/bin/env bash
# Tries `site/public/install.sh` against launcher releases in a folder, named by
# FENNEC_LAUNCHER_DIST as a `file://` address, whose `fennec` is a script that says its version and
# makes a toolchain when asked to install one. It installs the launcher `newest` names and then
# Fennec; run again when `newest` names an older launcher, it keeps the newer one there; what a stopped install or
# remove left in `toolchains` isn't taken for Fennec installed; and cut short at any byte before
# its last line, as a dropped download leaves it, it runs nothing. Its SHA256SUMS has to be signed
# by two of the release keys, here three made for the test and written into a copy of the script:
# signed by one, by one twice, by a key it doesn't trust, in another namespace, or not at all, or
# changed after it was signed, nothing is installed. So with `newest`, which has to be signed by two
# in its own namespace, unexpired, and numbered no lower than the one the launcher kept. With no
# keys written in, as now, it installs nothing.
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

# Three release keys, and a fourth the script doesn't trust, made for the test.
for key in 1 2 3 4; do
  ssh-keygen -q -t ed25519 -N '' -C "throwaway test key $key" -f "$work/key$key"
done
# The script with keys 1 to 3 written in, as RELEASE_KEYS would be.
keyed="$work/install.sh"
cat "$work/key1.pub" "$work/key2.pub" "$work/key3.pub" > "$work/keys"
sed "/^release_keys='\$/r $work/keys" "$script" > "$keyed"

# Signs the file $1 with the keys numbered after it, in the namespace NAMESPACE or the launcher's,
# the signatures one after another in $1.sig.
sign() {
  local file=$1
  shift
  : > "$file.sig"
  for key in "$@"; do
    cp "$file" "$work/signing"
    ssh-keygen -q -Y sign -f "$work/key$key" -n "${NAMESPACE:-fennec-launcher}" "$work/signing"
    cat "$work/signing.sig" >> "$file.sig"
    rm -f "$work/signing" "$work/signing.sig"
  done
}

# A launcher release of version $1 in the folder `$work/dist`, with its SHA256SUMS, signed by the
# keys numbered after it: 1 and 2 if none are.
release() {
  local version=$1 top="fennec-launcher-v$1-$target"
  shift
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
  if [ "$#" -eq 0 ]; then set -- 1 2; fi
  sign "$folder/SHA256SUMS" "$@"
}

# Runs the script with the test's keys written in, or the one SCRIPT names, as `sh` reads it from a
# pipe, with a `newest` naming launcher $1, into the home $2. The `newest` is numbered one past the
# last, good until EXPIRES or for long, and signed by NEWEST_KEYS, or keys 1 and 2.
number=0
install() {
  number=$((number + 1))
  printf 'fennec newest %s\nexpires %s\ntoolchain 0.9.0\nlauncher %s\n' "$number" "${EXPIRES:-2999-01-01}" "$1" > "$work/dist/newest"
  # shellcheck disable=SC2086
  NAMESPACE=fennec-newest sign "$work/dist/newest" ${NEWEST_KEYS:-1 2}
  env HOME="$work/user" FENNEC_HOME="$2" FENNEC_LAUNCHER_DIST="file://$work/dist" sh < "${SCRIPT:-$keyed}" > /dev/null 2> "$work/said"
}

# Installing $1 into a home of its own is refused, saying $2, and installs nothing.
refused() {
  local home="$work/refused-$1"
  if install "$1" "$home"; then
    fail "launcher $1 was installed: $(cat "$work/said")"
  fi
  grep -qF "$2" "$work/said" || fail "launcher $1 wasn't refused for what it should be: $(cat "$work/said")"
  [ ! -e "$home/bin/fennec" ] || fail "launcher $1 was refused, but put in place"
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

# What's newest signed by one key, expired, or numbered below the one the launcher kept: nothing is
# installed.
NEWEST_KEYS=1 refused 0.2.0 "what's newest is signed by 1 of the 3 release keys, and it needs 2"
NEWEST_KEYS="1 4" refused 0.2.0 "what's newest is signed by 1 of the 3 release keys, and it needs 2"
EXPIRES=2020-01-01 refused 0.2.0 "was good until 2020-01-01: one is signed at each release"
mkdir -p "$work/refused-0.2.0"
printf 'fennec newest 9999\nexpires 2999-01-01\ntoolchain 0.9.0\nlauncher 0.2.0\n' > "$work/refused-0.2.0/newest"
refused 0.2.0 "older than number 9999 read before"
rm -rf "$work/refused-0.2.0"

# A version that isn't one, from `latest` or FENNEC_LAUNCHER_VERSION, and a mirror that isn't
# HTTPS: nothing is fetched or installed.
refused "0.2.0/../../elsewhere" "\`0.2.0/../../elsewhere\` isn't a version"
for wrong in "../x" "0.2.0;x" "latest"; do
  env HOME="$work/user" FENNEC_HOME="$work/not-a-version" FENNEC_LAUNCHER_DIST="file://$work/dist" \
    FENNEC_LAUNCHER_VERSION="$wrong" sh < "$keyed" > /dev/null 2> "$work/said" && fail "version $wrong was installed"
  grep -qF "isn't a version" "$work/said" || fail "version $wrong wasn't refused as one: $(cat "$work/said")"
done
env HOME="$work/user" FENNEC_HOME="$work/plain-http" FENNEC_LAUNCHER_DIST="http://127.0.0.1:9/launcher" \
  sh < "$keyed" > /dev/null 2> "$work/said" && fail "a plain http mirror was taken"
grep -qF "only an https:// address is taken" "$work/said" || fail "a plain http mirror wasn't refused: $(cat "$work/said")"
[ ! -e "$work/not-a-version/bin" ] && [ ! -e "$work/plain-http/bin" ] || fail "something was installed from a refused run"

# Signed as it isn't enough: nothing is installed.
release 0.3.1 1
refused 0.3.1 "signed by 1 of the 3 release keys, and it needs 2"
release 0.3.2 1 1
refused 0.3.2 "signed by 1 of the 3 release keys, and it needs 2"
release 0.3.3 1 4
refused 0.3.3 "signed by 1 of the 3 release keys, and it needs 2"
NAMESPACE=fennec-toolchain release 0.3.4 1 2
refused 0.3.4 "signed by 0 of the 3 release keys, and it needs 2"
release 0.3.5 1 2
rm "$work/dist/v0.3.5/SHA256SUMS.sig"
refused 0.3.5 "has no SHA256SUMS.sig, so it isn't signed"
release 0.3.6 1 2
# The bucket's own sums for another archive, put beside the signature for the first.
printf 'tampered\n' >> "$work/build/fennec-launcher-v0.3.6-$target/fennec-fetch"
tar -czf "$work/dist/v0.3.6/fennec-launcher-v0.3.6-$target.tar.gz" -C "$work/build" "fennec-launcher-v0.3.6-$target"
(cd "$work/dist/v0.3.6" && { sha256sum ./*.tar.gz 2> /dev/null || shasum -a 256 ./*.tar.gz; } | sed 's# \./# #' > SHA256SUMS)
refused 0.3.6 "signed by 0 of the 3 release keys, and it needs 2"
release 0.3.7 2 3
install 0.3.7 "$work/two-three" || fail "a launcher keys 2 and 3 signed wasn't installed: $(cat "$work/said")"
# The script as it is, with no keys written in, installs nothing.
SCRIPT=$script refused 0.3.7 "this installer trusts no release keys yet, so it installs nothing"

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
