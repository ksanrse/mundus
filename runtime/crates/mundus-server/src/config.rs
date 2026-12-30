//! Command-line surface of `mundus-server`.
//!
//! Secrets never travel through argv: the control bearer token is generated
//! per run and read from the mode-0600 lock file by the client subcommands,
//! and the pairing code arrives via `pair --code-file PATH` (an owner-only
//! file), never as an argument. There is no `--auth-secret`, no `--transport`
//! (iroh only) and no relay URL flag — a custom iroh relay is configured
//! through the `MUNDUS_IROH_RELAY_URL` environment variable instead.
//!
//! The run-path parameters this parses into ([`NodeConfig`]) and the node
//! lifecycle itself live in the shared `mundus-node` crate; this module is
//! only the CLI surface.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;

use mundus_node::config::{BindChoice, NodeConfig};
use mundus_node::dirs;

/// A client subcommand target: the data dir the running server was started
/// with, plus whether `--data-dir` / `MUNDUS_DATA_DIR` was explicitly set.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub(crate) data_dir: PathBuf,
    pub(crate) explicit_data_dir: bool,
}

impl Target {
    pub(crate) fn resolve(data_dir_flag: Option<&str>) -> Result<Self, String> {
        let explicit_data_dir =
            data_dir_flag.is_some() || engine_base::brand::env("DATA_DIR").is_some();
        Ok(Self {
            data_dir: dirs::resolve_data_dir(data_dir_flag)?,
            explicit_data_dir,
        })
    }
}

#[derive(Clone, Debug)]
pub(crate) enum Command {
    Run(NodeConfig),
    Status(Target, Option<String>),
    Peers(Target, Option<String>),
    Stop(Target),
    Pair(Target, PathBuf),
    /// `sync start --node <id>` — remote sync control.
    SyncStart(Target, String),
    /// `sync stop --node <id>` — remote sync control.
    SyncStop(Target, String),
    /// `sync pause --node <id>` — pause the data plane, keep the channel.
    SyncPause(Target, String),
    /// `sync resume --node <id>` — restart the paused data plane.
    SyncResume(Target, String),
    /// `policy get --node <id>` — the target's local sync policy.
    PolicyGet(Target, String),
    /// `policy set --node <id> --policy-file <path>`.
    PolicySet(Target, String, PathBuf),
    /// `revoke <device-id> --node <id>` — decline a pending pairing.
    Revoke(Target, String, String),
    /// `device disable <device-id> --node <id>` — registry Disable.
    DeviceDisable(Target, String, String),
    /// `diag --node <id> --object-id <id> [--unit <unit>]` — the composite of
    /// the summary, storage and conflicts routes.
    Diag(Target, String, String, Option<String>),
    /// `menu` / `ui` — interactive terminal menu.
    Menu(Target),
    Help,
}

pub(crate) fn usage() -> &'static str {
    "usage:\n\
     \x20 mundus-server [run] [--data-dir DIR] [--bind auto|loopback|lan] \\\n\
     \x20   [--device-id ID] [--device-name NAME] [--control-addr 127.0.0.1:0] \\\n\
     \x20   [--test-ops] [--log-level FILTER]\n\
     \x20 mundus-server status [--data-dir DIR] [--node DEVICE-ID]\n\
     \x20 mundus-server peers [--data-dir DIR] [--node DEVICE-ID]\n\
     \x20 mundus-server stop [--data-dir DIR]\n\
     \x20 mundus-server pair --code-file PATH [--data-dir DIR]\n\
     \x20 mundus-server sync start|stop|pause|resume --node DEVICE-ID [--data-dir DIR]\n\
     \x20 mundus-server policy get --node DEVICE-ID [--data-dir DIR]\n\
     \x20 mundus-server policy set --node DEVICE-ID --policy-file PATH [--data-dir DIR]\n\
     \x20 mundus-server revoke DEVICE-ID --node DEVICE-ID [--data-dir DIR]\n\
     \x20 mundus-server device disable DEVICE-ID --node DEVICE-ID [--data-dir DIR]\n\
     \x20 mundus-server diag --node DEVICE-ID --object-id OBJECT-ID\n\
     \x20   [--unit UNIT] [--data-dir DIR]\n\
     \x20 mundus-server menu|ui [--data-dir DIR]\n\
     \n\
     With no subcommand the server runs in the foreground. The data dir\n\
     resolves as --data-dir, then MUNDUS_DATA_DIR, then the platform default\n\
     (~/.local/share/mundus-server on Linux/macOS). The client subcommands read\n\
     mundus-server.lock.json in that dir and talk to the running loopback\n\
     control API; pair takes the Manager's pairing code from an owner-only\n\
     file so the code stays out of argv, shell history and logs.\n\
     peers lists the nodes known to the local node (device_id and device\n\
     name) through the sync.peers control operation, so an id can be copied\n\
     into status --node DEVICE-ID, which asks that paired peer for its status\n\
     over the P2P management channel. With --node, peers asks the addressed\n\
     peer for its own connected-peer list instead.\n\
     The sync/policy/revoke/device/diag commands are the remote management\n\
     operations: each relays through the local node to the paired peer named\n\
     by --node (sync start/stop restart or stop its sync, sync pause/resume\n\
     pause and restart its data plane while the management channel stays\n\
     alive, policy get/set read or write its local sync policy, revoke\n\
     declines a pending pairing, device disable removes a device's access,\n\
     diag prints the composite of the summary, storage and conflicts\n\
     diagnostics for --object-id).\n\
     Exit codes: 0 success, 3 the server is not running, 4 a remote peer\n\
     refused or failed the request (status --node and the management\n\
     commands), 1 any other error.\n\
     A custom iroh relay URL is read from MUNDUS_IROH_RELAY_URL (never argv)."
}

pub(crate) fn parse(args: &[String]) -> Result<Command, String> {
    let mut values = HashMap::new();
    let mut flags = HashMap::new();
    let mut positionals: Vec<String> = Vec::new();
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if matches!(argument.as_str(), "--help" | "-h" | "help") {
            return Ok(Command::Help);
        }
        if !argument.starts_with("--") {
            positionals.push(argument.clone());
            index += 1;
            continue;
        }
        let (name, inline) = argument
            .split_once('=')
            .map_or((argument.as_str(), None), |(name, value)| {
                (name, Some(value))
            });
        let takes_value = matches!(
            name,
            "--data-dir"
                | "--bind"
                | "--device-id"
                | "--device-name"
                | "--control-addr"
                | "--log-level"
                | "--code-file"
                | "--node"
                | "--policy-file"
                | "--object-id"
                | "--unit"
        );
        if name == "--test-ops" {
            if inline.is_some() {
                return Err("--test-ops does not take a value".to_string());
            }
            if flags.insert(name, true).is_some() {
                return Err(format!("{name} was supplied more than once"));
            }
            index += 1;
            continue;
        }
        if !takes_value {
            return Err(format!("unknown argument: {argument}"));
        }
        let value = match inline {
            Some(value) => value.to_string(),
            None => {
                index += 1;
                args.get(index)
                    .ok_or_else(|| format!("{name} requires a value"))?
                    .clone()
            }
        };
        if value.is_empty() {
            return Err(format!("{name} requires a non-empty value"));
        }
        if values.insert(name, value).is_some() {
            return Err(format!("{name} was supplied more than once"));
        }
        index += 1;
    }

    let data_dir_flag = values.remove("--data-dir");
    // The multi-word management subcommands parse in their own module; a
    // `None` answer means the positionals are not one of them.
    if let Some(command) =
        crate::node_ops::parse(&positionals, &mut values, &flags, data_dir_flag.as_deref())?
    {
        return Ok(command);
    }
    let subcommand = positionals.first().map(String::as_str).unwrap_or("run");
    if positionals.len() > 1 {
        return Err(format!("unexpected argument: {}", positionals[1]));
    }
    match subcommand {
        "run" => parse_run(values, flags, data_dir_flag),
        "status" | "stop" | "peers" | "menu" | "ui" => {
            reject_extra_flags(
                &values,
                &flags,
                false,
                matches!(subcommand, "status" | "peers"),
            )?;
            let target = Target::resolve(data_dir_flag.as_deref())?;
            Ok(match subcommand {
                "status" => Command::Status(target, values.remove("--node")),
                "stop" => Command::Stop(target),
                "menu" | "ui" => Command::Menu(target),
                _ => Command::Peers(target, values.remove("--node")),
            })
        }
        "pair" => {
            reject_extra_flags(&values, &flags, true, false)?;
            let code_file = values
                .remove("--code-file")
                .ok_or_else(|| "pair requires --code-file PATH".to_string())?;
            if !values.is_empty() {
                return Err(format!("unconsumed arguments: {:?}", values.keys()));
            }
            let target = Target::resolve(data_dir_flag.as_deref())?;
            Ok(Command::Pair(target, PathBuf::from(code_file)))
        }
        other => Err(format!("unknown subcommand: {other}\n{}", usage())),
    }
}

fn reject_extra_flags(
    values: &HashMap<&str, String>,
    flags: &HashMap<&str, bool>,
    allow_code_file: bool,
    allow_node: bool,
) -> Result<(), String> {
    let mut allowed = vec!["--data-dir"];
    if allow_code_file {
        allowed.push("--code-file");
    }
    if allow_node {
        allowed.push("--node");
    }
    if !flags.is_empty() || values.keys().any(|name| !allowed.contains(name)) {
        return Err(
            "this subcommand only accepts --data-dir (and --code-file for pair, \
             --node for status/peers)"
                .to_string(),
        );
    }
    Ok(())
}

fn parse_run(
    mut values: HashMap<&str, String>,
    flags: HashMap<&str, bool>,
    data_dir_flag: Option<String>,
) -> Result<Command, String> {
    if values.contains_key("--code-file") {
        return Err("--code-file is only valid for the pair subcommand".to_string());
    }
    let bind = match values.remove("--bind").as_deref() {
        None | Some("auto") => BindChoice::Auto,
        Some("loopback") => BindChoice::Loopback,
        Some("lan") => BindChoice::Lan,
        Some(other) => return Err(format!("invalid --bind value: {other}")),
    };
    let control_addr = values
        .remove("--control-addr")
        .unwrap_or_else(|| "127.0.0.1:0".to_string())
        .parse::<SocketAddr>()
        .map_err(|error| format!("invalid --control-addr: {error}"))?;
    if !control_addr.ip().is_loopback() {
        return Err("--control-addr must be a numeric loopback address".to_string());
    }
    let log_level = values
        .remove("--log-level")
        .unwrap_or_else(|| "info".to_string());
    let device_id = values.remove("--device-id");
    let device_name = values.remove("--device-name");
    if !values.is_empty() {
        return Err(format!("unconsumed arguments: {:?}", values.keys()));
    }
    Ok(Command::Run(NodeConfig {
        data_dir: dirs::resolve_data_dir(data_dir_flag.as_deref())?,
        bind,
        device_id,
        device_name,
        control_addr,
        test_ops: flags.contains_key("--test-ops"),
        log_level,
    }))
}

#[cfg(test)]
mod tests;
