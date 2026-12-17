//! The Witty target: a server owning the PTY plus a client window, run in a
//! private XDG environment with the latency trace on.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{self, Write as _};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use crate::measure::SampleTimes;

use super::process::{Children, CommandLine, path_socket_listening};
use super::{Launches, Running, SHELL, Target, TargetError};

/// The Witty server's release binary, relative to the repository root.
const WITTY_SERVER: &str = "target/release/witty-server";
/// The Witty client's release binary, relative to the repository root.
const WITTY_CLIENT: &str = "target/release/witty";
/// How the Witty binaries are built for a measurement: each app alone, as shipped.
pub(super) const WITTY_BUILD: &str = "scripts/perf-latency.sh, which builds each app alone (build_release_apps in scripts/bench-common.sh)";

/// The server's socket, relative to the private root (under its `run`).
const WITTY_SOCKET: &str = "run/witty/server.sock";
/// The server's and the client's logs (their stderr), relative to the
/// private root.
const WITTY_LOGS: [&str; 2] = ["server.log", "client.log"];
/// Where each Witty launch's logs are copied, as `witty-<n>.log` (server
/// first, then client), relative to the repository root: they hold the
/// latency trace. The probe writes that launch's samples beside it, as
/// `probe-<n>.log`; `scripts/latency-split.sh --probe probe-<n>.log
/// witty-<n>.log` joins the two into a per-key waterfall.
const WITTY_TRACE_DIR: &str = "target/gate/latency-trace";

impl Launches {
    /// The next Witty launch's files ([`trace_logs`]): the file its logs are
    /// copied to, and its probe log; `<n>` counts Witty launches of this
    /// run. The first launch empties `trace_dir`, so it holds one run's
    /// launches only.
    ///
    /// # Errors
    /// [`TargetError::Io`] if the folder cannot be emptied or created.
    fn next_trace_logs(&self, trace_dir: &Path) -> Result<(PathBuf, PathBuf), TargetError> {
        let n = self.witty.get() + 1;
        self.witty.set(n);
        if n == 1 {
            match std::fs::remove_dir_all(trace_dir) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => {
                    return Err(TargetError::io("emptying the trace folder")(e));
                }
                _ => {}
            }
        }
        std::fs::create_dir_all(trace_dir).map_err(TargetError::io("creating the trace folder"))?;
        Ok(trace_logs(trace_dir, n))
    }
}

/// `witty-server` in the foreground.
fn witty_server_line(server: &Path) -> CommandLine {
    CommandLine::new(server, &["--foreground"])
}

/// The Witty client, optionally maximized. Never `--foreground-server`: the
/// probe starts (and later kills) the server itself.
fn witty_client_line(client: &Path, maximized: bool) -> CommandLine {
    let mut args = Vec::new();
    if maximized {
        args.push("--maximized");
    }
    CommandLine::new(client, &args)
}

/// The environment (names and values) a Witty process runs with under the
/// private `root`: its own runtime, state and config directories, so the
/// owner's Witty server and settings are never reached; no tray helper; and
/// the latency trace on.
///
/// The one value outside `root` is `WAYLAND_DISPLAY`, the compositor's
/// socket. The private `XDG_RUNTIME_DIR` hides the real one, so a relative
/// `wayland_display` is made absolute against `runtime_dir` (the real
/// runtime directory); an absolute one is kept. With no display, or a
/// relative one and no `runtime_dir`, it is left out.
fn witty_env(
    root: &Path,
    wayland_display: Option<&OsStr>,
    runtime_dir: Option<&OsStr>,
) -> Vec<(OsString, OsString)> {
    let mut env = vec![
        ("XDG_RUNTIME_DIR".into(), root.join("run").into_os_string()),
        ("XDG_STATE_HOME".into(), root.join("state").into_os_string()),
        ("XDG_CONFIG_HOME".into(), root.join("cfg").into_os_string()),
        // The tray helper reaches the session bus through `DBUS_SESSION_BUS_ADDRESS`, which the private
        // runtime directory does not hide: it would add a second icon to the owner's tray.
        ("WITTY_TRAY".into(), "0".into()),
        // The latency split trace: the server and client log their stamps (see `WITTY_TRACE_DIR`).
        ("WITTY_LATENCY_TRACE".into(), "1".into()),
    ];
    let display = wayland_display.map(Path::new).and_then(|d| {
        if d.is_absolute() {
            Some(d.to_path_buf())
        } else {
            runtime_dir.map(|dir| Path::new(dir).join(d))
        }
    });
    if let Some(display) = display {
        env.push(("WAYLAND_DISPLAY".into(), display.into_os_string()));
    }
    env
}

/// Launch `n`'s two files in `trace_dir`: `witty-<n>.log` (its server and
/// client logs) and `probe-<n>.log` (the probe's samples, which
/// `scripts/latency-split.sh --probe` joins with it).
fn trace_logs(trace_dir: &Path, n: usize) -> (PathBuf, PathBuf) {
    (
        trace_dir.join(format!("witty-{n}.log")),
        trace_dir.join(format!("probe-{n}.log")),
    )
}

/// Writes the `logs` that exist, in order, into `to` (replacing it), creating
/// its directory.
fn copy_launch_logs(logs: &[PathBuf], to: &Path) -> io::Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut out = File::create(to)?;
    for log in logs {
        match File::open(log) {
            Ok(mut f) => {
                io::copy(&mut f, &mut out)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// The settings file that makes Witty's terminals run [`SHELL`].
fn witty_config_toml() -> String {
    format!("shell = {SHELL:?}\n")
}

/// Creates the private directories under `root` and the settings file.
fn prepare_witty_root(root: &Path) -> Result<(), TargetError> {
    let prepare = || -> io::Result<()> {
        let run = root.join("run");
        std::fs::create_dir_all(&run)?;
        // The server refuses a runtime directory others can use.
        std::fs::set_permissions(&run, std::fs::Permissions::from_mode(0o700))?;
        std::fs::create_dir_all(root.join("state"))?;
        let cfg = root.join("cfg/witty");
        std::fs::create_dir_all(&cfg)?;
        std::fs::write(cfg.join("config.toml"), witty_config_toml())
    };
    prepare().map_err(TargetError::io("preparing Witty's private directory"))
}

/// A Witty launch's trace: its logs in the private root and the file they
/// are copied to, its probe log, and the private root itself.
pub(super) struct Trace {
    /// Witty's logs in the private root, server first.
    logs: Vec<PathBuf>,
    /// The file the logs are copied to once the children are gone
    /// (`witty-<n>.log`).
    copy_to: PathBuf,
    /// Where the probe's samples for this launch go (`probe-<n>.log`, beside
    /// the launch's `witty-<n>.log`).
    sample_log: PathBuf,
    /// Witty's private directory. [`Trace::finish`] removes it after the
    /// copy, and `Running::shutdown` finishes the trace only after killing
    /// the children that use it.
    private_root: tempfile::TempDir,
}

impl Trace {
    /// Writes `samples` to this launch's probe log, one
    /// `injected=<ns> seen=<ns>` line each.
    ///
    /// # Errors
    /// [`TargetError::SampleLog`] naming the probe log.
    pub(super) fn record(&self, samples: &[SampleTimes]) -> Result<(), TargetError> {
        let log = &self.sample_log;
        let write = || -> io::Result<()> {
            let mut out = io::BufWriter::new(File::create(log)?);
            for sample in samples {
                writeln!(out, "{sample}")?;
            }
            out.flush()
        };
        write().map_err(|source| TargetError::SampleLog {
            path: log.clone(),
            source,
        })
    }

    /// Copies the logs into `copy_to`, then removes the private root. Call
    /// it once the children that write the logs are gone.
    ///
    /// # Errors
    /// [`TargetError::CopyLogs`] if the copy failed; the root is removed
    /// either way, and a failed copy loses only the trace.
    pub(super) fn finish(self) -> Result<(), TargetError> {
        let Self {
            logs,
            copy_to,
            sample_log: _,
            private_root,
        } = self;
        // Before the private root goes.
        let copied = copy_launch_logs(&logs, &copy_to).map_err(|source| TargetError::CopyLogs {
            to: copy_to,
            source,
        });
        drop(private_root);
        copied
    }
}

/// The preset: the release binaries under `repo_root`, whether or not they
/// exist, and the trace folder under it.
pub(super) fn preset(repo_root: &Path) -> Target {
    Target::Witty {
        server: repo_root.join(WITTY_SERVER),
        client: repo_root.join(WITTY_CLIENT),
        trace_dir: repo_root.join(WITTY_TRACE_DIR),
    }
}

/// Checks that both binaries exist.
///
/// # Errors
/// [`TargetError::WittyNotFound`] if either is not a file.
pub(super) fn check(server: &Path, client: &Path) -> Result<(), TargetError> {
    if !server.is_file() || !client.is_file() {
        return Err(TargetError::WittyNotFound {
            server: server.to_path_buf(),
            client: client.to_path_buf(),
        });
    }
    Ok(())
}

/// Starts the server in a private temporary root, waits until it listens
/// (up to 5 s), then starts the client, maximized if `maximized`. The root
/// is prepared before the launch takes its number from `launches`, so a
/// launch that fails there takes none.
///
/// # Errors
/// A [`TargetError`]: a failed file operation, or, once the launch has its
/// number, [`TargetError::WittyLaunch`] naming its `witty-<n>.log` in
/// `trace_dir` (and a failed copy of the logs there). Children already
/// started are killed first.
pub(super) fn spawn(
    launches: &Launches,
    server: &Path,
    client: &Path,
    trace_dir: &Path,
    maximized: bool,
) -> Result<Running, TargetError> {
    // Removed on an early return here, and after the children are killed
    // once `running` holds it.
    let private_root =
        tempfile::TempDir::new().map_err(TargetError::io("creating Witty's private directory"))?;
    let root = private_root.path().to_path_buf();
    let env = witty_env(
        &root,
        std::env::var_os("WAYLAND_DISPLAY").as_deref(),
        std::env::var_os("XDG_RUNTIME_DIR").as_deref(),
    );
    prepare_witty_root(&root)?;
    let logs = WITTY_LOGS.map(|name| root.join(name));
    let (copy_to, sample_log) = launches.next_trace_logs(trace_dir)?;
    let mut running = Running {
        children: Children::default(),
        trace: Some(Trace {
            logs: logs.to_vec(),
            copy_to: copy_to.clone(),
            sample_log,
            private_root,
        }),
    };
    let socket = root.join(WITTY_SOCKET);
    let [server_log, client_log] = &logs;
    // The private root goes when `running` shuts down, after the logs
    // are copied to `copy_to`: a failure names that file.
    running
        .children
        .start(
            "witty-server",
            &witty_server_line(server),
            &env,
            Some(server_log),
        )
        .and_then(|()| {
            running.children.wait_for_socket("witty-server", |table| {
                path_socket_listening(table, &socket)
            })
        })
        .and_then(|()| {
            let client_line = witty_client_line(client, maximized);
            running
                .children
                .start("witty", &client_line, &env, Some(client_log))
        })
        .map_err(|source| TargetError::WittyLaunch {
            log: copy_to.clone(),
            // The logs are copied now, so a failed copy is told
            // here: the drop that would do it cannot report.
            copy: running.shutdown().err().map(Box::new),
            source: Box::new(source),
        })?;
    Ok(running)
}

#[cfg(test)]
mod tests;
