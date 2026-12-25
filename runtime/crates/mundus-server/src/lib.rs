//! Mundus Server — the autonomous headless host for the Mundus Core kernel.
//!
//! Same `kernel::service::MundusCoreService` the Desktop Engine hosts in-process,
//! same sync operations and wire names, but none of the desktop modules: no
//! tray, no updater, no usage tracker, no supervisor. The binary owns one
//! data dir (exactly one SQLite writer per dir — it refuses a dir that holds
//! a Desktop `engine.lock.json`), serves a loopback-only HTTP control API
//! behind a generated bearer token, and is driven by the `status` / `stop` /
//! `pair --code-file` subcommands, which discover the running server through
//! `<data-dir>/mundus-server.lock.json` (mode 0600).
//!
//! Layout contract (matches `docs/linux-server.md` on the packaging branch):
//!   data    `~/.local/share/mundus-server` (Linux/macOS; `--data-dir` or
//!           `MUNDUS_DATA_DIR` override) — `ark.db`, `mundus-device-id.txt`,
//!           `mundus-server.lock.json` inside
//!   control `127.0.0.1:<http_port>` with `Authorization: Bearer <token>`

mod client;
mod commands;
mod config;
mod control;
mod device;
mod dirs;
mod errors;
mod guard;
mod lock;
mod logging;
mod mundus_core;
mod presence;
mod pump;
mod routes;
mod runtime;
mod shutdown;
mod sync;
mod test_ops;

use std::process::ExitCode;

use engine_base::observability;

pub async fn run(args: Vec<String>) -> ExitCode {
    match config::parse(&args) {
        Ok(config::Command::Help) => {
            println!("{}", config::usage());
            ExitCode::SUCCESS
        }
        Ok(config::Command::Run(config)) => match runtime::run_config(config).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                observability::stderr(format!("[mundus-server] {error}"));
                ExitCode::FAILURE
            }
        },
        Ok(
            command @ (config::Command::Status(_)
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
