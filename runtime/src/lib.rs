#![cfg_attr(test, allow(clippy::unwrap_used))]
// Windows is the primary target and its build sees every item; code that only
// Windows callers reach is dead elsewhere, so the lint is silenced off-Windows
// and in test builds, which carry platform-gated fixtures.
#![cfg_attr(any(test, not(windows)), allow(dead_code))]

// Mundus backend — headless Mundus Core host runtime.
//
// Этот крейт extracted из Electron-шелла в Phase 0 pivot. Содержит
// весь backend layer без UI: WS server, in-process Mundus Core host, singleton,
// lock-file discovery, протокол handshake, auth, LAN sync wiring.
//
// Используется двумя binaries:
//   * `mundus-engine` (этот крейт) — headless engine binary.
//   * `mundus` — legacy desktop binary с tray + launcher.
//
// Оба binary запускают идентичный setup; UI binary добавляет tray + launcher
// поверх; headless binary только ждёт Ctrl+C / parent kill.

// foundation modules (brand, data_dir, file hashing, process tree,
// lock file, handle-relative FS, package manifest, observability, …) live in
// the `engine-base` crate; re-exported wholesale so `crate::<module>` paths
// keep working unchanged.
pub use engine_base::*;

// Package runtime removed: the Engine no longer hosts legacy packages,
// worker processes, grants or the package store. The in-process Mundus Core host and
// the native-app registry stay in the Engine.
pub mod mundus_core_host;
pub mod native_apps;

pub mod appearance;
pub mod backend_tray;
pub mod build_gate;
pub mod command_bus;
pub mod crash_reporter;
pub mod db_backup;
pub mod desktop_authority;
pub mod desktop_node;
pub(crate) mod device_name;
pub mod diagnostics;
// file_index + app_index + privileged live in the
// `engine-indexes` crate (one crate keeps the file_index<->privileged NTFS
// cycle internal); re-exported so `crate::<module>` paths keep working.
pub use engine_indexes::{app_index, file_index, privileged};
pub mod connectors_auth;
pub mod engine_api;
pub mod engine_control;
pub mod engine_settings;
pub mod engine_supervisor;
pub mod engine_versions;
pub mod hosts;
pub mod install_cleanup;
pub mod installer;
pub mod legacy_sweep;
#[cfg(target_os = "macos")]
pub mod macos_cli_shim;
pub mod macos_dock;
pub mod manager_api;
pub mod obsidian_import;
pub mod protocol_usage;
pub mod report;
pub mod storage_maintenance;
#[cfg(test)]
mod test_links;
pub mod updater;
pub mod usage_tracker;
pub mod user_data;
pub mod ws_server;
