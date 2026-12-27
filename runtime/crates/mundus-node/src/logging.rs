//! Structured logging for the server: rolling daily JSON file under
//! `<data-dir>/logs/mundus-server.<DATE>` plus pretty stderr, both through
//! engine-base's redacting writer so tokens, codes and home paths never
//! reach a log line.

use std::path::Path;

use engine_base::observability::RedactingWriter;
use tracing_subscriber::{fmt, prelude::*, EnvFilter};

pub(crate) fn init(
    data_dir: &Path,
    log_level: &str,
) -> tracing_appender::non_blocking::WorkerGuard {
    let log_dir = data_dir.join("logs");
    if let Err(error) = std::fs::create_dir_all(&log_dir) {
        eprintln!("[mundus-server] failed to create log directory: {error}");
    }
    let file_appender = tracing_appender::rolling::daily(&log_dir, "mundus-server");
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
    // try_init, not init: tests run several servers in one process and a
    // second global subscriber must not panic.
    let _ = tracing_subscriber::registry()
        .with(filter)
        .with(file_layer)
        .with(stderr_layer)
        .try_init();
    guard
}
