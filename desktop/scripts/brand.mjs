// Single source of truth for the Mundus product identity in desktop build
// scripts. Mirrors runtime/crates/engine-base/src/brand.rs — keep the two in sync.
//
// Persisted/legacy identifiers that must keep working are listed in
// docs/brand-legacy-identifiers.md.

export const PRODUCT_NAME = "Mundus";
export const PUBLISHER = "Kazui";

/** Installer file name: `Mundus-Setup-<ver>.exe`. */
export const installerName = (version) => `${PRODUCT_NAME}-Setup-${version}.exe`;

/** macOS disk image: `Mundus-<ver>.dmg` (KOS-349). */
export const dmgName = (version) => `${PRODUCT_NAME}-${version}.dmg`;

/** Packaged Manager binary name inside the macOS .app (no .exe). */
export const MANAGER_MAC_BIN = "Mundus";

/** Engine binary stem on Unix hosts. */
export const ENGINE_BINARY_UNIX = "mundus-engine";

/**
 * Server/CLI binary stem on Unix hosts. The mundus-server binary is the
 * product CLI (`status`, `stop`, `pair --code-file`); it ships inside the
 * macOS .app next to the Engine (package-macos-dmg.mjs) and as the headless
 * server delivery on every platform.
 */
export const SERVER_BINARY_UNIX = "mundus-server";

/**
 * Server/CLI executable name on Windows. Ships inside the desktop installer
 * payload at `resources/cli/mundus-server.exe` (staged by build-desktop.mjs,
 * built by build-backend.mjs) and as the headless zip delivery
 * (build-server-zip-windows.mjs).
 */
export const SERVER_BINARY_WIN = "mundus-server.exe";

/** Per-user install dir: `%LOCALAPPDATA%\Programs\Mundus`. */
export const PROGRAMS_DIR_NAME = PRODUCT_NAME;
/** Roaming data root: `%APPDATA%\Mundus`. */
export const CONFIG_DIR_NAME = PRODUCT_NAME;
/** Local data root: `%LOCALAPPDATA%\Mundus` (Engine under `...\Mundus\Engine`). */
export const LOCAL_DIR_NAME = PRODUCT_NAME;

export const ENGINE_BINARY = "mundus-engine.exe";
export const ENGINE_MANIFEST_PRODUCT = "mundus-engine";
/** Packaged Manager executable name (GPUI binary is renamed on stage). */
export const MANAGER_EXE = "Mundus.exe";
export const AUTOSTART_RUN_VALUE = "Mundus Engine";
export const UNINSTALL_KEY_NAME = "Mundus";

/**
 * Read env var `MUNDUS_<suffix>`. The pre-rename prefixes are deliberately not
 * read: see `runtime/crates/engine-base/src/brand.rs`.
 */
export function env(suffix, env = process.env) {
  const value = env[`MUNDUS_${suffix}`];
  return value === undefined || value === "" ? undefined : value;
}
