#!/bin/bash -p
# Own macOS runner for GitHub Actions, isolated in an account of its own.
#
#   sudo bash mac.sh install owner/repo [owner/repo...]
#   sudo /usr/local/own-runner/mac.sh add owner/repo | pause | resume | status | verify | uninstall
#
# DRY_RUN=1 prints what would be done and changes nothing.
set -euo pipefail
PATH=/usr/bin:/bin:/usr/sbin:/sbin

user=ownrunner
home=/Users/$user
config=/usr/local/own-runner
daemons=/Library/LaunchDaemons
label=own-mac
version=2.339.1
sha256=7858ee3f0b31047857e4d2a5ab1858ac57dc585152033cc3c806434376826962
acl="user:$user deny list,search,readattr,readextattr,readsecurity"
dry="${DRY_RUN:-}"

die() {
  echo "error: $*" >&2
  exit 1
}
run() { if [ -n "$dry" ]; then printf '+ %s\n' "$*"; else "$@"; fi; }
write() { if [ -n "$dry" ]; then
  echo "+ write $1"
  cat >/dev/null
else cat >"$1"; fi; }
# Everything done as the runner starts from an empty environment.
as_runner() {
  run sudo -u "$user" /usr/bin/env -i HOME="$home" USER="$user" PATH="$home/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin" "$@"
}
owner="${SUDO_USER:-}"
[ -n "$dry" ] || [ "$(id -u)" = 0 ] || die "run with sudo"
[ -n "$owner" ] && [ "$owner" != root ] || die "run with sudo from your own account"
owner_home="${OWNER_HOME:-/Users/$owner}"
gh_token() { # repo, registration|remove
  [ -n "$dry" ] && echo DRY-TOKEN && return
  sudo -u "$owner" -H /opt/homebrew/bin/gh api -X POST "repos/$1/actions/runners/$2-token" --jq .token
}
slug() { echo "$1" | tr '/' '-'; }
check_repo() { [[ "$1" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "not owner/repo: $1"; }

# What the macOS jobs take from the system; everything else they download
# themselves. The daemon's PATH is the system one, without Homebrew.
need_tools() {
  local tool path="${OWN_RUNNER_TOOL_PATH:-$PATH}" missing=""
  for tool in git curl tar unzip shasum jq python3 swiftc xcrun codesign hdiutil \
    sips iconutil tiffutil security xattr ditto spctl; do
    PATH="$path" command -v "$tool" >/dev/null || missing="$missing $tool"
  done
  PATH="$path" python3 -m pip --version >/dev/null 2>&1 || missing="$missing pip(python3)"
  PATH="$path" xcrun metal -v >/dev/null 2>&1 || missing="$missing metal(Xcode)"
  [ -z "$missing" ] || die "missing on this Mac:$missing
The Metal compiler is a separate download: xcodebuild -downloadComponent MetalToolchain"
  echo "ok: system tools present"
}

create_user() {
  id "$user" >/dev/null 2>&1 && return
  local n=550
  while dscl . -list /Users UniqueID | awk '{print $2}' | grep -qx "$n" ||
    dscl . -list /Groups PrimaryGroupID | awk '{print $2}' | grep -qx "$n"; do n=$((n + 1)); done
  # Its own group: a member of `staff` could enter your home folder.
  run dscl . -create "/Groups/$user" PrimaryGroupID "$n"
  run dscl . -create "/Users/$user" UniqueID "$n"
  run dscl . -create "/Users/$user" PrimaryGroupID "$n"
  run dscl . -create "/Users/$user" NFSHomeDirectory "$home"
  run dscl . -create "/Users/$user" UserShell /bin/bash
  run dscl . -create "/Users/$user" Password '*'
  run dscl . -create "/Users/$user" IsHidden 1
}

# Fails when the runner account can reach anything of yours.
verify() {
  local path bad=0
  dseditgroup -o checkmember -m "$user" admin >/dev/null 2>&1 && die "$user is an administrator"
  for path in "" /.ssh /.config/gh /Documents "/Library/Application Support/Mundus"; do
    if [ -n "$dry" ]; then
      echo "+ check $user cannot open $owner_home$path"
    elif as_runner /bin/ls "$owner_home$path/." >/dev/null 2>&1; then
      echo "FAIL: $user can open $owner_home$path" >&2
      bad=1
    else
      echo "ok: cannot open $owner_home$path"
    fi
  done
  [ -z "$dry" ] || return 0
  as_runner /usr/bin/sudo -n true >/dev/null 2>&1 && die "$user can use sudo"
  # A live Engine listens on localhost, which every account can reach; it must
  # refuse a caller that has no token.
  local pids port code
  pids=$(pgrep -u "$owner" -x mundus-engine | paste -sd, - || true)
  if [ -z "$pids" ]; then
    echo "note: no Engine is running; repeat 'verify' while Mundus is open"
  else
    for port in $(lsof -nP -a -p "$pids" -iTCP -sTCP:LISTEN -Fn | sed -n 's/^n.*:\([0-9]*\)$/\1/p'); do
      code=$(as_runner /usr/bin/curl -s -m 1 -o /dev/null -w '%{http_code}' -X POST "http://127.0.0.1:$port/v1/rpc" -d '{}' || true)
      case "$code" in
        2*)
          echo "FAIL: Engine port $port answered $code without a token" >&2
          bad=1
          ;;
        *) echo "ok: Engine port $port refuses $user ($code)" ;;
      esac
    done
  fi
  [ "$bad" = 0 ] || die "isolation check failed; no runner was started"
}

plist() { # repo
  local name dir
  name="own-runner.$(slug "$1")"
  dir="$home/runners/$(slug "$1")"
  write "$daemons/$name.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>$name</string>
  <key>UserName</key><string>$user</string>
  <key>WorkingDirectory</key><string>$dir</string>
  <key>ProgramArguments</key><array><string>$dir/run.sh</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
  <key>Nice</key><integer>10</integer>
  <key>StandardOutPath</key><string>$home/$name.log</string>
  <key>StandardErrorPath</key><string>$home/$name.log</string>
  <key>EnvironmentVariables</key><dict>
    <key>HOME</key><string>$home</string>
    <key>PATH</key><string>$home/.cargo/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
    <key>LANG</key><string>en_US.UTF-8</string>
    <key>ACTIONS_RUNNER_HOOK_JOB_STARTED</key><string>$config/job-gate.sh</string>
    <key>CARGO_BUILD_BUILD_DIR</key><string>$home/cache/build</string>
  </dict>
</dict></plist>
PLIST
}

add() { # repo
  local repo=$1 dir token archive
  check_repo "$repo"
  dir="$home/runners/$(slug "$repo")"
  if [ -f "$dir/.runner" ]; then
    echo "ok: $repo is already registered"
    start_repo "$repo"
    return
  fi
  archive="actions-runner-osx-arm64-$version.tar.gz"
  as_runner /bin/mkdir -p "$dir"
  as_runner /usr/bin/curl -fsSL -o "$dir/$archive" "https://github.com/actions/runner/releases/download/v$version/$archive"
  as_runner /bin/bash -c "cd '$dir' && echo '$sha256  $archive' | shasum -a 256 -c - && tar xzf '$archive' && rm '$archive'"
  run /bin/sh -c "grep -qxF '$repo' '$config/repos' 2>/dev/null || echo '$repo' >>'$config/repos'"
  token=$(gh_token "$repo" registration)
  as_runner /bin/bash -c "cd '$dir' && ./config.sh --unattended --replace --url 'https://github.com/$repo' --token '$token' --name mac-$(hostname -s) --labels $label"
  start_repo "$repo"
}

start_repo() { # repo
  local name
  name="own-runner.$(slug "$1")"
  plist "$1"
  run launchctl enable "system/$name"
  [ -z "$dry" ] && launchctl print "system/$name" >/dev/null 2>&1 && return
  run launchctl bootstrap system "$daemons/$name.plist"
}

each_plist() {
  local f
  for f in "$daemons"/own-runner.*.plist; do [ -e "$f" ] && "$1" "$f"; done
  return 0
}
stop_one() {
  run launchctl bootout system "$1" || true
  run launchctl disable "system/$(basename "$1" .plist)"
}
start_one() {
  run launchctl enable "system/$(basename "$1" .plist)"
  run launchctl bootstrap system "$1"
}
status_one() {
  local name
  name=$(basename "$1" .plist)
  if launchctl print "system/$name" >/dev/null 2>&1; then echo "$name: on"; else echo "$name: paused"; fi
}

install() {
  [ $# -gt 0 ] || die "name at least one owner/repo"
  local repo
  for repo; do check_repo "$repo"; done
  need_tools
  if [ -z "$dry" ]; then
    [ "$(uname -m)" = arm64 ] || die "Apple silicon only"
    [ "$(df -g /Users | awk 'NR==2 {print $4}')" -ge 40 ] || die "less than 40 GB free"
    sudo -u "$owner" -H /opt/homebrew/bin/gh auth status >/dev/null 2>&1 || die "gh is not logged in for $owner"
  fi
  create_user
  run dscacheutil -flushcache
  run mkdir -p "$home" "$config"
  run chown -R "$user:$user" "$home"
  run chmod 700 "$home"
  ls -lde "$owner_home" 2>/dev/null | grep -q "user:$user deny" || run chmod +a "$acl" "$owner_home"
  run cp "$(dirname "$0")/mac.sh" "$(dirname "$0")/job-gate.sh" "$config/"
  run chown -R root:wheel "$config"
  run chmod 755 "$config" "$config/mac.sh" "$config/job-gate.sh"
  verify
  cd /
  as_runner /usr/bin/xcrun metal -v ||
    die "$user cannot run the Metal compiler; no runner was started"
  as_runner /bin/bash -c "curl -fsSL https://static.rust-lang.org/rustup/dist/aarch64-apple-darwin/rustup-init -o /tmp/rustup-init.$$ && chmod +x /tmp/rustup-init.$$ && /tmp/rustup-init.$$ -y --no-modify-path --profile minimal --default-toolchain stable && rm /tmp/rustup-init.$$"
  for repo; do add "$repo"; done
  echo "installed; jobs stay on GitHub until the repository variable OWN_MAC is on"
  [ -n "$dry" ] || each_plist status_one
}

uninstall() {
  local repo dir
  each_plist stop_one
  cd /
  if [ -f "$config/repos" ]; then
    while read -r repo <&3; do
      dir="$home/runners/$(slug "$repo")"
      as_runner /bin/bash -c "cd '$dir' && ./config.sh remove --token '$(gh_token "$repo" remove)'" ||
        echo "note: remove the runner of $repo in its GitHub settings"
    done 3<"$config/repos"
  fi
  run pkill -u "$user" || true
  run rm -f "$daemons"/own-runner.*.plist
  run chmod -a "$acl" "$owner_home" || true
  run dscl . -delete "/Users/$user" || true
  run dscl . -delete "/Groups/$user" || true
  run rm -rf /Users/ownrunner /usr/local/own-runner
}

cmd="${1:-}"
[ $# -gt 0 ] && shift
case "$cmd" in
  install) install "$@" ;;
  add)
    cd /
    add "${1:?owner/repo}"
    ;;
  pause) each_plist stop_one ;;
  resume) each_plist start_one ;;
  status) each_plist status_one ;;
  verify) verify ;;
  uninstall) uninstall ;;
  *) die "usage: mac.sh install|add|pause|resume|status|verify|uninstall" ;;
esac
