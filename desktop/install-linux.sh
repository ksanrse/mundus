#!/usr/bin/env bash
# Mundus Server — per-user Linux install (no root, no sudo, ever).
#
# Shipped inside the mundus-server tarball next to the `mundus-server`
# binary and the `mundus-server.service` unit. Run it from the extracted
# tarball directory:
#
#   ./install-linux.sh                       # install (or update) + next steps
#   ./install-linux.sh --uninstall           # remove binary+unit+service, KEEP data
#   ./install-linux.sh --uninstall --purge   # also delete the data and config dirs
#
# Layout (all per-user; nothing here touches the Desktop Engine profile):
#   binary  ~/.local/bin/mundus-server
#   config  ~/.config/mundus/                 (0700; pairing code files live here)
#   unit    ~/.config/systemd/user/mundus-server.service
#   data    ~/.local/share/mundus-server/     (0700; mundus-server.lock.json inside)
#
# Update = re-run this script from a newer tarball: a running service is
# stopped, the binary and unit are replaced atomically, and a service that
# was active is started again. The data dir is never touched by an update.
# Uninstall without --purge preserves the data dir and the config dir.
set -euo pipefail

UNIT_NAME="mundus-server.service"
BIN_DEST="$HOME/.local/bin/mundus-server"
CONFIG_DIR="$HOME/.config/mundus"
UNIT_DEST="$HOME/.config/systemd/user/$UNIT_NAME"
DATA_DIR="$HOME/.local/share/mundus-server"
LOCK_NAME="mundus-server.lock.json"
# The Desktop Engine's lock name. Its presence in the server data dir means
# somebody pointed a Desktop profile here — exactly one SQLite writer per
# data dir, so refuse instead of opening it.
DESKTOP_LOCK_NAME="engine.lock.json"

say() { echo "install-linux: $*"; }
die() { echo "install-linux: $*" >&2; exit 1; }

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"

MODE="install"
PURGE=0
while [ $# -gt 0 ]; do
  case "$1" in
    --uninstall) MODE="uninstall" ;;
    --purge) PURGE=1 ;;
    --help|-h)
      sed -n '2,21p' "${BASH_SOURCE[0]}"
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
  command -v systemctl >/dev/null 2>&1 || die "systemctl not found — systemd is required"
}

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

install() {
  preflight
  [ -f "$SCRIPT_DIR/mundus-server" ] \
    || die "no mundus-server binary next to this script — run it from the extracted tarball directory"
  [ -f "$SCRIPT_DIR/mundus-server.service" ] \
    || die "no mundus-server.service next to this script — run it from the extracted tarball directory"
  [ ! -e "$DATA_DIR/$DESKTOP_LOCK_NAME" ] \
    || die "$DATA_DIR holds a Desktop Engine lock ($DESKTOP_LOCK_NAME); refusing to share a data dir"

  mkdir -p "$HOME/.local/bin" "$HOME/.config/systemd/user"
  mkdir -p "$CONFIG_DIR" "$DATA_DIR"
  chmod 700 "$CONFIG_DIR" "$DATA_DIR"

  WAS_ACTIVE=0
  if have_user_manager && systemctl --user is-active --quiet "$UNIT_NAME"; then
    WAS_ACTIVE=1
    say "stopping the running service for the swap"
    systemctl --user stop "$UNIT_NAME" || true
  fi

  # Atomic swap: stage beside the destination, then rename (same volume).
  local tmp_bin="$BIN_DEST.tmp.$$"
  trap 'rm -f "$tmp_bin"' EXIT
  install -m 0755 "$SCRIPT_DIR/mundus-server" "$tmp_bin"
  mv -f -- "$tmp_bin" "$BIN_DEST"
  trap - EXIT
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

  cat <<EOF

Installed layout:
  binary  $BIN_DEST
  config  $CONFIG_DIR
  unit    $UNIT_DEST
  data    $DATA_DIR  (lock: $LOCK_NAME once running; holds the auth token — do not share)

Exact commands:
  systemctl --user enable --now $UNIT_NAME     # start now and at every login
  systemctl --user status $UNIT_NAME           # service status
  $BIN_DEST status                             # CLI status (prints no tokens)
  journalctl --user -u $UNIT_NAME -f           # logs (follow)
  systemctl --user stop $UNIT_NAME             # stop the service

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
  if have_user_manager; then
    systemctl --user disable --now "$UNIT_NAME" >/dev/null 2>&1 || true
  fi
  rm -f "$UNIT_DEST" "$BIN_DEST"
  if have_user_manager; then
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
  say "uninstalled $UNIT_NAME and $BIN_DEST"
}

if [ "$MODE" = "uninstall" ]; then
  uninstall
else
  install
fi
