//! [`TargetError`]: why a target could not be checked, started or kept running.

use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::time::Duration;

use super::jetty::JETTY_BUILD;

/// Why a target could not be checked, started or kept running.
#[derive(Debug, thiserror::Error)]
pub enum TargetError {
    /// A target spec that is neither a preset nor `cmd:<command>`.
    #[error(
        "unknown target `{spec}`: give a preset (alacritty, spike, jetty) or a command as \
         `cmd:<command>`"
    )]
    UnknownTarget {
        /// The spec as given.
        spec: String,
    },
    /// The Alacritty binary is missing.
    #[error(
        "alacritty not found (looked for `{}`); install it or build the spike benchmark tools \
         (spike/bench/README.md)",
        bin.display()
    )]
    AlacrittyNotFound {
        /// The binary that was looked for.
        bin: PathBuf,
    },
    /// A spike binary is missing.
    #[error(
        "spike binaries not found ({}, {}); run `cd spike && cargo build --release`",
        server.display(),
        client.display()
    )]
    SpikeNotFound {
        /// The server binary.
        server: PathBuf,
        /// The client binary.
        client: PathBuf,
    },
    /// A Jetty binary is missing.
    #[error(
        "jetty binaries not found ({}, {}); build them with {JETTY_BUILD}",
        server.display(),
        client.display()
    )]
    JettyNotFound {
        /// The server binary.
        server: PathBuf,
        /// The client binary.
        client: PathBuf,
    },
    /// A child process could not be started.
    #[error("starting {name} ({program})")]
    Spawn {
        /// The child's name.
        name: String,
        /// The program that failed to start.
        program: String,
        /// Why.
        #[source]
        source: io::Error,
    },
    /// A child process has exited, so keys typed now would go elsewhere.
    #[error("{name} exited early ({status})")]
    Exited {
        /// The child's name.
        name: String,
        /// How it ended.
        status: ExitStatus,
    },
    /// A server did not start listening in time.
    #[error("{server} did not start listening within {within:?}")]
    NotListening {
        /// The server's name.
        server: String,
        /// How long it was given.
        within: Duration,
    },
    /// A file or directory operation failed.
    #[error("{context}")]
    Io {
        /// What was being done.
        context: &'static str,
        /// Why it failed.
        #[source]
        source: io::Error,
    },
    /// Writing the probe's samples beside the launch's trace failed.
    #[error("writing the samples to {}", path.display())]
    SampleLog {
        /// The probe log.
        path: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },
    /// Copying the launch's logs out of its private directory failed.
    #[error("copying the Jetty logs to {}", to.display())]
    CopyLogs {
        /// The file they were to be copied to.
        to: PathBuf,
        /// Why.
        #[source]
        source: io::Error,
    },
    /// A Jetty launch failed; its server and client logs are copied to `log`.
    #[error(
        "launching Jetty failed; the server and client logs are copied to {}{}",
        log.display(),
        copy_note(copy.as_deref())
    )]
    JettyLaunch {
        /// Where the launch's logs go when it ends.
        log: PathBuf,
        /// Why the logs could not be copied there after all, if so.
        copy: Option<Box<TargetError>>,
        /// What failed.
        #[source]
        source: Box<TargetError>,
    },
}

/// ` (but copying them failed: ...)` for a failed copy, else nothing.
fn copy_note(copy: Option<&TargetError>) -> String {
    copy.map_or_else(String::new, |e| {
        let mut text = format!(" (but {e}");
        let mut source = std::error::Error::source(e);
        while let Some(inner) = source {
            text.push_str(": ");
            text.push_str(&inner.to_string());
            source = inner.source();
        }
        text.push(')');
        text
    })
}

impl TargetError {
    pub(super) fn io(context: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |source| Self::Io { context, source }
    }
}

#[cfg(test)]
mod tests {
    use std::os::unix::process::ExitStatusExt as _;

    use super::*;

    #[test]
    fn every_target_error_reads_as_before() {
        let disk_full = || io::Error::other("disk full");
        let copy_logs = || TargetError::CopyLogs {
            to: PathBuf::from("/t/jetty-1.log"),
            source: disk_full(),
        };
        let launch = |copy| TargetError::JettyLaunch {
            log: PathBuf::from("/t/jetty-1.log"),
            copy,
            source: Box::new(TargetError::NotListening {
                server: "jetty-server".into(),
                within: Duration::from_secs(5),
            }),
        };
        let launch_text =
            "launching Jetty failed; the server and client logs are copied to /t/jetty-1.log";
        let cases = [
            (
                TargetError::UnknownTarget {
                    spec: "alacrity".into(),
                },
                "unknown target `alacrity`: give a preset (alacritty, spike, jetty) or a command as `cmd:<command>`".to_string(),
            ),
            (
                TargetError::AlacrittyNotFound {
                    bin: PathBuf::from("/x/alacritty"),
                },
                "alacritty not found (looked for `/x/alacritty`); install it or build the spike benchmark tools (spike/bench/README.md)".to_string(),
            ),
            (
                TargetError::SpikeNotFound {
                    server: PathBuf::from("/s"),
                    client: PathBuf::from("/c"),
                },
                "spike binaries not found (/s, /c); run `cd spike && cargo build --release`".to_string(),
            ),
            (
                TargetError::JettyNotFound {
                    server: PathBuf::from("/s"),
                    client: PathBuf::from("/c"),
                },
                "jetty binaries not found (/s, /c); build them with scripts/perf-latency.sh, which builds each app alone (build_release_apps in scripts/bench-common.sh)".to_string(),
            ),
            (
                TargetError::Spawn {
                    name: "jetty-server".into(),
                    program: "/x".into(),
                    source: disk_full(),
                },
                "starting jetty-server (/x)".to_string(),
            ),
            (
                TargetError::Exited {
                    name: "jetty".into(),
                    status: ExitStatus::from_raw(256),
                },
                "jetty exited early (exit status: 1)".to_string(),
            ),
            (
                TargetError::NotListening {
                    server: "spike-server".into(),
                    within: Duration::from_secs(5),
                },
                "spike-server did not start listening within 5s".to_string(),
            ),
            (
                TargetError::Io {
                    context: "reading /proc/net/unix",
                    source: disk_full(),
                },
                "reading /proc/net/unix".to_string(),
            ),
            (
                TargetError::SampleLog {
                    path: PathBuf::from("/t/probe-1.log"),
                    source: disk_full(),
                },
                "writing the samples to /t/probe-1.log".to_string(),
            ),
            (copy_logs(), "copying the Jetty logs to /t/jetty-1.log".to_string()),
            (launch(None), launch_text.to_string()),
            (
                launch(Some(Box::new(copy_logs()))),
                format!(
                    "{launch_text} (but copying the Jetty logs to /t/jetty-1.log: disk full)"
                ),
            ),
        ];
        for (err, text) in cases {
            assert_eq!(err.to_string(), text, "{err:?}");
        }
    }
}
