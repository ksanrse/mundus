use std::process::ExitCode;

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
async fn main() -> ExitCode {
    engine::syncd::run(std::env::args().skip(1).collect()).await
}
