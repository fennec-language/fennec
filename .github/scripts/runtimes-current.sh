#!/usr/bin/env bash
# Says whether the runtime libraries beside `fennec` are the ones its LLVM tests can link: each
# whole (see `whole-archive.sh`), and each from the same source as `fennec`, by the build each is
# stamped with. The gate runs it once `cargo test` has built `fennec` for the tests, right before
# they run.
#
#   .github/scripts/runtimes-current.sh target/debug/fennec
#
# A library from other source isn't only refused: the tests build the plain one again in place,
# under whatever `CARGO_INCREMENTAL` they're given, after the gate has checked the one it built.
# So #2848's gate checked a whole library, and its LLVM tests then linked one missing 65
# `….llvm.<number>` names: a test file changed while the gate ran. Exits 1, saying which library
# and why, when one isn't current.
set -euo pipefail
fennec=${1:?give the fennec whose runtime libraries to check}
here="$(cd "$(dirname "$0")" && pwd)"
[ -f "$fennec" ] || { echo "runtimes-current: there's no $fennec" >&2; exit 1; }
beside="$(dirname "$fennec")"
# The build a file is stamped with: the 64 hex digits after its marker. Each marker is written in
# two here, as in `aot.rs`, so a copy of this script that's read as a library has none.
stamp() {
  { grep -aoE "$1"'-build:[0-9a-f]{64}' "$2" || true; } | sed -n '1s/.*://p'
}
build="$(stamp 'fennec-''command' "$fennec")"
[ -n "$build" ] || { echo "runtimes-current: $fennec has no build stamp" >&2; exit 1; }
failed=0
for name in libfennec_runtime.a libfennec_runtime_threads.a libfennec_runtime_audit.a \
  libfennec_runtime_threads_audit.a; do
  library="$beside/$name"
  if [ ! -f "$library" ]; then
    echo "runtimes-current: there's no $library" >&2
    failed=1
    continue
  fi
  built="$(stamp 'fennec-''runtime' "$library")"
  if [ "$built" != "$build" ]; then
    echo "runtimes-current: $library is from build ${built:-none}, and $fennec from $build: the" >&2
    echo "  source changed after the runtimes were built, so what's tested isn't what was built." >&2
    echo "  Change nothing in the worktree while the gate runs, and run it again." >&2
    failed=1
    continue
  fi
  "$here/whole-archive.sh" "$library" || failed=1
done
exit "$failed"
