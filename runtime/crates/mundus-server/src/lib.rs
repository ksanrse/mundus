//! Mundus Server — the autonomous headless host for the Mundus Core kernel.
//!
//! Same `kernel::service::MundusCoreService` the Desktop Engine hosts in-process,
//! same sync operations and wire names, but none of the desktop modules: no
//! tray, no updater, no usage tracker, no supervisor. The binary owns one
//! data dir (exactly one SQLite writer per dir — it refuses a dir that holds
//! a Desktop `engine.lock.json`), serves a loopback-only HTTP control API
//! behind a generated bearer token, and is driven by the `status` / `peers`
//! / `stop` / `pair --code-file` subcommands, which discover the running
//! server through `<data-dir>/mundus-server.lock.json` (mode 0600).
//!
//! The run path (node lifecycle, control plane, sync, state files) lives in
//! the shared `mundus-node` crate; this crate keeps only the CLI surface —
//! argument parsing and the client subcommands — and delegates `run` to
//! `mundus_node::runtime::run_config` under the server [`NodeProfile`].
//!
//! Layout contract (matches `docs/linux-server.md` on the packaging branch):
//!   data    `~/.local/share/mundus-server` (Linux/macOS; `--data-dir` or
//!           `MUNDUS_DATA_DIR` override) — `ark.db`, `mundus-device-id.txt`,
//!           `mundus-server.lock.json` inside
//!   control `127.0.0.1:<http_port>` with `Authorization: Bearer <token>`

mod client;
mod commands;
mod config;
mod peers;
mod presence;

use std::process::ExitCode;

use engine_base::observability;
use mundus_node::profile::NodeProfile;

pub async fn run(args: Vec<String>) -> ExitCode {
    match config::parse(&args) {
        Ok(config::Command::Help) => {
            println!("{}", config::usage());
            ExitCode::SUCCESS
        }
        Ok(config::Command::Run(config)) => {
            let profile = NodeProfile::server();
            match mundus_node::runtime::run_config(config, &profile).await {
                Ok(()) => ExitCode::SUCCESS,
                Err(error) => {
                    observability::stderr(format!("[mundus-server] {error}"));
                    ExitCode::FAILURE
                }
            }
        }
        Ok(
            command @ (config::Command::Status(..)
            | config::Command::Peers(_)
            | config::Command::Stop(_)
            | config::Command::Pair(..)),
        ) => match commands::execute(command).await {
            Ok(code) => code,
            Err(error) => {
                observability::stderr(format!("[mundus-server] {error}"));
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            observability::stderr(format!("[mundus-server] {error}"));
            ExitCode::FAILURE
        }
    }
}
