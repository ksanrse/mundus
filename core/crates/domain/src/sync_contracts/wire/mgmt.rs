//! Closed wire structs for the P2P management protocol (the `mgmt_request` /
//! `mgmt_response` frames defined in `messages.rs`).
//!
//! Parameters are a closed bag: every field is optional, unknown fields are
//! rejected at deserialize time, and each allowlisted operation accepts only
//! the fields declared for it — the kernel validates that matrix on both the
//! origin (fail fast before sending) and the target (authoritative gate), so
//! a future operation cannot smuggle data past an old peer's parser.
//!
//! Results carry the typed `status` payload (built by the session itself)
//! plus a `payload` value that passes the wrapped kernel handler's output
//! through unchanged. The operation allowlist — not the payload shape — is
//! what keeps the channel closed: the origin can only request allowlisted
//! operations with closed parameters, and the target only ever answers with
//! its own handler output for those operations.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::SyncPolicyRuleWire;

/// Closed parameter bag for management operations. Which fields an operation
/// accepts is validated per operation by the kernel (see
/// `sync_session::mgmt`); fields an operation does not accept are refused
/// with `bad_request` instead of being silently ignored.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct MgmtParamsWire {
    /// `sync.policy.get`/`sync.policy.set`: reserved per-peer policy selector.
    /// The wrapped kernel operations manage the target's own local profile
    /// only, so targets refuse this field with `bad_request` for now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_device_id: Option<String>,
    /// `sync.pair.decline` / `devices.disable`: the subject device id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    /// `sync.policy.set`: the policy to write (validated like the local op).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<MgmtPolicySetWire>,
    /// `diag.summary`: usage time bindings for the wrapped `usage.summary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bindings: Option<Vec<crate::types::UsageTimeBinding>>,
    /// `diag.summary`: optional inclusive range start for `usage.summary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_start: Option<String>,
    /// `diag.summary`: optional inclusive range end for `usage.summary`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub range_end: Option<String>,
    /// `diag.conflicts`: the object whose merge conflicts are listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub object_id: Option<String>,
    /// `diag.conflicts`: optional single merge unit; absent lists every unit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<crate::task_merge::TaskMergeUnit>,
    /// `connectors.run`: the id of the connector installed on the target.
    /// No code bytes or paths ever cross the management channel — the
    /// target resolves the package from its own local install dir only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_id: Option<String>,
    /// `connectors.run`: the exact installed version the origin expects
    /// (semver). The target refuses a mismatch — running what the origin
    /// did not name is as wrong as running what it did not install.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connector_version: Option<String>,
    /// `connectors.run`: optional data input relayed verbatim to the
    /// entry's `main(input)` on the target — data text only, never code
    /// bytes or filesystem paths. Shape `{fileName, text}`; without it the
    /// run is an activation/availability check (`main` receives
    /// `undefined`). Validated by [`validate_connector_run_input`] on both
    /// sides of the channel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    /// `connectors.import.*`: the target-issued import session id
    /// (returned by `connectors.import.begin`, carried by every other
    /// import op). Validated by `validate_import_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_id: Option<String>,
    /// `connectors.import.chunk`: the window sequence number, starting at
    /// 0. Acks are idempotent per seq — a re-send of an applied seq is a
    /// no-op.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq: Option<u64>,
    /// `connectors.import.chunk`: the window's data text (UTF-8, at most
    /// `CONNECTOR_IMPORT_WINDOW_BYTES`). Data only — never code or paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// `connectors.import.begin`: the import file's name — a label for the
    /// entry, never a filesystem path. Validated by
    /// `validate_import_file_name`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file_name: Option<String>,
    /// `connectors.import.begin`: the declared total size in bytes, capped
    /// at `CONNECTOR_IMPORT_TOTAL_BYTES_CAP` (the target's disk spool cap).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
}

/// The maximum UTF-8 byte length of `connectors.run` input `text` (1 MiB).
/// Sized to stay inside the management channel's frame budget while still
/// carrying a real import file; larger input is refused with a clear error
/// on the origin (fail fast, before the frame is sent) and again on the
/// target (authoritative gate).
pub const CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES: usize = 1024 * 1024;

/// Validate the optional `connectors.run` data input. The input is DATA
/// relayed verbatim to `main(input)`, so extra fields pass through
/// untouched; the gate enforces only what the contract mandates: an object
/// with a non-empty string `fileName` and a string `text` within
/// [`CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES`] (measured in UTF-8 bytes).
pub fn validate_connector_run_input(input: &Value) -> Result<(), String> {
    let object = input
        .as_object()
        .ok_or_else(|| "connectors.run input must be an object {fileName, text}".to_string())?;
    match object.get("fileName").and_then(Value::as_str) {
        Some(name) if !name.trim().is_empty() => {}
        _ => return Err("connectors.run input.fileName must be a non-empty string".to_string()),
    }
    let Some(text) = object.get("text").and_then(Value::as_str) else {
        return Err("connectors.run input.text must be a string".to_string());
    };
    if text.len() > CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES {
        return Err(format!(
            "connectors.run input.text is {} bytes, over the 1 MiB limit ({} bytes)",
            text.len(),
            CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES
        ));
    }
    Ok(())
}

/// The policy payload of `sync.policy.set`, mirroring the local
/// `sync.policy.set` operation's inputs so the target validates them exactly
/// like a local write (rule count bound, filter parsing, expected revision).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct MgmtPolicySetWire {
    pub profile_id: String,
    pub name: String,
    pub active: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<i64>,
    #[serde(default)]
    pub rules: Vec<SyncPolicyRuleWire>,
}

/// The `status` operation payload: the target's own identity and its
/// authenticated peer set. Deliberately free of secrets — the CLI redacts
/// before printing anyway.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MgmtStatusWire {
    pub device_id: String,
    pub device_name: String,
    pub running: bool,
    pub peers: Vec<String>,
    /// Data-plane pause state (`sync.pause`/`sync.resume`). Absent on the
    /// wire while false so pre-pause peers see byte-identical status frames.
    #[serde(default, skip_serializing_if = "is_false")]
    pub paused: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Closed result bag: either an `ok` payload or an error code string.
///
/// `status` is the typed payload of the `status` operation. `payload` carries
/// the wrapped kernel handler's output for every other operation (peer list,
/// policy profile, diagnostics composites, action acknowledgements) — see the
/// module docs for why the allowlist, not this shape, is the closure.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MgmtResultWire {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<MgmtStatusWire>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub payload: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The target's own refusal detail next to the stable `error` code, so
    /// the origin (and the control route mapping it to HTTP) can say why a
    /// request was refused — an unknown connector id, a version mismatch, an
    /// integrity failure — instead of a bare `target_error`. Additive: peers
    /// built before this field ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_contracts::wire::{deserialize_message, serialize_message, LanSyncMessage};

    #[test]
    fn mgmt_params_round_trip_with_every_field() {
        let params = MgmtParamsWire {
            peer_device_id: Some("device-peer".to_string()),
            device_id: Some("device-b".to_string()),
            policy: Some(MgmtPolicySetWire {
                profile_id: "phone".to_string(),
                name: "Phone".to_string(),
                active: true,
                expected_revision: Some(2),
                rules: vec![SyncPolicyRuleWire {
                    resource_kind: "type".to_string(),
                    resource_id: "core.note".to_string(),
                    mode: crate::selective_sync::SyncMode::Full,
                    filter: serde_json::json!({"version": 1}),
                }],
            }),
            bindings: Some(vec![crate::types::UsageTimeBinding {
                binding_id: "b1".to_string(),
                binding_name: "Game".to_string(),
                match_type: "process".to_string(),
                match_value: "game.exe".to_string(),
            }]),
            range_start: Some("2026-01-01".to_string()),
            range_end: Some("2026-01-31".to_string()),
            object_id: Some("object-1".to_string()),
            unit: Some(crate::task_merge::TaskMergeUnit::Title),
            connector_id: Some("hello".to_string()),
            connector_version: Some("0.1.0".to_string()),
            input: Some(serde_json::json!({"fileName": "a.csv", "text": "x"})),
            import_id: Some("imp-1".to_string()),
            seq: Some(3),
            text: Some("chunk".to_string()),
            file_name: Some("a.csv".to_string()),
            total_bytes: Some(1024),
        };
        let raw = serde_json::to_string(&params).expect("params serialize");
        assert_eq!(
            serde_json::from_str::<MgmtParamsWire>(&raw).expect("params round trip"),
            params
        );
    }

    #[test]
    fn mgmt_params_reject_unknown_fields() {
        let raw = "{\"type\":\"mgmt_request\",\"request_id\":\"r\",\
                   \"target_device_id\":\"t\",\"origin_device_id\":\"o\",\
                   \"operation\":\"status\",\"params\":{\"smuggled\":true},\
                   \"deadline_ms\":1}";
        assert_eq!(deserialize_message(raw), None);
    }

    #[test]
    fn connector_run_input_validation_enforces_shape_and_the_text_limit() {
        // The contract shape passes, extra data fields relay verbatim.
        assert!(validate_connector_run_input(&serde_json::json!({
            "fileName": "workouts.csv",
            "text": "activity,durationSec\nrun,1500\n",
            "extra": "data passes through"
        }))
        .is_ok());
        // Exactly at the limit passes; one byte over is refused clearly.
        let at_limit = "x".repeat(CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES);
        assert!(validate_connector_run_input(&serde_json::json!({
            "fileName": "big.csv",
            "text": at_limit
        }))
        .is_ok());
        let over_limit = "x".repeat(CONNECTOR_RUN_INPUT_TEXT_LIMIT_BYTES + 1);
        let error = validate_connector_run_input(&serde_json::json!({
            "fileName": "big.csv",
            "text": over_limit
        }))
        .expect_err("over-limit text refused");
        assert!(error.contains("1 MiB limit"), "{error}");
        // Malformed shapes are refused.
        for bad in [
            serde_json::json!("not-an-object"),
            serde_json::json!({"text": "x"}),
            serde_json::json!({"fileName": "", "text": "x"}),
            serde_json::json!({"fileName": "a.csv"}),
            serde_json::json!({"fileName": "a.csv", "text": 42}),
        ] {
            assert!(
                validate_connector_run_input(&bad).is_err(),
                "{bad} must be refused"
            );
        }
    }

    #[test]
    fn mgmt_request_round_trips_through_the_wire_format() {
        let message = LanSyncMessage::MgmtRequest {
            request_id: "req-1".to_string(),
            target_device_id: "device-b".to_string(),
            origin_device_id: "device-a".to_string(),
            operation: "sync.policy.set".to_string(),
            params: MgmtParamsWire {
                policy: Some(MgmtPolicySetWire {
                    profile_id: "phone".to_string(),
                    name: "Phone".to_string(),
                    active: false,
                    expected_revision: None,
                    rules: vec![],
                }),
                ..MgmtParamsWire::default()
            },
            deadline_ms: 1_700_000_000_000,
        };
        let raw = serialize_message(&message);
        assert!(raw.contains("\"type\":\"mgmt_request\""), "{raw}");
        assert_eq!(deserialize_message(&raw), Some(message));
    }

    #[test]
    fn mgmt_response_round_trips_with_status_payload_and_error_results() {
        let ok = LanSyncMessage::MgmtResponse {
            request_id: "req-1".to_string(),
            origin_device_id: "device-a".to_string(),
            target_device_id: "device-b".to_string(),
            result: MgmtResultWire {
                ok: true,
                status: Some(MgmtStatusWire {
                    device_id: "device-b".to_string(),
                    device_name: "B".to_string(),
                    running: true,
                    peers: vec!["device-a".to_string()],
                    paused: false,
                }),
                payload: None,
                error: None,
                message: None,
            },
        };
        let raw = serialize_message(&ok);
        assert!(raw.contains("\"type\":\"mgmt_response\""), "{raw}");
        assert_eq!(deserialize_message(&raw), Some(ok));

        let payload = LanSyncMessage::MgmtResponse {
            request_id: "req-2".to_string(),
            origin_device_id: "device-a".to_string(),
            target_device_id: "device-b".to_string(),
            result: MgmtResultWire {
                ok: true,
                status: None,
                payload: Some(serde_json::json!({"accepted": true})),
                error: None,
                message: None,
            },
        };
        assert_eq!(
            deserialize_message(&serialize_message(&payload)),
            Some(payload)
        );

        let err = LanSyncMessage::MgmtResponse {
            request_id: "req-3".to_string(),
            origin_device_id: "device-a".to_string(),
            target_device_id: "device-b".to_string(),
            result: MgmtResultWire {
                ok: false,
                status: None,
                payload: None,
                error: Some("unauthorized".to_string()),
                message: None,
            },
        };
        assert_eq!(deserialize_message(&serialize_message(&err)), Some(err));
    }
}
