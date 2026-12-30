#!/usr/bin/env bash
# Runs on a GitHub machine next to a job sent to an own runner. If that job is
# still queued after LIMIT seconds (the machine fell asleep) and nothing else in
# the run is left to lose, cancel the run; requeue-stranded-jobs.yml re-runs it,
# and a second attempt always goes to GitHub. Needs GH_TOKEN with actions:write,
# REPO, RUN_ID, JOB (the job's name) and optionally AFTER (a job that must have
# finished first).
set -uo pipefail

limit="${LIMIT:-300}"
poll="${POLL:-30}"
waited=0
ready=0
while :; do
  jobs=$(gh api "repos/$REPO/actions/runs/$RUN_ID/jobs?filter=latest&per_page=100" \
    --jq '.jobs[] | [.name, .status] | @tsv' 2>/dev/null) || jobs=""
  status=$(printf '%s\n' "$jobs" | awk -F'\t' -v job="$JOB" '$1 == job { print $2 }')
  case "$status" in
    in_progress | completed)
      echo "$JOB was taken"
      exit 0
      ;;
  esac
  others=$(printf '%s\n' "$jobs" | awk -F'\t' -v job="$JOB" \
    '$1 != job && $1 != "Own runner guard" && $2 != "completed"')
  after=completed
  [ -n "${AFTER:-}" ] &&
    after=$(printf '%s\n' "$jobs" | awk -F'\t' -v job="$AFTER" '$1 == job { print $2 }')
  if [ "$status" = queued ] && [ "$waited" -ge "$limit" ] && [ -z "$others" ] && [ "$after" = completed ]; then
    ready=$((ready + 1))
  else
    ready=0
  fi
  if [ "$ready" -ge 2 ]; then
    echo "::warning::own runner did not take the job"
    gh run cancel "$RUN_ID" --repo "$REPO"
    exit 0
  fi
  sleep "$poll"
  waited=$((waited + poll))
done
