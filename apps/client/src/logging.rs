//! Logging: the `JETTY_LOG` level and the latency split trace's target.

use tracing_subscriber::filter::{LevelFilter, Targets};
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::SubscriberInitExt as _;

/// Whether `JETTY_LATENCY_TRACE` turns the latency split trace on: only `1`.
pub(crate) fn latency_trace(value: Option<&str>) -> bool {
    value == Some("1")
}

/// What reaches the log: `level`, except the latency trace's target, which
/// reaches it at `info` when `latency_trace` is on and never otherwise.
fn log_filter(level: tracing::Level, latency_trace: bool) -> Targets {
    let trace = if latency_trace {
        LevelFilter::INFO
    } else {
        LevelFilter::OFF
    };
    Targets::new()
        .with_default(level)
        .with_target("jetty_latency", trace)
}

pub(crate) fn init_tracing(latency_trace: bool) {
    let level = std::env::var("JETTY_LOG")
        .ok()
        .and_then(|v| v.parse::<tracing::Level>().ok())
        .unwrap_or(tracing::Level::WARN);
    tracing_subscriber::fmt()
        .with_max_level(LevelFilter::TRACE)
        .with_writer(std::io::stderr)
        .with_thread_names(true)
        .finish()
        .with(log_filter(level, latency_trace))
        .init();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_jetty_latency_trace_1_turns_the_trace_on() {
        assert!(latency_trace(Some("1")));
        for off in [None, Some(""), Some("0"), Some("true"), Some(" 1")] {
            assert!(!latency_trace(off), "{off:?}");
        }
    }

    /// Review focus 10: the trace's target reaches the log only when the trace
    /// is on, whatever `JETTY_LOG` says (the client's default, `warn`, would
    /// otherwise drop its `info` lines).
    #[test]
    fn the_trace_reaches_the_log_only_when_asked() {
        use tracing::Level;
        for level in [Level::ERROR, Level::WARN, Level::INFO, Level::TRACE] {
            assert!(log_filter(level, true).would_enable("jetty_latency", &Level::INFO));
            assert!(!log_filter(level, false).would_enable("jetty_latency", &Level::INFO));
        }
        let filter = log_filter(Level::WARN, true);
        assert!(filter.would_enable("jetty_ui", &Level::WARN));
        assert!(!filter.would_enable("jetty_ui", &Level::INFO));
    }
}
