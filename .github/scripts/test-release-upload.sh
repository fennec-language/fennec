#!/usr/bin/env bash
# Tries `release-upload.sh` against a bucket in a folder, with an rclone and a fennec-dist that
# answer as theirs do: nothing goes up unless the release is signed, the manifest signed is the one
# built, the archives are its own, their SHA256SUMS is theirs and two of the release keys signed
# it, checked with ssh-keygen against throwaway keys written into a copy of `install.sh`, and
# `newest` names it, is signed as the launcher and the install scripts need, numbered above the
# bucket's and naming nothing older; `newest` goes up last; a file
# already up never changes; and `check` writes nothing.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}

mkdir -p "$work/bin"
# An rclone whose `r2:` is the folder `$work/bucket`, as rclone does: `lsf` lists, `cat` reads,
# `copyto` writes, and with `--immutable` refuses to change a file that's there with other bytes.
# It fails as a wrong token does when `$work/denied` exists, and notes each write in `$work/wrote`.
cat > "$work/bin/rclone" << 'EOF'
#!/usr/bin/env bash
[ -e "$WORK/denied" ] && { echo "AccessDenied: 403" >&2; exit 1; }
[ "$RCLONE_CONFIG_R2_TYPE" = s3 ] && [ "$RCLONE_CONFIG_R2_ENDPOINT" = https://account.r2.cloudflarestorage.com ] || exit 9
immutable=0 include="" args=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --immutable) immutable=1 ;;
    --include) include=$2; shift ;;
    --config | --max-depth | --header-upload) shift ;;
    --*) ;;
    *) args+=("$1") ;;
  esac
  shift
done
command=${args[0]}
args=("${args[@]:1}")
at() { echo "$WORK/bucket/${1#r2:fennec-dl}"; }
case "$command" in
  lsf)
    if [ -n "$include" ]; then
      if [ -f "$(at "${args[0]}")$include" ]; then echo "${include#/}"; fi
    else
      ls "$(at "${args[0]}")"
    fi
    ;;
  cat) cat "$(at "${args[0]}")" ;;
  copyto)
    to=$(at "${args[1]}")
    if [ -f "$to" ] && ! cmp -s "${args[0]}" "$to"; then
      [ "$immutable" = 1 ] && { echo "Source and destination exist but do not match: immutable file modified" >&2; exit 1; }
    fi
    mkdir -p "$(dirname "$to")"
    cp "${args[0]}" "$to"
    echo "${args[1]#r2:fennec-dl/}" >> "$WORK/wrote"
    ;;
  *) exit 2 ;;
esac
EOF
# A fennec-dist whose manifest is each archive's name, size and hash, and whose `verify` passes a
# `.sig` that says it's signed by two keys, as the release keys' would.
cat > "$work/bin/fennec-dist" << 'EOF'
#!/usr/bin/env bash
case "$1" in
  manifest)
    echo "fennec $2 $3"
    shift 3
    for archive in "$@"; do
      echo "aarch64-apple-darwin $(basename "$archive") $(wc -c < "$archive" | tr -d ' ') $(shasum -a 256 "$archive" | cut -d ' ' -f 1)"
    done
    ;;
  verify)
    # `newest` is checked by ssh-keygen too, against the test's keys, which this can't know.
    if [ "$2" = newest ]; then echo "fennec newest: signed as it needs to be"; exit 0; fi
    grep -q 'two of the release keys' "$4" || { echo "error: the launcher release is signed by 0 of the 0 keys this build of Fennec trusts, and it needs 2" >&2; exit 1; }
    echo "fennec launcher: signed as it needs to be"
    ;;
esac
EOF
chmod +x "$work/bin/rclone" "$work/bin/fennec-dist"

# Three release keys, made for the test, written into a copy of the install script, whose keys the
# sums are checked against.
for key in 1 2 3; do
  ssh-keygen -q -t ed25519 -N '' -C "throwaway test key $key" -f "$work/key$key"
done
cat "$work/key1.pub" "$work/key2.pub" "$work/key3.pub" > "$work/keys"
sed "/^release_keys='\$/r $work/keys" "$here/../../site/public/install.sh" > "$work/install.sh"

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

# What's newest, naming launcher $1, numbered $2, signed by the keys numbered after them, in the
# release's folder.
number=0
newest() {
  printf 'fennec newest %s\nexpires 2999-01-01\ntoolchain %s\nlauncher %s\n' "$2" "$1" "$1" > "$work/signed/newest"
  shift 2
  NAMESPACE=fennec-newest sign "$work/signed/newest" "$@"
}

# A release of launcher `$1`: what this run built, and what the signer put on the release.
release() {
  rm -rf "$work/built" "$work/signed" "$work/wrote"
  mkdir -p "$work/built" "$work/signed"
  echo "launcher $1 for the Arm Mac" > "$work/built/fennec-launcher-v$1-aarch64-apple-darwin.tar.gz"
  echo "launcher $1 for Linux" > "$work/built/fennec-launcher-v$1-aarch64-unknown-linux-gnu.tar.gz"
  "$work/bin/fennec-dist" manifest launcher "$1" "$work"/built/*.tar.gz > "$work/built/fennec-launcher-v$1.manifest"
  cp "$work/built/fennec-launcher-v$1.manifest" "$work/signed/"
  echo "signed by two of the release keys" > "$work/signed/fennec-launcher-v$1.manifest.sig"
  (cd "$work/built" && shasum -a 256 fennec-launcher-v*.tar.gz | LC_ALL=C sort -k 2) > "$work/signed/fennec-launcher-v$1.SHA256SUMS"
  sign "$work/signed/fennec-launcher-v$1.SHA256SUMS" 1 2
  newest "$1" "$((number += 1))" 1 2
}
upload() {
  env PATH="$work/bin:$PATH" WORK="$work" R2_ACCOUNT_ID=account R2_ACCESS_KEY_ID=id R2_SECRET_ACCESS_KEY=secret \
    RELEASE_UPLOAD_RCLONE="$work/bin/rclone" RELEASE_UPLOAD_DIST="$work/bin/fennec-dist" \
    RELEASE_UPLOAD_PUBLIC="file://$work/bucket/launcher" RELEASE_UPLOAD_INSTALLER="$work/install.sh" \
    "$here/release-upload.sh" "$@" > "$work/said" 2>&1
}
# Nothing was written to the bucket.
untouched() {
  [ -f "$work/wrote" ] && fail "$1, yet it wrote $(paste -s -d ' ' - < "$work/wrote")"
  grep -q 'Nothing was uploaded' "$work/said" || fail "$1, and it didn't say nothing was uploaded: $(cat "$work/said")"
}
mkdir -p "$work/bucket"

# The token check lists the bucket, and writes nothing.
upload check || fail "the check failed on a token that lists the bucket: $(cat "$work/said")"
[ -f "$work/wrote" ] && fail "the check wrote to the bucket"
touch "$work/denied"
upload check && fail "the check passed on a token the bucket refused"
grep -q "can't list r2:fennec-dl" "$work/said" || fail "a refused token didn't say so: $(cat "$work/said")"
rm "$work/denied"
env -u R2_SECRET_ACCESS_KEY PATH="$work/bin:$PATH" RELEASE_UPLOAD_RCLONE="$work/bin/rclone" \
  "$here/release-upload.sh" check > /dev/null 2>&1 && fail "the check passed with no token"

# What isn't signed, rebuilt and its own never goes up.
release 1.0.0
rm "$work/signed/fennec-launcher-v1.0.0.manifest.sig"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "an unsigned release was uploaded"
untouched "an unsigned release was refused"
grep -q "isn't signed: the release has no fennec-launcher-v1.0.0.manifest.sig" "$work/said" || fail "it didn't say the release isn't signed: $(cat "$work/said")"

release 1.0.0
echo "signed by one key" > "$work/signed/fennec-launcher-v1.0.0.manifest.sig"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "a release the release keys didn't sign was uploaded"
untouched "a badly signed release was refused"
grep -q "isn't signed as it needs to be: error: the launcher release is signed by 0 of the 0 keys" "$work/said" || fail "it didn't say why the signatures fall short: $(cat "$work/said")"

release 1.0.0
echo "aarch64-apple-darwin fennec-launcher-v1.0.0-x86_64-pc-windows-gnullvm.zip 9 abc" >> "$work/signed/fennec-launcher-v1.0.0.manifest"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "a manifest other than the one built was uploaded"
untouched "another manifest was refused"
grep -q "isn't the one this run built" "$work/said" || fail "it didn't say the manifests differ: $(cat "$work/said")"

release 1.0.0
echo "changed" >> "$work/built/fennec-launcher-v1.0.0-aarch64-apple-darwin.tar.gz"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "an archive that isn't the manifest's was uploaded"
untouched "a changed archive was refused"

release 1.0.0
rm "$work/built/fennec-launcher-v1.0.0-aarch64-unknown-linux-gnu.tar.gz"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "a release missing an archive was uploaded"
untouched "a missing archive was refused"

# Sums not signed, signed by one key, or not the archives' never go up.
release 1.0.0
rm "$work/signed/fennec-launcher-v1.0.0.SHA256SUMS.sig"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "sums with no signature were uploaded"
untouched "unsigned sums were refused"
grep -q "sums aren't signed: the release needs fennec-launcher-v1.0.0.SHA256SUMS and fennec-launcher-v1.0.0.SHA256SUMS.sig" "$work/said" ||
  fail "it didn't say the sums aren't signed: $(cat "$work/said")"

release 1.0.0
sign "$work/signed/fennec-launcher-v1.0.0.SHA256SUMS" 3
upload upload 1.0.0 "$work/built" "$work/signed" && fail "sums one key signed were uploaded"
untouched "sums one key signed were refused"
grep -q "isn't signed as the install scripts need: it's signed by 1 of the 3 release keys the install scripts trust, and they need 2" "$work/said" ||
  fail "it didn't say the sums are signed by one key: $(cat "$work/said")"

release 1.0.0
echo "0000  fennec-launcher-v1.0.0-x86_64-pc-windows-gnullvm.zip" >> "$work/signed/fennec-launcher-v1.0.0.SHA256SUMS"
sign "$work/signed/fennec-launcher-v1.0.0.SHA256SUMS" 1 2
upload upload 1.0.0 "$work/built" "$work/signed" && fail "sums other than the archives' were uploaded"
untouched "other sums were refused"
grep -q "isn't the SHA-256 of the archives this run built" "$work/said" || fail "it didn't say the sums differ: $(cat "$work/said")"

# What's newest, missing, naming another launcher, or signed by one key, never goes up.
release 1.0.0
rm "$work/signed/newest.sig"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "a release with no newest.sig was uploaded"
untouched "a release with no newest.sig was refused"
grep -q "the release has no newest and newest.sig" "$work/said" || fail "it didn't say newest is missing: $(cat "$work/said")"
release 1.0.0
newest 0.9.0 "$((number += 1))" 1 2
upload upload 1.0.0 "$work/built" "$work/signed" && fail "a newest naming another launcher was uploaded"
untouched "a newest naming another launcher was refused"
grep -q "the release's newest names launcher 0.9.0, not 1.0.0" "$work/said" || fail "it didn't say newest names another: $(cat "$work/said")"
release 1.0.0
newest 1.0.0 "$((number += 1))" 3
upload upload 1.0.0 "$work/built" "$work/signed" && fail "a newest one key signed was uploaded"
untouched "a newest one key signed was refused"
grep -q "the release's newest isn't signed as the install scripts need: it's signed by 1 of the 3" "$work/said" || fail "it didn't say newest is signed by one: $(cat "$work/said")"

# A signed release goes up, `newest` last, and reads back.
release 1.0.0
upload upload 1.0.0 "$work/built" "$work/signed" || fail "a signed release wasn't uploaded: $(cat "$work/said")"
[ "$(tail -n 1 "$work/wrote")" = launcher/newest ] || fail "newest didn't go up last: $(paste -s -d ' ' - < "$work/wrote")"
uploads=$(wc -l < "$work/wrote")
[ "${uploads// /}" = 8 ] || fail "it didn't upload two archives, their SHA256SUMS and its .sig, the manifest, its .sig, and newest and its .sig: $(paste -s -d ' ' - < "$work/wrote")"
cmp -s "$work/bucket/launcher/v1.0.0/SHA256SUMS" "$work/signed/fennec-launcher-v1.0.0.SHA256SUMS" || fail "the SHA256SUMS up isn't the one signed"
cmp -s "$work/bucket/launcher/v1.0.0/SHA256SUMS.sig" "$work/signed/fennec-launcher-v1.0.0.SHA256SUMS.sig" || fail "the SHA256SUMS.sig up isn't the one signed"
# What the installers check an archive against: each archive's SHA-256, by its name.
for archive in "$work"/built/fennec-launcher-v1.0.0-*; do
  name=$(basename "$archive")
  wanted=$(shasum -a 256 "$archive")
  wanted=${wanted%% *}
  grep -qx "$wanted  $name" "$work/bucket/launcher/v1.0.0/SHA256SUMS" || fail "SHA256SUMS doesn't give $name its hash: $(cat "$work/bucket/launcher/v1.0.0/SHA256SUMS")"
done
cmp -s "$work/bucket/launcher/newest" "$work/signed/newest" || fail "the bucket's newest isn't the one signed"
cmp -s "$work/bucket/launcher/newest.sig" "$work/signed/newest.sig" || fail "the bucket's newest.sig isn't the one signed"
[ ! -e "$work/bucket/launcher/latest" ] || fail "latest went up, which nothing reads now"
for file in fennec-launcher-v1.0.0-aarch64-apple-darwin.tar.gz fennec-launcher-v1.0.0.manifest fennec-launcher-v1.0.0.manifest.sig; do
  cmp -s "$work/bucket/launcher/v1.0.0/$file" "$( [ -f "$work/built/$file" ] && echo "$work/built/$file" || echo "$work/signed/$file")" || fail "$file in the bucket isn't what was signed"
done
grep -q 'serves launcher v1.0.0' "$work/said" || fail "it didn't read the release back: $(cat "$work/said")"

# The same again is fine; other bytes under a version already up aren't.
upload upload 1.0.0 "$work/built" "$work/signed" || fail "uploading the same release again failed: $(cat "$work/said")"
rm -f "$work/wrote"
echo "another build" > "$work/bucket/launcher/v1.0.0/fennec-launcher-v1.0.0-aarch64-apple-darwin.tar.gz"
upload upload 1.0.0 "$work/built" "$work/signed" && fail "a file already up was replaced with other bytes"
grep -q 'already holds other bytes' "$work/said" || fail "it didn't say a file up there differs: $(cat "$work/said")"
grep -qs launcher/newest "$work/wrote" && fail "newest moved after a file failed to go up"

# `newest` only moves on: to a newer launcher, and a higher number.
release 1.1.0
upload upload 1.1.0 "$work/built" "$work/signed" || fail "a newer release wasn't uploaded: $(cat "$work/said")"
grep -qx 'launcher 1.1.0' "$work/bucket/launcher/newest" || fail "newest didn't move to 1.1.0"
release 1.0.1
upload upload 1.0.1 "$work/built" "$work/signed" && fail "an older release moved newest back"
untouched "an older release was refused"
grep -q "bucket's newest launcher is 1.1.0, newer than 1.0.1" "$work/said" || fail "it didn't say newest is newer: $(cat "$work/said")"
release 1.10.0
upload upload 1.10.0 "$work/built" "$work/signed" || fail "1.10.0 was taken as older than 1.1.0: $(cat "$work/said")"
release 1.12.0
newest 1.12.0 1 1 2
upload upload 1.12.0 "$work/built" "$work/signed" && fail "a newest numbered below the bucket's was uploaded"
untouched "a newest numbered below the bucket's was refused"
grep -q "the release's newest is number 1, below the bucket's" "$work/said" || fail "it didn't say the number is below: $(cat "$work/said")"

# A bucket that can't be read isn't taken for one without `newest`.
release 1.11.0
touch "$work/denied"
upload upload 1.11.0 "$work/built" "$work/signed" && fail "a bucket that couldn't be read was uploaded to"
rm "$work/denied"
untouched "an unreadable bucket was refused"
grep -q "couldn't read r2:fennec-dl" "$work/said" || fail "it didn't say the bucket couldn't be read: $(cat "$work/said")"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "release-upload.sh: every case as it should be"
