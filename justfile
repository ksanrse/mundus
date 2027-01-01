# Mundus: every command a human or CI runs. `just --list` shows the ones meant
# for people. Nothing here installs anything: the `.mjs` scripts run on `node`
# and the formatter is Bun's own `bun fmt`, so the repository has no package
# manager and no dependency tree to install.

# Every check CI runs, fail-closed.
check:
    node scripts/check-plan.mjs --full --run

# Only what this branch changed — the same list a push gates.
check-affected:
    node scripts/check-plan.mjs --mode worktree --run

# The cheap half of the gate: layout, pins, brand, size, formatting. No compile.
check-fast:
    node scripts/check-layout.mjs
    node scripts/check-core-pin.mjs
    node scripts/check-toolchain.mjs
    node scripts/check-brand.mjs
    node scripts/check-live-data.mjs
    node scripts/check-test-flakiness.mjs
    node scripts/check-test-skips.mjs
    node scripts/check-source-size.mjs
    node scripts/check-ui-import-aliases.mjs
    node scripts/check-skills.mjs
    node scripts/check-doc-unicode.mjs
    node scripts/check-format.mjs
    cargo fmt --all -- --check

# Rewrite the formatting of the files this branch changed, Rust included.
fmt:
    node scripts/check-format.mjs --fix
    cargo fmt --all
    cargo fmt --manifest-path manager/Cargo.toml --all

# Every test: the Node suite, then the Rust workspace.
test: test-static test-rust

# The Rust workspace through nextest.
test-rust:
    node runtime/scripts/test-lib.mjs --workspace

# Every Node test that needs no compiler.
test-static: test-own-runner test-source-size test-formatting test-package-manager test-check-plan test-release-bom test-desktop-contracts test-native-build test-db-writers test-live-data test-flakiness test-kernel-storage test-toolchain test-hevy

[private]
test-own-runner:
    node --test scripts/own-runner/own-runner.test.mjs

[private]
test-hevy:
    node --test scripts/hevy-import.test.mjs connectors/hevy/workout.test.mjs

# Import workouts into a running Engine. Start with just hevy-import --help.
[positional-arguments]
hevy-import *args:
    node scripts/hevy-import.mjs "$@"

# The Manager is its own Cargo workspace with its own gate.
check-manager:
    cargo fmt --manifest-path manager/Cargo.toml --all -- --check
    cargo clippy --manifest-path manager/Cargo.toml --all-targets -- -D warnings
    cargo test --manifest-path manager/Cargo.toml

# Engine and Manager against one data dir; stops an installed Engine first.
dev:
    node scripts/dev.mjs

# A throwaway Manager on a demo database, apart from this machine's profile.
[positional-arguments]
demo *args:
    node scripts/demo.mjs "$@"

# Install the git hooks (`hk`). Run once per clone.
hooks:
    hk install

# Release Windows installer: preflight, backend, components, icons, NSIS.
[windows]
build:
    node desktop/scripts/build-backend.mjs
    node desktop/scripts/release-preflight.mjs --platform win
    node desktop/scripts/build-macos-native.mjs
    node desktop/scripts/build-package-components.mjs
    node desktop/scripts/build-desktop.mjs --platform win --skip-preflight

# The same installer from the working tree, skipping the clean-main preflight.
[windows]
build-local:
    node desktop/scripts/build-backend.mjs
    node desktop/scripts/build-package-components.mjs --local
    node desktop/scripts/build-desktop.mjs --platform win --local

# The same tree packaged into a directory instead of an installer.
[windows]
package-dir:
    node desktop/scripts/build-backend.mjs
    node desktop/scripts/release-preflight.mjs --platform win
    node desktop/scripts/build-package-components.mjs
    node desktop/scripts/build-desktop.mjs --platform win --skip-preflight --package-dir

# macOS app bundle.
[macos]
build-mac:
    node desktop/scripts/build-macos-native.mjs
    node desktop/scripts/build-desktop.mjs --platform mac --skip-preflight

# Headless Linux server tarball: mundus-server binary + install-linux.sh + unit.
[linux]
build-server:
    node desktop/scripts/build-server-tarball.mjs

# Headless Windows server zip: mundus-server binary + install-windows-server.ps1.
[windows]
build-server-windows:
    node desktop/scripts/build-server-zip-windows.mjs

# Engine binary and its sidecar files for the installer.
build-backend:
    node desktop/scripts/build-backend.mjs

# Manager and the committed icons under build/components.
build-package-components:
    node desktop/scripts/build-package-components.mjs

# GPUI native helpers for the macOS app.
build-native:
    node desktop/scripts/build-native-components.mjs

# Assert the published release feed points at the Windows channel.
verify-channel:
    node desktop/scripts/verify-release-channel.mjs

# The same assertion for the macOS asset of a release.
verify-channel-mac:
    node desktop/scripts/verify-release-channel.mjs --platform mac

# The same assertion for the Linux server tarball of a release.
verify-channel-linux:
    node desktop/scripts/verify-release-channel.mjs --platform linux

# Source and doc scans: file size, doc paths, brand, test skips.
[private]
test-source-size:
    node --test scripts/check-source-size.test.mjs scripts/check-doc-paths.test.mjs scripts/check-ui-import-aliases.test.mjs

[private]
test-formatting:
    node --test scripts/check-format.test.mjs

[private]
test-package-manager:
    node --test scripts/package-manager-migration.test.mjs scripts/spawn-shell-contract.test.mjs

[private]
test-check-plan:
    node --test scripts/check-plan.test.mjs scripts/check-plan-commands.test.mjs scripts/check-plan-cache.test.mjs scripts/check-plan-commit.test.mjs scripts/check-plan-push.test.mjs scripts/check-plan-rust.test.mjs scripts/check-test-skips.test.mjs scripts/argv.test.mjs

[private]
test-release-bom:
    node --test desktop/scripts/release-bom.test.mjs desktop/scripts/release-build-contract.test.mjs desktop/scripts/release-pipeline.test.mjs desktop/scripts/release-preflight.test.mjs desktop/scripts/release-channel-local.test.mjs desktop/scripts/release-manifest.test.mjs desktop/scripts/nightly-plan.test.mjs desktop/scripts/release-plan.test.mjs desktop/scripts/release-version.test.mjs desktop/scripts/build-macos-native.test.mjs desktop/scripts/macos-dock-policy.test.mjs desktop/scripts/publish-release.test.mjs desktop/scripts/package-macos-dmg.test.mjs desktop/scripts/macos-codesign.test.mjs desktop/scripts/verify-manifest-retry.test.mjs desktop/scripts/verify-release-channel.test.mjs desktop/scripts/defender-gate.test.mjs scripts/check-pr-title.test.mjs

[private]
test-desktop-contracts:
    node scripts/check-brand.mjs
    node --test desktop/build/installer-shortcut.test.mjs desktop/build/installer-script.test.mjs desktop/build/installer-cwd-contract.test.mjs desktop/scripts/engine-distribution.test.mjs desktop/scripts/engine-bootstrap-contract.test.mjs desktop/scripts/build-package-components.test.mjs desktop/scripts/ensure-nsis.test.mjs desktop/install-linux.test.mjs desktop/install-linux.fixture.test.mjs desktop/scripts/build-server-tarball.test.mjs desktop/install-windows-server.test.mjs desktop/install-windows-server.fixture.test.mjs desktop/scripts/build-server-zip-windows.test.mjs desktop/scripts/verify-build-info.test.mjs

[private]
test-native-build:
    node --test desktop/scripts/build-native-components.test.mjs

[private]
test-db-writers:
    node --test scripts/audit-db-writers.test.mjs
    node scripts/audit-db-writers.mjs --check

[private]
test-live-data:
    node --test scripts/check-live-data.test.mjs connectors/lib/data-guard.test.mjs
    node scripts/check-live-data.mjs

[private]
test-flakiness:
    node --test scripts/check-test-flakiness.test.mjs
    node scripts/check-test-flakiness.mjs

[private]
test-kernel-storage:
    node --test scripts/check-kernel-storage-boundary.test.mjs
    node --test scripts/audit-kernel-storage-census.test.mjs

[private]
test-toolchain:
    node --test runtime/scripts/test-lib.test.mjs scripts/check-toolchain.test.mjs
