//! Bundle pre-install happy paths: fresh bring-up installs and lists,
//! repeat bring-up is a no-op, a newer bundled version updates, and an
//! older bundled version never downgrades a newer manual install.

mod support;

use mundus_connectors::{BundleOutcome, ConnectorInstaller};
use support::{build_bundle, Pkg, ENTRY};

const BODY_V1: &str = "function main(input) { return { hello: 'v1' }; }\n";
const BODY_V2: &str = "function main(input) { return { hello: 'v2' }; }\n";

fn pkg(id: &'static str, version: &'static str, body: &'static str) -> Pkg {
    Pkg {
        id,
        version,
        entry_source: body,
        permissions: &[],
    }
}

#[test]
fn fresh_data_dir_preinstalls_and_lists() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bundle = build_bundle(
        &temp.path().join("connectors-bundle"),
        &[
            pkg("alpha", "1.0.0", BODY_V1),
            pkg("beta", "0.2.0", BODY_V1),
        ],
    );
    let installer = ConnectorInstaller::new(&temp.path().join("data"));

    let report = installer.preinstall_bundled(&bundle).expect("preinstall");

    assert_eq!(report.refused_count(), 0);
    assert!(
        report
            .packages
            .iter()
            .all(|package| package.outcome == BundleOutcome::Installed),
        "fresh bring-up installs every package: {:?}",
        report.packages
    );
    let listed = installer.list_installed();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].id, "alpha");
    assert_eq!(listed[1].id, "beta");
    let loaded = installer.load("alpha").expect("load");
    assert_eq!(loaded.entry_source, BODY_V1);
    assert_eq!(loaded.manifest.entry, ENTRY);
}

#[test]
fn repeat_bringup_is_a_noop() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bundle = build_bundle(
        &temp.path().join("connectors-bundle"),
        &[pkg("alpha", "1.0.0", BODY_V1)],
    );
    let installer = ConnectorInstaller::new(&temp.path().join("data"));
    installer
        .preinstall_bundled(&bundle)
        .expect("first bring-up");

    let report = installer
        .preinstall_bundled(&bundle)
        .expect("repeat bring-up");

    assert_eq!(report.packages.len(), 1);
    assert_eq!(report.packages[0].outcome, BundleOutcome::Kept);
    assert_eq!(
        installer.installed_version("alpha").expect("installed"),
        semver::Version::new(1, 0, 0)
    );
}

#[test]
fn newer_bundled_version_updates() {
    let temp = tempfile::tempdir().expect("tempdir");
    let bundle = build_bundle(
        &temp.path().join("connectors-bundle"),
        &[pkg("alpha", "1.0.0", BODY_V1)],
    );
    let installer = ConnectorInstaller::new(&temp.path().join("data"));
    installer
        .preinstall_bundled(&bundle)
        .expect("first bring-up");

    // The next shipment carries a newer build of the same connector.
    let bundle = build_bundle(
        &temp.path().join("connectors-bundle"),
        &[pkg("alpha", "1.1.0", BODY_V2)],
    );
    let report = installer
        .preinstall_bundled(&bundle)
        .expect("update bring-up");

    assert_eq!(report.packages[0].outcome, BundleOutcome::Updated);
    assert_eq!(
        installer.installed_version("alpha").expect("installed"),
        semver::Version::new(1, 1, 0)
    );
    assert_eq!(installer.load("alpha").expect("load").entry_source, BODY_V2);
}

#[test]
fn older_bundle_never_downgrades_a_newer_manual_install() {
    let temp = tempfile::tempdir().expect("tempdir");
    let installer = ConnectorInstaller::new(&temp.path().join("data"));
    // A newer version was installed manually (the local install route)
    // before the shipment bundle with the older build arrives.
    let manual = temp.path().join("manual");
    support::build_bundle(&manual, &[pkg("alpha", "2.0.0", BODY_V2)]);
    installer
        .install_or_existing(&manual.join("dist").join("alpha"))
        .expect("manual install");

    let bundle = build_bundle(
        &temp.path().join("connectors-bundle"),
        &[pkg("alpha", "1.0.0", BODY_V1)],
    );
    let report = installer.preinstall_bundled(&bundle).expect("bring-up");

    assert_eq!(report.packages[0].outcome, BundleOutcome::Kept);
    assert_eq!(
        installer.installed_version("alpha").expect("installed"),
        semver::Version::new(2, 0, 0)
    );
}
