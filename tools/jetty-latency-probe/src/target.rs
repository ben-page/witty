//! Adapter: the terminals under test, launched as child processes.
//!
//! Every target runs the same shell command, `sh -c 'clear; exec cat >
//! /dev/null'`, so typed keys are echoed by the terminal's line discipline
//! and swallowed by `cat`; nothing typed ever reaches a real shell. Argument
//! lists are built by pure functions (unit-tested); [`Target::spawn`] only
//! runs them.
//!
//! Each child gets its own process group (see `process`).

use std::cell::Cell;
use std::path::{Path, PathBuf};

use crate::measure::{Alive, Launch, SampleTimes};

mod alacritty;
mod command;
mod error;
mod jetty;
mod process;
mod spike;

pub use alacritty::BUNDLED_ALACRITTY;
pub use error::TargetError;
pub use process::CommandLine;

/// The preset names [`Target::preset`] knows.
pub const PRESETS: [&str; 3] = ["alacritty", "spike", "jetty"];

/// What every preset runs inside the terminal: clear the screen, then swallow
/// input. The terminal echoes typed keys; nothing executes them.
const SHELL: [&str; 3] = ["sh", "-c", "clear; exec cat > /dev/null"];

/// What one run's launches share: the count that numbers the Jetty trace
/// files and the count that names spike sockets. The composition root makes
/// one, so every [`Launcher`] of the run (both sides of a comparison) counts
/// on the same numbers and the trace folder is emptied once.
#[derive(Debug, Default)]
pub struct Launches {
    /// Jetty launches so far.
    jetty: Cell<usize>,
    /// Socket names handed out so far.
    sockets: Cell<usize>,
}

impl Launches {
    /// `target` as a [`Launch`] that counts on `self`.
    #[must_use]
    pub fn launcher<'a>(&'a self, target: &'a Target) -> Launcher<'a> {
        Launcher {
            target,
            launches: self,
        }
    }
}

/// A [`Target`] that launches on a run's [`Launches`].
#[derive(Debug, Clone, Copy)]
pub struct Launcher<'a> {
    target: &'a Target,
    launches: &'a Launches,
}

/// A terminal to measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Alacritty, the reference terminal.
    Alacritty {
        /// The `alacritty` binary (a path, or a bare name looked up on `PATH`).
        bin: PathBuf,
    },
    /// The v0 spike: a server owning the PTY plus a client window.
    Spike {
        /// The `spike-server` binary.
        server: PathBuf,
        /// The `spike_client` binary.
        client: PathBuf,
    },
    /// Jetty: a server owning the PTY plus a client window, run in a private
    /// XDG environment (see `jetty::jetty_env`) so a running Jetty is never
    /// touched, with the latency trace on. Their logs (stderr) go to the
    /// private root and are copied to `trace_dir` when the launch ends.
    Jetty {
        /// The `jetty-server` binary.
        server: PathBuf,
        /// The `jetty` client binary.
        client: PathBuf,
        /// Where each launch's logs are copied, as `jetty-<n>.log`, and its
        /// samples written, as `probe-<n>.log`; emptied at this process's
        /// first launch.
        trace_dir: PathBuf,
    },
    /// Any shell command that opens a terminal window and stays in the
    /// foreground until killed.
    Command(String),
}

impl Target {
    /// The preset called `name` (one of [`PRESETS`]), with binaries resolved
    /// under `repo_root`; `None` for an unknown name.
    ///
    /// `alacritty` uses [`BUNDLED_ALACRITTY`] if that file exists, else
    /// `alacritty` from `PATH`. `spike` and `jetty` use the release binaries
    /// whether or not they exist; [`check`](Self::check) reports missing ones.
    #[must_use]
    pub fn preset(name: &str, repo_root: &Path) -> Option<Self> {
        match name {
            "alacritty" => Some(alacritty::preset(repo_root)),
            "spike" => Some(spike::preset(repo_root)),
            "jetty" => Some(jetty::preset(repo_root)),
            _ => None,
        }
    }

    /// Runs `path` as the Alacritty binary when this is the `alacritty` preset
    /// and `path` is given; any other target, or `None`, is returned unchanged.
    #[must_use]
    pub fn with_alacritty(self, path: Option<&Path>) -> Self {
        match (self, path) {
            (Self::Alacritty { .. }, Some(bin)) => Self::Alacritty {
                bin: bin.to_path_buf(),
            },
            (target, _) => target,
        }
    }

    /// The preset called `spec`, or else `spec` as a shell command.
    #[must_use]
    pub fn parse(spec: &str, repo_root: &Path) -> Self {
        Self::preset(spec, repo_root).unwrap_or_else(|| Self::Command(spec.to_owned()))
    }

    /// A short name for messages: the preset name, or the command.
    #[must_use]
    pub fn label(&self) -> &str {
        match self {
            Self::Alacritty { .. } => "alacritty",
            Self::Spike { .. } => "spike",
            Self::Jetty { .. } => "jetty",
            Self::Command(cmd) => cmd,
        }
    }

    /// For the Alacritty preset, which binary runs and its version, as
    /// `alacritty binary: <path> (<version>)`: the preset falls back to
    /// `PATH`, so results should say which build was measured. Runs
    /// `<path> --version`. `None` for other targets.
    #[must_use]
    pub fn identify(&self) -> Option<String> {
        let Self::Alacritty { bin } = self else {
            return None;
        };
        Some(alacritty::identify(bin))
    }

    /// Checks that the target's binaries exist, so a missing build is
    /// reported before the screen-share dialog rather than after it.
    ///
    /// # Errors
    /// [`TargetError::AlacrittyNotFound`], [`TargetError::SpikeNotFound`] or
    /// [`TargetError::JettyNotFound`], whose messages say how to get the
    /// binary. A [`Target::Command`] is not checked (`sh` reports it).
    pub fn check(&self) -> Result<(), TargetError> {
        match self {
            Self::Alacritty { bin } => alacritty::check(bin),
            Self::Spike { server, client } => spike::check(server, client),
            Self::Jetty { server, client, .. } => jetty::check(server, client),
            Self::Command(_) => Ok(()),
        }
    }

    /// Starts the target, maximized if `maximized`.
    ///
    /// For the spike and Jetty this starts the server, waits until it listens
    /// (up to 5 s), then starts the client. Jetty runs in a private
    /// temporary directory that [`Running`] removes after it kills the
    /// children. If any step fails, children already
    /// started are killed before the error returns.
    ///
    /// `launches` numbers the launch's files and sockets.
    ///
    /// # Errors
    /// A [`TargetError`]: a child that will not start, a server that never
    /// listens or exits, or a failed file operation. A failed Jetty launch
    /// comes back as [`TargetError::JettyLaunch`], naming its logs.
    pub fn spawn(&self, launches: &Launches, maximized: bool) -> Result<Running, TargetError> {
        match self {
            Self::Alacritty { bin } => alacritty::spawn(bin, maximized),
            Self::Spike { server, client } => spike::spawn(launches, server, client, maximized),
            Self::Jetty {
                server,
                client,
                trace_dir,
            } => jetty::spawn(launches, server, client, trace_dir, maximized),
            Self::Command(cmd) => command::spawn(cmd),
        }
    }
}

impl Launch for Launcher<'_> {
    type Running = Running;

    fn label(&self) -> &str {
        self.target.label()
    }

    fn launch(&self, maximized: bool) -> Result<Running, TargetError> {
        self.target.spawn(self.launches, maximized)
    }
}

impl Alive for Running {
    fn check_alive(&mut self) -> Result<(), TargetError> {
        Running::check_alive(self)
    }

    /// Writes `samples` to this launch's probe log, one
    /// `injected=<ns> seen=<ns>` line each; a launch without a trace keeps
    /// nothing.
    fn record_samples(&mut self, samples: &[SampleTimes]) -> Result<(), TargetError> {
        self.trace
            .as_ref()
            .map_or(Ok(()), |trace| trace.record(samples))
    }

    fn stop(mut self) -> Result<(), TargetError> {
        self.shutdown()
    }
}

/// A started target. Dropping it kills and reaps every child, last started
/// first (a client before its server), with each child's whole process group.
pub struct Running {
    /// The started children, which each lead their process group.
    children: process::Children,
    /// A Jetty launch's trace: its logs, the file they are copied to, its
    /// probe log and its private root; `None` for targets without a trace.
    /// Finished by [`Running::shutdown`] after the children are killed.
    trace: Option<jetty::Trace>,
}

impl Running {
    /// Checks that no child has exited (a dead target means typed keys would
    /// go to some other window).
    ///
    /// # Errors
    /// [`TargetError::Exited`] naming the child and its exit status, or
    /// [`TargetError::Io`] if querying a child failed.
    pub fn check_alive(&mut self) -> Result<(), TargetError> {
        self.children.check_alive()
    }

    /// Kills and reaps every child, last started first, then finishes the
    /// Jetty trace: copies the logs out of the private root and removes it.
    /// Does each once: a second call, and the drop after it, do nothing.
    ///
    /// # Errors
    /// [`TargetError::CopyLogs`] if the copy failed; the children are gone
    /// either way, and a failed copy loses only the trace.
    fn shutdown(&mut self) -> Result<(), TargetError> {
        self.children.kill_all();
        // The trace copies the logs, then removes the private root.
        self.trace.take().map_or(Ok(()), jetty::Trace::finish)
    }
}

impl Drop for Running {
    /// Kills the children on every path. A launch stopped by
    /// [`Alive::stop`] has nothing left to do here; one that is dropped
    /// (a failed start, an early return) loses a failed log copy, as the
    /// error it is already returning names the file.
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_names() {
        let root = tempfile::tempdir().unwrap();
        assert!(Target::preset("alacritty", root.path()).is_some());
        assert!(Target::preset("spike", root.path()).is_some());
        assert!(Target::preset("nope", root.path()).is_none());
    }

    #[test]
    fn alacritty_preset_prefers_bundled_binary() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(
            Target::preset("alacritty", root.path()),
            Some(Target::Alacritty {
                bin: PathBuf::from("alacritty")
            })
        );
        let bundled = root.path().join(BUNDLED_ALACRITTY);
        std::fs::create_dir_all(bundled.parent().unwrap()).unwrap();
        std::fs::write(&bundled, b"").unwrap();
        assert_eq!(
            Target::preset("alacritty", root.path()),
            Some(Target::Alacritty { bin: bundled })
        );
    }

    #[test]
    fn explicit_alacritty_path_overrides_the_preset() {
        let root = tempfile::tempdir().unwrap();
        let pinned = Path::new("/pinned/alacritty");
        let preset = Target::preset("alacritty", root.path()).unwrap();
        assert_eq!(
            preset.clone().with_alacritty(Some(pinned)),
            Target::Alacritty {
                bin: pinned.to_path_buf()
            }
        );
        assert_eq!(preset.clone().with_alacritty(None), preset);
        let spike = Target::preset("spike", Path::new("/repo")).unwrap();
        assert_eq!(spike.clone().with_alacritty(Some(pinned)), spike);
    }

    #[test]
    fn spike_preset_points_at_release_binaries() {
        let root = Path::new("/repo");
        assert_eq!(
            Target::preset("spike", root),
            Some(Target::Spike {
                server: root.join("spike/target/release/spike-server"),
                client: root.join("spike/target/release/spike_client"),
            })
        );
    }

    #[test]
    fn jetty_preset_resolves_release_binaries() {
        let root = Path::new("/repo");
        let target = Target::preset("jetty", root).unwrap();
        assert_eq!(
            target,
            Target::Jetty {
                server: root.join("target/release/jetty-server"),
                client: root.join("target/release/jetty"),
                trace_dir: root.join("target/gate/latency-trace"),
            }
        );
        assert_eq!(target.label(), "jetty");
        assert!(PRESETS.contains(&"jetty"));
    }

    #[test]
    fn jetty_check_names_the_build_command() {
        let target = Target::Jetty {
            server: PathBuf::from("/nonexistent/jetty-server"),
            client: PathBuf::from("/nonexistent/jetty"),
            trace_dir: PathBuf::from("/nonexistent/trace"),
        };
        let err = target.check().unwrap_err();
        assert!(matches!(err, TargetError::JettyNotFound { .. }), "{err:?}");
        assert!(err.to_string().contains("build_release_apps"), "{err}");
    }

    #[test]
    fn parse_falls_back_to_command() {
        let root = Path::new("/repo");
        assert!(matches!(Target::parse("spike", root), Target::Spike { .. }));
        assert_eq!(
            Target::parse("foot -o x=y", root),
            Target::Command("foot -o x=y".into())
        );
    }

    #[test]
    fn only_alacritty_identifies_its_binary() {
        let root = Path::new("/repo");
        assert_eq!(Target::parse("spike", root).identify(), None);
        assert_eq!(Target::parse("foot", root).identify(), None);
        let missing = Target::Alacritty {
            bin: PathBuf::from("/nonexistent/alacritty"),
        };
        assert_eq!(
            missing.identify().as_deref(),
            Some("alacritty binary: /nonexistent/alacritty (not found)")
        );
    }
}
