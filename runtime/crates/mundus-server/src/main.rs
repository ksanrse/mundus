use std::process::ExitCode;

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Answers before anything touches a data directory.
    if args.first().map(String::as_str) == Some("--build-info") {
        println!("{}", data_guard::BUILD_INFO);
        return ExitCode::SUCCESS;
    }
    if let Err(refused) = data_guard::check_env_overrides() {
        eprintln!("[mundus-server] {refused}");
        return ExitCode::FAILURE;
    }
    mundus_server::run(args).await
}
