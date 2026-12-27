# Mundus Server (headless) + the mundus CLI — macOS Homebrew formula.
#
# STATUS: PREPARED, NOT PUBLISHED. This file lives in the cortex repo until
# the owner creates the tap repository and the macOS server tarball publish
# channel (see desktop/homebrew/README.md for the exact steps). Do NOT copy
# this file into a tap and do NOT `brew install` from it as-is: `version`,
# `url` and `sha256` below are placeholders that must be filled at publish
# time, and the release asset they point at does not exist yet (no CI job
# publishes the macOS server tarball today).
#
# What this formula delivers: the `mundus-server` binary, which is BOTH the
# headless sync server and the product CLI (`mundus-server status|stop|
# pair --code-file`). One binary, one formula — there is no separate CLI
# formula. The server runs as a launchd user agent through `brew services`
# (homebrew-services generates the plist from the `service` block below;
# desktop/install-macos-server.sh remains the non-brew install path).
#
# Source of the payload: desktop/scripts/build-server-tarball-macos.mjs packs
#   mundus-server-<version>-macos-arm64.tar.gz
# with flat entries: mundus-server (0755), install-macos-server.sh (0755),
# mundus-server.plist (0644). The formula installs only the binary; the
# installer script and the plist template belong to the manual path.
class MundusServer < Formula
  desc "Mundus headless sync server and CLI (mundus-server)"
  homepage "https://github.com/makekosmos/cortex"
  # TODO(publish): set from desktop/release-versions.json (mac channel) at
  # publish time; keep in sync with the release tag v<version>.
  version "0.0.0"

  # TODO(publish): the asset URL assumes the owner adds a publish job for the
  # macOS server tarball to .github/workflows/nightly-release.yml (today no
  # job uploads it — see desktop/homebrew/README.md). Apple Silicon only:
  # build-server-tarball-macos.mjs names the arch arm64 on arm64 hosts.
  url "https://github.com/makekosmos/cortex/releases/download/v#{version}/mundus-server-#{version}-macos-arm64.tar.gz"
  # TODO(publish): fill with `shasum -a 256` of the published tarball.
  sha256 "TODO_FILL_AT_PUBLISH_TIME"

  # Matches LSMinimumSystemVersion of the desktop bundle (Info.plist).
  depends_on :macos => ">= 13"

  def install
    # Flat tarball: the binary sits at the extraction root.
    bin.install "mundus-server"
  end

  # Mirrors desktop/server/mundus-server.plist semantics:
  # - run the binary directly (no shell wrapper, no second manual process);
  # - restart on failure only: a clean exit (`mundus-server stop`) stays
  #   down, a crash is restarted by launchd;
  # - the data dir is NOT pinned here: the binary's default resolution
  #   (~/.local/share/mundus-server) is the documented contract, and the
  #   installer refuses a data dir that holds a Desktop engine.lock.json.
  #   Logs: the binary writes daily JSON to <data>/logs itself.
  service do
    run [opt_bin/"mundus-server"]
    keep_alive successful_exit: false
  end

  # Pairing (first connection) is a control client of the RUNNING service:
  #   mundus-server pair --code-file ~/.config/mundus/pairing-code.txt
  # See docs/macos-server.md in the cortex repository for the full flow.
  def caveats
    <<~EOS
      Mundus Server installed as the `mundus-server` CLI.

      Start the server:      brew services start mundus-server
      Status (no tokens):    mundus-server status
      Stop gracefully:       mundus-server stop
      Logs:                  ~/.local/share/mundus-server/logs/

      First-connection pairing: see docs/macos-server.md (Manager shows the
      code; consume it with `mundus-server pair --code-file PATH`).
    EOS
  end
end
