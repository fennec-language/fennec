#!/usr/bin/env bash
# mutants-fits.sh MUTANTS TOOK JOBS LEFT: whether MUTANTS mutants, tried JOBS at a time, can be
# tried in the LEFT seconds a job has, when the tests a mutant runs took TOOK seconds unmutated.
# What it reckons is a floor: each mutant's build, and a test a mutant slows, come on top. So a run
# past the floor can't end before the job's limit, and has no verdict: it says so and exits 1, so
# the check is red and says why, where it was cancelled at the limit and said nothing. #2771's was,
# after 120 minutes: fennec-fuzz's whole test set, about 8 minutes, for each of 91 mutants, 2 at a
# time, which is six hours of tests at the least.
set -euo pipefail
mutants=${1:?give the number of mutants}
took=${2:?the seconds their tests took unmutated}
jobs=${3:?how many are tried at once}
left=${4:?and the seconds the job has left}
rounds=$(((mutants + jobs - 1) / jobs))
floor=$((rounds * took))
# What's needed is rounded up to a minute, and what's left down, and the run is judged in those
# minutes, so what it says never reads as fitting when it doesn't, or the other way.
needed=$(((floor + 59) / 60))
left=$((left / 60))
said_in_minutes() {
  if [ "$1" -eq 1 ]; then echo "1 minute"; else echo "$1 minutes"; fi
}
if [ "$needed" -gt "$left" ]; then
  echo "No verdict: $mutants mutants, $jobs at a time, each running tests that took ${took} seconds unmutated, need $(said_in_minutes "$needed") of tests at the least, and the job has $(said_in_minutes "$left") left. Nothing was mutated. Give the mutated files' tests a set that fits, in \`.github/scripts/mutants-tests.sh\`."
  exit 1
fi
echo "$mutants mutants, $jobs at a time, each running tests that took ${took} seconds unmutated: $(said_in_minutes "$needed") of tests at the least, of the $(said_in_minutes "$left") the job has left."
