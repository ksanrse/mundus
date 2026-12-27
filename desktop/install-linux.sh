#!/usr/bin/env bash
# Mundus Server — per-user Linux install (no root, no sudo, ever).
#
# Shipped inside the mundus-server tarball next to the `mundus-server`
# binary and the `mundus-server.service` unit. Run it from the extracted
# tarball directory:
#
#   ./install-linux.sh                       # install (or update) + next steps
#   ./install-linux.sh start | stop | status # service control (backend auto)
#   ./install-linux.sh --uninstall           # remove binary+unit+service, KEEP data
#   ./install-linux.sh --uninstall --purge   # also delete the data and config dirs
#
# Service backend: systemd --user when systemctl exists (the default). On
# devices without systemd (NAS boxes, minimal images) the installer falls
# back to a direct-run background process with a pid file and logs under
# the data dir; the layout and the update/uninstall contract stay the same.
#
# Layout (all per-user; nothing here touches the Desktop Engine profile):
#   binary  ~/.local/bin/mundus-server
#   bundle  ~/.local/share/mundus-server/connectors-bundle/  (official connector
#           packages; MUNDUS_CONNECTORS_BUNDLE_DIR pins it in the unit and the
#           direct-run start command)
#   config  ~/.config/mundus/                 (0700; pairing code files live here)
#   unit    ~/.config/systemd/user/mundus-server.service  (systemd backend)
#   pid     ~/.local/share/mundus-server/mundus-server.pid (direct-run backend)
#   logs    ~/.local/share/mundus-server/logs/            (direct-run console log)
#   data    ~/.local/share/mundus-server/     (0700; mundus-server.lock.json inside)
#
# Update = re-run this script from a newer tarball: a running server is
# stopped, the binary is replaced atomically, and a server that was running
# is started again. The data dir is never touched by an update.
# Uninstall without --purge preserves the data dir and the config dir.
set -euo pipefail

UNIT_NAME="mundus-server.service"
BIN_DEST="$HOME/.local/bin/mundus-server"
CONFIG_DIR="$HOME/.config/mundus"
UNIT_DEST="$HOME/.config/systemd/user/$UNIT_NAME"
DATA_DIR="$HOME/.local/share/mundus-server"
BUNDLE_DEST="$DATA_DIR/connectors-bundle"
LOCK_NAME="mundus-server.lock.json"
PID_FILE="$DATA_DIR/mundus-server.pid"
LOG_DIR="$DATA_DIR/logs"
CONSOLE_LOG="$LOG_DIR/mundus-server.console.log"
# The Desktop Engine's lock name. Its presence in the server data dir means
# somebody pointed a Desktop profile here — exactly one SQLite writer per
# data dir, so refuse instead of opening it.
DESKTOP_LOCK_NAME="engine.lock.json"

say() { echo "install-linux: $*"; }
die() { echo "install-linux: $*" >&2; exit 1; }

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BUNDLE_SRC="$SCRIPT_DIR/connectors-bundle"

MODE="install"
PURGE=0
while [ $# -gt 0 ]; do
  case "$1" in
    --uninstall) MODE="uninstall" ;;
    --purge) PURGE=1 ;;
    start|stop|status) MODE="$1" ;;
    --help|-h)
      awk '/^#!/ { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"
      exit 0
      ;;
    *) die "unknown argument: $1 (try --help)" ;;
  esac
  shift
done

preflight() {
  [ "$(uname -s)" = "Linux" ] || die "this installer is Linux-only (got $(uname -s))"
  [ "${EUID}" -ne 0 ] \
    || die "running as root — install as your own user; root is neither needed nor wanted"
}

# Backend: systemd --user when systemctl exists (the default); direct-run on
# devices without systemd. Set once, at sourcing time, so every function
# agrees on the backend.
USE_SYSTEMD=0
if command -v systemctl >/dev/null 2>&1; then
  USE_SYSTEMD=1
fi

# The per-user manager may not be up (no active session, containers). Service
# management steps are skipped with a warning then; the file layout is still
# installed and the printed commands work once the session exists.
have_user_manager() { systemctl --user show-environment >/dev/null 2>&1; }

warn_if_no_user_manager() {
  if ! have_user_manager; then
    say "WARNING: no running systemd --user manager detected."
    say "The files are installed; run the printed systemctl --user commands"
    say "once your login session (and with it the user manager) is active."
  fi
}

# --- direct-run backend (devices without systemd) -------------------------

# True when the pid file names a live process.
direct_running() {
  [ -f "$PID_FILE" ] || return 1
  local pid
  pid=$(cat "$PID_FILE" 2>/dev/null) || return 1
  [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null
}

# Start the server as a plain background process. The pid file is what
# update/uninstall use to manage the server, so always start through this
# function (or the exact printed command) — a server started some other way
# is invisible to them. --data-dir pins the server to its own data dir (the
# Windows task pins the same flag; the systemd unit pins the env var), so a
# stray environment cannot drift it onto the Desktop profile. Logs: the
# binary writes daily JSON to $LOG_DIR itself; console stdout/stderr goes to
# $CONSOLE_LOG.
direct_start() {
  if direct_running; then
    say "already running (pid $(cat "$PID_FILE"))"
    return 0
  fi
  mkdir -p "$LOG_DIR"
  chmod 700 "$LOG_DIR"
  MUNDUS_CONNECTORS_BUNDLE_DIR="$BUNDLE_DEST" \
    nohup "$BIN_DEST" --data-dir "$DATA_DIR" >>"$CONSOLE_LOG" 2>&1 </dev/null &
  echo $! >"$PID_FILE"
  say "started $BIN_DEST in the background (pid $(cat "$PID_FILE"))"
  say "logs: $LOG_DIR (daily JSON) and $CONSOLE_LOG (console output)"
}

# Stop the direct-run server: graceful through the server's own control API
# first (the single SQLite writer and the lock file need a clean shutdown),
# SIGTERM only as a bounded fallback and only when /proc confirms the pid is
# really our binary — a stale pid file must never kill a stranger process.
direct_stop() {
  local pid=""
  if direct_running; then
    pid=$(cat "$PID_FILE")
    "$BIN_DEST" stop --data-dir "$DATA_DIR" >/dev/null 2>&1 || true
    local n=0
    while [ "$n" -lt 10 ] && kill -0 "$pid" 2>/dev/null; do
      sleep 1
      n=$((n + 1))
    done
    if kill -0 "$pid" 2>/dev/null; then
      if [ -r "/proc/$pid/cmdline" ] &&
        tr '\0' '\n' <"/proc/$pid/cmdline" | grep -qx "$BIN_DEST"; then
        say "graceful stop timed out; sending SIGTERM to pid $pid"
        kill "$pid" 2>/dev/null || true
      else
        die "pid $pid from $PID_FILE is not $BIN_DEST — refusing to kill it; stop the server manually"
      fi
    fi
  fi
  rm -f "$PID_FILE"
}

# Named do_install, not install: a function named `install` would shadow the
# coreutils `install` binary used below for the atomic swap (bash resolves
# functions before PATH), recursing into itself on every real run.
do_install() {
  preflight
  [ -f "$SCRIPT_DIR/mundus-server" ] \
    || die "no mundus-server binary next to this script — run it from the extracted tarball directory"
  [ -f "$BUNDLE_SRC/catalog.json" ] \
    || die "no connectors-bundle/catalog.json next to this script — the tarball must carry the official connector packages (rebuild with node desktop/scripts/build-server-tarball.mjs)"
  if [ "$USE_SYSTEMD" = 1 ]; then
    [ -f "$SCRIPT_DIR/mundus-server.service" ] \
      || die "no mundus-server.service next to this script — run it from the extracted tarball directory"
  fi
  [ ! -e "$DATA_DIR/$DESKTOP_LOCK_NAME" ] \
    || die "$DATA_DIR holds a Desktop Engine lock ($DESKTOP_LOCK_NAME); refusing to share a data dir"

  mkdir -p "$HOME/.local/bin"
  if [ "$USE_SYSTEMD" = 1 ]; then
    mkdir -p "$HOME/.config/systemd/user"
  fi
  mkdir -p "$CONFIG_DIR" "$DATA_DIR"
  chmod 700 "$CONFIG_DIR" "$DATA_DIR"

  WAS_ACTIVE=0
  if [ "$USE_SYSTEMD" = 1 ]; then
    if have_user_manager && systemctl --user is-active --quiet "$UNIT_NAME"; then
      WAS_ACTIVE=1
      say "stopping the running service for the swap"
      systemctl --user stop "$UNIT_NAME" || true
    fi
  elif direct_running; then
    WAS_ACTIVE=1
    say "stopping the running server for the swap"
    direct_stop
  fi

  # Atomic swap: stage beside the destination, then rename (same volume).
  local tmp_bin="$BIN_DEST.tmp.$$"
  trap 'rm -f "$tmp_bin"' EXIT
  install -m 0755 "$SCRIPT_DIR/mundus-server" "$tmp_bin"
  mv -f -- "$tmp_bin" "$BIN_DEST"
  trap - EXIT

  # Replace the bundled official connector packages: stage beside the
  # destination, then swap. The server is stopped here, so the brief window
  # without a bundle has no reader. Payload, like the binary: replaced on
  # every install/update, removed on uninstall, never user data.
  local tmp_bundle="$DATA_DIR/.connectors-bundle.new.$$"
  rm -rf "$tmp_bundle"
  cp -R "$BUNDLE_SRC" "$tmp_bundle"
  rm -rf "$BUNDLE_DEST"
  mv -f -- "$tmp_bundle" "$BUNDLE_DEST"

  if [ "$USE_SYSTEMD" = 1 ]; then
    install -m 0644 "$SCRIPT_DIR/mundus-server.service" "$UNIT_DEST"
    if have_user_manager; then
      systemctl --user daemon-reload
      if [ "$WAS_ACTIVE" = 1 ]; then
        systemctl --user start "$UNIT_NAME"
        say "updated and restarted $UNIT_NAME (data dir untouched)"
      else
        say "installed (service not running — start it with the commands below)"
      fi
    else
      warn_if_no_user_manager
    fi
  elif [ "$WAS_ACTIVE" = 1 ]; then
    direct_start
    say "updated and restarted (data dir untouched)"
  else
    say "installed (server not running — start it with the commands below)"
  fi

  cat <<EOF

Installed layout:
  binary  $BIN_DEST
  bundle  $BUNDLE_DEST  (official connector packages; MUNDUS_CONNECTORS_BUNDLE_DIR pins it)
  config  $CONFIG_DIR
  data    $DATA_DIR  (lock: $LOCK_NAME once running; holds the auth token — do not share)
EOF
  if [ "$USE_SYSTEMD" = 1 ]; then
    cat <<EOF
  unit    $UNIT_DEST

Exact commands:
  systemctl --user enable --now $UNIT_NAME     # start now and at every login
  systemctl --user status $UNIT_NAME           # service status
  $BIN_DEST status                             # CLI status (prints no tokens)
  journalctl --user -u $UNIT_NAME -f           # logs (follow)
  systemctl --user stop $UNIT_NAME             # stop the service
EOF
  else
    cat <<EOF
  pid     $PID_FILE    (direct-run backend: no systemd on this device)
  logs    $LOG_DIR      (daily JSON from the binary)
          $CONSOLE_LOG  (console output)

Exact commands (work from any directory):
  start:  MUNDUS_CONNECTORS_BUNDLE_DIR="$BUNDLE_DEST" nohup "$BIN_DEST" --data-dir "$DATA_DIR" >>"$CONSOLE_LOG" 2>&1 </dev/null & echo \$! >"$PID_FILE"
  stop:   "$BIN_DEST" stop --data-dir "$DATA_DIR" && rm -f "$PID_FILE"
  status: "$BIN_DEST" status
  logs:   tail -f "$CONSOLE_LOG"
  or through this installer while the extracted directory exists:
  $0 start | stop | status
EOF
  fi
  cat <<EOF

First-connection pairing (control client of the running service):
  1. In the Manager on your desktop: Devices (Девайсы) page -> "Код этого компьютера" -> Показать.
  2. Write that code to an owner-only file on this machine:
       install -m 600 /dev/stdin $CONFIG_DIR/pairing-code.txt
  3. With the service running, pair — a control client of the running
     service: it discovers $LOCK_NAME in the default server data dir and
     authenticates to the loopback control API (no data-dir override,
     no stop/start around pair):
       $BIN_DEST pair --code-file $CONFIG_DIR/pairing-code.txt
  4. Accept the incoming request in the Manager, then delete the code file:
       shred -u $CONFIG_DIR/pairing-code.txt 2>/dev/null || rm -f $CONFIG_DIR/pairing-code.txt

Docs: docs/linux-server.md in the cortex repository.
EOF
}

uninstall() {
  preflight
  if [ "$USE_SYSTEMD" = 1 ]; then
    if have_user_manager; then
      systemctl --user disable --now "$UNIT_NAME" >/dev/null 2>&1 || true
    fi
  else
    direct_stop
  fi
  rm -f "$UNIT_DEST" "$BIN_DEST"
  rm -rf "$BUNDLE_DEST"
  if [ "$USE_SYSTEMD" = 1 ] && have_user_manager; then
    systemctl --user daemon-reload
    systemctl --user reset-failed "$UNIT_NAME" >/dev/null 2>&1 || true
  fi
  if [ "$PURGE" = 1 ]; then
    # --purge is the only path that deletes user data, and only these two
    # exact per-user dirs — never a Desktop Engine profile.
    rm -rf "$DATA_DIR" "$CONFIG_DIR"
    say "purged $DATA_DIR and $CONFIG_DIR"
  else
    say "data preserved at $DATA_DIR and config at $CONFIG_DIR (delete manually if wanted)"
  fi
  if [ "$USE_SYSTEMD" = 1 ]; then
    say "uninstalled $UNIT_NAME and $BIN_DEST"
  else
    say "uninstalled $BIN_DEST (direct-run backend; pid file removed)"
  fi
}

start_server() {
  preflight
  if [ "$USE_SYSTEMD" = 1 ]; then
    if have_user_manager; then
      systemctl --user start "$UNIT_NAME"
      say "started $UNIT_NAME"
    else
      warn_if_no_user_manager
      die "no running systemd --user manager; start the service once your session is active"
    fi
  else
    direct_start
  fi
}

stop_server() {
  preflight
  if [ "$USE_SYSTEMD" = 1 ]; then
    if have_user_manager; then
      systemctl --user stop "$UNIT_NAME"
      say "stopped $UNIT_NAME"
    else
      say "no running systemd --user manager; nothing to stop"
    fi
  else
    direct_stop
    say "stopped (direct-run backend)"
  fi
}

status_server() {
  preflight
  if [ "$USE_SYSTEMD" = 1 ]; then
    if have_user_manager; then
      systemctl --user status "$UNIT_NAME" || true
    else
      say "no running systemd --user manager"
    fi
  elif direct_running; then
    say "running (pid $(cat "$PID_FILE"), pid file $PID_FILE)"
  else
    say "not running (no live pid in $PID_FILE)"
  fi
  # The CLI status works on both backends: it discovers the lock file in the
  # default server data dir and prints no tokens.
  "$BIN_DEST" status || true
  say "logs: $LOG_DIR"
}

case "$MODE" in
  uninstall) uninstall ;;
  start) start_server ;;
  stop) stop_server ;;
  status) status_server ;;
  *) do_install ;;
esac
