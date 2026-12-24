use std::path::Path;

use tracing_subscriber::{fmt, prelude::*, EnvFilter};

use crate::observability::RedactingWriter;

pub(crate) fn init(
    data_dir: &Path,
    log_level: &str,
) -> tracing_appender::non_blocking::WorkerGuard {
    let log_dir = data_dir.join("logs");
    if let Err(error) = std::fs::create_dir_all(&log_dir) {
        eprintln!("[mundus-syncd] failed to create log directory: {error}");
    }
    let file_appender = tracing_appender::rolling::daily(&log_dir, "mundus-syncd");
    let (non_blocking, guard) = tracing_appender::non_blocking(file_appender);
    let filter = EnvFilter::try_new(log_level).unwrap_or_else(|_| EnvFilter::new("info"));
    let file_layer = fmt::layer()
        .json()
        .with_writer(move || RedactingWriter::new(non_blocking.clone()))
        .with_target(true)
        .with_thread_ids(false)
        .with_current_span(false);
    let stderr_layer = fmt::layer()
        .with_writer(|| RedactingWriter::new(std::io::stderr()))
        .with_target(false)
        .with_ansi(false);
    tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .init();
    guard
}
