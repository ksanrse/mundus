# Homebrew tap — PREPARED, NOT PUBLISHED

This directory holds the prepared Homebrew formula for the macOS Mundus
Server + CLI (`Formula/mundus-server.rb`). Nothing here is published: no tap
repository exists, and publishing needs an owner decision. Do not create a
tap, do not push this file anywhere, do not run `brew install` against it.

## What exists today

- `desktop/scripts/build-server-tarball-macos.mjs` packs the reproducible
  macOS server tarball (`mundus-server-<version>-macos-<arch>.tar.gz` +
  `.sha512` + `.bom.json`) locally. **No CI job publishes it** — unlike the
  Linux tarball, which `nightly-release.yml` publishes through
  `publish-linux-server`.
- `desktop/install-macos-server.sh` is the manual per-user install path
  (contract: `docs/macos-server.md`).
- The formula installs the same `mundus-server` binary the tarball carries;
  that binary is both the headless server and the product CLI
  (`status`, `stop`, `pair --code-file`), so one formula covers Server+CLI.

## Exact publish steps (owner decision pending)

1. **Decide the publish channel for the macOS server tarball.** Add a
   `release-mac-server` job to `.github/workflows/nightly-release.yml`
   (modeled on `release-linux-server` + `publish-linux-server`) that runs
   `node desktop/scripts/build-server-tarball-macos.mjs` on the macOS runner
   and uploads `mundus-server-<version>-macos-arm64.tar.gz` (+ `.sha512`) as
   release assets. Without this, the formula `url` points at a nonexistent
   asset.
2. **Create the tap repository** `makekosmos/homebrew-mundus` (public,
   conventional Homebrew tap layout: `Formula/mundus-server.rb` at the root
   or under `Formula/`).
3. **Fill the placeholders** in `Formula/mundus-server.rb`:
   - `version` — from `desktop/release-versions.json` (mac channel), matching
     the release tag `v<version>`;
   - `sha256` — `shasum -a 256 mundus-server-<version>-macos-arm64.tar.gz`
     of the published asset.
4. **Validate on a Mac before announcing**:
   - `brew audit --strict --online mundus-server` in the tap checkout;
   - `brew install ./Formula/mundus-server.rb` (or from the tapped repo),
     `brew services start mundus-server`, `mundus-server status`;
   - walk the pairing flow from `docs/macos-server.md` once against the real
     binary (the fixture tests never execute a real server).
5. **Announce install instructions**: `brew tap makekosmos/mundus && brew
   install mundus-server`, then `brew services start mundus-server`.

## Open choices for the owner

- **Tap name**: `makekosmos/mundus` assumed above; the org rename history
  (KOS-266) makes the final name an owner call.
- **Bottles**: the formula currently installs from the source tarball
  (no `bottle` block). Adding portable-ruby bottles is a separate decision.
- **Signing/notarization**: the macOS DMG is unsigned today (KOS-349 TODO);
  the server tarball inherits that status. Gatekeeper/quarantine guidance for
  brew users should be decided together with the DMG signing work.
- **x86_64 Macs**: `build-server-tarball-macos.mjs` can pack `macos-x86_64`
  on Intel hosts, but CI macos-latest runners are arm64; publishing an Intel
  asset needs an Intel runner or a cross build — same owner decision as the
  Linux aarch64 assessment in `docs/linux-server.md`.
