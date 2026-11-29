#!/usr/bin/env bash
# A newcomer's first hour, as the site and the guide tell it, against a release's archive: the
# commands of the front page's install box, run word for word in a home with nothing in it, then
# `fennec test`, `fennec fmt` and `fennec check` in the kit they made, and the guide's HTTP server,
# answering a request.
#
#   .github/scripts/first-hour.sh fennec-v0.4.2-x86_64-unknown-linux-gnu.tar.gz
#
# The commands are read from `site/src/pages/index.astro` and the server from `docs/guide.md`, so
# what's checked is what a person reads: change either and this runs the change, and a box or a
# sample it can't find fails it. The one thing put in place is where they're fetched from, which
# nothing outside a release can be: the installer is this checkout's `site/public/install.sh`, read
# where the box says `https://fennec-lang.dev/install.sh`, and the archive is served to it from a
# folder, through `FENNEC_DOWNLOAD` and `FENNEC_VERSION`, the installer's own. The installer's line
# saying what to add to PATH is followed as it's said.
#
# It reads only those three files of the checkout, so on Linux it runs in a fresh container with
# nothing else in it, which the release workflow gives it.
set -euo pipefail
archive=$(cd "$(dirname "${1:?give the toolchain archive to try}")" && pwd)/$(basename "$1")
repo=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

fail() {
  echo "::error::first hour: $*" >&2
  exit 1
}
# Runs the command for at most `$1` seconds by the clock, in which a first build can take a while,
# so a hang fails here and names what hung.
limited() {
  local seconds=$1
  shift
  "$@" &
  local pid=$!
  (sleep "$seconds" && kill -9 "$pid" 2> /dev/null && echo "::error::first hour: stopped after ${seconds}s: $*" >&2) &
  local watcher=$!
  local status=0
  wait "$pid" || status=$?
  kill "$watcher" 2> /dev/null || true
  wait "$watcher" 2> /dev/null || true
  return "$status"
}

# The version and platform, from the archive's name, as the installer names what it fetches.
name=$(basename "$archive")
version='' target=''
for each in aarch64-apple-darwin x86_64-apple-darwin x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu; do
  case "$name" in
    fennec-*-"$each".tar.gz)
      target=$each
      version=${name#fennec-}
      version=${version%-"$each".tar.gz}
      ;;
  esac
done
[ -n "$target" ] || fail "$name isn't the toolchain's archive for a platform the site installs"

# The install box's commands: each `$` line of its terminal, as HTML has them.
box=$(awk '/id="install"/ { inside = 1 } inside && /<\/pre>/ { print; exit } inside' "$repo/site/src/pages/index.astro")
commands=$(sed -n 's/.*<span class="p">\$<\/span> <span class="c">\(.*\)<\/span>.*/\1/p' <<< "$box" \
  | sed -e 's/&amp;/\&/g' -e 's/&lt;/</g' -e 's/&gt;/>/g' -e 's/&quot;/"/g')
[ "$(grep -c . <<< "$commands")" -ge 2 ] || fail "the front page's install box has no commands to follow: $box"
install=$(head -n 1 <<< "$commands")
case "$install" in
  *"https://fennec-lang.dev/install.sh"*) ;;
  *) fail "the install box's first command doesn't fetch https://fennec-lang.dev/install.sh: $install" ;;
esac
echo "The front page's install box, followed:"
sed 's/^/  $ /' <<< "$commands"

# Where the installer fetches from: the release's folder, as GitHub lays one out.
mkdir -p "$work/download/$version" "$work/home"
cp "$archive" "$work/download/$version/"
(cd "$work/download/$version" && { sha256sum "$name" 2> /dev/null || shasum -a 256 "$name"; } > SHA256SUMS)
export HOME="$work/home" FENNEC_DOWNLOAD="file://$work/download" FENNEC_VERSION="$version"
unset FENNEC_HOME
cd "$HOME"

# The install, with the site's address read from this checkout, and the PATH it says to set.
install=${install//https:\/\/fennec-lang.dev\/install.sh/file:\/\/$repo\/site\/public\/install.sh}
limited 300 bash -c "set -eo pipefail; $install" 2> "$work/installed" || { cat "$work/installed" >&2; fail "the install failed"; }
cat "$work/installed"
path_line=$(sed -n 's/.*add it to PATH, in your shell.s profile: \(export PATH=.*\)$/\1/p' "$work/installed")
[ -n "$path_line" ] || fail "the installer didn't say what to add to PATH"
eval "$path_line"
command -v fennec > /dev/null || fail "after \`$path_line\`, there's no fennec on PATH"

# The rest of the box, in one shell, as a person types them one after another.
rest=$(tail -n +2 <<< "$commands")
limited 600 bash -c "set -e; $rest" > "$work/ran" 2>&1 || { cat "$work/ran" >&2; fail "the install box's commands after the install failed"; }
cat "$work/ran"
[ -s "$work/ran" ] || fail "the install box's program printed nothing"
# The kit the box made: the folder its `cd` names.
kit=$(sed -n 's/^cd \([^ &;]*\).*/\1/p' <<< "$rest" | head -n 1)
[ -n "$kit" ] && [ -f "$HOME/$kit/kit.toml" ] || fail "the install box made no kit to go on in: $rest"
cd "$HOME/$kit"

# What comes next in the first hour, in that kit.
for step in "fennec test" "fennec fmt" "fennec fmt --check" "fennec check"; do
  echo "  $ $step"
  # Split into its words on purpose.
  # shellcheck disable=SC2086
  limited 600 $step > "$work/said" 2>&1 || { cat "$work/said" >&2; fail "\`$step\` failed in the kit \`fennec new\` made"; }
  sed 's/^/    /' "$work/said"
done

# The guide's server, the first sample under `## Servers` with a `main`, answering a request.
# A `##` inside a sample is a doc comment, not a heading.
awk '/^## Servers$/ { inside = 1; next }
  taking && /^```$/ { taking = 0; if (sample ~ /def main\(/) { printf "%s", sample; exit } next }
  taking { sample = sample $0 "\n"; next }
  inside && /^## / { exit }
  inside && /^```fennec$/ { taking = 1; sample = "" }' "$repo/docs/guide.md" > server.fen
grep -q 'def main(' server.fen || fail "docs/guide.md has no server sample under \`## Servers\` to run"
port=$(sed -n 's/.*net\.listen(\([0-9][0-9]*\)).*/\1/p' server.fen | head -n 1)
[ -n "$port" ] || fail "the guide's server listens on no port this can find"
mkdir -p .hoard/objects
printf 'hi' > .hoard/objects/abc
echo "  $ fennec run server.fen, then GET /objects/abc and /objects/nope"
fennec run server.fen > "$work/served" 2>&1 &
server=$!
for _ in $(seq 1 600); do
  grep -q "serving on" "$work/served" && break
  kill -0 "$server" 2> /dev/null || { cat "$work/served" >&2; fail "the guide's server ended before it served"; }
  sleep 1
done
grep -q "serving on" "$work/served" || { kill -9 "$server"; cat "$work/served" >&2; fail "the guide's server didn't say it was serving within 10 minutes"; }
answered=$(curl -fsS --max-time 20 "http://localhost:$port/objects/abc") || { kill -9 "$server"; fail "the guide's server didn't answer GET /objects/abc"; }
missing=$(curl -s -o /dev/null -w '%{http_code}' --max-time 20 "http://localhost:$port/objects/nope") || true
kill "$server" 2> /dev/null || true
wait "$server" 2> /dev/null || true
[ "$answered" = hi ] || fail "the guide's server answered GET /objects/abc with \`$answered\`, not \`hi\`"
[ "$missing" = 404 ] || fail "the guide's server answered GET /objects/nope with $missing, not 404"
echo "    200 hi, then 404"
echo "The first hour on $target, from the install box to the guide's server: every step as it reads"
