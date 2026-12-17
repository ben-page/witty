//! What the binary prints: the identity, progress, summaries and the error chain.

use std::process::ExitCode;

use witty_latency_probe::Summary;
use witty_latency_probe::measure::{self, Progress};
use witty_latency_probe::target::Target;

use super::EXIT_CANCELLED;

/// Prints a line to stdout. A closed stdout (the reader went away, or the terminal did) is not an error worth a
/// panic, which the standard print macros make of it, so the result is dropped.
macro_rules! say {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = writeln!(::std::io::stdout().lock(), $($arg)*);
    }};
}

/// As [`say!`], to stderr.
macro_rules! say_err {
    ($($arg:tt)*) => {{
        use ::std::io::Write as _;
        let _ = writeln!(::std::io::stderr().lock(), $($arg)*);
    }};
}

pub(super) use {say, say_err};

pub(super) fn cancelled() -> ExitCode {
    say!("cancelled");
    ExitCode::from(EXIT_CANCELLED)
}

/// Which Alacritty build runs, if the target is the Alacritty preset.
pub(super) fn print_identity(target: &Target) {
    if let Some(identity) = target.identify() {
        say!("{identity}");
    }
}

pub(super) fn note_rounding(flag: &str, n: u32) {
    let even = measure::even(n as usize);
    if even != n as usize {
        say!("{flag} {n} rounded up to {even} (sampling ends on Backspace)");
    }
}

pub(super) fn print_progress(progress: Progress<'_>) {
    match progress {
        Progress::Launching { label, block, of } => {
            say!("[{block}/{of}] {label}: launching");
        }
        Progress::Recalibrating {
            label,
            attempt,
            of,
            cause,
        } => say!("        {label}: {cause}\n        {label}: calibration attempt {attempt}/{of}"),
        Progress::NotSaved { label, error } => {
            say_err!("warning: {label}: {}", chain(error));
        }
        Progress::Calibrated { label, region } => {
            say!("        {label}: calibrated {region} region");
        }
        Progress::Sampled { label, samples } => {
            let s = witty_latency_probe::summarize(samples);
            say!(
                "        {label}: {} samples, {} timeouts, p50 {:.1} ms",
                s.n,
                s.timeouts,
                s.p50_ms
            );
        }
    }
}

pub(super) fn print_summary(label: &str, s: &Summary, evicted: u64) {
    say!(
        "{label}: n={} timeouts={} | min {:.1}  p50 {:.1}  p95 {:.1}  max {:.1}  mean {:.1}  sd {:.1} ms",
        s.n,
        s.timeouts,
        s.min_ms,
        s.p50_ms,
        s.p95_ms,
        s.max_ms,
        s.mean_ms,
        s.stddev_ms
    );
    say!("{label}: frames dropped while a key was awaited: {evicted}");
}

/// `error` and each of its sources, outermost first, joined by `: `.
fn chain(error: &dyn std::error::Error) -> String {
    let mut text = error.to_string();
    let mut source = error.source();
    while let Some(inner) = source {
        text.push_str(": ");
        text.push_str(&inner.to_string());
        source = inner.source();
    }
    text
}
