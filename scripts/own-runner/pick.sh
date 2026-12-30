#!/usr/bin/env bash
# Prints `label=<LABEL>` when an own runner with that label is online and idle,
# else `label=`. No token, an error or an odd answer all mean GitHub's machine.
# Needs GH_TOKEN with read-only Administration on the repository, REPO, LABEL.
set -uo pipefail

idle=""
if [ -n "${GH_TOKEN:-}" ]; then
  idle=$(gh api "repos/$REPO/actions/runners" --jq \
    "[.runners[] | select(.status == \"online\" and .busy == false and any(.labels[]; .name == \"$LABEL\"))] | length" \
    2>/dev/null) || idle=""
fi
case "$idle" in
  [1-9]*) echo "label=$LABEL" ;;
  *) echo "label=" ;;
esac
