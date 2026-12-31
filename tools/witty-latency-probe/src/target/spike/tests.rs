//! Tests of the spike target.

use std::os::linux::net::SocketAddrExt as _;
use std::os::unix::net::{SocketAddr, UnixListener};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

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
    let not_found =
        |result: Result<(), TargetError>| matches!(result, Err(TargetError::SpikeNotFound { .. }));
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

/// A script that ignores its arguments and stops until it is killed; its
/// command line holds `dir`. It starts no process of its own: a fork has its
/// parent's command line until it runs a program, and would count as one more
/// here. Written by a child `sh`, so this process never holds a writable
/// descriptor of a file it runs (a fork on another test thread would
/// make the run fail with ETXTBSY).
fn script(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let status = Command::new("sh")
        .args([
            "-c",
            r#"printf '#!/bin/sh\nkill -STOP $$\n' > "$1" && chmod +x "$1""#,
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
    // The name production code hands the launch whose counter starts at `n`.
    let scratch = Launches::default();
    scratch.sockets.set(n);
    let addr = SocketAddr::from_abstract_name(scratch.socket_name()).unwrap();
    UnixListener::bind_addr(&addr).unwrap()
}

/// Pids of the processes whose command line holds `dir`. A process that
/// exits during the scan, or whose command line cannot be read, is skipped;
/// an unreadable `/proc` panics, so a scan that saw nothing cannot pass.
fn processes_running_from(dir: &Path) -> Vec<u32> {
    let needle = dir.as_os_str().as_encoded_bytes();
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read(format!("/proc/{pid}/cmdline"))
                .is_ok_and(|cmdline| cmdline.windows(needle.len()).any(|w| w == needle))
        })
        .collect()
}

/// Bounds a wait that only a hang makes long.
const HANG: Duration = Duration::from_secs(30);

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
    // Both children run: the server, and the client started after it. A
    // started child's command line is empty for a moment: the kernel closes
    // the pipe `Command::spawn` waits on before it fills the line in (#839).
    let deadline = Instant::now() + HANG;
    let mut pids = processes_running_from(dir.path());
    while pids.len() < 2 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
        pids = processes_running_from(dir.path());
    }
    assert_eq!(pids.len(), 2, "{pids:?}");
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
