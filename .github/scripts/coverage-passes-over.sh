#!/usr/bin/env bash
# coverage-passes-over.sh [WORKFLOW]: fails unless every native build CI's coverage job passes
# over is made in its test job, where it has to work. Coverage sets `FENNEC_COVERAGE`, under which
# a test passes over each build it makes only where LLVM is here (`fennec_llvm::coverage_passes_over`),
# so coverage stays the measurement it's for and leaves those builds to the test jobs. That holds
# only while:
#   - `FENNEC_COVERAGE` is set in the coverage job alone, on the step that measures it;
#   - the test job sets `FENNEC_EXPECT_LLVM`, under which a build a test can't make fails it, and
#     `FENNEC_COVERAGE` set too fails it, so none is passed over there;
#   - the test job's three parts, `llvm::` in `fennec`'s main test binary, the rest of `fennec`,
#     and every other package, run every test between them, on Linux.
# Each is checked here, from the workflow's YAML.
#
#   .github/scripts/coverage-passes-over.sh [WORKFLOW]
set -euo pipefail
workflow=${1:-.github/workflows/ci.yml}
# shellcheck disable=SC2016
exec ruby -ryaml -e '
  doc = YAML.load_file(ARGV[0])
  jobs = doc.fetch("jobs")
  wrong = []
  # Where `FENNEC_COVERAGE` is set: the workflow, a job or a step, by name.
  setting = []
  setting << "the workflow" if (doc["env"] || {}).key?("FENNEC_COVERAGE")
  jobs.each do |name, job|
    setting << "job `#{name}`" if (job["env"] || {}).key?("FENNEC_COVERAGE")
    (job["steps"] || []).each do |step|
      setting << "`#{name}`, step `#{step["name"] || step["run"]}`" if (step["env"] || {}).key?("FENNEC_COVERAGE")
    end
  end
  # Each coverage step that measures: one running `cargo llvm-cov` for more than to clean.
  measuring = (jobs.dig("coverage", "steps") || []).select { |step| step["run"].to_s.match?(/cargo llvm-cov(?! clean\b)/) }
  wrong << "the coverage job has no step running `cargo llvm-cov`" if measuring.empty?
  measuring.reject { |step| (step["env"] || {}).key?("FENNEC_COVERAGE") }.each do |step|
    wrong << "coverage measures without `FENNEC_COVERAGE`, in step `#{step["name"] || step["run"]}`, so it builds natively what the test jobs build"
  end
  places = measuring.map { |step| "`coverage`, step `#{step["name"] || step["run"]}`" }
  others = setting.reject { |place| places.include?(place) }
  others.each { |place| wrong << "#{place} sets `FENNEC_COVERAGE`, which only coverage may: a test passes over its native builds there" }

  test = jobs["test"] || {}
  if (test["env"] || {})["FENNEC_EXPECT_LLVM"].to_s.empty?
    wrong << "the test job doesn\x27t set `FENNEC_EXPECT_LLVM`, so a build coverage passes over could be passed over there too"
  end
  matrix = test.dig("strategy", "matrix") || {}
  wrong << "the test job doesn\x27t run on ubuntu-latest" unless matrix["os"].to_s.include?("ubuntu-latest")
  parts = { "llvm" => "-p fennec --test fennec \x27llvm::\x27", "fennec" => "-p fennec -- --skip \x27llvm::\x27", "others" => "--workspace --exclude fennec" }
  wrong << "the test job\x27s parts are #{matrix["part"].inspect}, not #{parts.keys.inspect}" unless matrix["part"] == parts.keys
  steps = test["steps"] || []
  parts.each do |part, args|
    # The whole command, so a filter added to it is found: `cargo test` or the script running
    # it two at a time, with only these flags before what the part runs.
    command = /(?:cargo test|two-at-a-time\.sh)(?: --locked| --no-fail-fast)* #{Regexp.escape(args)}\s*$/
    ran = steps.any? { |step| step["if"].to_s.include?("matrix.part == \x27#{part}\x27") && step["run"].to_s.lines.any? { |line| line.match?(command) } }
    wrong << "the test job\x27s `#{part}` part doesn\x27t run `#{args}`" unless ran
  end

  wrong.each { |why| puts "coverage-passes-over: #{why}" }
  exit 1 unless wrong.empty?
  puts "coverage-passes-over: only coverage passes native builds over, and the test job, with FENNEC_EXPECT_LLVM, runs every test in its three parts"
' "$workflow"
