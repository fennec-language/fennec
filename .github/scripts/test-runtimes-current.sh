#!/usr/bin/env bash
# Tries runtimes-current.sh on runtime libraries made here with `cc` and `ar`, beside a `fennec`
# that's only its stamp: four whole and current ones pass; one from other source, one whose
# objects use a `….llvm.<number>` name none defines, as #2848's gate linked, and one that's missing
# each fail it, saying which and why.
set -u
here="$(cd "$(dirname "$0")" && pwd)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
failures=0
fail() {
  echo "FAILED: $*"
  failures=$((failures + 1))
}

ours=$(printf 'a%.0s' {1..64})
other=$(printf 'b%.0s' {1..64})
# Written in two, as runtimes-current.sh reads them, so this file holds no marker either.
command_marker='fennec-''command-build:'
runtime_marker='fennec-''runtime-build:'

# A library named `$1` in `$work/bin`, stamped with build `$2`; with `broken` as `$3`, one of its
# objects calls a function by a name LLVM gave it that none of them defines.
library() {
  local name=$1 build=$2 broken=${3:-}
  local dir="$work/objects/$name"
  mkdir -p "$dir"
  cat > "$dir/defines.c" <<C
__attribute__((used)) const char fennec_stamp[] = "$runtime_marker$build";
void fennec_rt_used(void) {}
C
  if [ "$broken" = broken ]; then
    cat > "$dir/uses.c" <<'C'
extern void gone(void) __asm__("_ZN9fennec_rt4gone17h0123456789abcdefE.llvm.4242");
void fennec_rt_caller(void) { gone(); }
C
  else
    cat > "$dir/uses.c" <<'C'
void fennec_rt_used(void);
void fennec_rt_caller(void) { fennec_rt_used(); }
C
  fi
  cc -c -o "$dir/defines.o" "$dir/defines.c" && cc -c -o "$dir/uses.o" "$dir/uses.c" \
    && rm -f "$work/bin/$name" && ar rcs "$work/bin/$name" "$dir/defines.o" "$dir/uses.o"
}

# The four libraries the gate builds, whole and from build `ours`, beside a `fennec` from `ours`.
fresh() {
  rm -rf "${work:?}/bin" "${work:?}/objects"
  mkdir -p "$work/bin"
  printf 'the command %s%s and the rest\n' "$command_marker" "$ours" > "$work/bin/fennec"
  local name
  for name in libfennec_runtime.a libfennec_runtime_threads.a libfennec_runtime_audit.a \
    libfennec_runtime_threads_audit.a; do
    library "$name" "$ours" || { echo "couldn't make $name with cc and ar"; exit 1; }
  done
}

# `runtimes-current.sh` on them: its status, with what it said in `$work/said`.
check() {
  "$here/runtimes-current.sh" "$work/bin/fennec" > "$work/said" 2>&1
}

fresh
check || fail "four whole libraries from fennec's build didn't pass: $(cat "$work/said")"

fresh
library libfennec_runtime.a "$other"
if check; then
  fail "a library from other source than fennec passed"
elif ! grep -q "libfennec_runtime.a is from build $other" "$work/said" \
  || ! grep -q "source changed after the runtimes were built" "$work/said"; then
  fail "a library from other source wasn't named with why: $(cat "$work/said")"
fi

fresh
library libfennec_runtime_threads.a "$ours" broken
if check; then
  fail "a library missing a .llvm. name its objects use passed"
elif ! grep -q 'fennec_rt4gone17h0123456789abcdefE.llvm.4242' "$work/said"; then
  fail "a library missing a .llvm. name didn't say which: $(cat "$work/said")"
fi

fresh
rm "$work/bin/libfennec_runtime_audit.a"
if check; then
  fail "a missing library passed"
elif ! grep -q "there's no .*libfennec_runtime_audit.a" "$work/said"; then
  fail "a missing library wasn't named: $(cat "$work/said")"
fi

fresh
printf 'a command with no stamp\n' > "$work/bin/fennec"
check && fail "a fennec with no stamp passed"

if [ "$failures" -gt 0 ]; then
  echo "$failures failed"
  exit 1
fi
echo "runtimes-current: every case passed"
