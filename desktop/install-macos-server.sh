#!/usr/bin/env bash
# install-macos-server.sh — per-user, no-root installer for the headless
# Mundus Server (mundus-server) on macOS. The server runs as a launchd user
# agent; nothing here needs sudo and nothing touches another user's files.
#
# Usage:
#   install-macos-server.sh install <server.tar.gz>   # fresh install
#   install-macos-server.sh update  <server.tar.gz>   # atomic update, keeps data
#   install-macos-server.sh enable                    # load the launchd agent (starts it)
#   install-macos-server.sh start                     # kickstart a loaded agent
#   install-macos-server.sh stop                      # unload the agent (stays stopped)
#   install-macos-server.sh status                    # launchd state + lock file
#   install-macos-server.sh logs                      # tail the newest server log
#   install-macos-server.sh uninstall [--purge]       # remove binary+plist; --purge also wipes config+data
#
# Layout (all per-user, no root):
#   binary   ~/.local/bin/mundus-server
#   config   ~/.config/mundus                    (mode 0700)
#   data     ~/.local/share/mundus-server        (mode 0700; never the Desktop dir)
#   lock     <data>/mundus-server.lock.json
#   launchd  ~/Library/LaunchAgents/mundus-server.plist
#
# The tarball is built by desktop/scripts/build-server-tarball-macos.mjs and
# carries mundus-server, this installer and the launchd plist template.
# MUNDUS_SERVER_LAUNCHCTL_BIN overrides the launchctl binary (test seam).
set -euo pipefail

LABEL="computer.mundus.server"
BIN_NAME="mundus-server"
PLIST_NAME="mundus-server.plist"
BIN_DIR="$HOME/.local/bin"
BIN_PATH="$BIN_DIR/$BIN_NAME"
CONFIG_DIR="$HOME/.config/mundus"
DATA_DIR="$HOME/.local/share/mundus-server"
LOG_DIR="$DATA_DIR/logs"
LOCK_FILE="$DATA_DIR/mundus-server.lock.json"
LAUNCH_AGENTS_DIR="$HOME/Library/LaunchAgents"
PLIST_DST="$LAUNCH_AGENTS_DIR/$PLIST_NAME"
DESKTOP_DATA_DIR="$HOME/Library/Application Support/Mundus"
DESKTOP_LOCK_NAME="engine.lock.json"
LAUNCHCTL="${MUNDUS_SERVER_LAUNCHCTL_BIN:-launchctl}"

STAGE=""
cleanup() { if [ -n "$STAGE" ]; then rm -rf "$STAGE"; fi; }
trap cleanup EXIT

say() { echo "install-macos-server: $*"; }
die() { echo "install-macos-server: $*" >&2; exit 1; }

usage() {
  awk '/^#!/ { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"
}

loaded() { "$LAUNCHCTL" print "gui/$(id -u)/$LABEL" >/dev/null 2>&1; }

# The server must never open the Desktop engine's data dir: refuse a data dir
# that holds the Desktop lock or that is the Desktop dir itself.
check_data_dir() {
  if [ -e "$DATA_DIR/$DESKTOP_LOCK_NAME" ]; then
    die "refusing: $DATA_DIR contains a Desktop $DESKTOP_LOCK_NAME; the server and the Desktop engine must never open the same data dir"
  fi
  if [ "$DATA_DIR" = "$DESKTOP_DATA_DIR" ]; then
    die "refusing: the server data dir equals the Desktop data dir $DESKTOP_DATA_DIR"
  fi
}

install_or_update() {
  local tarball="${1:-}"
  [ -n "$tarball" ] || die "usage: install-macos-server.sh $COMMAND <server.tar.gz>"
  [ -f "$tarball" ] || die "tarball not found: $tarball"
  if [ "$COMMAND" = "update" ] && [ ! -f "$BIN_PATH" ]; then
    die "mundus-server is not installed at $BIN_PATH; run install first"
  fi
  check_data_dir
  if [ -f "$tarball.sha512" ]; then
    (cd "$(dirname "$tarball")" && shasum -a 512 -c "$(basename "$tarball").sha512" >/dev/null) \
      || die "sha512 mismatch for $tarball (sidecar $tarball.sha512)"
  fi

  mkdir -p "$BIN_DIR" "$CONFIG_DIR" "$DATA_DIR" "$LOG_DIR" "$LAUNCH_AGENTS_DIR"
  chmod 700 "$CONFIG_DIR" "$DATA_DIR" "$LOG_DIR"

  # Same-volume staging: the atomic swaps below are renames within one volume.
  STAGE=$(mktemp -d "$BIN_DIR/.mundus-server-install.XXXXXX")
  tar -xzf "$tarball" -C "$STAGE" || die "could not extract $tarball"
  local member
  for member in "$BIN_NAME" "$PLIST_NAME" "install-macos-server.sh"; do
    [ -f "$STAGE/$member" ] || die "tarball is missing required member: $member"
  done

  local was_loaded=0
  if loaded; then
    was_loaded=1
    # Unload first so KeepAlive cannot restart the old binary mid-swap.
    "$LAUNCHCTL" bootout "gui/$(id -u)/$LABEL" >/dev/null 2>&1 || true
  fi
  if [ -f "$BIN_PATH" ]; then cp -p "$BIN_PATH" "$STAGE/old-bin"; fi

  # Atomic binary swap: stage in BIN_DIR, then rename over the destination.
  install -m 0755 "$STAGE/$BIN_NAME" "$BIN_DIR/.$BIN_NAME.new.$$"
  mv -f "$BIN_DIR/.$BIN_NAME.new.$$" "$BIN_PATH"

  # Render the plist template with this user's absolute paths. sed, not
  # plutil -replace: plutil inserts on array indices instead of replacing
  # (ProgramArguments.0), which would leave the token in the argument list.
  sed_escape() { printf '%s' "$1" | sed -e 's/[\\&|]/\\&/g'; }
  sed -e "s|@MUNDUS_SERVER_BIN@|$(sed_escape "$BIN_PATH")|g" \
    -e "s|@MUNDUS_SERVER_DATA_DIR@|$(sed_escape "$DATA_DIR")|g" \
    -e "s|@MUNDUS_SERVER_LOG_DIR@|$(sed_escape "$LOG_DIR")|g" \
    "$STAGE/$PLIST_NAME" > "$STAGE/rendered.plist"
  if grep -q '@MUNDUS_SERVER_' "$STAGE/rendered.plist" \
    || ! plutil -lint "$STAGE/rendered.plist" >/dev/null; then
    if [ -f "$STAGE/old-bin" ]; then cp -p "$STAGE/old-bin" "$BIN_PATH"; fi
    die "could not render a valid launchd plist; rolled back the binary"
  fi
  install -m 0644 "$STAGE/rendered.plist" "$LAUNCH_AGENTS_DIR/.$PLIST_NAME.new.$$"
  mv -f "$LAUNCH_AGENTS_DIR/.$PLIST_NAME.new.$$" "$PLIST_DST"

  if [ "$was_loaded" = "1" ]; then
    "$LAUNCHCTL" bootstrap "gui/$(id -u)" "$PLIST_DST" >/dev/null \
      || die "service was loaded and is now unloaded; run enable to start it again"
    say "service restarted on the new binary"
  fi
  say "installed $BIN_NAME to $BIN_PATH"
  say "data dir $DATA_DIR preserved (ark.db, mundus-device-id.txt survive updates)"
  if [ "$was_loaded" = "0" ]; then
    say "next: $0 enable && $0 start — then see docs/macos-server.md for pairing"
  fi
}

enable() {
  [ -f "$PLIST_DST" ] || die "no launchd plist at $PLIST_DST; run install first"
  if loaded; then
    say "already loaded; use start to kickstart it"
    return 0
  fi
  "$LAUNCHCTL" bootstrap "gui/$(id -u)" "$PLIST_DST" || die "bootstrap failed"
  say "enabled $LABEL (launchd restarts it on failure)"
}

start() {
  loaded || die "service is not loaded; run enable first"
  "$LAUNCHCTL" kickstart -k "gui/$(id -u)/$LABEL" || die "kickstart failed"
  say "started $LABEL"
}

stop() {
  if loaded; then
    "$LAUNCHCTL" bootout "gui/$(id -u)/$LABEL" || die "bootout failed"
    say "stopped $LABEL (unloaded; stays down until enable/start)"
  else
    say "service is not loaded"
  fi
}

status() {
  if loaded; then
    "$LAUNCHCTL" print "gui/$(id -u)/$LABEL" || true
  else
    say "service is not loaded"
  fi
  if [ -f "$LOCK_FILE" ]; then
    say "lock file: $LOCK_FILE (pid $(plutil -extract pid raw "$LOCK_FILE" 2>/dev/null || echo '?'))"
  else
    say "no lock file at $LOCK_FILE (server not running)"
  fi
  say "binary: $BIN_PATH"
  say "data:   $DATA_DIR"
}

logs() {
  [ -d "$LOG_DIR" ] || die "no log dir at $LOG_DIR yet"
  local newest
  newest=$(ls -t "$LOG_DIR"/* 2>/dev/null | head -n 1 || true)
  [ -n "$newest" ] || die "no log files in $LOG_DIR yet"
  say "tailing $newest"
  tail -n 200 "$newest"
}

# --purge is limited to the exact server config/data paths: verify them
# literally before any recursive delete, and refuse symlinks.
purge_data() {
  [ -n "$HOME" ] && [ "$HOME" != "/" ] || die "refusing --purge: unsafe HOME"
  [ "$CONFIG_DIR" = "$HOME/.config/mundus" ] \
    || die "refusing --purge: unexpected config path $CONFIG_DIR"
  [ "$DATA_DIR" = "$HOME/.local/share/mundus-server" ] \
    || die "refusing --purge: unexpected data path $DATA_DIR"
  local dir
  for dir in "$CONFIG_DIR" "$DATA_DIR"; do
    if [ -L "$dir" ]; then die "refusing --purge: $dir is a symlink"; fi
  done
  rm -rf "$CONFIG_DIR" "$DATA_DIR"
  say "purged $CONFIG_DIR and $DATA_DIR"
}

uninstall() {
  local purge=0 arg
  for arg in "$@"; do
    case "$arg" in
      --purge) purge=1 ;;
      *) die "unknown argument: $arg" ;;
    esac
  done
  if loaded; then
    "$LAUNCHCTL" bootout "gui/$(id -u)/$LABEL" >/dev/null 2>&1 || true
  fi
  rm -f "$PLIST_DST" "$BIN_PATH"
  say "removed $BIN_PATH and $PLIST_DST"
  if [ "$purge" = "1" ]; then
    purge_data
  else
    say "data preserved at $DATA_DIR (config at $CONFIG_DIR); use uninstall --purge to wipe them"
  fi
}

COMMAND="${1:-}"
if [ $# -ge 1 ]; then shift; fi

case "$COMMAND" in
  ""|-h|--help|help)
    usage
    exit 0
    ;;
esac

[ -n "${HOME:-}" ] || die "HOME is not set"
[ "$(uname -s)" = "Darwin" ] || die "this installer runs on macOS only"
[ "$(id -u)" -ne 0 ] || die "refusing to run as root; the server installs per-user, without sudo"

case "$COMMAND" in
  install|update) install_or_update "${1:-}" ;;
  enable) enable ;;
  start) start ;;
  stop) stop ;;
  status) status ;;
  logs) logs ;;
  uninstall) uninstall "$@" ;;
  *) die "unknown command: $COMMAND (run $0 --help)" ;;
esac
