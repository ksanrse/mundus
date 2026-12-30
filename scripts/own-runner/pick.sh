#!/usr/bin/env bash
# Prints `label=<LABEL>` when a job should go to the own runner, else `label=`
# (GitHub's machine). No API call: the repository variable OWN_MAC switches the
# routing on, and guard.sh covers a machine that is off or busy.
#
# This only chooses. job-gate.sh on the machine enforces the same rules, since a
# pull request can change this file.
#
# Needs REPO, LABEL, OWN_MAC, TRIAL and GitHub's GITHUB_EVENT_NAME, GITHUB_REF,
# GITHUB_EVENT_PATH.
set -uo pipefail

# A pull request the owner opened from a branch of this very repository. A
# missing field or any error reads as "no".
own_pull_request() {
  [[ "${GITHUB_REF:-}" =~ ^refs/pull/[0-9]+/merge$ ]] || return 1
  jq -e --arg repo "${REPO:-}" --arg ref "$GITHUB_REF" '
    ($repo | split("/")[0]) as $owner
    | .repository.full_name == $repo
      and .pull_request.head.repo.full_name == $repo
      and .pull_request.base.ref == "main"
      and .pull_request.user.login == $owner
      and .sender.login == $owner
      and "refs/pull/\(.pull_request.number)/merge" == $ref
  ' "${GITHUB_EVENT_PATH:-/nonexistent}" >/dev/null 2>&1
}

pick=
case "${GITHUB_EVENT_NAME:-}" in
  push)
    [ "${OWN_MAC:-}" = on ] && [ "${GITHUB_REF:-}" = refs/heads/main ] && pick=$LABEL
    ;;
  pull_request)
    [ "${OWN_MAC:-}" = on ] && own_pull_request && pick=$LABEL
    ;;
  # The trial that has to pass before OWN_MAC is turned on.
  workflow_dispatch)
    [ "${TRIAL:-}" = true ] && [ "${GITHUB_REF:-}" = refs/heads/main ] && pick=$LABEL
    ;;
esac
echo "label=$pick"
