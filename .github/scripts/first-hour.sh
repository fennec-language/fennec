#!/usr/bin/env bash
# A newcomer's first hour, as the site and the guide tell it, against a release's archives: the
# commands of the front page's install box for this system, run word for word in a home with
# nothing in it, then `fennec test`, `fennec fmt` and `fennec check` in the kit they made, and the
# guide's HTTP server, answering a request.
#
#   .github/scripts/first-hour.sh fennec-v0.4.2-<platform>.tar.gz fennec-launcher-v0.4.2-<platform>.tar.gz dry_run
#
# The commands are read from `site/src/pages/index.astro` and the server from `docs/guide.md`, so
# what's checked is what a person reads: change either and this runs the change, and a box or a
# sample it can't find fails it. What's put in place is where things are fetched from, which
# nothing outside a release can be:
# - the installer is this checkout's `site/public/install.sh` or `install.ps1`, read where the box
#   names `https://fennec-lang.dev/`;
# - the launcher it installs comes from a folder laid out as `https://dl.fennec-lang.dev/launcher`
#   is, through `FENNEC_LAUNCHER_DIST`, the installer's own, with a SHA256SUMS beside it as the
#   upload job writes one and a `newest` naming it, each signed by two keys made for this run, which
#   are written into a copy of the installer in place of the release keys, there being none yet;
# - and until there are release keys, the toolchain is installed beforehand. The launcher installs
#   only what the release keys signed, and there are none yet, so `dry_run`, the release's dry run's
#   installer, lays the release out as the bucket is, signed with keys made for this run, and
#   installs the toolchain into the home through the launcher's own code. The box's installer then
#   finds it installed, rather than fetching the newest. Once there are keys, that goes, and the box's
#   installer installs the toolchain itself.
#
# The installer's line saying what to add to PATH is followed as it's said. It reads only those
# files of the checkout, so on Linux it runs in a fresh container with nothing else in it, which the
# release workflow gives it.
set -euo pipefail
toolchain=$(cd "$(dirname "${1:?give the toolchain archive to try}")" && pwd)/$(basename "$1")
launcher=$(cd "$(dirname "${2:?and the launcher archive}")" && pwd)/$(basename "$2")
dry_run=$(cd "$(dirname "${3:?and the dry run installer, dry_run}")" && pwd)/$(basename "$3")
repo=$(cd "$(dirname "$0")/../.." && pwd)
work=$(mktemp -d)
server=''
trap '[ -z "$server" ] || kill "$server" 2> /dev/null; rm -rf "$work"' EXIT
windows=''
case "$(uname -s)" in MINGW* | MSYS* | CYGWIN*) windows=yes ;; esac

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
# A path as this system's own programs take it: on Windows, `C:/...` rather than Git Bash's `/c/...`.
native() {
  if [ -n "$windows" ]; then cygpath -m "$1"; else printf '%s\n' "$1"; fi
}

# The install box for this system: each command of its terminal, as HTML has them.
if [ -n "$windows" ]; then
  system=Windows prompt='&gt;' shown='>' installer=install.ps1
else
  system='macOS · Linux' prompt='\$' shown='$' installer=install.sh
fi
box=$(awk -v cap="<span>$system</span>" 'index($0, cap) { inside = 1 } inside { print } inside && /<\/pre>/ { exit }' \
  "$repo/site/src/pages/index.astro")
commands=$(sed -n "s/.*<span class=\"p\">$prompt<\/span> <span class=\"c\">\(.*\)<\/span>.*/\1/p" <<< "$box" \
  | sed -e 's/&amp;/\&/g' -e 's/&lt;/</g' -e 's/&gt;/>/g' -e 's/&quot;/"/g')
[ "$(grep -c . <<< "$commands")" -ge 2 ] || fail "the front page has no install box for $system with commands to follow: $box"
install=$(head -n 1 <<< "$commands")
case "$install" in
  *"https://fennec-lang.dev/$installer"*) ;;
  *) fail "the $system install box's first command doesn't fetch https://fennec-lang.dev/$installer: $install" ;;
esac
echo "The front page's install box for $system, followed:"
while IFS= read -r command; do echo "  $shown $command"; done <<< "$commands"

# The release, laid out as the bucket is, and its toolchain installed in a home with nothing else.
person="$work/person"
home="$person/.fennec"
mkdir -p "$home"
installed=$("$dry_run" "$(native "$toolchain")" "$(native "$launcher")" "$(native "$work/dist")" "$(native "$home")") \
  || fail "the dry run's installer couldn't lay out the release or install its toolchain"
version=$("$installed" --version | awk '{ print $NF }')
# The launcher is the box's installer's to put in place.
rm -rf "${home:?}/bin"
# Beside the launcher's archive, what the installer checks it against, as the upload job writes it.
(
  cd "$work/dist/launcher/v$version"
  for archive in fennec-launcher-v*; do
    hash=$(sha256sum "$archive" 2> /dev/null || shasum -a 256 "$archive")
    printf '%s  %s\n' "${hash%% *}" "$archive"
  done > SHA256SUMS
)
# Signed by two keys made for this run, as two of the release keys sign them: the sums, and the
# `newest` the dry run wrote naming this launcher, which the installer reads in place of the
# bucket's word. And the installer with those keys written in, as `RELEASE_KEYS` will be.
for key in 1 2; do
  ssh-keygen -q -t ed25519 -N '' -C "first hour's key $key" -f "$work/key$key"
  cat "$work/key$key.pub" >> "$work/keys"
done
for signed in "v$version/SHA256SUMS fennec-launcher" "newest fennec-newest"; do
  read -r file namespace <<< "$signed"
  : > "$work/dist/launcher/$file.sig"
  for key in 1 2; do
    cp "$work/dist/launcher/$file" "$work/signing"
    ssh-keygen -q -Y sign -f "$work/key$key" -n "$namespace" "$work/signing"
    cat "$work/signing.sig" >> "$work/dist/launcher/$file.sig"
    rm -f "$work/signing" "$work/signing.sig"
  done
done
mkdir -p "$work/site"
if [ -n "$windows" ]; then
  sed "/^\$releaseKeys = @'\r\{0,1\}\$/r $work/keys" "$repo/site/public/install.ps1" > "$work/site/install.ps1"
else
  sed "/^release_keys='\$/r $work/keys" "$repo/site/public/install.sh" > "$work/site/install.sh"
fi
grep -qF "$(head -c 40 "$work/key1.pub")" "$work/site/$installer" || fail "the run's keys weren't written into the installer"

export HOME="$person"
if [ -n "$windows" ]; then
  USERPROFILE=$(native "$person")
  export USERPROFILE
fi
unset FENNEC_HOME FENNEC_DIST FENNEC_LAUNCHER_DIST
cd "$person"

# The install, as the box says it, with the site and the bucket served from here.
if [ -n "$windows" ]; then
  # PowerShell fetches only over HTTP, so the two are served on this machine.
  served="$work/served"
  mkdir -p "$served"
  cp "$work/site/install.ps1" "$served/"
  cp -R "$work/dist/launcher" "$served/launcher"
  port=8611
  python -m http.server "$port" --bind 127.0.0.1 --directory "$(native "$served")" > "$work/served.log" 2>&1 &
  server=$!
  for _ in $(seq 1 50); do
    curl -fsS -o /dev/null "http://127.0.0.1:$port/install.ps1" 2> /dev/null && break
    sleep 0.2
  done
  site="http://127.0.0.1:$port"
  export FENNEC_LAUNCHER_DIST="$site/launcher"
  install=${install//https:\/\/fennec-lang.dev\/$installer/$site\/$installer}
  limited 600 pwsh -NoProfile -Command "$install" 2> "$work/installed" || { cat "$work/installed" >&2; fail "the install failed"; }
else
  export FENNEC_LAUNCHER_DIST="file://$work/dist/launcher"
  install=${install//https:\/\/fennec-lang.dev\/$installer/file:\/\/$work\/site\/$installer}
  limited 600 bash -c "set -eo pipefail; $install" 2> "$work/installed" || { cat "$work/installed" >&2; fail "the install failed"; }
fi
cat "$work/installed"
unset FENNEC_LAUNCHER_DIST
grep -q "installed the Fennec launcher $version" "$work/installed" || fail "the installer didn't say it installed launcher $version"

# The PATH it says to set: on Windows the user's PATH, for a new terminal, which this is from here
# on; elsewhere the line for a shell's profile.
if [ -n "$windows" ]; then
  grep -q 'add it to PATH, for your user:' "$work/installed" || fail "the installer didn't say what to add to PATH"
  export PATH="$home/bin:$PATH"
else
  path_line=$(sed -n 's/.*add it to PATH, in your shell.s profile: \(export PATH=.*\)$/\1/p' "$work/installed")
  [ -n "$path_line" ] || fail "the installer didn't say what to add to PATH"
  eval "$path_line"
fi
command -v fennec > /dev/null || fail "after following the installer, there's no fennec on PATH"

# The rest of the box, in one shell, as a person types them one after another.
rest=$(tail -n +2 <<< "$commands")
if [ -n "$windows" ]; then
  limited 900 pwsh -NoProfile -Command "\$ErrorActionPreference = 'Stop'; $rest" > "$work/ran" 2>&1 \
    || { cat "$work/ran" >&2; fail "the install box's commands after the install failed"; }
else
  limited 900 bash -c "set -e; $rest" > "$work/ran" 2>&1 || { cat "$work/ran" >&2; fail "the install box's commands after the install failed"; }
fi
cat "$work/ran"
[ -s "$work/ran" ] || fail "the install box's program printed nothing"
# The kit the box made: the folder its `cd` names.
kit=$(sed -n 's/^cd \([^ &;]*\).*/\1/p' <<< "$rest" | head -n 1)
[ -n "$kit" ] && [ -f "$person/$kit/kit.toml" ] || fail "the install box made no kit to go on in: $rest"
cd "$person/$kit"

# What comes next in the first hour, in that kit.
for step in "fennec test" "fennec fmt" "fennec fmt --check" "fennec check"; do
  echo "  $ $step"
  # Split into its words on purpose.
  # shellcheck disable=SC2086
  limited 600 $step > "$work/said" 2>&1 || { cat "$work/said" >&2; fail "\`$step\` failed in the kit \`fennec new\` made"; }
  sed 's/^/    /' "$work/said"
done

# The guide's server, the first sample under `## Servers` with a `main`, answering a request. A
# `##` inside a sample is a doc comment, not a heading.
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
fennec run server.fen > "$work/served-said" 2>&1 &
running=$!
for _ in $(seq 1 600); do
  grep -q "serving on" "$work/served-said" && break
  kill -0 "$running" 2> /dev/null || { cat "$work/served-said" >&2; fail "the guide's server ended before it served"; }
  sleep 1
done
grep -q "serving on" "$work/served-said" || { kill -9 "$running"; cat "$work/served-said" >&2; fail "the guide's server didn't say it was serving within 10 minutes"; }
answered=$(curl -fsS --max-time 20 "http://localhost:$port/objects/abc") || { kill -9 "$running"; fail "the guide's server didn't answer GET /objects/abc"; }
missing=$(curl -s -o /dev/null -w '%{http_code}' --max-time 20 "http://localhost:$port/objects/nope") || true
kill "$running" 2> /dev/null || true
wait "$running" 2> /dev/null || true
[ "$answered" = hi ] || fail "the guide's server answered GET /objects/abc with \`$answered\`, not \`hi\`"
[ "$missing" = 404 ] || fail "the guide's server answered GET /objects/nope with $missing, not 404"
echo "    200 hi, then 404"
echo "The first hour on $system, from the install box to the guide's server: every step as it reads"
