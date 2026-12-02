#!/bin/sh
# Installs Fennec: curl -fsSL https://fennec-lang.dev/install.sh | sh
#
# It installs the launcher, `fennec`, into ~/.fennec/bin: the newest launcher release, as two of the
# release keys say in `newest`, or the one FENNEC_LAUNCHER_VERSION names (like 0.1.0), checked
# against the release's SHA256SUMS, which two of the release keys have to have signed, as they
# sign the launcher itself. A launcher installed already that's newer is kept. Then the launcher
# installs the newest Fennec, which it checks is signed by the release keys, unless one is
# installed already. From then on `fennec` runs the version each kit's kit.toml pins, and installs
# one the first time a kit asks for it. Nothing outside ~/.fennec is changed: it says what to add
# to PATH instead of editing a shell's profile.
#
# FENNEC_HOME puts it somewhere other than ~/.fennec. FENNEC_LAUNCHER_DIST is where launcher
# releases are fetched from, as `fennec self update` reads it, for a mirror or a test.
#
# Everything is in `main`, called on the last line: piped to `sh`, a download cut short anywhere
# defines functions and runs nothing.
set -eu

say() { printf 'fennec: %s\n' "$*" >&2; }
fail() { say "$*"; exit 1; }

# Fetches $1 into $2, over HTTPS only, as the launcher fetches: never plain HTTP, not even through
# a redirect, so what's downloaded has at least TLS between it and the network. A `file://` folder
# is taken too, for a mirror on this machine or a test.
fetch() {
  if command -v curl > /dev/null 2>&1; then
    curl --proto '=https,file' --proto-redir '=https' --tlsv1.2 -fsSL --retry 3 -o "$2" "$1"
  elif command -v wget > /dev/null 2>&1; then
    wget --https-only -q -O "$2" "$1"
  else
    fail "this needs curl or wget to download Fennec"
  fi
}

# The keys that sign releases, as `RELEASE_KEYS` in crates/dist/src/lib.rs holds them, an OpenSSH
# public key line each: a test holds the two lists the same. There are none yet: until there are,
# nothing verifies, so nothing is installed, as the launcher installs nothing.
release_keys='
'

# Checks that two of the release keys signed the file $1, in the namespace $3, with the signatures in
# $2, one after another, said as $4 if they didn't. OpenSSH's ssh-keygen checks each, in a folder of
# its own in `$work`. Not the bucket's word, a mirror's or TLS's: only the keys'.
signed() {
  command -v ssh-keygen > /dev/null 2>&1 ||
    fail "checking the launcher's signatures needs ssh-keygen, which comes with OpenSSH: install it, and run this again"
  checking="$work/checking-$3"
  mkdir -p "$checking"
  printf '%s\n' "$release_keys" |
    awk -v namespace="$3" 'NF { n++; printf "fennec-release-%d namespaces=\"%s\" %s\n", n, namespace, $0 }' > "$checking/allowed_signers"
  [ -s "$checking/allowed_signers" ] || fail "this installer trusts no release keys yet, so it installs nothing"
  awk -v at="$checking/signature." '/^-----BEGIN SSH SIGNATURE-----/ { n++ } n { print > (at n) }' "$2"
  : > "$checking/signers"
  for signature in "$checking"/signature.*; do
    [ -f "$signature" ] || continue
    signer=$(ssh-keygen -Y find-principals -s "$signature" -f "$checking/allowed_signers" 2> /dev/null) || continue
    if ssh-keygen -Y verify -f "$checking/allowed_signers" -I "$signer" -n "$3" -s "$signature" < "$1" > /dev/null 2>&1; then
      echo "$signer" >> "$checking/signers"
    fi
  done
  count=$(sort -u "$checking/signers" | grep -c .) || count=0
  [ "$count" -ge 2 ] ||
    fail "$4 is signed by $count of the $(grep -c . "$checking/allowed_signers") release keys, and it needs 2, so nothing was installed"
}

# The number of the `newest` $1 says it is.
numbered() {
  sed -n 's/^fennec newest \([0-9][0-9]*\)$/\1/p' "$1" | head -n 1
}

# Whether version $1 comes before $2, both plain, as 0.4.2 before 0.4.10.
older() {
  [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -t . -k 1,1n -k 2,2n -k 3,3n | head -n 1)" = "$1" ]
}

main() {
  dist=${FENNEC_LAUNCHER_DIST:-https://dl.fennec-lang.dev/launcher}
  case "$dist" in
    https://* | file://*) ;;
    *) fail "FENNEC_LAUNCHER_DIST is $dist: only an https:// address is taken, or a file:// folder" ;;
  esac
  home=${FENNEC_HOME:-$HOME/.fennec}

  case "$(uname -s)-$(uname -m)" in
    Darwin-arm64) target=aarch64-apple-darwin ;;
    Darwin-x86_64) target=x86_64-apple-darwin ;;
    Linux-x86_64) target=x86_64-unknown-linux-gnu ;;
    Linux-aarch64 | Linux-arm64) target=aarch64-unknown-linux-gnu ;;
    *) fail "there's no Fennec release for $(uname -s) on $(uname -m) yet" ;;
  esac

  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT

  version=${FENNEC_LAUNCHER_VERSION:-}
  if [ -z "$version" ]; then
    # Which launcher is newest is what two of the release keys say in `newest`, not the bucket's or
    # a mirror's word, as the launcher itself reads it: its number never below one read before, as
    # the launcher keeps the last it read, and not past the day it's good for.
    fetch "$dist/newest" "$work/newest" || fail "couldn't find what's newest at $dist/newest"
    fetch "$dist/newest.sig" "$work/newest.sig" ||
      fail "$dist/newest has no newest.sig, so it isn't signed, and nothing was installed"
    signed "$work/newest" "$work/newest.sig" fennec-newest "what's newest"
    number=$(numbered "$work/newest")
    expires=$(sed -n 's/^expires \([0-9]\{4\}-[0-9]\{2\}-[0-9]\{2\}\)$/\1/p' "$work/newest" | head -n 1)
    # The whole line: what isn't a version is refused as one below.
    version=$(sed -n 's/^launcher \(.*\)$/\1/p' "$work/newest" | head -n 1)
    [ -n "$number" ] && [ -n "$expires" ] && [ -n "$version" ] ||
      fail "$dist/newest doesn't say its number, the day it's good until and the newest launcher; set FENNEC_LAUNCHER_VERSION to the one you want"
    [ "$(date -u +%Y%m%d)" -le "$(printf '%s' "$expires" | tr -d -)" ] ||
      fail "what's newest at $dist/newest was good until $expires: one is signed at each release, so it hasn't had a new one since, and what's newest can't be told from it"
    known=""
    if [ -f "$home/newest" ]; then known=$(numbered "$home/newest"); fi
    [ -z "$known" ] || [ "$number" -ge "$known" ] ||
      fail "what's newest at $dist/newest is number $number, older than number $known read before: a mirror behind the releases, or one holding Fennec back"
  fi
  version=${version#v}
  # A version as the launcher takes one, and nothing else: it goes into addresses and file names,
  # so `latest`, a mirror's word, can't hold a `/` or `..` that takes the download elsewhere.
  case "$version" in
    [0-9]*) ;;
    *) fail "\`$version\` isn't a version, so nothing was installed" ;;
  esac
  case "$version" in
    *[!0-9A-Za-z.+-]*) fail "\`$version\` isn't a version, so nothing was installed" ;;
  esac
  [ "${#version}" -le 64 ] || fail "\`$version\` is too long for a version, so nothing was installed"

  archive="fennec-launcher-v$version-$target.tar.gz"
  say "downloading the Fennec launcher $version for $target"
  fetch "$dist/v$version/$archive" "$work/$archive" || fail "there's no launcher $version for $target"
  fetch "$dist/v$version/SHA256SUMS" "$work/SHA256SUMS" || fail "launcher $version has no SHA256SUMS to check it against"
  fetch "$dist/v$version/SHA256SUMS.sig" "$work/SHA256SUMS.sig" ||
    fail "launcher $version's SHA256SUMS has no SHA256SUMS.sig, so it isn't signed, and nothing was installed"
  signed "$work/SHA256SUMS" "$work/SHA256SUMS.sig" fennec-launcher "the launcher's SHA256SUMS"

  expected=$(awk -v name="$archive" '$2 == name || $2 == "*" name { print $1 }' "$work/SHA256SUMS")
  [ -n "$expected" ] || fail "$archive isn't in the release's SHA256SUMS"
  if command -v sha256sum > /dev/null 2>&1; then
    actual=$(sha256sum "$work/$archive" | awk '{ print $1 }')
  else
    actual=$(shasum -a 256 "$work/$archive" | awk '{ print $1 }')
  fi
  [ "$actual" = "$expected" ] || fail "$archive doesn't match its checksum, so it wasn't installed"

  tar -xzf "$work/$archive" -C "$work"
  unpacked="$work/fennec-launcher-v$version-$target"
  for program in fennec fennec-setup fennec-fetch; do
    [ -f "$unpacked/$program" ] || fail "$archive has no $program in it"
  done
  # Its user's alone, as fennec makes it: what's kept there is run. One that's another user's, or
  # that anyone can write to, may hold what isn't this user's, so it's refused, as fennec refuses it.
  if [ -e "$home" ]; then
    [ -n "$(find "$home" -prune -user "$(id -u)")" ] || fail "$home is another user's: set FENNEC_HOME to a folder of your own"
    [ -z "$(find "$home" -prune -perm -0002)" ] || fail "$home can be written by anyone, so what's in it may not be yours: \`chmod -R go-w $home\` fixes it, or remove it"
  fi
  # Never an older launcher over a newer one, as `fennec self update` never puts one: run again
  # when what's newest, or FENNEC_LAUNCHER_VERSION, names an older launcher, it keeps the one there.
  # One too old to say its version is older than any that can.
  installed=""
  if [ -x "$home/bin/fennec" ]; then
    installed=$(FENNEC_HOME="$home" "$home/bin/fennec" self version 2> /dev/null | tr -d '[:space:]') || installed=""
  fi
  if [ -n "$installed" ] && older "$version" "$installed"; then
    say "the launcher installed, $installed, is newer than $version, so it's kept"
  else
    (umask 077 && mkdir -p "$home/bin")
    chmod go-rwx "$home"
    # Each put in place by a rename, so a `fennec` running now goes on as it was.
    for program in fennec fennec-setup fennec-fetch; do
      mv "$unpacked/$program" "$home/bin/.$program.new"
      chmod 755 "$home/bin/.$program.new"
      mv -f "$home/bin/.$program.new" "$home/bin/$program"
    done
    say "installed the Fennec launcher $version in $home/bin"
  fi

  # The launcher alone can't start a kit: it runs a version of Fennec, and none is installed yet.
  # Only a version's folder with its manifest is one: what a stopped install or remove left, a
  # folder starting with `.` or one with no manifest, isn't.
  if [ -n "$(find "$home/toolchains" -mindepth 2 -maxdepth 2 -name manifest -path "$home/toolchains/[!.]*/manifest" 2> /dev/null | head -n 1)" ]; then
    say "Fennec is installed already: \`fennec toolchain install --latest\` adds the newest"
  else
    say "installing the newest Fennec"
    FENNEC_HOME="$home" "$home/bin/fennec" toolchain install --latest > "$work/installed" ||
      fail "the launcher is installed, but it couldn't install Fennec: \`fennec toolchain install --latest\` tries again"
    say "installed Fennec $(cat "$work/installed")"
  fi

  case ":$PATH:" in
    *":$home/bin:"*) ;;
    *) say "add it to PATH, in your shell's profile: export PATH=\"$home/bin:\$PATH\"" ;;
  esac
}

main "$@"
