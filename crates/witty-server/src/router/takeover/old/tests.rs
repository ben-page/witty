//! A waiting window's relaunch arguments.

use witty_protocol::{
    AttachTo, HandoffRequest, LaunchSpec, TerminalId, WireName, WirePath, WireText, WireVec,
    WorkspaceId,
};

use super::waiting_args;
use crate::router::test_support::{RouterHarness, config};

fn profile(name: &str) -> LaunchSpec {
    LaunchSpec {
        profile: WireName::cut(name),
        ..LaunchSpec::default()
    }
}

fn command(program: &str) -> LaunchSpec {
    LaunchSpec {
        command: WireVec::cut(vec![WireText::cut(program)]),
        ..LaunchSpec::default()
    }
}

fn new_workspace(cwd_from: Option<u64>, name: Option<&str>) -> AttachTo {
    AttachTo::NewWorkspace {
        cwd_from: cwd_from.map(TerminalId),
        name: name.map(WireName::cut),
    }
}

fn handoff(request: HandoffRequest) -> AttachTo {
    AttachTo::Handoff {
        request,
        activation_token: None,
    }
}

fn strs(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

/// A window that waited is relaunched as the launch it asked for, with flags every later build's client parses; a
/// plain attach as no target at all, so it reattaches plain.
#[test]
fn a_waiting_launch_is_relaunched_as_that_launch() {
    let p = profile("Claude Code here");
    assert_eq!(
        waiting_args(&new_workspace(None, None), None),
        strs(&["--new-workspace"])
    );
    assert_eq!(
        waiting_args(&new_workspace(Some(7), Some("release prep")), Some(&p)),
        strs(&[
            "--new-workspace",
            "--cwd-from",
            "7",
            "--profile",
            "Claude Code here",
            "--name",
            "release prep"
        ])
    );
    let request = HandoffRequest::NewWorkspace {
        cwd_from: Some(TerminalId(7)),
    };
    assert_eq!(
        waiting_args(&handoff(request), Some(&p)),
        strs(&[
            "--new-workspace",
            "--cwd-from",
            "7",
            "--profile",
            "Claude Code here"
        ])
    );
    let nine = WorkspaceId(9);
    let attach = strs(&["--attach-workspace", "9"]);
    assert_eq!(waiting_args(&AttachTo::Workspace(nine), None), attach);
    assert_eq!(
        waiting_args(&handoff(HandoffRequest::Workspace(nine)), None),
        attach
    );
    assert_eq!(
        waiting_args(&AttachTo::Default, Some(&p)),
        Vec::<String>::new()
    );
    assert_eq!(
        waiting_args(&handoff(HandoffRequest::Raise), None),
        Vec::<String>::new()
    );
    assert_eq!(
        waiting_args(&AttachTo::Overview, None),
        strs(&["--overview"])
    );
}

/// The client refuses id 0, a flag with no value, and `--profile` or `--name` without `--new-workspace`: nothing
/// written here is any of those, and a value that looks like a flag follows its flag, where the client reads it as
/// the value.
#[test]
fn a_relaunch_never_writes_what_the_client_refuses() {
    let overview = strs(&["--overview"]);
    let htop = command("htop");
    assert_eq!(
        waiting_args(&new_workspace(None, None), Some(&htop)),
        overview
    );
    assert_eq!(waiting_args(&AttachTo::Default, Some(&htop)), overview);
    assert_eq!(
        waiting_args(&new_workspace(Some(0), None), None),
        strs(&["--new-workspace"])
    );
    assert_eq!(
        waiting_args(&AttachTo::Workspace(WorkspaceId(0)), None),
        overview
    );
    assert_eq!(
        waiting_args(&handoff(HandoffRequest::Workspace(WorkspaceId(0))), None),
        overview
    );
    assert_eq!(
        waiting_args(&new_workspace(None, Some("  release prep  ")), None),
        strs(&["--new-workspace", "--name", "  release prep  "])
    );
    assert_eq!(
        waiting_args(&new_workspace(None, Some("   ")), Some(&profile(""))),
        strs(&["--new-workspace"])
    );
    assert_eq!(
        waiting_args(
            &new_workspace(None, Some("-h")),
            Some(&profile("--overview"))
        ),
        strs(&["--new-workspace", "--profile", "--overview", "--name", "-h"])
    );
}

/// A launch that waited on a handoff is relaunched as that launch, through the router's own close.
#[test]
fn a_launch_waiting_on_a_handoff_is_relaunched_as_that_launch() {
    let exe = WirePath::new("/opt/new/witty").expect("a path");
    let mut h = RouterHarness::new(config());
    h.attach(1, AttachTo::Default);
    h.r.takeover.set_paused();
    h.attach_launching(2, new_workspace(None, None), profile("Claude Code here"));
    assert!(h.sent(2).is_empty(), "it waits");
    h.r.relaunch_windows(&exe, true);
    assert_eq!(
        h.relaunch_args(2),
        Some(strs(&["--new-workspace", "--profile", "Claude Code here"]))
    );
}
