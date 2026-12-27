//! Pruning of `<engine_root>/versions/<v>` install dirs — the rule
//! itself lives in [`prune`]; this module only hosts the runners that
//! share it:
//!
//!   * `mundus-engine prune-versions` — one-shot CLI mode for direct
//!     invocation (the installer itself calls [`prune_at`] in-process after
//!     switching `current.json`, so the selection rule is never
//!     duplicated).
//!
//! The CLI derives the engine root from the running exe's own path
//! (`<root>/versions/<v>/mundus-engine.exe`), so a dev build launched from
//! `target/` can never prune anything. The unconditional startup pass
//! (`prune_self_install`) was removed: startup cleanup of version dirs is
//! now the dry-run-first, opt-in `install_cleanup` pass (see
//! `docs/engine-version-cleanup.md`).

mod prune;

pub use prune::{engine_root_of_exe, Report};

/// Apply the retention rule to an explicit engine root — the `install`
/// subcommand calls this in-process after switching `current.json`
/// (; previously a separate `prune-versions` child process from
/// install-engine.ps1).
pub(crate) fn prune_at(engine_root: &std::path::Path) -> Result<Option<Report>, String> {
    prune::prune(engine_root)
}

use std::process::ExitCode;

/// Called first from `main` — when argv starts with `prune-versions` the
/// whole process is dedicated to the cleanup and never starts the Engine
/// (same shape as `privileged::cli::run_if_privileged`). Prints one JSON
/// outcome line for a calling installer.
pub fn run_if_prune_versions(args: &[String]) -> Option<ExitCode> {
    if args.first().map(String::as_str) != Some("prune-versions") {
        return None;
    }
    let outcome = std::env::current_exe()
        .map_err(|e| e.to_string())
        .and_then(|exe| {
            engine_root_of_exe(&exe)
                .ok_or_else(|| format!("{exe:?} is not installed under <root>/versions/<v>/"))
        })
        .and_then(|root| prune::prune(&root));
    Some(match outcome {
        Ok(report) => {
            let body = serde_json::json!({ "ok": true, "report": report });
            println!("{body}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!("{}", serde_json::json!({ "ok": false, "error": error }));
            ExitCode::FAILURE
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_prune_argv_is_not_intercepted() {
        assert!(run_if_prune_versions(&[]).is_none());
        assert!(run_if_prune_versions(&["--start".to_string()]).is_none());
        assert!(run_if_prune_versions(&["--core-worker".to_string()]).is_none());
    }
}
