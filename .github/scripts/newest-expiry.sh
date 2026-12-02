#!/usr/bin/env bash
# newest-expiry.sh [URL]: fails, saying so, once the `newest` the bucket serves expires within 30
# days, or has. Each launcher's `--latest` and `self update`, and the install scripts, refuse an
# expired `newest` (`fennec_dist::newest`), so one not signed again in time stops every update and
# every first install. The release workflow runs this each night, so a red night says so a month
# ahead: sign a new `newest` (docs/releases.md). Until one is published, there's nothing to check.
#
# URL is where `newest` is served, https://dl.fennec-lang.dev/launcher/newest by default, or a
# `file://` path for a test. NEWEST_TODAY gives today as `2027-06-01`, for a test.
set -euo pipefail
url=${1:-https://dl.fennec-lang.dev/launcher/newest}
warn_days=30
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# A day as seconds since 1970, on Linux's date or a Mac's.
seconds() {
  date -u -d "$1" +%s 2> /dev/null || date -u -j -f "%Y-%m-%d %H:%M:%S" "$1 00:00:00" +%s
}

status=0
curl -sS -o "$work/newest" -w '%{http_code}' "$url" > "$work/code" 2> "$work/said" || status=$?
code=$(cat "$work/code")
if [ "$status" -ne 0 ] && [ "$code" != 404 ] && [ "$code" != 000 ]; then
  echo "::error::newest-expiry: couldn't read $url: $(cat "$work/said")" >&2
  exit 1
fi
if [ "$code" = 404 ] || { [ "$status" -ne 0 ] && [ "${url#file://}" != "$url" ]; }; then
  echo "newest-expiry: $url isn't published yet, so there's nothing to check"
  exit 0
fi
[ "$status" -eq 0 ] || { echo "::error::newest-expiry: couldn't read $url: $(cat "$work/said")" >&2; exit 1; }
expires=$(sed -n 's/^expires \([0-9]\{4\}-[0-9]\{2\}-[0-9]\{2\}\)$/\1/p' "$work/newest" | head -n 1)
[ -n "$expires" ] || { echo "::error::newest-expiry: $url says no day it's good until" >&2; exit 1; }
today=${NEWEST_TODAY:-$(date -u +%Y-%m-%d)}
left=$(( ($(seconds "$expires") - $(seconds "$today")) / 86400 ))
if [ "$left" -lt 0 ]; then
  echo "::error::newest-expiry: the newest at $url was good until $expires, ${left#-} days ago: every update and first install refuses it until a new one is signed (docs/releases.md)" >&2
  exit 1
fi
if [ "$left" -le "$warn_days" ]; then
  echo "::error::newest-expiry: the newest at $url is good until $expires, $left days from now: sign a new one before then (docs/releases.md), or every update and first install stops" >&2
  exit 1
fi
echo "newest-expiry: the newest at $url is good until $expires, $left days from now"
