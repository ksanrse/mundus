//! Icon and VERSIONINFO for the packaged exe — the manifest comes from gpui-pre.
//!
//! A windowed exe with no version metadata reads as a dropper to Defender, so
//! this build script stamps one. The application manifest is *not* ours:
//! gpui-pre 0.3.16 embeds `resources/windows/gpui.rc` (RT_MANIFEST id 1 from
//! `gpui.manifest.xml`) and its build script's link argument reaches this
//! binary, so a manifest of our own is a second RT_MANIFEST id 1 and the MSVC
//! link dies with `CVT1100: duplicate resource` (MNDS-8). gpui-pre has no
//! `windows-manifest-provided-by-host` switch — that feature exists only in
//! gpui-fast — so `Manifest::None` here is the only arrangement that leaves
//! exactly one. `desktop/scripts/build-desktop.mjs` asserts what gpui-pre's
//! file has to carry (asInvoker, Common-Controls v6, PerMonitorV2, SegmentHeap)
//! so a dependency cannot drop it silently: gpui's backend imports
//! `TaskDialogIndirect`, which only comctl32 v6 exports, and without that
//! dependency the process dies before `main`.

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
        // gpui-pre's, and the only one in the exe: the link argument its build
        // script emits reaches this binary too, so embedding a manifest here
        // would be a duplicate RT_MANIFEST id 1 (see the note above).
        manifest: pe_version_info::Manifest::None,
    });
}
