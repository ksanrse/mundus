//! Command-line surface of `mundus-server`.
//!
//! Secrets never travel through argv: the control bearer token is generated
//! per run and read from the mode-0600 lock file by the client subcommands,
//! and the pairing code arrives via `pair --code-file PATH` (an owner-only
//! file), never as an argument. There is no `--auth-secret`, no `--transport`
//! (iroh only) and no relay URL flag — a custom iroh relay is configured
//! through the `MUNDUS_IROH_RELAY_URL` environment variable instead.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;

use crate::dirs;

/// The only transport this build ships. Pairing codes, lock files and
/// health responses all report it; there is no transport flag.
pub(crate) const TRANSPORT: &str = "iroh";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BindChoice {
    /// Loopback until a paired peer (or a stored peer ticket) exists, then
    /// all interfaces — the same boot policy the Desktop Engine uses.
    Auto,
    /// Explicit loopback: single-machine use and tests never bind off-loopback.
    Loopback,
    /// Explicit all-interfaces bind.
    Lan,
}

#[derive(Clone, Debug)]
pub(crate) struct Config {
    pub(crate) data_dir: PathBuf,
    pub(crate) bind: BindChoice,
    pub(crate) device_id: Option<String>,
    pub(crate) device_name: Option<String>,
    pub(crate) control_addr: SocketAddr,
    pub(crate) test_ops: bool,
    pub(crate) log_level: String,
}

/// A client subcommand target: the data dir the running server was started
/// with, where `mundus-server.lock.json` is discovered.
#[derive(Clone, Debug)]
pub(crate) struct Target {
    pub(crate) data_dir: PathBuf,
}

#[derive(Clone, Debug)]
pub(crate) enum Command {
    Run(Config),
    Status(Target),
    Stop(Target),
    Pair(Target, PathBuf),
    Help,
}

pub(crate) fn usage() -> &'static str {
    "usage:\n\
     \x20 mundus-server [run] [--data-dir DIR] [--bind auto|loopback|lan] \\\n\
     \x20   [--device-id ID] [--device-name NAME] [--control-addr 127.0.0.1:0] \\\n\
     \x20   [--test-ops] [--log-level FILTER]\n\
     \x20 mundus-server status [--data-dir DIR]\n\
     \x20 mundus-server stop [--data-dir DIR]\n\
     \x20 mundus-server pair --code-file PATH [--data-dir DIR]\n\
     \n\
     With no subcommand the server runs in the foreground. The data dir\n\
     resolves as --data-dir, then MUNDUS_DATA_DIR, then the platform default\n\
     (~/.local/share/mundus-server on Linux/macOS). status/stop/pair read\n\
     mundus-server.lock.json in that dir and talk to the running loopback\n\
     control API; pair takes the Manager's pairing code from an owner-only\n\
     file so the code stays out of argv, shell history and logs.\n\
     A custom iroh relay URL is read from MUNDUS_IROH_RELAY_URL (never argv)."
}

pub(crate) fn parse(args: &[String]) -> Result<Command, String> {
    let mut values = HashMap::new();
    let mut flags = HashMap::new();
    let mut subcommand: Option<String> = None;
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if matches!(argument.as_str(), "--help" | "-h" | "help") {
            return Ok(Command::Help);
        }
        if !argument.starts_with("--") {
            if subcommand.is_some() {
                return Err(format!("unexpected argument: {argument}"));
            }
            subcommand = Some(argument.clone());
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

    let subcommand = subcommand.as_deref().unwrap_or("run");
    let data_dir_flag = values.remove("--data-dir");
    match subcommand {
        "run" => parse_run(values, flags, data_dir_flag),
        "status" | "stop" => {
            reject_extra_flags(&values, &flags, false)?;
            let target = Target {
                data_dir: dirs::resolve_data_dir(data_dir_flag.as_deref())?,
            };
            Ok(if subcommand == "status" {
                Command::Status(target)
            } else {
                Command::Stop(target)
            })
        }
        "pair" => {
            reject_extra_flags(&values, &flags, true)?;
            let code_file = values
                .remove("--code-file")
                .ok_or_else(|| "pair requires --code-file PATH".to_string())?;
            if !values.is_empty() {
                return Err(format!("unconsumed arguments: {:?}", values.keys()));
            }
            let target = Target {
                data_dir: dirs::resolve_data_dir(data_dir_flag.as_deref())?,
            };
            Ok(Command::Pair(target, PathBuf::from(code_file)))
        }
        other => Err(format!("unknown subcommand: {other}\n{}", usage())),
    }
}

fn reject_extra_flags(
    values: &HashMap<&str, String>,
    flags: &HashMap<&str, bool>,
    allow_code_file: bool,
) -> Result<(), String> {
    let mut allowed = vec!["--data-dir"];
    if allow_code_file {
        allowed.push("--code-file");
    }
    if !flags.is_empty() || values.keys().any(|name| !allowed.contains(name)) {
        return Err(
            "this subcommand only accepts --data-dir (and --code-file for pair)".to_string(),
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
    Ok(Command::Run(Config {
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
