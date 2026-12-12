//! The spike target: a server owning the PTY plus a client window.

use std::path::Path;

use super::process::{Children, CommandLine, socket_listed};
use super::{Launches, Running, SHELL, Target, TargetError};

/// The spike server's release binary, relative to the repository root.
const SPIKE_SERVER: &str = "spike/target/release/spike-server";
/// The spike client's release binary, relative to the repository root.
const SPIKE_CLIENT: &str = "spike/target/release/spike_client";

impl Launches {
    /// A socket name no other spawn (in this or another probe process) uses.
    fn socket_name(&self) -> String {
        let n = self.sockets.get();
        self.sockets.set(n + 1);
        format!("latency-probe-{}-{n}", std::process::id())
    }
}

/// The spike server on `socket`, running [`SHELL`].
fn spike_server_line(server: &Path, socket: &str) -> CommandLine {
    let mut args = vec!["--socket", socket, "--"];
    args.extend(SHELL);
    CommandLine::new(server, &args)
}

/// The spike client connecting to `socket`, optionally maximized.
fn spike_client_line(client: &Path, socket: &str, maximized: bool) -> CommandLine {
    let mut args = vec!["--connect", socket];
    if maximized {
        args.push("--maximized");
    }
    CommandLine::new(client, &args)
}

/// The preset: the release binaries under `repo_root`, whether or not they exist.
pub(super) fn preset(repo_root: &Path) -> Target {
    Target::Spike {
        server: repo_root.join(SPIKE_SERVER),
        client: repo_root.join(SPIKE_CLIENT),
    }
}

/// Checks that both binaries exist.
///
/// # Errors
/// [`TargetError::SpikeNotFound`] if either is not a file.
pub(super) fn check(server: &Path, client: &Path) -> Result<(), TargetError> {
    if server.is_file() && client.is_file() {
        Ok(())
    } else {
        Err(TargetError::SpikeNotFound {
            server: server.to_path_buf(),
            client: client.to_path_buf(),
        })
    }
}

/// Starts the server, waits until it listens (up to 5 s), then starts the
/// client, maximized if `maximized`. The launch takes a socket name from
/// `launches` first, so a failed launch still counts.
///
/// # Errors
/// A [`TargetError`]: a child that will not start, or a server that never
/// listens or exits. Children already started are killed first.
pub(super) fn spawn(
    launches: &Launches,
    server: &Path,
    client: &Path,
    maximized: bool,
) -> Result<Running, TargetError> {
    let mut running = Running {
        children: Children::default(),
        trace_copy: None,
        sample_log: None,
        private_root: None,
    };
    let socket = launches.socket_name();
    let server_line = spike_server_line(server, &socket);
    running
        .children
        .start("spike-server", &server_line, &[], None)?;
    // Dropping `running` on an early return kills the server.
    running
        .children
        .wait_for_socket("spike-server", |table| socket_listed(table, &socket))?;
    running.children.start(
        "spike_client",
        &spike_client_line(client, &socket, maximized),
        &[],
        None,
    )?;
    Ok(running)
}

#[cfg(test)]
mod tests {
    use std::os::linux::net::SocketAddrExt as _;
    use std::os::unix::net::{SocketAddr, UnixListener};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    use super::super::test_support::strings;
    use super::super::{Launches, TargetError};
    use super::*;

    #[test]
    fn spike_server_runs_cat_on_the_socket() {
        let line = spike_server_line(Path::new("/s/spike-server"), "sock-1");
        assert_eq!(
            strings(&line),
            [
                "/s/spike-server",
                "--socket",
                "sock-1",
                "--",
                "sh",
                "-c",
                "clear; exec cat > /dev/null",
            ]
        );
    }

    #[test]
    fn spike_client_connects_and_maximizes_on_request() {
        let client = Path::new("/s/spike_client");
        assert_eq!(
            strings(&spike_client_line(client, "sock-1", true)),
            ["/s/spike_client", "--connect", "sock-1", "--maximized"]
        );
        assert_eq!(
            strings(&spike_client_line(client, "sock-1", false)),
            ["/s/spike_client", "--connect", "sock-1"]
        );
    }

    #[test]
    fn socket_names_are_unique() {
        let launches = Launches::default();
        assert_ne!(launches.socket_name(), launches.socket_name());
    }

    #[test]
    fn spike_check_wants_both_binaries() {
        let dir = tempfile::tempdir().unwrap();
        let server = dir.path().join("spike-server");
        let client = dir.path().join("spike_client");
        let not_found = |result: Result<(), TargetError>| {
            matches!(result, Err(TargetError::SpikeNotFound { .. }))
        };
        assert!(not_found(check(&server, &client)));
        // One binary is not enough, whichever it is.
        std::fs::write(&server, b"").unwrap();
        assert!(not_found(check(&server, &client)));
        std::fs::remove_file(&server).unwrap();
        std::fs::write(&client, b"").unwrap();
        assert!(not_found(check(&server, &client)));
        std::fs::write(&server, b"").unwrap();
        assert!(check(&server, &client).is_ok());
    }

    /// A script that ignores its arguments and sleeps; its command line holds
    /// `dir`. Written by a child `sh`, so this process never holds a writable
    /// descriptor of a file it runs (a fork on another test thread would
    /// make the run fail with ETXTBSY).
    fn script(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        let status = Command::new("sh")
            .args([
                "-c",
                r#"printf '#!/bin/sh\nsleep 30\n' > "$1" && chmod +x "$1""#,
                "sh",
            ])
            .arg(&path)
            .status()
            .unwrap();
        assert!(status.success());
        path
    }

    /// Binds the abstract socket the launch numbered `n` will wait for, so
    /// `/proc/net/unix` lists it as listening.
    fn listen_as_launch(n: usize) -> UnixListener {
        let name = format!("latency-probe-{}-{n}", std::process::id());
        let addr = SocketAddr::from_abstract_name(name).unwrap();
        UnixListener::bind_addr(&addr).unwrap()
    }

    /// Pids of the processes whose command line holds `dir`. A process that
    /// exits during the scan, or whose command line cannot be read, is skipped.
    fn processes_running_from(dir: &Path) -> Vec<u32> {
        let needle = dir.as_os_str().as_encoded_bytes();
        let Ok(entries) = std::fs::read_dir("/proc") else {
            return Vec::new();
        };
        entries
            .flatten()
            .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
            .filter(|pid| {
                std::fs::read(format!("/proc/{pid}/cmdline"))
                    .is_ok_and(|cmdline| cmdline.windows(needle.len()).any(|w| w == needle))
            })
            .collect()
    }

    #[test]
    fn a_spike_launch_starts_the_client_once_the_server_listens() {
        let dir = tempfile::tempdir().unwrap();
        let server = script(dir.path(), "server.sh");
        let client = script(dir.path(), "client.sh");
        let launches = Launches::default();
        launches.sockets.set(7000);
        let _listener = listen_as_launch(7000);
        let mut running = spawn(&launches, &server, &client, false).unwrap();
        running.check_alive().unwrap();
        // Both children run: the server, and the client started after it.
        assert_eq!(processes_running_from(dir.path()).len(), 2);
        drop(running);
        assert_eq!(processes_running_from(dir.path()), Vec::<u32>::new());
    }

    #[test]
    fn a_failed_spike_client_takes_its_server_down() {
        let dir = tempfile::tempdir().unwrap();
        let server = script(dir.path(), "server.sh");
        let launches = Launches::default();
        launches.sockets.set(7001);
        let _listener = listen_as_launch(7001);
        let err = spawn(
            &launches,
            &server,
            Path::new("/nonexistent/spike_client"),
            false,
        )
        .err()
        .unwrap();
        assert!(
            matches!(&err, TargetError::Spawn { name, .. } if name == "spike_client"),
            "{err:?}"
        );
        // `kill_all` reaped the server (the direct child) before `spawn` returned.
        assert_eq!(processes_running_from(dir.path()), Vec::<u32>::new());
    }
}
