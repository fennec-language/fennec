#!/usr/bin/env bash
# Fails unless `CI passed`, the one check branch protection requires, waits on every job in
# ci.yml: a job it doesn't name can fail, be cancelled or be skipped by mistake with the run still
# passing, as Postgres's could until this. A job left out on purpose is named below, with why.
#
#   .github/scripts/ok-needs.sh [WORKFLOW]
set -euo pipefail
workflow=${1:-.github/workflows/ci.yml}
# shellcheck disable=SC2016
exec ruby -ryaml -e '
  # Jobs `CI passed` leaves out, and why: none is a check on the code.
  exempt = {
    "prune-caches" => "it clears old caches after a push to main, and checks nothing",
  }
  doc = YAML.load_file(ARGV[0])
  jobs = doc.fetch("jobs").keys
  ok = doc.dig("jobs", "ok") or abort "ok-needs: #{ARGV[0]} has no job `ok`"
  needs = Array(ok["needs"])
  missing = jobs - needs - ["ok"] - exempt.keys
  stale = (needs - jobs) + (exempt.keys - jobs)
  missing.each { |job| puts "ok-needs: `CI passed` doesn\x27t wait on `#{job}`: add it to `ok`\x27s needs, or to the jobs left out here with why" }
  stale.each { |job| puts "ok-needs: `#{job}` is named but isn\x27t a job in #{ARGV[0]}" }
  exit 1 unless missing.empty? && stale.empty?
  puts "ok-needs: `CI passed` waits on all #{needs.size} jobs but #{exempt.keys.join(", ")}"
' "$workflow"
