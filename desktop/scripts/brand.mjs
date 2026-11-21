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

/** Read env var `MUNDUS_<suffix>` with legacy `KOSMOS_`/`KEPLER_` fallback. */
// MIGRATION(KOS-267): remove the legacy-prefix fallbacks after 2026-11-01.
export function env(suffix, env = process.env) {
  for (const prefix of ["MUNDUS_", "KOSMOS_", "KEPLER_"]) {
    const value = env[`${prefix}${suffix}`];
    if (value !== undefined && value !== "") return value;
  }
  return undefined;
}
