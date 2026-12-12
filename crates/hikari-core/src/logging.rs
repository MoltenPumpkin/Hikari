//! Logging for the long-running processes: daily-rotated files in
//! `~/.local/state/hikari/`, keeping a week, plus stderr when attached to a terminal.

use std::io::IsTerminal;
use std::path::Path;
use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{RollingFileAppender, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::fmt::writer::MakeWriterExt;

/// Log files kept per process.
pub const KEEP_FILES: usize = 7;

/// Start logging for the process `name` (e.g. `hikarid`). `level` is used when
/// `RUST_LOG` is unset. Keep the returned guard alive until exit so buffered
/// lines are written.
pub fn init(name: &str, dir: &Path, level: &str) -> Option<WorkerGuard> {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(level));
    let to_stderr = std::io::stderr().is_terminal();
    let file = std::fs::create_dir_all(dir).ok().and_then(|_| {
        RollingFileAppender::builder()
            .rotation(Rotation::DAILY)
            .filename_prefix(name)
            .filename_suffix("log")
            .max_log_files(KEEP_FILES)
            .build(dir)
            .ok()
    });
    match file {
        Some(file) => {
            let (writer, guard) = tracing_appender::non_blocking(file);
            let builder = tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false);
            if to_stderr {
                builder.with_writer(writer.and(std::io::stderr)).init();
            } else {
                builder.with_writer(writer).init();
            }
            Some(guard)
        }
        None => {
            tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();
            tracing::warn!("could not open a log file in {}; logging to stderr only", dir.display());
            None
        }
    }
}
