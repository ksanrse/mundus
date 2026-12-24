use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;

use kernel::SyncBind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TransportKind {
    Iroh,
    Tailcat,
}

impl TransportKind {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Iroh => "iroh",
            Self::Tailcat => "tailcat",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RelayChoice {
    Off,
    Auto,
    Url(String),
}

#[derive(Clone)]
pub(crate) struct Config {
    pub(crate) data_dir: PathBuf,
    pub(crate) bind: SyncBind,
    pub(crate) relay: RelayChoice,
    pub(crate) transport: TransportKind,
    pub(crate) device_id: Option<String>,
    pub(crate) device_name: Option<String>,
    pub(crate) auth_secret: Option<String>,
    pub(crate) control_addr: SocketAddr,
    pub(crate) test_ops: bool,
    pub(crate) log_level: String,
}

pub(crate) enum ParseOutcome {
    Run(Config),
    Help,
}

pub(crate) fn usage() -> &'static str {
    "usage: mundus-syncd --data-dir DIR [--bind loopback|lan] [--relay off|auto|URL] \
     [--transport iroh|tailcat] [--device-id ID] [--device-name NAME] \
     [--auth-secret SECRET] [--control-addr 127.0.0.1:0] [--test-ops] [--log-level FILTER]"
}

pub(crate) fn parse(args: &[String]) -> Result<ParseOutcome, String> {
    let mut values = HashMap::new();
    let mut test_ops = false;
    let mut index = 0;
    while index < args.len() {
        let argument = &args[index];
        if matches!(argument.as_str(), "--help" | "-h") {
            return Ok(ParseOutcome::Help);
        }
        if argument == "--test-ops" {
            if test_ops {
                return Err("--test-ops was supplied more than once".to_string());
            }
            test_ops = true;
            index += 1;
            continue;
        }
        let (name, inline) = argument
            .split_once('=')
            .map_or((argument.as_str(), None), |(name, value)| {
                (name, Some(value))
            });
        if !matches!(
            name,
            "--data-dir"
                | "--bind"
                | "--relay"
                | "--transport"
                | "--device-id"
                | "--device-name"
                | "--auth-secret"
                | "--control-addr"
                | "--log-level"
        ) {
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

    let data_dir = values
        .remove("--data-dir")
        .ok_or_else(|| format!("--data-dir is required\n{}", usage()))?;
    let bind = match values.remove("--bind").as_deref() {
        None | Some("loopback") => SyncBind::Loopback,
        Some("lan") => SyncBind::AllInterfaces,
        Some(other) => return Err(format!("invalid --bind value: {other}")),
    };
    let relay = match values.remove("--relay").as_deref() {
        None | Some("off") => RelayChoice::Off,
        Some("auto") => RelayChoice::Auto,
        Some(url) => RelayChoice::Url(url.to_string()),
    };
    if bind == SyncBind::AllInterfaces && matches!(relay, RelayChoice::Off | RelayChoice::Auto) {
        return Err(
            "--bind lan with --relay off|auto is unsupported because it could select a public relay; use loopback or an explicit relay URL"
                .to_string(),
        );
    }
    let transport = match values.remove("--transport").as_deref() {
        None | Some("iroh") => TransportKind::Iroh,
        Some("tailcat") => TransportKind::Tailcat,
        Some(other) => return Err(format!("invalid --transport value: {other}")),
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
    let auth_secret = values.remove("--auth-secret");
    if !values.is_empty() {
        return Err(format!("unconsumed arguments: {:?}", values.keys()));
    }

    Ok(ParseOutcome::Run(Config {
        data_dir: PathBuf::from(data_dir),
        bind,
        relay,
        transport,
        device_id,
        device_name,
        auth_secret,
        control_addr,
        test_ops,
        log_level,
    }))
}

#[cfg(test)]
mod tests {
    use super::{parse, ParseOutcome, RelayChoice, TransportKind};
    use kernel::SyncBind;

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_string()).collect()
    }

    #[test]
    fn defaults_are_offline_loopback_iroh() {
        let ParseOutcome::Run(config) =
            parse(&args(&["--data-dir", "/tmp/syncd-test"])).expect("default config parses")
        else {
            panic!("expected run config");
        };
        assert_eq!(config.bind, SyncBind::Loopback);
        assert_eq!(config.relay, RelayChoice::Off);
        assert_eq!(config.transport, TransportKind::Iroh);
        assert!(config.control_addr.ip().is_loopback());
    }

    #[test]
    fn rejects_non_loopback_control_and_public_relay_fallback() {
        assert!(parse(&args(&[
            "--data-dir",
            "/tmp/syncd-test",
            "--control-addr",
            "0.0.0.0:0"
        ]))
        .is_err());
        assert!(parse(&args(&[
            "--data-dir",
            "/tmp/syncd-test",
            "--bind",
            "lan",
            "--relay",
            "auto"
        ]))
        .is_err());
    }

    #[test]
    fn parses_explicit_values_and_test_ops() {
        let ParseOutcome::Run(config) = parse(&args(&[
            "--data-dir",
            "/tmp/syncd-test",
            "--transport",
            "tailcat",
            "--device-id",
            "device-a",
            "--device-name",
            "A",
            "--auth-secret",
            "secret",
            "--test-ops",
            "--log-level",
            "debug",
        ]))
        .expect("explicit config parses") else {
            panic!("expected run config");
        };
        assert_eq!(config.transport, TransportKind::Tailcat);
        assert_eq!(config.device_id.as_deref(), Some("device-a"));
        assert!(config.test_ops);
        assert_eq!(config.log_level, "debug");
    }
}
