#!/usr/bin/env bash
# The checks a commit passes on this machine before it lands. It tests the working tree, so whatever
# runs it has to be sure that's the commit in question.
#
# The quick checks come first: formatting, the lints, the ratchets and the pinned counts, which
# take a minute or two where the rest take an hour. One that fails stops the gate there, since
# what it found is a fix to make before an hour of tests is worth spending.
#
# After them, every step runs, whatever an earlier one did, so a failure main already has never
# hides one this change brings: tests run with `--no-fail-fast`, and the examples step goes
# through every program. Only the steps that need the build are left out when it fails,
# and a step that didn't run fails the gate. A step's failures are named: a test by its exact name, a program by
# its path. The gate passes when every step ran and failed on nothing but what
# `.github/known-failures.txt` names, the failures main has, each with the change that broke it.
# It ends with a line for every step: whether it ran, and what it found.
set -u
# Each of these has tests rewrite what they expect from what they get, and pass: set by a shell
# that pinned outputs before, they'd hold the gate to whatever this commit does.
unset FENNEC_PIN_OUTPUTS FENNEC_UPDATE_UNCHECKED
root="$(git rev-parse --show-toplevel)" || exit 1
cd "$root" || exit 1
# One gate a worktree: a second one here builds and tests in the same target folder as the first,
# and each corrupts the other (#2294). Run by open-pr.sh, which holds the lock for it, it goes on
# under that. Run on its own, it takes the lock, and lets it go when it ends.
holder=${FENNEC_GATE_LOCK_HOLDER:-$$}
"$root/.github/scripts/gate-lock.sh" take "$holder" || exit 1
let_go() {
  [ "$holder" != "$$" ] || "$root/.github/scripts/gate-lock.sh" release "$$"
}
trap let_go EXIT
# The incremental builds gates leave here go before this one builds. Every branch gated in a
# worktree leaves its own, which another branch's build barely uses, and they were about 18 of a
# gate folder's 21 GB on 2026-12-03. Only `debug/incremental` goes, the runtime variants' and
# Windows' too, so the dependencies stay built, and the workspace's own crates build cold. Not
# while a compiler here is using them: one run by hand, outside the gate's lock, would lose its
# files part way. What it freed is said.
clear_incremental() {
  local folder size kb=0
  if pgrep -f -- "incremental=$root/target/" > /dev/null; then
    echo "gate: a build here is using its incremental builds, so they stay" >&2
    return 0
  fi
  for folder in target/debug/incremental target/*/debug/incremental target/*/*/debug/incremental; do
    [ -d "$folder" ] || continue
    size=$(du -sk "$folder" 2> /dev/null) || size=0
    rm -rf "$folder" || { echo "gate: couldn't clear $folder" >&2; continue; }
    kb=$((kb + ${size%%[[:space:]]*}))
  done
  # In tenths of a GB, rounded.
  local tenths=$(((kb * 10 + 524288) / 1048576))
  [ "$kb" -eq 0 ] || echo "gate: cleared the incremental builds left here, $((tenths / 10)).$((tenths % 10)) GB" >&2
}
clear_incremental
# How much the disk it builds on has free, said loudly first when it's under 40 GB, and again by
# its summary: a gate builds 7 to 13 GB in its worktree, and a build that runs out of room part way
# leaves broken objects behind, as one gate's did with 12 GB free on 2026-11-17. It still runs.
# Under the mark, it first deletes the builds of the worktrees nothing has built in for two hours,
# as the two-hourly sweep does, since the warning alone left the disk to fill on 2026-11-18.
# GATE_LEAST_FREE_GB sets the mark.
least_free=${GATE_LEAST_FREE_GB:-40}
# The GB free, or a failure. Through a pipe, a `df` that failed was lost, and nothing was swept or
# said.
free_space() {
  local said
  said=$(df -Pk "$root" 2> /dev/null) || return 1
  awk 'NR == 2 { print int($4 / 1048576) }' <<< "$said"
}
if ! free_gb=$(free_space) || ! [[ $free_gb =~ ^[0-9]+$ ]]; then
  echo "gate: couldn't read how much of the disk is free, so nothing was swept to make room" >&2
  free_gb=''
elif [ "$free_gb" -lt "$least_free" ]; then
  echo "gate: only $free_gb GB free, so the builds idle for two hours go first" >&2
  "$root/.github/scripts/sweep-builds.sh" --hours 2 >&2 || echo "gate: the sweep of idle builds failed" >&2
  free_gb=$(free_space) || free_gb=''
fi
low_disk=''
if [[ $free_gb =~ ^[0-9]+$ ]] && [ "$free_gb" -lt "$least_free" ]; then
  low_disk="WARNING: only $free_gb GB free on the disk this builds on, under $least_free GB: a build that runs out part way leaves broken objects. Free some first: remove the worktrees of merged pull requests, their target folders first."
  printf '\n%s\n%s\n%s\n\n' '!!!!!!!!' "$low_disk" '!!!!!!!!' >&2
fi
logs="$(mktemp -d)"
# Its logs, and the programs and Fennec folder it makes, go however it ends: what a failed step
# printed is shown before then.
trap 'rm -rf "$logs"; let_go' EXIT
log="$logs/gate.log"
: > "$log"
# LLVM is the main backend, so its tests have to run, not skip.
export FENNEC_EXPECT_LLVM=1
# Everything builds in its own process, as a first build and CI do, never through a build daemon
# kept between commands: what's checked and timed is the build on its own.
export FENNEC_NO_DAEMON=1
# As on GitHub's runners, which set `CI` for every step: what reads it does here what it does
# there. A `fennec run` under `CI` starts no daemon, so #2956's tests started none on Linux, where
# a daemon was what they waited for, and passed here without it, and main went red.
export CI=true
# But with `CI` set, cargo builds without incremental compilation, and the debug runtime a release
# hello world links came out 64 KB bigger after dead-strip, past `linkage-check`'s budget, measured
# from builds without it. So the builds stay incremental, as they were, but the runtime's own crate,
# which `runtime_cargo` builds as `Cargo.toml` says.
export CARGO_INCREMENTAL=1
# Every executable a build makes as a new file, a line each, which macOS may hold at its first
# launch: counted for each step at the end.
export FENNEC_NEW_EXECUTABLES="$logs/new-executables.txt"
: > "$FENNEC_NEW_EXECUTABLES"
# How many each step made, as `name|count`.
made=()

# Each step's outcome, in order, as `name|outcome`: passed, known, unavailable, failed or didn't
# run.
outcomes=()
# What main is known to fail, one name a line, from `.github/known-failures.txt`.
known="$logs/known.txt"
.github/scripts/known-failures.sh names > "$known" || exit 1

# Runs a step and keeps its outcome. A step may name its failures in `$names`, one a line: a step
# that fails naming only what main is known to fail is "known"; one that fails naming nothing, or
# anything else, has failed.
names="$logs/names.txt"
# What a step writes in `$names` once it's run to its end, having named every failure: one that
# stopped part way, as when a build it needs failed, may have named only some, so it can't pass as
# failing on what's known.
every_named=':every failure named'
step() {
  local name=$1 started=$SECONDS status=0 before
  shift
  : > "$names"
  before=$(wc -l < "$FENNEC_NEW_EXECUTABLES")
  "$@" > "$logs/step.log" 2>&1 || status=$?
  local took=$((SECONDS - started))
  made+=("$name|$(($(wc -l < "$FENNEC_NEW_EXECUTABLES") - before))")
  if [ "$status" -eq 0 ]; then
    echo "${took}s  $name"
    outcomes+=("$name|passed")
    return 0
  fi
  # A check this machine can't run, as the Linux one with no VM, exits 75 having said why in a line
  # `unavailable: <why>`: the gate goes on, and says so wherever it says what passed.
  local why
  why=$(sed -n 's/^unavailable: //p' "$logs/step.log" | tail -n 1)
  if [ "$status" -eq 75 ] && [ -n "$why" ]; then
    echo "${took}s  $name: unavailable here, $why"
    outcomes+=("$name (not run here: $why)|unavailable")
    return 0
  fi
  local unknown named complete=no
  grep -qxF "$every_named" "$names" && complete=yes
  named=$(grep -vxF "$every_named" "$names" || true)
  unknown=$(grep -vxF -f "$known" <<< "$named" || true)
  if [ -n "$named" ] && [ -z "$unknown" ] && [ "$complete" = no ]; then
    unknown="(it stopped before its end, on something it didn't name)"
  elif [ -n "$named" ] && [ -z "$unknown" ]; then
    echo "${took}s  $name: failed only on what main is known to fail:"
    printf '%s\n' "$named" | sed 's/^/  /'
    outcomes+=("$name|known")
    return 0
  fi
  echo "FAILED after ${took}s: $name"
  if [ -n "$unknown" ]; then
    echo "  failures main isn't known to have:"
    printf '%s\n' "$unknown" | sed 's/^/    /'
  fi
  kept_failure "$name"
  tail -n 60 "$logs/step.log"
  grep gate-watch "$log"
  # A corrupt build isn't the code, nor a flake: it's said plainly, with what mends it, and isn't
  # kept for the ledger.
  if .github/scripts/known-failures.sh corrupt-build "$logs/step.log"; then
    echo "  this reads as a corrupt build: undefined \`….llvm.<number>\` symbols, from objects a stopped"
    echo "  cargo left half written. Run .github/scripts/clean-workspace.sh, then the gate again."
  else
    # Kept under the code it tested: if that passes later, this was a flake, and goes in the
    # ledger. See `flakes.sh`.
    .github/scripts/flakes.sh failed "$name" "$logs/step.log"
  fi
  outcomes+=("$name|failed")
  return 1
}

# What a failed step said, kept whole where it outlasts the gate's folder: its whole log, each
# failing test's panic in full, which the 60 lines printed after can cut off, and any temporary
# folder a panic names that's still there. Printed too: each failing test in a line, then each
# panic whole.
kept_failure() {
  local name=$1 kept panics folder
  kept="${FENNEC_HOME:-$HOME/.fennec}/gate-logs/$(date '+%Y-%m-%d-%H%M%S')-$(git rev-parse --short HEAD)-$(printf '%s' "$1" | tr -c 'a-zA-Z0-9' '-' | cut -c1-40)"
  mkdir -p "$kept" || return 0
  cp "$logs/step.log" "$kept/step.log"
  .github/scripts/failed-tests.sh "$logs/step.log" > "$kept/failed-tests.txt"
  # Each test's panic, from its `---- name stdout ----` to the next one, or the list of failures.
  panics="$kept/panics.txt"
  awk '/^---- .* stdout ----$/ { on = 1 } /^failures:$/ && on { on = 0 } on' "$logs/step.log" > "$panics"
  if [ -s "$kept/failed-tests.txt" ]; then
    echo "  each test that failed:"
    sed 's/^/    /' "$kept/failed-tests.txt"
  fi
  if [ -s "$panics" ]; then
    echo "  what each said, whole:"
    sed 's/^/    /' "$panics"
  fi
  # A temporary folder a failing test kept, or its panic names: what a program it built printed,
  # its source, its recording. Moved here, so the temporary folder is left as tidy as a pass leaves
  # it.
  grep -oE '(/private)?/(var/folders|tmp)/[^] ":)]*fennec-[A-Za-z0-9_.-]+' "$panics" 2> /dev/null | sort -u \
    | while read -r folder; do
      [ -d "$folder" ] || continue
      mv "$folder" "$kept/" 2> /dev/null && echo "  kept the folder $folder"
    done
  echo "  all of it is kept in $kept"
}

# A step left out, which fails the gate as surely as one that failed.
skipped() {
  echo "didn't run: $1, $2"
  outcomes+=("$1|didn't run")
}

# A runtime library built a little at a time has come out without parts of what it uses, which a
# program then fails to link with, as if the program were at fault. So each one is checked, and one
# missing parts is built again from nothing, which makes it whole; if it still isn't, the gate stops.
#
#   whole_runtime <library> <target folder> <what cargo builds it with>...
whole_runtime() {
  local library=$1 folder=$2 manifest
  shift 2
  .github/scripts/whole-archive.sh "$library" && return 0
  echo "gate: $library was missing parts, so it's built again from nothing" >&2
  local crates=()
  for manifest in crates/*/Cargo.toml; do
    crates+=(-p "$(sed -n 's/^name = "\(.*\)"$/\1/p' "$manifest" | sed -n 1p)")
  done
  cargo clean --target-dir "$folder" "${crates[@]}" || return 1
  runtime_cargo build --locked --target-dir "$folder" "$@" || return 1
  .github/scripts/whole-archive.sh "$library"
}

# Cargo without `CI` or `CARGO_INCREMENTAL`, each of which turns incremental compilation on or off
# for every crate at once, over what `Cargo.toml` says: so the runtime's own crate is built whole,
# as it says, and every other incrementally, as the rest of the gate builds them. A build only, so
# nothing that runs reads the `CI` it leaves out.
runtime_cargo() {
  env -u CI -u CARGO_INCREMENTAL cargo "$@"
}

runtime() {
  runtime_cargo build --locked -p fennec -p fennec-runtime || return 1
  whole_runtime target/debug/libfennec_runtime.a target -p fennec -p fennec-runtime || return 1
  # Every variant `fennec build` may take, fresh, so none is left over from another commit.
  for features in threads audit threads,audit; do
    dir="target/$(echo "$features" | tr , -)"
    runtime_cargo build --locked -p fennec-runtime --features "$features" --target-dir "$dir" || return 1
    whole_runtime "$dir/debug/libfennec_runtime.a" "$dir" -p fennec-runtime --features "$features" || return 1
    cp "$dir/debug/libfennec_runtime.a" "target/debug/libfennec_runtime_$(echo "$features" | tr , _).a" || return 1
  done
}

# `fennec` with these arguments, within its limit, saying what was run and how it ended if it
# fails: a program killed by a signal prints nothing of its own.
fennec_ok() {
  local status=0
  .github/scripts/within.sh 120 ./target/debug/fennec "$@" || status=$?
  [ "$status" -eq 0 ] && return 0
  if [ "$status" -gt 128 ] && [ "$status" -ne 124 ]; then
    echo "\`fennec $*\` was killed by signal $((status - 128))" >&2
  else
    echo "\`fennec $*\` gave $status" >&2
  fi
  return 1
}

# Whether a program run with `FENNEC_COUNTS=1`, which said what's in `$1`, ended holding no block:
# its counts line, the last thing it writes, says `live 0`. One left live is a block nothing freed.
none_live() {
  if grep -qE ' live [1-9][0-9]*$' "$1"; then
    echo "it ended with blocks still live: $(grep -E ' live [0-9]+$' "$1" | tail -n 1)" >&2
    return 1
  fi
}

# The SHA-256 of the lines of `$1`, sorted, or a failure. Through a pipe, a `shasum` that failed
# gave an empty hash for what was printed and for what should have been, and every fixture passed.
sorted_hash() {
  local hash
  LC_ALL=C sort "$1" > "$logs/sorted.txt" || return 1
  hash=$(shasum -a 256 < "$logs/sorted.txt") || return 1
  hash=${hash%% *}
  [[ $hash =~ ^[0-9a-f]{64}$ ]] || return 1
  echo "$hash"
}

# Every example and kit through the command, as the first thing a person would do with them, each
# counting what it holds, so one that ends with a block nothing freed fails too. Each one is
# tried, and each that fails is named by its path.
examples() {
  local printed="$logs/printed.txt" said="$logs/said.txt" program kit failed=0
  for program in examples/*.fen; do
    if ! { FENNEC_COUNTS=1 fennec_ok run "$program" > "$printed" 2> "$said" \
      && none_live "$said" \
      && diff --strip-trailing-cr "${program%.fen}.out" "$printed" \
      && fennec_ok test "$program" > /dev/null; }; then
      cat "$said" >&2
      echo "$program" >> "$names"
      failed=1
    fi
  done
  for kit in examples/projects/*/; do
    [ -f "$kit/kit.toml" ] || continue
    if ! { FENNEC_COUNTS=1 fennec_ok run "$kit" > "$printed" 2> "$said" \
      && none_live "$said" \
      && diff --strip-trailing-cr "${kit%/}.out" "$printed" \
      && fennec_ok test "$kit" > /dev/null; }; then
      cat "$said" >&2
      echo "${kit%/}" >> "$names"
      failed=1
    fi
  done
  # Every workers fixture with a pinned output, as CI's jobs on Linux run them: built natively with
  # the threads runtime, run with no arguments at 1 and 4 threads, and holding to its `.out`, sorted,
  # or the hash in its `.sorted.sha256`. A fixture with neither is driven by its own test. Without
  # this, one that ran only with an argument passed the gate and failed three of CI's jobs (#1769).
  local fixture wanted threads got
  for fixture in crates/fennec/tests/fixtures/workers/*.fen; do
    if [ -f "${fixture%.fen}.out" ]; then
      wanted=$(sorted_hash "${fixture%.fen}.out") || wanted=''
    elif [ -f "${fixture%.fen}.sorted.sha256" ]; then
      wanted=$(cut -d' ' -f1 "${fixture%.fen}.sorted.sha256")
    else
      continue
    fi
    if ! [[ $wanted =~ ^[0-9a-f]{64}$ ]]; then
      echo "workers: no hash of what $fixture should print" >&2
      echo "workers:$fixture" >> "$names"
      failed=1
      continue
    fi
    if ! FENNEC_THREADS_RUNTIME=1 fennec_ok build "$fixture" -o "$logs/worker" > /dev/null 2> "$said"; then
      cat "$said" >&2
      echo "workers:$fixture" >> "$names"
      failed=1
      continue
    fi
    for threads in 1 4; do
      if ! FENNEC_THREADS=$threads .github/scripts/within.sh 120 "$logs/worker" < /dev/null > "$printed" 2> "$said" \
        || ! got=$(sorted_hash "$printed") || [ "$got" != "$wanted" ]; then
        echo "$fixture at $threads threads printed something other than it should, or failed:" >&2
        cat "$said" >&2
        echo "workers:$fixture@$threads" >> "$names"
        failed=1
      fi
    done
  done
  # The oracle (crates/oracle) runs each example a second way, from its source, as CI does. One it
  # runs has to print what the example's `.out` says and end with 0. One it gives no answer for,
  # not modeled or past its budget, has to be listed, with why, in crates/oracle's never.txt,
  # excluded.txt or gaps.txt, and one listed there that it runs has to come off. One that doesn't
  # check, or that the oracle stops on, always fails. A difference is named `oracle:<path>`.
  cargo build --locked --quiet -p fennec-oracle || return 1
  unmodelled=$(sed -n 's/^\([^#][^ |]*\) |.*/examples\/\1/p' \
    crates/oracle/never.txt crates/oracle/excluded.txt crates/oracle/gaps.txt)
  for program in examples/*.fen; do
    if ! oracle_agrees "$program" "${program%.fen}.out"; then
      echo "oracle:$program" >> "$names"
      failed=1
    fi
  done
  # The workflows' own checks that read them as text, as CI's workflow lint job runs them: every
  # pipe with pipefail, and CI passed waiting on every job. #2857 added a pipe with none, and the
  # gate passed it, as it ran neither.
  for script in check-pipefail ok-needs; do
    if ! ".github/scripts/$script.sh" > "$said" 2>&1; then
      cat "$said"
      echo "$script" >> "$names"
      failed=1
    fi
  done
  echo "$every_named" >> "$names"
  return "$failed"
}

# Whether the oracle, run on the program `$1`, agrees with the output `$2` it should print: it
# prints that and ends with 0, or gives no answer for a program `$unmodelled` lists. How the run
# ended is read from the verdict file, which a program can't write, never from exit code 3, which
# its `main` may return. No verdict means the oracle never finished.
oracle_agrees() {
  local status=0 printed="$logs/oracle.txt" verdict="$logs/oracle-verdict.txt" said
  /bin/rm -f "$verdict"
  .github/scripts/within.sh 120 ./target/debug/fennec-oracle run --verdict "$verdict" "$1" \
    < /dev/null > "$printed" 2> "$logs/oracle-said.txt" || status=$?
  if [ ! -f "$verdict" ]; then
    cat "$logs/oracle-said.txt" >&2
    echo "the oracle never finished $1: it wrote no verdict, and ended with $status" >&2
    return 1
  fi
  said=$(< "$verdict")
  case "$said" in
    "the oracle stopped"* | "doesn't check"*)
      cat "$logs/oracle-said.txt" >&2
      echo "the oracle on $1: $said" >&2
      return 1
      ;;
  esac
  if grep -qxF "$1" <<< "$unmodelled"; then
    [ "$said" != ran ] && return 0
    echo "the oracle ran $1, which crates/oracle lists as one it doesn't model: take it off the list" >&2
    return 1
  fi
  if [ "$said" != ran ]; then
    cat "$logs/oracle-said.txt" >&2
    echo "the oracle gave no answer for $1 ($said): model it, or list it, with why, in crates/oracle/gaps.txt" >&2
    return 1
  fi
  if [ "$status" -ne 0 ]; then
    echo "the oracle ran $1 and it ended with $status:" >&2
    cat "$logs/oracle-said.txt" >&2
    return 1
  fi
  diff --strip-trailing-cr "$2" "$printed" >&2 || { echo "the oracle ran $1 and printed something else" >&2; return 1; }
}

# What takes a minute or two, rather than the hour the rest takes, and has failed gates an hour
# in: each check runs, and what fails is named.
# - Every `.fen` file git tracks is formatted, but those `.github/fmt-unchecked.txt` lists with
#   why: the test fixtures, selfhost and the scripts' programs too, so a change to the formatter
#   can't leave one behind.
# - The examples pass the linter.
# - No file git tracks points at how the work was organized, which a reader can't open
#   (`process-words.sh`).
# - The uses of `unsafe` are what `.github/unsafe-allowed.txt` lists.
# - No list `.github/shrink-only.txt` names grew from main's, but where a commit names the issue.
# - The ratchet of unchecked runtime calls, `crates/llvm/unchecked_runtime_calls.txt`, holds.
# - The crates from outside Fennec the runtime names are what `.github/runtime-crates.txt` lists.
# - Each benchmark kernel makes exactly the copies `bench/copies.txt` says.
# - The ThreadSanitizer suppressions keep to their rules, and the known failures' file to its form.
# - A hello world and a program using only `fs` link no SQLite, TLS or cryptography beyond what
#   `.github/linkage-known.txt` lists.
# - The Rust docs build as CI's lint job builds them, with any warning an error: a public item's
#   doc that links to a private one fails there.
# - The workflows pass actionlint and zizmor, where they're installed.
# - The landing scripts' own tests pass on their throwaway repositories, with no git settings but
#   git's own, as on CI's runners.
quick() {
  local failed=0 program said="$logs/quick.txt"
  if ! .github/scripts/fmt-check-all.sh ./target/debug/fennec; then
    echo "fennec fmt --check" >> "$names"
    failed=1
  fi
  for program in examples/*.fen examples/projects/*/; do
    [ -f "$program" ] || [ -f "$program/kit.toml" ] || continue
    if ! .github/scripts/within.sh 60 ./target/debug/fennec lint "$program" > /dev/null; then
      echo "lint:$program" >> "$names"
      failed=1
    fi
  done
  # As CI's lint job counts them: every use outside a comment, by file, in one perl.
  git ls-files -z '*.rs' | perl -e 'my @files = split /\0/, do { local $/; <STDIN> }; my %c;
    for my $file (@files) { open(my $f, "<", $file) or die "$file: $!";
      while (<$f>) { next if m{^\s*//}; $c{$file} += () = /\bunsafe\b/g } }
    printf "%s: %d\n", $_, $c{$_} for grep { $c{$_} } sort keys %c' > "$logs/unsafe.txt"
  if ! diff -u <(grep -v '^#' .github/unsafe-allowed.txt) "$logs/unsafe.txt"; then
    echo "the uses of unsafe changed: update .github/unsafe-allowed.txt, and say why" >&2
    echo "the uses of unsafe" >> "$names"
    failed=1
  fi
  .github/scripts/process-words.sh || { echo "process-words" >> "$names"; failed=1; }
  # Each run on its own, so one failing doesn't leave the other unrun, and each held to run at
  # least one test: a filter a rename leaves matching nothing passes with none.
  local filtered
  for filtered in "-p fennec-llvm --lib -- failure_checks::" \
    "-p fennec --test fennec -- --exact examples::benchmark_kernels_copy_what_was_pinned"; do
    # Split into its words on purpose.
    # shellcheck disable=SC2086
    if ! cargo test --locked $filtered > "$said" 2>&1; then
      cat "$said"
      .github/scripts/known-failures.sh tests-failed "$said" >> "$names"
      failed=1
    elif ! grep -qE '^test result: ok\. [1-9][0-9]* passed' "$said"; then
      cat "$said"
      echo "cargo test $filtered ran no test" | tee -a "$names" >&2
      failed=1
    fi
  done
  .github/scripts/shrink-only.sh || { echo "shrink-only" >> "$names"; failed=1; }
  .github/scripts/runtime-crates.sh || { echo "runtime-crates" >> "$names"; failed=1; }
  .github/scripts/tsan-suppressions-check.sh || { echo "tsan-suppressions-check" >> "$names"; failed=1; }
  .github/scripts/test-known-failures.sh > /dev/null || { echo "test-known-failures" >> "$names"; failed=1; }
  .github/scripts/linkage-check.sh target/debug/fennec || { echo "linkage-check" >> "$names"; failed=1; }
  # With no git settings but git's own, as CI's runners have: this Mac's git names a new
  # repository's first branch `main`, which hid two tests that needed it, and CI found them.
  local script
  for script in test-fetch test-open-pr test-shrink-only test-landing test-sweep-worktrees test-flakes test-nightly-report test-mutants test-gate-lock test-runtimes-current; do
    if ! GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null ".github/scripts/$script.sh" > "$said" 2>&1; then
      cat "$said"
      echo "$script" >> "$names"
      failed=1
    fi
  done
  if ! RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --locked > "$said" 2>&1; then
    cat "$said"
    echo "cargo doc" >> "$names"
    failed=1
  fi
  # Each is a check the gate claims, so one that isn't installed fails it, saying so, rather than
  # passing unrun.
  if ! command -v actionlint > /dev/null; then
    echo "actionlint isn't installed, so the workflows weren't checked: brew install actionlint" >&2
    echo "actionlint" >> "$names"
    failed=1
  elif ! actionlint; then
    echo "actionlint" >> "$names"
    failed=1
  fi
  if ! command -v zizmor > /dev/null; then
    echo "zizmor isn't installed, so the workflows' security wasn't checked: brew install zizmor" >&2
    echo "zizmor" >> "$names"
    failed=1
  elif ! zizmor --offline --min-severity low -q .github/workflows; then
    echo "zizmor" >> "$names"
    failed=1
  fi
  echo "$every_named" >> "$names"
  return "$failed"
}

# Every test, with `--no-fail-fast`, so a test binary that fails doesn't stop the rest. Each test
# that fails is named exactly, as `cargo test` says it; a binary that fails without naming one,
# by not building or by crashing, is named as that, which nothing known matches.
#
# In CI's three parts, with CI's commands (see "Test" in `ci.yml`), so the two can't disagree about
# what's built with what. A `cargo test` of the whole workspace builds every package against
# `fennec` with `std-private`, which only `fennec`'s own tests turn on, through its dev-dependency on
# itself; CI's other packages get `fennec` without it. So #2353 passed the gate, the fuzzer's
# `postgres` reader built against std's private names, and broke CI's "others" on every system.
# Each part runs even after one fails, as each is a job of its own in CI.
tests() {
  local said="$logs/tests.txt" status=0
  : > "$said"
  # What the tests of `fennec` run, built first, and then the runtime libraries they link checked,
  # right before they run: each whole, and from the same source as the `fennec` just built (see
  # runtimes-current.sh). A change to the source after `runtime` built them has the tests build the
  # plain library again in place, which `runtime` never checked: so #2848's gate checked a whole
  # library, and its LLVM tests then linked one missing 65 `….llvm.<number>` names.
  if ! { cargo test --locked --no-run -p fennec && .github/scripts/runtimes-current.sh target/debug/fennec; } \
    >> "$said" 2>&1; then
    cat "$said"
    echo "runtimes-current" >> "$names"
    echo "$every_named" >> "$names"
    return 1
  fi
  # A failing test keeps its temporary folder and says where (see `fennec-temp`), for the step's
  # failure to keep with its log.
  FENNEC_KEEP_FAILED=1 cargo test --locked --no-fail-fast -p fennec --test fennec 'llvm::' >> "$said" 2>&1 \
    || status=$?
  FENNEC_KEEP_FAILED=1 cargo test --locked --no-fail-fast -p fennec -- --skip 'llvm::' >> "$said" 2>&1 \
    || status=$?
  { cargo build --locked -p fennec --features std-private \
    && FENNEC_KEEP_FAILED=1 cargo test --locked --no-fail-fast --workspace --exclude fennec; } >> "$said" 2>&1 \
    || status=$?
  cat "$said"
  [ "$status" -eq 0 ] && return 0
  .github/scripts/known-failures.sh tests-failed "$said" >> "$names"
  echo "$every_named" >> "$names"
  return "$status"
}

# x86-64 is CI's to check, on its native x86-64 Linux and macOS runners, not this Mac's under
# Rosetta: every gate built every example as a new x86-64 program, and Rosetta keeps a translation of
# each one it runs, in a folder no cleanup here reaches.
watched() {
  "$@" &
  local pid=$!
  .github/scripts/gate-watch.sh "$pid" "$log" "" "" "" "$logs/holds.txt" &
  local watcher=$!
  wait "$pid"
  local status=$?
  # One that couldn't watch said why, and stopped the step: it fails, though what stopped it is
  # no failure of its own.
  wait "$watcher" 2> /dev/null || status=1
  return "$status"
}

started=$SECONDS
# A quick check that fails, on anything main isn't known to fail, stops the gate after it.
stopped=0
step "format" cargo fmt --check || stopped=1
built=1
step "build the command and the runtimes" runtime || built=0
if [ "$built" -eq 1 ]; then
  step "the quick checks" quick || stopped=1
else
  skipped "the quick checks" "since the build failed"
fi
for name in "clippy" "the workspace and its tests compile on Linux" "the workspace and its tests compile for Windows" \
  "tests" "examples and kits"; do
  if [ "$stopped" -eq 1 ]; then
    skipped "$name" "since a quick check failed: fix it, and run the gate again"
    continue
  fi
  case "$name" in
    # With the runtime's test-only fault hook too, whose reading of `FENNEC_FAULTS` is built only
    # with `faults`.
    clippy) step "$name" bash -c 'cargo clippy --all-targets --locked -- -D warnings &&
      cargo clippy --locked -p fennec-runtime --features faults -- -D warnings' ;;
    *Linux) step "$name" .github/scripts/linux-check.sh ;;
    *Windows) step "$name" .github/scripts/windows-check.sh ;;
    *)
      if [ "$built" -eq 0 ]; then
        skipped "$name" "since the build failed"
        continue
      fi
      case "$name" in
        tests) step "$name" watched tests ;;
        *) step "$name" watched examples ;;
      esac
      ;;
  esac
done
if [ -s "$log" ]; then
  echo "the gate stopped test programs:"
  cat "$log"
  .github/scripts/flakes.sh failed "test programs the gate stopped" "$log"
  outcomes+=("test programs the gate stopped|failed")
fi

# How many new executables each step made.
echo "new executables made: $(wc -l < "$FENNEC_NEW_EXECUTABLES" | tr -d ' ')"
for each in "${made[@]}"; do
  [ "${each##*|}" -gt 0 ] && printf '  %6d  %s\n' "${each##*|}" "${each%|*}"
done
# How long macOS held brand-new programs at launch, which counts against no limit, but is time
# the gate waited.
if [ -s "$logs/holds.txt" ]; then
  sort -rn "$logs/holds.txt" | awk '
    { count++; total += $1; if (NR <= 5) longest[NR] = $0 }
    END {
      printf "%d test programs were held at launch, %ds altogether; the longest:\n", count, total
      for (at = 1; at <= NR && at <= 5; at++) printf "  %ss  %s\n", substr(longest[at], 1, index(longest[at], " ") - 1), substr(longest[at], index(longest[at], " ") + 1, 120)
    }'
fi

# A line for every step, and the verdict: every step ran, and failed on nothing main isn't known
# to fail.
echo
[ -z "$low_disk" ] || echo "$low_disk"
echo "the gate's steps:"
passed=1
for outcome in "${outcomes[@]}"; do
  printf '  %-12s %s\n' "${outcome##*|}" "${outcome%|*}"
  case "${outcome##*|}" in
    passed | known | unavailable) ;;
    *) passed=0 ;;
  esac
done
echo "$((SECONDS - started))s  altogether"
if [ "$passed" -eq 0 ]; then
  # What gate-watch stopped, and what each was doing, printed above, kept beyond the gate's own
  # folder, which goes when it ends.
  if [ -s "$log" ]; then
    kept="${FENNEC_HOME:-$HOME/.fennec}/gate-logs"
    mkdir -p "$kept"
    kept="$kept/$(date '+%Y-%m-%d-%H%M%S')-$(git rev-parse --short HEAD).log"
    cp "$log" "$kept"
    echo "what gate-watch stopped, and what each was doing, is kept in $kept"
  fi
  echo "the gate failed"
  exit 1
fi
# Whatever failed before on this same code passed now, so each is a flake, written in the ledger.
.github/scripts/flakes.sh passed
