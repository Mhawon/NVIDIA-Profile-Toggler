//! Logs go to daily files in the logs folder (kept for a week), so that problems on
//! users' PCs can be investigated; debug builds also log to the terminal.

use std::path::Path;

use tracing_subscriber::EnvFilter;
use tracing_subscriber::Layer as _;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Writes are synchronous: with `panic = "abort"`, a background writer would lose the
/// last lines, which are the ones that matter.
pub fn init(dir: &Path) {
    let filter = || EnvFilter::try_from_env("NPT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let file = tracing_appender::rolling::Builder::new()
        .rotation(tracing_appender::rolling::Rotation::DAILY)
        .filename_prefix("nvidia-profile-toggler")
        .filename_suffix("log")
        .max_log_files(7)
        .build(dir);
    let file_layer = match file {
        Ok(appender) => Some(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(appender)
                .with_filter(filter()),
        ),
        Err(err) => {
            eprintln!("cannot write logs to {}: {err}", dir.display());
            None
        }
    };
    let console =
        cfg!(debug_assertions).then(|| tracing_subscriber::fmt::layer().with_filter(filter()));
    let _ = tracing_subscriber::registry()
        .with(file_layer)
        .with(console)
        .try_init();

    // Release builds abort on panic: log it first, the default hook only writes to a
    // console that does not exist.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("panic: {info}");
        default_hook(info);
    }));
}
