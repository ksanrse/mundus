#!/bin/bash -p
# ACTIONS_RUNNER_HOOK_JOB_STARTED on an own machine. The installer copies it to a
# root-owned folder, so no job can edit it, and workflow `env:` never reaches a
# runner hook. It lets through only jobs of an allowed repository running main.
#
# A hook that merely fails is not enough: later steps with `if: always()` would
# still run. A refusal therefore kills the runner's worker process, and so does
# every unexpected exit of this script.

set -u
config="${OWN_RUNNER_CONFIG:-/usr/local/own-runner}"
state="${OWN_RUNNER_STATE:-$HOME/state}"
limit_kb="${OWN_RUNNER_CACHE_KB:-31457280}" # 30 GB
approved=0
worker=$PPID

find_worker() {
  local pid=$PPID
  while [ "${pid:-1}" -gt 1 ]; do
    case "$(/bin/ps -o comm= -p "$pid")" in
      *Runner.Worker*)
        worker=$pid
        return
        ;;
    esac
    pid=$(/bin/ps -o ppid= -p "$pid" | /usr/bin/tr -d ' ')
  done
}

finish() {
  [ "$approved" = 1 ] && return
  echo "own runner: refused ${GITHUB_REPOSITORY:-?} ${GITHUB_EVENT_NAME:-?} ${GITHUB_REF:-?}: ${reason:-gate interrupted or failed}"
  /bin/sleep "${OWN_RUNNER_FLUSH:-3}" # let the line reach the job log
  kill -9 "$worker"
  exit 1
}
trap finish EXIT
trap 'exit 1' INT TERM HUP
find_worker

refuse() {
  reason=$1
  exit 1
}

/usr/bin/grep -qxF -- "${GITHUB_REPOSITORY:-}" "$config/repos" || refuse "repository is not allowed"
case "${GITHUB_EVENT_NAME:-}" in
  push | schedule | workflow_dispatch) ;;
  *) refuse "event is not push, schedule or workflow_dispatch" ;;
esac
[ "${GITHUB_REF:-}" = refs/heads/main ] || refuse "ref is not main"
case "${GITHUB_WORKFLOW_REF:-}" in
  "$GITHUB_REPOSITORY"/.github/workflows/*@refs/heads/main) ;;
  *) refuse "workflow file is not the one on main" ;;
esac

# One job at a time on the machine, across the runners of every repository. The
# lock belongs to the worker process and is stale once that process is gone.
/bin/mkdir -p "$state" || refuse "no state folder"
lock="$state/job.pid"
until (set -o noclobber && echo "$worker" >"$lock") 2>/dev/null; do
  holder=$(/bin/cat "$lock" 2>/dev/null)
  if [ -n "$holder" ] && kill -0 "$holder" 2>/dev/null; then
    /bin/sleep 10
  else
    /bin/rm -f "$lock"
  fi
done

# A clean workspace, a capped build cache, and no idle sleep while the job runs.
case "${GITHUB_WORKSPACE:-}" in
  "$HOME"/runners/*/_work/*)
    [ -d "$GITHUB_WORKSPACE" ] && /usr/bin/find "$GITHUB_WORKSPACE" -mindepth 1 -delete
    ;;
  *) refuse "unexpected workspace path" ;;
esac
cache="$HOME/cache"
if [ -d "$cache" ] && [ "$(/usr/bin/du -sk "$cache" | /usr/bin/cut -f1)" -gt "$limit_kb" ]; then
  /bin/rm -rf "$cache"
fi
# Its output must not stay on the hook's pipes, or the runner waits for it.
if [ -x /usr/bin/caffeinate ]; then
  /usr/bin/caffeinate -i -w "$worker" </dev/null >/dev/null 2>&1 &
fi

approved=1
echo "own runner: accepted $GITHUB_REPOSITORY $GITHUB_EVENT_NAME $GITHUB_REF"
