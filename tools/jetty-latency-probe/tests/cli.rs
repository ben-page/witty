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
