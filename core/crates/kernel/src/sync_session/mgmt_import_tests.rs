//! Parameter-matrix tests for the streaming-import ops
//! (`connectors.import.*`, contract v3): the allowlist, the per-op
//! accepted/required params and the data-only validators, enforced on both
//! sides of the channel.

use super::*;

fn begin_params() -> MgmtParamsWire {
    MgmtParamsWire {
        connector_id: Some("importer".to_string()),
        connector_version: Some("1.0.0".to_string()),
        file_name: Some("workouts.csv".to_string()),
        total_bytes: Some(1024),
        ..MgmtParamsWire::default()
    }
}

fn chunk_params() -> MgmtParamsWire {
    MgmtParamsWire {
        import_id: Some("imp-1".to_string()),
        seq: Some(0),
        text: Some("activity,durationSec\nrun,1500\n".to_string()),
        ..MgmtParamsWire::default()
    }
}

#[test]
fn import_ops_are_in_the_management_allowlist() {
    for op in [
        "connectors.import.begin",
        "connectors.import.chunk",
        "connectors.import.finish",
        "connectors.import.cancel",
        "connectors.import.status",
    ] {
        assert!(mgmt_operation_allowed(op), "{op} must be allowlisted");
    }
}

#[test]
fn parameter_matrix_enforces_the_import_begin_contract() {
    // The id+version+fileName+totalBytes quartet is required.
    assert!(validate_mgmt_params("connectors.import.begin", &MgmtParamsWire::default()).is_err());
    for missing in [
        MgmtParamsWire {
            connector_id: None,
            ..begin_params()
        },
        MgmtParamsWire {
            connector_version: None,
            ..begin_params()
        },
        MgmtParamsWire {
            file_name: None,
            ..begin_params()
        },
        MgmtParamsWire {
            total_bytes: None,
            ..begin_params()
        },
    ] {
        assert!(
            validate_mgmt_params("connectors.import.begin", &missing).is_err(),
            "incomplete begin params must be refused"
        );
    }
    assert!(validate_mgmt_params("connectors.import.begin", &begin_params()).is_ok());
    // Fields other ops carry are refused here, and the import fields are
    // refused on ops that do not accept them.
    let smuggled = MgmtParamsWire {
        seq: Some(0),
        ..begin_params()
    };
    assert!(validate_mgmt_params("connectors.import.begin", &smuggled).is_err());
    assert!(validate_mgmt_params("connectors.run", &begin_params()).is_err());
    assert!(validate_mgmt_params("status", &begin_params()).is_err());
    // The file name is a label, never a path.
    for bad_name in ["", "a/b", "a\\b", ".", ".."] {
        let params = MgmtParamsWire {
            file_name: Some(bad_name.to_string()),
            ..begin_params()
        };
        assert!(
            validate_mgmt_params("connectors.import.begin", &params).is_err(),
            "file_name {bad_name:?} must be refused"
        );
    }
    // The declared total is capped at the 512 MiB disk spool cap, with a
    // clear error naming the cap.
    let over_cap = MgmtParamsWire {
        total_bytes: Some(::domain::sync_contracts::wire::CONNECTOR_IMPORT_TOTAL_BYTES_CAP + 1),
        ..begin_params()
    };
    let error = validate_mgmt_params("connectors.import.begin", &over_cap)
        .expect_err("over-cap totalBytes refused");
    assert!(error.contains("512 MiB spool cap"), "{error}");
}

#[test]
fn parameter_matrix_enforces_the_import_chunk_contract() {
    assert!(validate_mgmt_params("connectors.import.chunk", &chunk_params()).is_ok());
    // All three fields are required.
    for missing in [
        MgmtParamsWire {
            import_id: None,
            ..chunk_params()
        },
        MgmtParamsWire {
            seq: None,
            ..chunk_params()
        },
        MgmtParamsWire {
            text: None,
            ..chunk_params()
        },
    ] {
        assert!(
            validate_mgmt_params("connectors.import.chunk", &missing).is_err(),
            "incomplete chunk params must be refused"
        );
    }
    // Over the 256 KiB window the origin refuses fail-fast, naming the
    // window — no oversized frame is ever sent.
    let over_window = MgmtParamsWire {
        text: Some("x".repeat(::domain::sync_contracts::wire::CONNECTOR_IMPORT_WINDOW_BYTES + 1)),
        ..chunk_params()
    };
    let error = validate_mgmt_params("connectors.import.chunk", &over_window)
        .expect_err("over-window text refused");
    assert!(error.contains("256 KiB window"), "{error}");
    // Exactly at the window passes.
    let at_window = MgmtParamsWire {
        text: Some("x".repeat(::domain::sync_contracts::wire::CONNECTOR_IMPORT_WINDOW_BYTES)),
        ..chunk_params()
    };
    assert!(validate_mgmt_params("connectors.import.chunk", &at_window).is_ok());
    // A malformed import id (it names the target's spool file) is refused.
    let bad_id = MgmtParamsWire {
        import_id: Some("../escape".to_string()),
        ..chunk_params()
    };
    assert!(validate_mgmt_params("connectors.import.chunk", &bad_id).is_err());
    // Chunk fields are refused on ops that do not accept them.
    assert!(validate_mgmt_params("connectors.run", &chunk_params()).is_err());
    assert!(validate_mgmt_params("connectors.import.begin", &chunk_params()).is_err());
}

#[test]
fn parameter_matrix_enforces_the_import_session_ops_contract() {
    for op in [
        "connectors.import.finish",
        "connectors.import.cancel",
        "connectors.import.status",
    ] {
        // import_id is required and the only accepted field.
        assert!(validate_mgmt_params(op, &MgmtParamsWire::default()).is_err());
        let params = MgmtParamsWire {
            import_id: Some("imp-1".to_string()),
            ..MgmtParamsWire::default()
        };
        assert!(validate_mgmt_params(op, &params).is_ok(), "{op}");
        let smuggled = MgmtParamsWire {
            seq: Some(0),
            ..params.clone()
        };
        assert!(validate_mgmt_params(op, &smuggled).is_err(), "{op}");
        let bad_id = MgmtParamsWire {
            import_id: Some("a b".to_string()),
            ..MgmtParamsWire::default()
        };
        assert!(validate_mgmt_params(op, &bad_id).is_err(), "{op}");
    }
}
