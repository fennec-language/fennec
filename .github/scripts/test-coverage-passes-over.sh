#!/usr/bin/env bash
# Tries `coverage-passes-over.sh` on CI's workflow and on copies of it made wrong each way it
# checks: it passes the workflow as it is, and fails, saying why, a test job without
# `FENNEC_EXPECT_LLVM`, a job other than coverage setting `FENNEC_COVERAGE`, coverage measuring
# without it, in its measuring step or in one that measured rather than only cleaned, and a test
# job part that no longer runs the tests it ran.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
workflow="$here/../workflows/ci.yml"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}

said=$("$here/coverage-passes-over.sh" "$workflow" 2>&1) || fail "CI's own workflow failed: $said"

# Checks a copy of the workflow changed by the sed script `$1` fails, saying `$2`.
wrong() {
  sed -e "$1" "$workflow" > "$work/ci.yml"
  cmp -s "$workflow" "$work/ci.yml" && fail "\`$1\` changed nothing in the workflow"
  said=$("$here/coverage-passes-over.sh" "$work/ci.yml" 2>&1) && fail "it passed a workflow where $2"
  grep -qF "$2" <<< "$said" || fail "it didn't say \"$2\": $said"
}
wrong "/^      FENNEC_EXPECT_LLVM: '1'$/d" "doesn't set \`FENNEC_EXPECT_LLVM\`"
wrong "s/^      FENNEC_EXPECT_LLVM: '1'$/&\n      FENNEC_COVERAGE: no/" "job \`test\` sets \`FENNEC_COVERAGE\`"
wrong '/^          FENNEC_COVERAGE: /d' "coverage measures without \`FENNEC_COVERAGE\`"
wrong 's/cargo llvm-cov clean --workspace/cargo llvm-cov --workspace/' "coverage measures without \`FENNEC_COVERAGE\`, in step \`Build the runtime libraries\`"
wrong "s/-p fennec -- --skip 'llvm::'/-p fennec -- --skip 'llvm::' --skip 'cli::'/" "part doesn't run \`-p fennec -- --skip 'llvm::'\`"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "coverage-passes-over.sh: every case passed"
