//! The remote node-management subcommands (mgmt-ops contract v2): `sync
//! start|stop --node`, `policy get|set --node`, `peers --node`,
//! `revoke <device-id> --node`, `device disable <device-id> --node` and
//! `diag --node` — each relayed through the local node's loopback control
//! API to the addressed paired peer, exactly like the `status --node` relay.
//!
//! The routes these call live in `mundus-node`'s `node_ops` module; this
//! module is only the CLI surface — argument parsing for the multi-word
//! subcommands and the client execution. Exit codes: 0 success, 3 the server
//! is not running, 4 the remote peer refused or failed the request, 1 any
//! other error. Everything printed is redacted; no secret ever appears in
//! argv, env or output.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use serde_json::{json, Value};

use mundus_node::dirs;

use crate::client::ControlClient;
use crate::commands::discover;
use crate::config::{Command, Target};

/// Parse the multi-word node-management subcommands. Returns `None` when the
/// positionals do not start with a node-management word, so the caller falls
/// back to the single-word subcommands (`status`, `stop`, `peers`, `pair`).
pub(crate) fn parse(
    positionals: &[String],
    values: &mut HashMap<&str, String>,
    flags: &HashMap<&str, bool>,
    data_dir_flag: Option<&str>,
) -> Result<Option<Command>, String> {
    let Some((first, rest)) = positionals.split_first() else {
        return Ok(None);
    };
    if !matches!(
        first.as_str(),
        "sync" | "policy" | "device" | "revoke" | "diag"
    ) {
        return Ok(None);
    }
    let target = || -> Result<Target, String> {
        Ok(Target {
            data_dir: dirs::resolve_data_dir(data_dir_flag)?,
        })
    };
    let command = match (first.as_str(), rest) {
        ("sync", [sub]) => {
            let node = take_node(values)?;
            no_extra(values, flags)?;
            let target = target()?;
            match sub.as_str() {
                "start" => Command::SyncStart(target, node),
                "stop" => Command::SyncStop(target, node),
                "pause" => Command::SyncPause(target, node),
                "resume" => Command::SyncResume(target, node),
                _ => {
                    return Err(
                        "usage: mundus-server sync start|stop|pause|resume --node DEVICE-ID"
                            .to_string(),
                    )
                }
            }
        }
        ("policy", [sub]) if sub == "get" => {
            let node = take_node(values)?;
            no_extra(values, flags)?;
            Command::PolicyGet(target()?, node)
        }
        ("policy", [sub]) if sub == "set" => {
            let node = take_node(values)?;
            let file = values
                .remove("--policy-file")
                .ok_or_else(|| "policy set requires --policy-file PATH".to_string())?;
            no_extra(values, flags)?;
            Command::PolicySet(target()?, node, PathBuf::from(file))
        }
        ("revoke", [device]) => {
            let node = take_node(values)?;
            no_extra(values, flags)?;
            Command::Revoke(target()?, node, device.clone())
        }
        ("device", [sub, device]) if sub == "disable" => {
            let node = take_node(values)?;
            no_extra(values, flags)?;
            Command::DeviceDisable(target()?, node, device.clone())
        }
        ("diag", []) => {
            let node = take_node(values)?;
            let object_id = values
                .remove("--object-id")
                .ok_or_else(|| "diag requires --object-id OBJECT-ID".to_string())?;
            let unit = values.remove("--unit");
            no_extra(values, flags)?;
            Command::Diag(target()?, node, object_id, unit)
        }
        // Any other shape of a recognized management word is a usage error.
        _ => {
            let usage = match first.as_str() {
                "sync" => "sync start|stop|pause|resume --node DEVICE-ID",
                "policy" => {
                    "policy get --node DEVICE-ID | policy set --node DEVICE-ID --policy-file PATH"
                }
                "revoke" => "revoke DEVICE-ID --node DEVICE-ID",
                "device" => "device disable DEVICE-ID --node DEVICE-ID",
                _ => "diag --node DEVICE-ID --object-id OBJECT-ID [--unit UNIT]",
            };
            return Err(format!("usage: mundus-server {usage}"));
        }
    };
    Ok(Some(command))
}

/// The `--node` target every management command addresses.
fn take_node(values: &mut HashMap<&str, String>) -> Result<String, String> {
    values
        .remove("--node")
        .ok_or_else(|| "--node DEVICE-ID is required".to_string())
}

/// Client subcommands accept no run-path flags and no leftover values.
fn no_extra(values: &HashMap<&str, String>, flags: &HashMap<&str, bool>) -> Result<(), String> {
    if !flags.is_empty() {
        return Err(format!(
            "unexpected flags: {:?}",
            flags.keys().collect::<Vec<_>>()
        ));
    }
    if !values.is_empty() {
        return Err(format!(
            "unconsumed arguments: {:?}",
            values.keys().collect::<Vec<_>>()
        ));
    }
    Ok(())
}

/// Execute one of the node-management commands parsed above.
pub(crate) async fn execute(command: Command) -> Result<ExitCode, String> {
    match command {
        Command::SyncStart(target, node) => {
            sync_control(&target, &node, "/v1/node/sync/start").await
        }
        Command::SyncStop(target, node) => sync_control(&target, &node, "/v1/node/sync/stop").await,
        Command::SyncPause(target, node) => {
            sync_control(&target, &node, "/v1/node/sync/pause").await
        }
        Command::SyncResume(target, node) => {
            sync_control(&target, &node, "/v1/node/sync/resume").await
        }
        Command::PolicyGet(target, node) => {
            let client = match discover(&target)? {
                Ok(client) => client,
                Err(code) => return Ok(code),
            };
            run_one(&client, "/v1/node/policy/get", &json!({ "node": node })).await
        }
        Command::PolicySet(target, node, file) => policy_set(&target, &node, &file).await,
        Command::Revoke(target, node, device) => {
            device_op(&target, &node, &device, "/v1/node/revoke").await
        }
        Command::DeviceDisable(target, node, device) => {
            device_op(&target, &node, &device, "/v1/node/devices/disable").await
        }
        Command::Diag(target, node, object_id, unit) => {
            diag(&target, &node, &object_id, unit.as_deref()).await
        }
        _ => Err("internal error: expected a node management subcommand".to_string()),
    }
}

/// The answer of one relayed management call.
enum Answer {
    /// HTTP 200 with `ok: true` — the operation's result value.
    Data(Value),
    /// A mapped remote refusal or failure (400/403/502/504) — the error body.
    Remote(Value),
}

/// POST one management route. Transport and protocol failures are hard
/// errors; a mapped remote refusal is an `Answer`, not an error, so the
/// caller can print it and exit 4.
async fn ask(client: &ControlClient, path: &str, body: &Value) -> Result<Answer, String> {
    let (status, value) = client.post_raw(path, body).await?;
    match status {
        200 if value.get("ok").and_then(Value::as_bool) == Some(true) => Ok(Answer::Data(
            value.get("data").cloned().unwrap_or(Value::Null),
        )),
        400 | 403 | 502 | 504 => Ok(Answer::Remote(value)),
        other => Err(format!("control API returned HTTP {other} for {path}")),
    }
}

/// Print one JSON value redacted: device names, policy names and error
/// strings are user-controlled and must not leak emails, home paths or
/// tokens.
fn print_redacted(value: &Value) {
    let printed = serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
    println!("{}", engine_base::observability::redact_text(&printed));
}

/// Run one single-route command: print the answer redacted; exit 0 on the
/// operation result, 4 on a remote refusal.
async fn run_one(client: &ControlClient, path: &str, body: &Value) -> Result<ExitCode, String> {
    match ask(client, path, body).await? {
        Answer::Data(data) => {
            print_redacted(&data);
            Ok(ExitCode::SUCCESS)
        }
        Answer::Remote(error) => {
            print_redacted(&error);
            Ok(ExitCode::from(4))
        }
    }
}

async fn sync_control(target: &Target, node: &str, path: &str) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    run_one(&client, path, &json!({ "node": node })).await
}

async fn device_op(
    target: &Target,
    node: &str,
    device: &str,
    path: &str,
) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    run_one(&client, path, &json!({ "node": node, "device_id": device })).await
}

/// One leg of a composite command: the operation's data, or the remote
/// refusal printed redacted together with its exit code (4).
async fn ask_leg(
    client: &ControlClient,
    path: &str,
    body: &Value,
) -> Result<Result<Value, ExitCode>, String> {
    match ask(client, path, body).await? {
        Answer::Data(data) => Ok(Ok(data)),
        Answer::Remote(error) => {
            print_redacted(&error);
            Ok(Err(ExitCode::from(4)))
        }
    }
}

/// `peers --node <id>`: the addressed peer's own connected-peer list,
/// projected onto the same operator fields the local `peers` listing prints.
pub(crate) async fn remote_peers(target: &Target, node: &str) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    match ask_leg(&client, "/v1/node/peers", &json!({ "node": node })).await? {
        Ok(data) => {
            print_redacted(&crate::peers::peers_summary(&data));
            Ok(ExitCode::SUCCESS)
        }
        Err(code) => Ok(code),
    }
}

async fn policy_set(target: &Target, node: &str, file: &Path) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    let policy = read_policy_file(file)?;
    run_one(
        &client,
        "/v1/node/policy/set",
        &json!({ "node": node, "policy": policy }),
    )
    .await
}

/// Read the policy document from a JSON file. The policy travels in a file,
/// not argv, so rule filters with spaces, quotes or Unicode stay intact and
/// out of shell history.
fn read_policy_file(path: &Path) -> Result<Value, String> {
    let raw = std::fs::read_to_string(path)
        .map_err(|error| format!("failed to read policy file {}: {error}", path.display()))?;
    let value: Value = serde_json::from_str(&raw)
        .map_err(|error| format!("policy file {} is not valid JSON: {error}", path.display()))?;
    if !value.is_object() {
        return Err(format!(
            "policy file {} must hold a JSON object",
            path.display()
        ));
    }
    Ok(value)
}

/// `diag --node <id> --object-id <id>`: the composite of the three
/// diagnostics routes — summary, storage and conflicts — printed as one
/// document. The first remote refusal aborts the composite with exit 4.
async fn diag(
    target: &Target,
    node: &str,
    object_id: &str,
    unit: Option<&str>,
) -> Result<ExitCode, String> {
    let client = match discover(target)? {
        Ok(client) => client,
        Err(code) => return Ok(code),
    };
    let summary = match ask_leg(&client, "/v1/node/diag/summary", &json!({ "node": node })).await? {
        Ok(data) => data,
        Err(code) => return Ok(code),
    };
    let storage = match ask_leg(&client, "/v1/node/diag/storage", &json!({ "node": node })).await? {
        Ok(data) => data,
        Err(code) => return Ok(code),
    };
    let mut conflicts_body = json!({ "node": node, "object_id": object_id });
    if let Some(unit) = unit {
        conflicts_body["unit"] = json!(unit);
    }
    let conflicts = match ask_leg(&client, "/v1/node/diag/conflicts", &conflicts_body).await? {
        Ok(data) => data,
        Err(code) => return Ok(code),
    };
    print_redacted(&json!({
        "summary": summary,
        "storage": storage,
        "conflicts": conflicts,
    }));
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
