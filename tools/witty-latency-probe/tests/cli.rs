//! The binary's command line, run for real. Every run has a dead session bus and a temporary state directory, so
//! the screencast portal can never open and no dialog can reach a desktop; these tests all end before the screencast
//! or at its failure.

#![cfg(target_os = "linux")]

use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use anyhow::Context;

/// The probe with a dead bus, `state` as its state directory, and stdin null.
fn probe(state: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_latency-probe"));
    cmd.args(args)
        .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent/bus")
        .env("XDG_STATE_HOME", state)
        .stdin(Stdio::null());
    cmd
}

fn run(args: &[&str]) -> anyhow::Result<(Output, String)> {
    let state = tempfile::tempdir()?;
    let out = probe(state.path(), args).output()?;
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    Ok((out, stderr))
}

#[test]
fn a_mistyped_target_is_refused_before_the_screencast() -> anyhow::Result<()> {
    let (out, stderr) = run(&["compare", "alacrity", "cmd:true"])?;
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("unknown target `alacrity`"), "{stderr}");
    assert!(!stderr.contains("screencast"), "{stderr}");
    Ok(())
}

#[test]
fn a_closed_stdout_is_not_a_panic() -> anyhow::Result<()> {
    let state = tempfile::tempdir()?;
    let (reader, writer) = std::io::pipe()?;
    drop(reader);
    let out = probe(state.path(), &["compare", "alacrity", "cmd:true"])
        .stdout(writer)
        .stderr(Stdio::piped())
        .output()?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(!stderr.contains("panicked"), "{stderr}");
    Ok(())
}

#[test]
fn a_bad_csv_path_fails_before_the_screencast() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let csv = tmp.path().join("missing/x.csv");
    let csv = csv.to_str().context("a utf-8 path")?;
    let (out, stderr) = run(&["run", "--cmd", "true", "--csv", csv])?;
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("creating"), "{stderr}");
    assert!(!stderr.contains("screencast"), "{stderr}");
    Ok(())
}

#[test]
fn a_failed_run_leaves_an_existing_csv_alone() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let csv = tmp.path().join("x.csv");
    fs::write(&csv, "old")?;
    let csv_arg = csv.to_str().context("a utf-8 path")?;
    let (out, stderr) = run(&["run", "--cmd", "true", "--csv", csv_arg])?;
    // The dead bus stops the screencast, which is the failure under test.
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("screencast"), "{stderr}");
    assert_eq!(fs::read_to_string(&csv)?, "old");
    let names: Vec<_> = fs::read_dir(tmp.path())?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<Result<_, _>>()?;
    assert_eq!(names, ["x.csv"], "the temp file was left behind");
    Ok(())
}

#[test]
fn a_csv_path_that_is_a_directory_fails_before_the_screencast() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path().join("out");
    fs::create_dir(&dir)?;
    let dir_arg = dir.to_str().context("a utf-8 path")?;
    let (out, stderr) = run(&["run", "--cmd", "true", "--csv", dir_arg])?;
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains(dir_arg), "{stderr}");
    assert!(!stderr.contains("screencast"), "{stderr}");
    Ok(())
}

#[test]
fn a_csv_path_without_a_file_name_fails_before_the_screencast() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    // Neither can be created by a rename: `new` does not exist, so it is no folder either.
    for path in ["new/", "new/."] {
        let csv = format!("{}/{path}", tmp.path().display());
        let (out, stderr) = run(&["run", "--cmd", "true", "--csv", &csv])?;
        assert_eq!(out.status.code(), Some(2), "{stderr}");
        assert!(
            stderr.contains(&format!("{csv} does not name a file")),
            "{stderr}"
        );
        assert!(!stderr.contains("screencast"), "{stderr}");
    }
    Ok(())
}

/// Kills and reaps the child when dropped, so a failed assertion leaves no probe running.
struct Reaped(std::process::Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A signal during the share dialog ends the probe without drops, so the CSV's real temp file must not exist yet.
#[test]
fn a_signal_during_the_dialog_leaves_no_temp_file() -> anyhow::Result<()> {
    use std::os::unix::net::UnixListener;
    use std::sync::mpsc;
    use std::time::Duration;

    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    // A bus that accepts and never answers: the probe sits in the portal step.
    let bus_dir = tempfile::tempdir()?;
    let socket = bus_dir.path().join("bus");
    let listener = UnixListener::bind(&socket)?;
    let (connected_tx, connected_rx) = mpsc::channel();
    std::thread::spawn(move || {
        // The stream travels with the message, so the connection stays open until the test ends.
        if let Ok((stream, _)) = listener.accept() {
            let _ = connected_tx.send(stream);
        }
    });

    let out_dir = tempfile::tempdir()?;
    let csv = out_dir.path().join("x.csv");
    let csv_arg = csv.to_str().context("a utf-8 path")?;
    let state = tempfile::tempdir()?;
    let mut cmd = probe(state.path(), &["run", "--cmd", "true", "--csv", csv_arg]);
    cmd.env(
        "DBUS_SESSION_BUS_ADDRESS",
        format!("unix:path={}", socket.display()),
    )
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    let mut child = Reaped(cmd.spawn()?);

    let _held = connected_rx
        .recv_timeout(Duration::from_secs(30))
        .context("the probe never reached the portal")?;
    let pid = rustix::process::Pid::from_child(&child.0);
    let pidfd = rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())?;
    rustix::process::kill_process(pid, rustix::process::Signal::TERM)?;
    // A probe that ignores the signal fails here; `Reaped` still kills and reaps it.
    let mut fds = [PollFd::new(&pidfd, PollFlags::IN)];
    let bound = Timespec {
        tv_sec: 30,
        tv_nsec: 0,
    };
    anyhow::ensure!(
        poll(&mut fds, Some(&bound))? == 1,
        "the probe ignored SIGTERM for 30 s"
    );
    let status = child.0.wait()?;
    assert!(!status.success(), "{status:?}");

    let names: Vec<_> = fs::read_dir(out_dir.path())?
        .map(|e| e.map(|e| e.file_name()))
        .collect::<Result<_, _>>()?;
    assert!(names.is_empty(), "left behind: {names:?}");
    Ok(())
}
