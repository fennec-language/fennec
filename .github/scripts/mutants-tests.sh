#!/usr/bin/env bash
# mutants-tests.sh PACKAGE...: the tests a mutant in these packages runs, as two lines: the
# packages whose tests are built, for cargo-mutants' `--test-package`, then the nextest filter that
# picks the tests. That's each package's own tests, and a small set of `fennec`'s that run
# programs end to end:
# - `newcomers::`, `syntax_errors::` and `hints::`: what the checker says, through the command;
# - `executables::`: programs built, run and killed at their limits;
# - the error examples, each failing as it says;
# - a sample of `llvm::`, programs built through LLVM and run: a ninth of them, those whose name
#   ends in g, h, n, o, w or x, which picks as a hash would;
# - and by name, `llvm::` tests outside the sample that are the only ones to catch a mutant the
#   sample missed (2026-11-21): a copy that mustn't see a change, a put under a lock that keeps
#   nothing more, and an index into a big array; and a failed lock's block putting back what it
#   changed, of every kind, an enum's and two values' at once (2026-11-22); a planted false
#   proof stopping a build checking proofs, the only test of `FENNEC_PROOF_CANARY` (2026-11-28);
# - and by name, `cli::`'s tests of what each kit holds: what's handed to a kit, what comes back to
#   it, and `kit.lock`. They're the only tests of `fennec-check`'s `holds.rs`, a security boundary,
#   which needs a kit beside the program and `kit.lock` to test, so without them no mutant there
#   was caught (2026-11-28);
# - `fennec`'s own unit tests. For a mutant in `fennec` itself, that's its set: its other tests
#   take 19 minutes.
#
# A mutant used to run every test in the workspace, which takes CI three jobs of 17 to 28
# minutes. Every one timed out at 420 seconds, so for weeks no mutant was caught or missed
# (2026-11-20). Timed then on a runner under nextest, as mutants run them: fennec-check's own
# tests took 138 s, fennec-ir's 167 s, fennec-llvm's 88 s and fennec-rt's 8 s. The set above is
# 135 tests and 262 s of test time, none over 17 s. All of `llvm::` is 630 tests and 2,300 s.
#
#   .github/scripts/mutants-tests.sh fennec-ir
#   .github/scripts/mutants-tests.sh --diff changes.diff
#
# With `--diff`, the packages are those whose files the diff changes, and a pull request's job,
# which has two hours, gets a narrower set than the nightly, which tries every mutant of a crate in
# slices with the whole set above:
# - a mutant in `fennec-check` runs its unit tests, its test modules named for the changed files,
#   and the sample `llvm::` has of the rest, not all 572 of its tests;
# - `cli::`'s tests of what each kit holds run only when `holds.rs` changed;
# - and when nothing that builds or runs a program changed (`fennec`, `fennec-ir`, `fennec-llvm`,
#   `fennec-rt`, the runtime or `fennec-build`), `llvm::`'s sample is a third as big.
# - and when nothing changed but what makes a checked program run (`fennec-llvm`, `fennec-rt` and
#   the runtime) or the commands round it (`fennec`, `fennec-build` and `fennec-deps`), a mutant
#   runs `llvm::`'s tests in the modules named for the changed files, the smaller sample of the
#   rest and none of what the checker says, or without its error examples where `fennec` changed;
#   and in `fennec-llvm` and `fennec-rt`, their unit tests in those modules and that sample of the
#   rest. The one of `llvm::text::`'s that builds every example isn't run: it takes 137 s, after
#   all the rest.
# So #2888's 69 mutants in `fennec-check` and `fennec-lsp` run 305 tests and 454 s of test time
# each, where they would have run 802 and 1,714 s, and fit its job (2026-12-02). And #3340's 57 in
# `fennec-llvm` and `fennec-rt` run 317 tests each, where they would have run 1,057 and had no
# verdict (2026-12-23). And #3423's 54, in those and in the commands, run about 400 tests, where
# they would have run 1,251 and had no verdict (2026-12-26).
#
# `fennec-fuzz` is the tests' oracle, and its own tests are a mutant's whole set there: nothing
# depends on it, so `fennec`'s tests can't catch one, and they aren't added for it. Its own tests
# are 115 and took 423 s on the Mac, two at a time (2026-11-29), most of it the program writers'
# (`generate::` and `programs::`). With `--diff`, a mutant in one of its files runs that file's
# tests, those of the files that name it, and the kept inputs' (`tests/kept.rs`), which run each
# target on what it found and a short run of each: for `http_rules.rs`, about a minute. #2771's
# 91 mutants there each ran all of them and `fennec`'s set, about 8 minutes, and its job was
# cancelled at 120 minutes with no verdict. A change to `main.rs`, which every file is reached
# through, runs all of them.
set -euo pipefail
here="$(cd "$(dirname "$0")/../.." && pwd)"
fuzz='package(fennec-fuzz)'
check='package(fennec-check)'
llvm='package(fennec-llvm)'
rt='package(fennec-rt)'
# Whether what the checker says is tested (`commands` leaves out its error examples), and which of
# `llvm::`'s modules run whole.
says=1
llvm_modules=
# The sample of `llvm::`, by the last letter of a test's name, and whether `cli::`'s tests of what
# each kit holds run: everything, unless a diff narrows them.
llvm_sample=ghnowx
kits=1
if [ "${1:-}" = --diff ]; then
  # Each changed file of `fennec-fuzz`'s, as the module it's in: `http_rules.rs` and
  # `programs/ast.rs` are `http_rules` and `programs`.
  changed=$(sed -n 's#^+++ b/crates/fuzz/src/\([^/.]*\).*#\1#p' "$2" | sort -u)
  if [ -n "$changed" ] && ! grep -qx main <<< "$changed"; then
    modules=$changed
    while read -r module; do
      # The files that name it, which a mutant in it can reach through.
      named=$(grep -rlE "(^|[^a-z0-9_])$module::" "$here/crates/fuzz/src" | sed "s#^$here/crates/fuzz/src/\([^/.]*\).*#\1#") || true
      modules+=$'\n'$named
    done <<< "$changed"
    # `main.rs`'s own tests are its `tests` module.
    modules=$(awk '$0 == "main" { $0 = "tests" } NF' <<< "$modules" | sort -u | paste -sd '|' -)
    fuzz="(package(fennec-fuzz) & (binary(kept) | test(/^($modules)::/)))"
  elif [ -z "$changed" ]; then
    # Only its kept inputs or tests changed.
    fuzz='(package(fennec-fuzz) & binary(kept))'
  fi
  # A mutant in `fennec-check` runs its unit tests, the test modules named for each changed file,
  # by how they start (`call.rs` is `calls::`, `generic.rs` `generics::`), and a sample of the
  # rest, the one `llvm::` has. All of its tests, 572 of them, are 906 s of test time, so #2888's
  # 69 mutants needed 271 minutes, and the job had 104: none was tried. The nightly runs them all.
  # `lib.rs`, which every file is reached through, names no module, so it gets the sample.
  changed=$(sed -n 's#^+++ b/crates/check/src/\([^/.]*\).*#\1#p' "$2" | { grep -vx lib || true; } | sort -u | paste -sd '|' -)
  if [ -n "$changed" ]; then
    check="(package(fennec-check) & (kind(lib) | test(/^($changed)[a-z_]*::/) | test(/[ghnowx]$/)))"
  elif grep -q '^+++ b/crates/check/src/' "$2"; then
    check='(package(fennec-check) & (kind(lib) | test(/[ghnowx]$/)))'
  fi
  # `cli::`'s tests of what each kit holds are there for `holds.rs` (below), and take 169 s.
  grep -q '^+++ b/crates/check/src/holds\.rs' "$2" || kits=0
  # A change to none of what builds or runs a program runs a third of the sample of `llvm::`: those
  # that end in g or x, 25 tests and 74 s, where the whole sample was 93 and 462 s, one of them
  # 136 s, more than a checker-sized change's mutant can take.
  grep -qE '^\+\+\+ b/crates/(fennec|ir|llvm|rt|runtime|build)/' "$2" || llvm_sample=gx
  # A change only to what makes a checked program run, or to the commands round it, can't change
  # what the checker says, and its tests are the ones its files' names say, with the smaller
  # sample. All of `fennec-llvm`'s 157 tests are 516 s, two of them 214 s. The commands' own tests
  # of what's said stay when a command changed, but for the one that builds every error example.
  if ! grep -E '^\+\+\+ b/crates/' "$2" | grep -qvE '^\+\+\+ b/crates/(build|deps|fennec|llvm|rt|runtime)/'; then
    says=0
    llvm_sample=gx
    ! grep -q '^+++ b/crates/fennec/src/' "$2" || says=commands
    changed=$(sed -nE 's#^\+\+\+ b/crates/(llvm|rt|runtime)/src/(.*/)?([^/.]+)\.rs$#\3#p' "$2" |
      { grep -vxE 'lib|tests' || true; } | sort -u | paste -sd '|' -)
    if [ -n "$changed" ]; then
      llvm_modules=$changed
      llvm="(package(fennec-llvm) & (test(/^($changed)::/) | test(/[gx]\$/)))"
      rt="(package(fennec-rt) & (test(/(^|::)($changed)::/) | test(/[gx]\$/)))"
    fi
  fi
  # A package is a folder under `crates/` with a `Cargo.toml`, named by its `name =`.
  # Read whole first: from `< <( )`, a diff that couldn't be read was lost, and gave no packages.
  folders=$(sed -n 's#^+++ b/crates/\([^/]*\)/.*#\1#p' "$2" | sort -u)
  packages=()
  while read -r folder; do
    manifest="$here/crates/$folder/Cargo.toml"
    [ -f "$manifest" ] || continue
    packages+=("$(sed -n 's/^name = "\(.*\)"$/\1/p' "$manifest" | head -n 1)")
  done <<< "$folders"
  set -- ${packages[@]+"${packages[@]}"}
fi
end_to_end='test(/^executables::/)'
if [ "$says" != 0 ]; then
  end_to_end='test(/^(newcomers|syntax_errors|hints|executables)::/)'
fi
if [ "$says" = 1 ]; then
  end_to_end+=' | test(=examples::error_examples_the_checker_catches_fail_with_their_expected_message)'
fi
if [ -n "$llvm_modules" ]; then
  end_to_end+=" | (test(/^llvm::($llvm_modules)::/) - test(=llvm::text::the_examples_it_takes_print_what_they_should))"
fi
end_to_end+=" | test(/^llvm::.*[$llvm_sample]\$/)"
end_to_end+=' | test(=llvm::lists::changing_an_item_doesnt_show_through_a_copy)'
end_to_end+=' | test(=llvm::dicts::a_put_where_a_lookup_found_the_key_holds_nothing_more_kept_or_undone)'
end_to_end+=' | test(=llvm::lists::a_big_array_behaves_as_a_small_one)'
end_to_end+=' | test(=llvm::locks::a_failure_out_of_a_lock_puts_back_every_kind_of_write)'
end_to_end+=' | test(=llvm::locks::a_failure_out_of_a_lock_puts_back_every_kind_of_field)'
end_to_end+=' | test(=llvm::locks::a_failure_out_of_a_lock_puts_back_an_enum_field)'
end_to_end+=' | test(=llvm::locks::a_failure_out_of_a_lock_puts_back_each_word_of_an_enum_holding_only_numbers)'
end_to_end+=' | test(=llvm::locks::a_crash_in_a_lock_of_two_values_puts_both_back_whatever_their_order)'
end_to_end+=' | test(=llvm::facts::a_planted_false_proof_stops_a_build_checking_proofs)'
if [ "$kits" -eq 1 ]; then
  end_to_end+=' | test(=cli::a_dependency_handed_a_capability_stops_until_update_accepts_it)'
  end_to_end+=' | test(=cli::a_capability_smuggled_through_a_generic_is_found_in_every_kit_it_reaches)'
  end_to_end+=' | test(=cli::what_a_kit_gives_back_and_still_reaches_is_handed_to_it)'
  end_to_end+=' | test(=cli::what_a_kits_source_lends_comes_back_to_it_holding_what_was_put_in)'
  end_to_end+=' | test(=cli::a_shared_value_a_kit_gives_back_comes_back_to_it)'
  end_to_end+=' | test(=cli::what_a_kit_gives_back_inside_its_own_types_comes_back_to_it)'
  end_to_end+=' | test(=cli::what_a_kit_gives_back_to_another_kits_code_is_said_as_that_codes)'
  end_to_end+=' | test(=cli::a_generator_handed_to_a_kit_may_hold_anything_the_program_does)'
  end_to_end+=' | test(=cli::an_operator_on_a_kits_type_hands_it_what_is_on_the_right_there)'
  end_to_end+=' | test(=cli::a_kits_grants_belong_to_its_source_not_its_name)'
  end_to_end+=' | test(=cli::a_function_handed_to_a_dependency_holds_what_it_captures)'
  end_to_end+=' | test(=cli::what_goes_into_a_kits_value_after_its_built_is_handed_to_it)'
  end_to_end+=' | test(=cli::functions_handles_and_failures_a_kit_is_handed_count_whatever_holds_them)'
  end_to_end+=' | test(=cli::a_function_that_calls_itself_handed_to_a_kit_checks)'
  end_to_end+=' | test(=cli::update_narrows_and_only_update_accept_widens)'
fi
built=()
filters=()
end_to_end_too=0
for package in "$@"; do
  case "$package" in
    fennec) end_to_end_too=1 ;;
    fennec-fuzz)
      built+=(fennec-fuzz)
      filters+=("$fuzz")
      ;;
    fennec-check)
      built+=(fennec-check)
      filters+=("$check")
      end_to_end_too=1
      ;;
    fennec-llvm)
      built+=(fennec-llvm)
      filters+=("$llvm")
      end_to_end_too=1
      ;;
    fennec-rt)
      built+=(fennec-rt)
      filters+=("$rt")
      end_to_end_too=1
      ;;
    *)
      built+=("$package")
      filters+=("package($package)")
      end_to_end_too=1
      ;;
  esac
done
if [ "$end_to_end_too" -eq 1 ] || [ ${#built[@]} -eq 0 ]; then
  built+=(fennec)
  filters+=("(package(fennec) & (kind(lib) | $end_to_end))")
fi
(
  IFS=,
  echo "${built[*]}"
)
joined=${filters[0]}
for more in "${filters[@]:1}"; do
  joined+=" | $more"
done
echo "$joined"
