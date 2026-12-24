mod config;
mod control;
mod lock;
mod logging;
mod routes;
mod runtime;
mod test_ops;

use std::process::ExitCode;

use crate::observability;

pub async fn run(args: Vec<String>) -> ExitCode {
    match config::parse(&args) {
        Ok(config::ParseOutcome::Help) => {
            println!("{}", config::usage());
            ExitCode::SUCCESS
        }
        Ok(config::ParseOutcome::Run(config)) => match runtime::run_config(config).await {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                observability::stderr(format!("[mundus-syncd] {error}"));
                ExitCode::FAILURE
            }
        },
        Err(error) => {
            observability::stderr(format!("[mundus-syncd] {error}"));
            ExitCode::FAILURE
        }
    }
}
