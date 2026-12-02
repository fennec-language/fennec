#!/usr/bin/env bash
# Puts a signed launcher release in the bucket `fennec self update` reads, `fennec-dl`, served at
# https://dl.fennec-lang.dev (docs/releases.md). The release workflow runs it, in the `release`
# environment, when it's started by hand on a tag that's been signed:
#
#   release-upload.sh install               fetches rclone, pinned by version and hash
#   release-upload.sh check                 lists the bucket, writing nothing, so the token is proved
#                                           before anything is published
#   release-upload.sh upload VERSION BUILT SIGNED
#
# `upload` takes the launcher archives and manifest this run built from the tag in BUILT, and what
# the signer put on the GitHub release in SIGNED: the manifest and its `.sig`, and the archives'
# SHA256SUMS and its `.sig`, and `newest` and its `.sig`. It uploads nothing, and fails saying why,
# unless:
#   - the release has a `.sig`, and its signatures are the ones the launcher needs, from the release
#     keys built into `fennec-dist`: with none built in yet, nothing is ever uploaded;
#   - the manifest signed is the manifest this run built, byte for byte, and each archive is the
#     manifest's, so what's uploaded is what was rebuilt and signed;
#   - the SHA256SUMS signed is the archives', and two of the release keys signed it, as the install
#     scripts check it, against the keys written into `site/public/install.sh`;
#   - `newest` names this launcher, two of the release keys signed it, as the launcher and the install
#     scripts each check it, and its number is above the bucket's `newest`, which names no newer
#     launcher (`fennec_dist::newest`).
# Then it uploads the archives, their SHA256SUMS and its `.sig`, which `install.sh` and
# `install.ps1` check what they download against, the manifest and its `.sig` under
# `launcher/v<VERSION>/`, never replacing a file there with other bytes, and `newest` last, so
# nothing that reads it sees a version whose files aren't all there. It reads `newest` and the
# manifest back from the public address.
#
# The bucket's token is R2_ACCOUNT_ID, R2_ACCESS_KEY_ID and R2_SECRET_ACCESS_KEY. RELEASE_UPLOAD_RCLONE
# and RELEASE_UPLOAD_DIST name the rclone and fennec-dist to run, RELEASE_UPLOAD_BUCKET the bucket
# (`r2:fennec-dl`), RELEASE_UPLOAD_PUBLIC its public address for the launcher, and
# RELEASE_UPLOAD_INSTALLER the install script whose keys SHA256SUMS is checked against.
set -euo pipefail

rclone_version=v1.76.0
rclone_sha256=b00f00b3266c3764413afe599d3ec316f6f43b3e0ea8a0bc1d186d2133e46df7
rclone=${RELEASE_UPLOAD_RCLONE:-${RUNNER_TEMP:-/tmp}/rclone/rclone}
dist=${RELEASE_UPLOAD_DIST:-target/release/fennec-dist}
bucket=${RELEASE_UPLOAD_BUCKET:-r2:fennec-dl}
public=${RELEASE_UPLOAD_PUBLIC:-https://dl.fennec-lang.dev/launcher}
installer=${RELEASE_UPLOAD_INSTALLER:-site/public/install.sh}

refuse() {
  echo "::error::release-upload: $*. Nothing was uploaded." >&2
  exit 1
}

# How many of the release keys signed the file $1 in the namespace $3, with the signatures in $2,
# one after another, said as `install.sh` would say it. Checked as `install.sh`
# checks them, with ssh-keygen, against the keys written into it: what goes up is what an install
# takes.
signers() {
  local folder signature signer count
  folder=$(mktemp -d)
  sed -n "/^release_keys='\$/,/^'\$/p" "$installer" | sed '1d;$d' |
    awk -v namespace="$3" 'NF { n++; printf "fennec-release-%d namespaces=\"%s\" %s\n", n, namespace, $0 }' > "$folder/allowed_signers"
  awk -v at="$folder/signature." '/^-----BEGIN SSH SIGNATURE-----/ { n++ } n { print > (at n) }' "$2"
  : > "$folder/signers"
  for signature in "$folder"/signature.*; do
    [ -f "$signature" ] || continue
    signer=$(ssh-keygen -Y find-principals -s "$signature" -f "$folder/allowed_signers" 2> /dev/null) || continue
    if ssh-keygen -Y verify -f "$folder/allowed_signers" -I "$signer" -n "$3" -s "$signature" < "$1" > /dev/null 2>&1; then
      echo "$signer" >> "$folder/signers"
    fi
  done
  count=$(sort -u "$folder/signers" | grep -c .) || count=0
  echo "signed by $count of the $(grep -c . "$folder/allowed_signers" || true) release keys the install scripts trust"
  rm -rf "$folder"
  [ "$count" -ge 2 ]
}

# rclone reaches R2 as S3, configured here rather than in a file. The token is limited to the one
# bucket, so rclone mustn't try to make it.
r2() {
  : "${R2_ACCOUNT_ID:?set the release environment secrets}" "${R2_ACCESS_KEY_ID:?}" "${R2_SECRET_ACCESS_KEY:?}"
  env RCLONE_CONFIG_R2_TYPE=s3 RCLONE_CONFIG_R2_PROVIDER=Cloudflare \
    RCLONE_CONFIG_R2_ACCESS_KEY_ID="$R2_ACCESS_KEY_ID" RCLONE_CONFIG_R2_SECRET_ACCESS_KEY="$R2_SECRET_ACCESS_KEY" \
    RCLONE_CONFIG_R2_ENDPOINT="https://$R2_ACCOUNT_ID.r2.cloudflarestorage.com" RCLONE_CONFIG_R2_NO_CHECK_BUCKET=true \
    "$rclone" --config /dev/null "$@"
}

case "${1:-}" in
  install)
    folder=$(dirname "$rclone")
    zip="rclone-$rclone_version-linux-amd64.zip"
    mkdir -p "$folder"
    curl -fsSL --retry 3 -o "$folder/$zip" "https://github.com/rclone/rclone/releases/download/$rclone_version/$zip"
    echo "$rclone_sha256  $folder/$zip" | sha256sum -c --quiet - ||
      refuse "$zip isn't the rclone pinned here: its SHA-256 isn't $rclone_sha256"
    unzip -q -j -o "$folder/$zip" "rclone-$rclone_version-linux-amd64/rclone" -d "$folder"
    "$rclone" version | head -n 1
    ;;

  check)
    # Listing writes nothing, and a token that's wrong, expired or for another bucket can't.
    if ! listed=$(r2 lsf --max-depth 1 "$bucket" 2>&1); then
      refuse "the release environment's token can't list $bucket, so it can't upload either: $listed"
    fi
    echo "release-upload: the token lists $bucket: $(echo "$listed" | grep -c . || true) entries at its top"
    ;;

  upload)
    version=${2:?give the version, like 1.0.0}
    built=${3:?and the folder of what this run built}
    signed=${4:?and the folder of what the signer put on the release}
    manifest="fennec-launcher-v$version.manifest"
    sums="fennec-launcher-v$version.SHA256SUMS"

    [ -f "$built/$manifest" ] || refuse "this run built no $manifest"
    [ -f "$signed/$manifest.sig" ] ||
      refuse "launcher v$version isn't signed: the release has no $manifest.sig. It's uploaded only once it's been rebuilt and signed (docs/releases.md)"
    [ -f "$signed/$manifest" ] || refuse "the release has a $manifest.sig but no $manifest"
    [ -f "$signed/newest" ] && [ -f "$signed/newest.sig" ] ||
      refuse "the release has no newest and newest.sig, which say this launcher is the newest (docs/releases.md)"
    [ -f "$signed/$sums" ] && [ -f "$signed/$sums.sig" ] ||
      refuse "launcher v$version's sums aren't signed: the release needs $sums and $sums.sig, which the install scripts check (docs/releases.md)"
    cmp -s "$built/$manifest" "$signed/$manifest" ||
      refuse "the manifest signed isn't the one this run built from the tag: $(diff "$signed/$manifest" "$built/$manifest" | head -n 10 | paste -s -d ' ' -)"
    if ! verdict=$("$dist" verify launcher "$signed/$manifest" "$signed/$manifest.sig" 2>&1); then
      refuse "launcher v$version isn't signed as it needs to be: $verdict"
    fi
    echo "release-upload: $verdict"

    # The archives the manifest names, each the manifest's own size and hash.
    archives=()
    while read -r _ name _; do
      [ -f "$built/$name" ] || refuse "the manifest names $name, which this run didn't build"
      archives+=("$built/$name")
    done < <(tail -n +2 "$signed/$manifest")
    [ "${#archives[@]}" -gt 0 ] || refuse "the manifest names no archives"
    "$dist" manifest launcher "$version" "${archives[@]}" | cmp -s - "$signed/$manifest" ||
      refuse "the archives aren't the ones the manifest names"

    # What's newest names this launcher, signed as the launcher and the install scripts each check
    # it.
    if ! verdict=$("$dist" verify newest "$signed/newest" "$signed/newest.sig" 2>&1); then
      refuse "the release's newest isn't signed as the launcher needs: $verdict"
    fi
    if ! said=$(signers "$signed/newest" "$signed/newest.sig" fennec-newest); then
      refuse "the release's newest isn't signed as the install scripts need: it's $said, and they need 2"
    fi
    named=$(sed -n 's/^launcher //p' "$signed/newest")
    [ "$named" = "$version" ] || refuse "the release's newest names launcher ${named:-none}, not $version"
    number=$(sed -n 's/^fennec newest //p' "$signed/newest")
    echo "release-upload: $verdict"

    # Never back: the bucket's `newest` only moves to a higher number and a launcher no older.
    # A bucket that can't be read stops it, rather than read as one with no `newest`.
    if ! there=$(r2 lsf --files-only --max-depth 2 --include /launcher/newest "$bucket" 2>&1); then
      refuse "couldn't read $bucket: $there"
    fi
    live="" live_number=""
    if [ -n "$there" ]; then
      live_text=$(r2 cat "$bucket/launcher/newest") || refuse "couldn't read the bucket's newest"
      live=$(sed -n 's/^launcher //p' <<< "$live_text")
      live_number=$(sed -n 's/^fennec newest //p' <<< "$live_text")
    fi
    if [ -n "$live" ] && [ "$live" != "$version" ] &&
      [ "$(printf '%s\n%s\n' "$live" "$version" | sort -V | tail -n 1)" = "$live" ]; then
      refuse "the bucket's newest launcher is $live, newer than $version"
    fi
    if [ -n "$live_number" ] && [ "$number" -lt "$live_number" ]; then
      refuse "the release's newest is number $number, below the bucket's, number $live_number: each newest signed is numbered above the last"
    fi

    # What the installers check a launcher they download against, by each archive's name: the
    # archives' own, and signed as the installers check it.
    made="$(mktemp -d)/SHA256SUMS"
    for archive in "${archives[@]}"; do
      if command -v sha256sum > /dev/null; then
        hash=$(sha256sum "$archive")
      else
        hash=$(shasum -a 256 "$archive")
      fi
      printf '%s  %s\n' "${hash%% *}" "$(basename "$archive")"
    done | LC_ALL=C sort -k 2 > "$made"
    if ! cmp -s "$made" "$signed/$sums"; then
      # diff says 1 when they differ, which is what's being said.
      shown=$(diff "$signed/$sums" "$made" | head -n 6 | paste -s -d ' ' -) || true
      refuse "the $sums signed isn't the SHA-256 of the archives this run built: $shown"
    fi
    if ! verdict=$(signers "$signed/$sums" "$signed/$sums.sig" fennec-launcher); then
      refuse "launcher v$version's $sums isn't signed as the install scripts need: it's $verdict, and they need 2"
    fi
    echo "release-upload: $sums is $verdict"

    # The version's files never change once they're up, so they're cached for good, and a file
    # already there with other bytes stops the upload.
    # Each file, and the name it goes up as: the sums as the installers fetch them.
    files=()
    for archive in "${archives[@]}"; do
      files+=("$archive" "$(basename "$archive")")
    done
    files+=("$signed/$sums" SHA256SUMS "$signed/$sums.sig" SHA256SUMS.sig)
    files+=("$signed/$manifest" "$manifest" "$signed/$manifest.sig" "$manifest.sig")
    for ((at = 0; at < ${#files[@]}; at += 2)); do
      file=${files[at]} name=${files[at + 1]}
      r2 copyto --immutable --header-upload "Cache-Control: public, max-age=31536000, immutable" \
        "$file" "$bucket/launcher/v$version/$name" ||
        refuse "$name couldn't be uploaded, or launcher/v$version/ already holds other bytes by that name. What went up before it is in the bucket, but its newest still names ${live:-nothing}"
      echo "release-upload: uploaded launcher/v$version/$name"
    done
    # Its signatures first, so `newest` is never read beside another's.
    for name in newest.sig newest; do
      r2 copyto --header-upload "Cache-Control: no-cache" "$signed/$name" "$bucket/launcher/$name" ||
        refuse "launcher/v$version/ is up, but $name couldn't be put beside it"
    done
    echo "release-upload: newest is number $number, launcher $version"

    # Read back as a person's launcher reads them, past any cache.
    fresh=""
    case "$public" in http*) fresh="?uploaded=$(date +%s)" ;; esac
    curl -fsSL --retry 3 "$public/newest$fresh" | cmp -s - "$signed/newest" ||
      { echo "::error::release-upload: $public/newest isn't the newest signed" >&2; exit 1; }
    curl -fsSL --retry 3 "$public/v$version/$manifest$fresh" | cmp -s - "$signed/$manifest" ||
      { echo "::error::release-upload: $public/v$version/$manifest isn't the manifest signed" >&2; exit 1; }
    echo "release-upload: $public serves launcher v$version"
    ;;

  *)
    echo "usage: release-upload.sh install | check | upload VERSION BUILT SIGNED" >&2
    exit 2
    ;;
esac
