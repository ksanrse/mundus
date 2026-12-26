use std::env;
use std::path::PathBuf;

// Ship the exe with VERSIONINFO + an application manifest — Defender's ML
// treats a bare exe with empty CompanyName/FileDescription as dropper-shaped
// (KOS-306), and the Windows server zip / desktop installer gates assert these
// fields on the real binary. `pe-version-info` holds the single resource
// script shared with the Engine's and the Manager's build.rs.
// Build script: a failure must abort the build — panic/expect is the
// mechanism, an Err return would be silently ignored.
#[allow(clippy::panic, clippy::unwrap_used)]
fn main() {
    let manifest_dir =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    // `product_version` reads the product version pin from the desktop
    // directory one level above <package_dir> (KOS-233 one product, one
    // version: the server carries the product version, whose pin of record
    // is the win channel — never the crate's own 0.1.0; the pin file itself
    // stays owned by release-version.mjs and read only by pe-version-info).
    // This crate sits one level deeper than the Engine/Manager crates, so
    // the package dir passed here is `runtime/` itself.
    let package_dir = manifest_dir.join("../..");
    pe_version_info::embed(&pe_version_info::ExeInfo {
        description: "Mundus Server",
        exe_name: "mundus-server.exe",
        version: pe_version_info::product_version(&package_dir),
        // A headless CLI shows no icon; the KOS-306 gates assert the
        // VERSIONINFO fields and the manifest, not an icon.
        icon: None,
        // No dependency of this crate ships an RT_MANIFEST, so the helper
        // owns it — the same asInvoker manifest the Engine embeds.
        manifest: pe_version_info::Manifest::Background,
    });
}
