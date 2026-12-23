#!/usr/bin/env bash
# Tries `windows-macos-red.sh` against a GitHub answering from files: a job that failed files an
# issue, or a comment on the one open, and one that never got a runner does neither.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}

# A `gh` that answers `api` and `issue list` from `$ANSWERS`, through `jq -r` with what `--jq` asks,
# and notes each issue filed or commented on in `$ANSWERS/wrote`.
mkdir -p "$work/bin"
cat > "$work/bin/gh" << 'EOF'
#!/usr/bin/env bash
if [ "$1" = issue ] && [ "$2" != list ]; then
  echo "$*" >> "$ANSWERS/wrote"
  exit 0
fi
file=""
[ "$1" = issue ] && file=issues.json
filter=.
while [ "$#" -gt 0 ]; do
  case "$1" in
    --jq) filter=$2; shift ;;
    */jobs) file=jobs.json ;;
    */check-runs/*/annotations) id=${1#*/check-runs/}; file="notes-${id%%/*}.json" ;;
  esac
  shift
done
[ -n "$file" ] || exit 2
[ -f "$ANSWERS/$file" ] || { echo '[]' | jq -r "$filter"; exit 0; }
jq -r "$filter" "$ANSWERS/$file"
EOF
chmod +x "$work/bin/gh"

# A job as the API gives one: its id, name, conclusion as JSON, runner and how many steps it has.
job() {
  local steps='[{"name":"Set up job"}]'
  [ "$5" = 0 ] && steps='[]'
  printf '{"id":%s,"name":"%s","conclusion":%s,"runner_name":"%s","steps":%s}' "$1" "$2" "$3" "$4" "$steps"
}
answers() {
  rm -rf "$work/answers"
  mkdir -p "$work/answers"
  local IFS=,
  echo "{\"jobs\":[$*]}" > "$work/answers/jobs.json"
  echo '[{"message":"The job was not acquired by Runner of type hosted even after multiple attempts"}]' \
    > "$work/answers/notes-1.json"
}
red() {
  env PATH="$work/bin:$PATH" ANSWERS="$work/answers" RUN_ID=7 RUN_ATTEMPT=1 COMMIT=abc123 GITHUB_REPOSITORY=owner/name \
    "$here/windows-macos-red.sh" > "$work/said" 2>&1 || fail "it failed: $(cat "$work/said")"
}
wrote() { cat "$work/answers/wrote" 2> /dev/null; }

waited=$(job 1 "ci / Test (macos-latest, fennec)" '"cancelled"' "" 0)
broke=$(job 2 "ci / Test (windows-latest, llvm::)" '"failure"' "runner 1" 5)
passed=$(job 3 "ci / Test (macos-latest, others)" '"success"' "runner 2" 5)
summary=$(job 4 "ci / CI passed" '"failure"' "runner 3" 4)
itself=$(job 5 "File an issue if a Windows or macOS job failed" null "runner 4" 2)

# Only a job that never got a runner is missing: nothing is filed.
answers "$waited" "$passed" "$summary" "$itself"
red
[ -z "$(wrote)" ] || fail "it filed one for a job that never got a runner: $(wrote)"

# A job failed: an issue names it, the commit and the run, and nothing that didn't fail.
answers "$waited" "$broke" "$passed" "$summary" "$itself"
red
wrote | grep -q '^issue create .*--title Windows or macOS tests failed on main' || fail "it filed no issue: $(cat "$work/said")"
wrote | grep -qx -- '- ci / Test (windows-latest, llvm::): failure' || fail "the issue doesn't name the job: $(wrote)"
wrote | grep -q 'abc123' || fail "the issue doesn't name the commit: $(wrote)"
wrote | grep -q 'owner/name/actions/runs/7' || fail "the issue doesn't link the run: $(wrote)"
wrote | grep '^- ' | grep -qv 'llvm::' && fail "the issue names a job that didn't fail: $(wrote)"

# A job stopped at its time limit, cancelled with no such note, failed too.
answers "$(job 6 "ci / Test (macos-latest, fennec)" '"cancelled"' "runner 1" 9)" "$itself"
red
wrote | grep -q '^issue create ' || fail "it filed nothing for a job stopped at its limit: $(cat "$work/said")"

# With that issue open, another failure is a comment on it, not a second issue.
answers "$broke" "$itself"
echo '[{"number":11,"title":"Something else"},{"number":12,"title":"Windows or macOS tests failed on main"}]' > "$work/answers/issues.json"
red
wrote | grep -q '^issue comment 12 ' || fail "it didn't comment on the open issue: $(wrote)"
wrote | grep -q '^issue create ' && fail "it filed a second issue: $(wrote)"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "windows-macos-red.sh: every case as it should be"
