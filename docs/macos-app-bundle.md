# macOS desktop app: bundled official connector packages

The regular-user DMG (`Mundus-<ver>.dmg`, built by
`desktop/scripts/package-macos-dmg.mjs` via `just build-mac`) stages the
official connector packages inside the app, so a clean Mac receives them
with no manual file copying. This note is the macOS placement contract; the
cross-shipment table lives in `docs/connectors.md`.

## Placement

```text
Mundus.app/Contents/MacOS/mundus-server        (the product CLI binary)
Mundus.app/Contents/MacOS/mundus-engine
Mundus.app/Contents/Resources/connectors-bundle/catalog.json
Mundus.app/Contents/Resources/connectors-bundle/dist/<id>/...   (payload + connector.json + integrity.json)
```

`stageMacosApp` runs the independent connector build through
`desktop/scripts/connectors-bundle.mjs` — the same helper the Linux tarball,
Windows zip and NSIS shipments use — and fails closed when the build fails.
`packageMacosDmg` re-verifies the staged tree with `verifyStagedBundle`
before the DMG is produced, and the nightly `release-mac` job re-checks it
before the artifact upload (`node desktop/scripts/connectors-bundle.mjs
--verify <bundleDir>`), so a DMG without a verifiable bundle never publishes.

## Node resolution

`resolve_bundle_dir` (`runtime/crates/mundus-node/src/connectors_bundle.rs`)
tries, in fixed priority order: the `MUNDUS_CONNECTORS_BUNDLE_DIR` env
override, then `<exe_dir>/connectors-bundle`, then
`<exe_dir>/../connectors-bundle` (the Windows NSIS `resources/` layout),
then `<exe_dir>/../Resources/connectors-bundle` — the macOS .app fallback
through which the binaries in `Contents/MacOS/` find
`Contents/Resources/connectors-bundle`. Verification against the catalog
digests and each `entrySha256` is the unchanged fail-closed bring-up
pre-install.

`runtime/crates/mundus-server/tests/macos_bundle_pickup.rs` proves the pickup
end to end on macOS CI: the staged binary, a fresh temp profile, no
`MUNDUS_*` env vars, no repo cwd — the loopback `GET /v1/connectors` lists
hevy and huawei-health installed from the bundle.

## Recorded remainder

The macOS **server** shipment (`desktop/install-macos-server.sh`, packed by
`desktop/scripts/build-server-tarball-macos.mjs`) still does not carry the
bundle; this note covers the desktop app DMG only.
