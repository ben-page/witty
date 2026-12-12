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
    use super::super::Launches;
    use super::super::test_support::strings;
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
}
