//! Icon, VERSIONINFO and the application manifest for the packaged exe.
//!
//! A windowed exe with no version metadata reads as a dropper to Defender, and
//! the manifest has to come from somewhere: gpui's backend imports
//! `TaskDialogIndirect`, which only comctl32 v6 exports, and without the
//! Common-Controls v6 dependency the loader binds v5.82 and the process dies
//! before `main`. Since MNDS-8 it comes from the dependency: gpui-pre ships
//! `gpui.manifest.xml` and embeds it (see `Manifest::None` below).

use std::{env, path::PathBuf};

fn main() {
    let manifest_dir = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("a manifest dir"));
    let icon_path = manifest_dir.join("../desktop/build/icon.ico");
    println!("cargo:rerun-if-changed={}", icon_path.display());
    // Same helper as the Engine and the Manager this replaces: the release
    // version and the brand strings live in one place, and
    // `release-build-contract.test.mjs` keeps them in step with the installer.
    pe_version_info::embed(&pe_version_info::ExeInfo {
        description: "Mundus Manager",
        exe_name: "Mundus Manager.exe",
        version: pe_version_info::product_version(&manifest_dir),
        icon: Some(icon_path),
        // No manifest of our own: the gpui-pre crate this links ships
        // `resources/windows/gpui.manifest.xml` (Common-Controls v6,
        // PerMonitorV2, SegmentHeap) and embed-resource puts it in the exe, so a
        // second RT_MANIFEST id 1 would be a duplicate resource.
        manifest: pe_version_info::Manifest::None,
    });
}
