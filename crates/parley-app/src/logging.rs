//! File logging: daily rolling files in `<data_dir>/logs`, at most 7 kept.

use std::io;
use std::path::Path;
use std::sync::Mutex;

use tracing_appender::non_blocking::WorkerGuard;
use tracing_appender::rolling::{Builder, Rotation};
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::fmt::MakeWriter;
use tracing_subscriber::prelude::*;

pub const LOG_FILE_PREFIX: &str = "parley";
pub const MAX_LOG_FILES: usize = 7;

/// Flush guard of the non-blocking writer; dropped by [`flush`].
static GUARD: Mutex<Option<WorkerGuard>> = Mutex::new(None);

/// Installs the global subscriber. Level comes from `RUST_LOG`, default `info`.
/// Call [`flush`] before the process exits.
pub fn init(log_dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(log_dir)?;
    let appender = Builder::new()
        .rotation(Rotation::DAILY)
        .filename_prefix(LOG_FILE_PREFIX)
        .filename_suffix("log")
        .max_log_files(MAX_LOG_FILES)
        .build(log_dir)
        .map_err(io::Error::other)?;
    let (writer, guard) = tracing_appender::non_blocking(appender);
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    subscriber(filter, writer)
        .try_init()
        .map_err(io::Error::other)?;
    if let Ok(mut slot) = GUARD.lock() {
        *slot = Some(guard);
    }
    Ok(())
}

pub fn subscriber<W>(filter: EnvFilter, writer: W) -> impl tracing::Subscriber + Send + Sync
where
    W: for<'a> MakeWriter<'a> + Send + Sync + 'static,
{
    tracing_subscriber::registry()
        .with(filter)
        // Not part of the filter above, where `RUST_LOG` could turn it on.
        .with(filter_fn(|m| !has_content(m)))
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(writer)
                .with_ansi(false),
        )
}

/// Whether it logs what users and models write, or secrets.
fn has_content(metadata: &tracing::Metadata<'_>) -> bool {
    let target = metadata.target();
    // `rmcp` logs whole messages for debugging: forms, prompts and results of tools.
    // Its errors may quote what an HTTP server answered, perhaps with what it was sent.
    let is_message = target.starts_with("rmcp")
        && (*metadata.level() > tracing::Level::INFO || metadata.fields().field("error").is_some());
    is_message || !is_safe(target)
}

/// Whether the logs of this target have no secrets.
fn is_safe(target: &str) -> bool {
    let unsafe_ones = [
        parley_mcp::UNSAFE_LOG_TARGET,
        parley_providers::UNSAFE_LOG_TARGET,
    ];
    !unsafe_ones.iter().any(|other| target.starts_with(other))
}

/// Writes buffered log lines. Later lines are dropped.
pub fn flush() {
    if let Ok(mut slot) = GUARD.lock() {
        drop(slot.take());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logs_that_may_have_secrets_are_dropped() {
        for target in ["rmcp::transport::worker", "rmcp::transport::auth"] {
            assert!(!is_safe(target), "{target}");
        }
        assert!(!is_safe(parley_providers::UNSAFE_LOG_TARGET));
        assert!(is_safe("mcp") && is_safe("rmcp::service") && is_safe("parley_app"));
    }
}
