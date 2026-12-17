//! The `witty` executable's command line. These tests also make `cargo test --workspace` build the `witty` binary,
//! which `apps/server/tests` (take-over and upgrade) need beside `witty-server`: cargo builds a package's binaries
//! for its integration tests. Every run is sandboxed (own runtime, state and config folders, no display), and
//! `--help` and a bad argument end in the parser, before any window, connection or server start.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::process::{Command, Output};

fn witty(arg: &str) -> Output {
    let tmp = tempfile::tempdir().expect("tempdir");
    Command::new(env!("CARGO_BIN_EXE_witty"))
        .arg(arg)
        .env("XDG_RUNTIME_DIR", tmp.path().join("run"))
        .env("XDG_STATE_HOME", tmp.path().join("state"))
        .env("XDG_CONFIG_HOME", tmp.path().join("config"))
        .env("HOME", tmp.path())
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .env_remove("WITTY_LOG")
        .stdin(std::process::Stdio::null())
        .output()
        .expect("run witty")
}

#[test]
fn help_prints_the_usage_and_succeeds() {
    let out = witty("--help");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{:?}: {stdout}", out.status);
    assert!(stdout.starts_with("usage: witty"), "{stdout}");
}

#[test]
fn an_unknown_flag_fails_with_the_usage() {
    let out = witty("--no-such-flag");
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success(), "{:?}", out.status);
    assert!(stderr.contains("unknown argument"), "{stderr}");
    assert!(stderr.contains("usage: witty"), "{stderr}");
}
