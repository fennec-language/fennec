#!/usr/bin/env bash
# A newcomer's first hour, as the site and the guide tell it: the commands of one of the front
# page's install boxes for this system, run word for word in a home with nothing in it, then
# `fennec test`, `fennec fmt` and `fennec check` in the kit they made, and the guide's HTTP server,
# answering a request.
#
#   .github/scripts/first-hour.sh fennec-v0.4.2-<platform>.tar.gz fennec-launcher-v0.4.2-<platform>.tar.gz dry_run
#   .github/scripts/first-hour.sh --from-source
#
# Until the first release, the front page shows two boxes for macOS and Linux: the one Fennec is
# installed with today, which clones this repository and runs `.github/scripts/install.sh`, and
# the one a release is installed with, which fetches `https://fennec-lang.dev/install.sh`. Given a
# release's archives, this follows the box that fetches the installer. With `--from-source`, it
# follows the box that clones, while the page shows one: once a release ships and that box goes,
# there's nothing of it left to follow, and this says so. A box for this system that does neither
# fails both.
#
# The commands are read from `site/src/pages/index.astro` and the server from `docs/guide.md`, so
# what's checked is what a person reads: change either and this runs the change, and a box or a
# sample it can't find fails it. What's put in place is where things are fetched from, which
# nothing outside a release can be:
# - the repository the box clones is this checkout, cloned through a link named as the box's
#   repository is, so the clone's folder has the name the box goes on with. Its install builds with
#   the git, Rust and C compiler of the machine it runs on, which `install.sh` asks for, and a
#   runner has: Rust stays where rustup put it, through `RUSTUP_HOME` and `CARGO_HOME`, and only
#   Fennec's home is the fresh one;
# - the installer is this checkout's `site/public/install.sh` or `install.ps1`, read where the box
#   names `https://fennec-lang.dev/`;
# - the launcher it installs comes from a folder laid out as `https://dl.fennec-lang.dev/launcher`
#   is, through `FENNEC_LAUNCHER_DIST`, the installer's own, with a SHA256SUMS beside it as the
#   upload job writes one;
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
from_source=''
if [ "${1:-}" = --from-source ]; then
  from_source=yes
else
  toolchain=$(cd "$(dirname "${1:?give the toolchain archive to try, or --from-source}")" && pwd)/$(basename "$1")
  launcher=$(cd "$(dirname "${2:?and the launcher archive}")" && pwd)/$(basename "$2")
  dry_run=$(cd "$(dirname "${3:?and the dry run installer, dry_run}")" && pwd)/$(basename "$3")
fi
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

# The install boxes for this system: each one's commands, as HTML has them, one to a line, with a
# blank line after each box.
if [ -n "$windows" ]; then
  system=Windows prompt='&gt;' shown='>' installer=install.ps1
else
  system='macOS · Linux' prompt='\$' shown='$' installer=install.sh
fi
fetches="https://fennec-lang.dev/$installer"
clone_url=https://github.com/fennec-language/fennec
clones="git clone $clone_url"
boxes=$(awk -v cap="<span>$system</span>" 'index($0, cap) { inside = 1 } inside { print } inside && /<\/pre>/ { inside = 0; print "" }' \
  "$repo/site/src/pages/index.astro" \
  | sed -n -e "s/.*<span class=\"p\">$prompt<\/span> <span class=\"c\">\(.*\)<\/span>.*/\1/p" -e '/^$/p' \
  | sed -e 's/&amp;/\&/g' -e 's/&lt;/</g' -e 's/&gt;/>/g' -e 's/&quot;/"/g')
# Each box installs one of the two ways, so none goes unfollowed.
firsts=$(awk -v RS= '{ split($0, line, "\n"); print line[1] }' <<< "$boxes")
[ -n "$firsts" ] || fail "the front page has no install box for $system"
while IFS= read -r first; do
  case "$first" in
    *"$fetches"* | "$clones" | "$clones "*) ;;
    *) fail "the $system install box's first command neither fetches $fetches nor runs \`$clones\`: $first" ;;
  esac
done <<< "$firsts"
# The box this follows.
if [ -n "$from_source" ]; then want=$clones; else want=$fetches; fi
commands=$(awk -v RS= -v want="$want" '{ split($0, line, "\n"); if (index(line[1], want)) { print; exit } }' <<< "$boxes")
if [ -z "$commands" ] && [ -n "$from_source" ]; then
  echo "The front page has no $system install box that runs \`$clones\`, so there's no install from source to follow"
  exit 0
fi
[ -n "$commands" ] || fail "the front page has no $system install box that fetches $fetches"
# The install is the box's commands up to the one that installs. The rest are typed after it, in
# the folder it left the terminal in.
installs=1
if [ -n "$from_source" ]; then
  installs=$(grep -n -m 1 -F .github/scripts/install.sh <<< "$commands" | cut -d: -f1) || true
  [ -n "$installs" ] || fail "the $system install box clones the repository but doesn't run .github/scripts/install.sh: $commands"
fi
install=$(head -n "$installs" <<< "$commands")
rest=$(tail -n "+$((installs + 1))" <<< "$commands")
[ -n "$rest" ] || fail "the front page has no install box for $system with commands to follow after the install: $commands"
echo "The front page's install box for $system, followed:"
while IFS= read -r command; do echo "  $shown $command"; done <<< "$commands"

person="$work/person"
home="$person/.fennec"
if [ -z "$from_source" ]; then
  # The release, laid out as the bucket is, and its toolchain installed in a home with nothing else.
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
else
  # The repository the box clones, as this checkout, through a link with its name; and Rust, the
  # machine's own, where rustup put it in the home that has it.
  mkdir -p "$person" "$work/github"
  ln -s "$repo" "$work/github/fennec"
  export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
fi

export HOME="$person"
if [ -n "$windows" ]; then
  USERPROFILE=$(native "$person")
  export USERPROFILE
fi
unset FENNEC_HOME FENNEC_DIST FENNEC_LAUNCHER_DIST
cd "$person"

# The install, as the box says it, with the site and the bucket served from here, or the
# repository cloned from here. A build from source takes a while.
if [ -n "$from_source" ]; then
  install=${install//"$clone_url"/$work/github/fennec}
  limited 2400 bash -c "set -eo pipefail; $install; pwd > '$work/where'" 2> "$work/installed" \
    || { cat "$work/installed" >&2; fail "the install failed"; }
elif [ -n "$windows" ]; then
  # PowerShell fetches only over HTTP, so the two are served on this machine.
  served="$work/served"
  mkdir -p "$served"
  cp "$repo/site/public/install.ps1" "$served/"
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
  install=${install//https:\/\/fennec-lang.dev\/$installer/file:\/\/$repo\/site\/public\/$installer}
  limited 600 bash -c "set -eo pipefail; $install; pwd > '$work/where'" 2> "$work/installed" \
    || { cat "$work/installed" >&2; fail "the install failed"; }
fi
cat "$work/installed"
unset FENNEC_LAUNCHER_DIST
if [ -n "$from_source" ]; then
  # The backticks are what install.sh says, not a command.
  # shellcheck disable=SC2016
  grep -q 'as the toolchain `dev`, run by the launcher' "$work/installed" \
    || fail "install.sh didn't say it installed the toolchain \`dev\` and the launcher"
else
  grep -q "installed the Fennec launcher $version" "$work/installed" || fail "the installer didn't say it installed launcher $version"
fi

# The PATH it says to set: on Windows the user's PATH, for a new terminal, which this is from here
# on; elsewhere the line for a shell's profile, or from source, for the shell.
if [ -n "$windows" ]; then
  grep -q 'add it to PATH, for your user:' "$work/installed" || fail "the installer didn't say what to add to PATH"
  export PATH="$home/bin:$PATH"
else
  said='add it to PATH, in your shell.s profile: '
  [ -z "$from_source" ] || said='add it to your PATH: '
  path_line=$(sed -n "s/.*$said\(export PATH=.*\)\$/\1/p" "$work/installed")
  [ -n "$path_line" ] || fail "the installer didn't say what to add to PATH"
  eval "$path_line"
fi
command -v fennec > /dev/null || fail "after following the installer, there's no fennec on PATH"

# The rest of the box, in one shell, as a person types them one after another, in the folder the
# install left them in.
where=$person
[ ! -s "$work/where" ] || where=$(cat "$work/where")
cd "$where"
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
[ -n "$kit" ] && [ -f "$where/$kit/kit.toml" ] || fail "the install box made no kit to go on in: $rest"
cd "$where/$kit"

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
echo "The first hour on $system${from_source:+ from source}, from the install box to the guide's server: every step as it reads"
