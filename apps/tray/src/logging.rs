//! Logging: the `WITTY_LOG` level, to stderr.

pub(crate) fn init_tracing() {
    let level = std::env::var("WITTY_LOG")
        .ok()
        .and_then(|v| v.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::WARN);
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_writer(std::io::stderr)
        .with_thread_names(true)
        .init();
}
