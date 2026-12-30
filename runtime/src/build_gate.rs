//! What a build may do before the Engine runtime starts.

use std::process::ExitCode;

/// One-shot modes that install, update or stop the product on this machine.
const PRODUCT_MODES: [&str; 5] = [
    "privileged",
    "prune-versions",
    "install",
    "post-install",
    "kill-product-processes",
];

/// `Some` ends the process here: `--build-info` (which touches nothing), a data
/// override naming live data, or a product mode in an unofficial build.
pub fn run(args: &[String]) -> Option<ExitCode> {
    let first = args.first().map(String::as_str);
    if first == Some("--build-info") {
        println!("{}", data_guard::BUILD_INFO);
        return Some(ExitCode::SUCCESS);
    }
    if let Err(refused) = data_guard::check_env_overrides() {
        eprintln!("[mundus-engine] {refused}");
        return Some(ExitCode::FAILURE);
    }
    let mode = first.filter(|mode| PRODUCT_MODES.contains(mode))?;
    (!data_guard::OFFICIAL_BUILD).then(|| {
        eprintln!(
            "[mundus-engine] Неофициальная сборка не выполняет «{mode}»: \
             эта команда меняет установленный продукт"
        );
        ExitCode::FAILURE
    })
}
