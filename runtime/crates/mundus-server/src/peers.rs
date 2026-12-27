//! The `peers` subcommand: list the nodes known to the local node through
//! the loopback control API's `sync.peers` operation — the same discovery
//! path (lock file + bearer token) the `status` / `stop` / `pair`
//! subcommands use. The output carries each node's device_id and device
//! name so an operator can copy the id into `status --node <id>`; anything
//! user-controlled is redacted before printing. `peers --node <id>` (the
//! addressed peer's own list) lives in [`crate::node_ops`] and reuses
//! [`peers_summary`] for the same printed contract.
//!
//! Exit codes: 0 success (including an empty list when sync is stopped —
//! the kernel answers `[]` then), 3 the server is not running, 1 any other
//! error. `peers` never talks to a remote peer, so exit 4 does not apply.

use std::process::ExitCode;

use serde_json::{json, Value};

use crate::commands::discover;
use crate::config::Target;

pub(crate) async fn peers(target: &Target) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    let data = client.get("/v1/sync/peers").await?;
    let summary = peers_summary(&data);
    // Redact before printing: device names are user-controlled and must not
    // leak emails, home paths or tokens.
    let printed = serde_json::to_string_pretty(&summary).unwrap_or_else(|_| summary.to_string());
    println!("{}", engine_base::observability::redact_text(&printed));
    Ok(ExitCode::SUCCESS)
}

/// Project the `sync.peers` response onto the operator-facing fields. The
/// control API answers a JSON array of peer entries
/// (device_id/device_name/platform/app_version); unrecognized fields are
/// dropped so the printed contract stays stable. Shared with the remote
/// `peers --node` listing ([`crate::node_ops`]).
pub(crate) fn peers_summary(data: &Value) -> Value {
    let peers = data
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .map(|peer| {
                    json!({
                        "device_id": peer.get("device_id").cloned().unwrap_or(json!(null)),
                        "device_name": peer.get("device_name").cloned().unwrap_or(json!(null)),
                        "platform": peer.get("platform").cloned().unwrap_or(json!(null)),
                        "app_version": peer.get("app_version").cloned().unwrap_or(json!(null)),
                    })
                })
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    json!({ "peers": peers })
}

#[cfg(test)]
mod tests {
    use super::peers_summary;
    use serde_json::json;

    #[test]
    fn projects_operator_fields_and_drops_unrecognized_ones() {
        let data = json!([
            {
                "device_id": "device-b",
                "device_name": "B",
                "platform": "windows",
                "app_version": "1.0.0",
                "internal_note": "drop-me"
            },
            { "device_id": "device-c" }
        ]);
        let summary = peers_summary(&data);
        assert_eq!(summary["peers"][0]["device_id"], "device-b");
        assert_eq!(summary["peers"][0]["device_name"], "B");
        assert_eq!(summary["peers"][0]["platform"], "windows");
        assert_eq!(summary["peers"][1]["device_id"], "device-c");
        assert_eq!(summary["peers"][1]["device_name"], json!(null));
        assert!(summary["peers"][0].get("internal_note").is_none());
    }

    #[test]
    fn empty_or_unexpected_responses_yield_an_empty_list() {
        assert_eq!(peers_summary(&json!([])), json!({ "peers": [] }));
        assert_eq!(peers_summary(&json!(null)), json!({ "peers": [] }));
        assert_eq!(
            peers_summary(&json!({ "unexpected": true })),
            json!({ "peers": [] })
        );
    }
}
