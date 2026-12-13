use super::*;

pub(crate) fn parse(v: &[&str]) -> anyhow::Result<Args> {
    parse_args(v.iter().map(|s| (*s).to_owned()))
}

#[test]
fn parses_debug_options() {
    let a = parse(&[
        "--foreground-server",
        "--screenshot",
        "out.png",
        "1500",
        "--debug-action",
        "split_right",
    ])
    .unwrap();
    assert!(a.foreground_server);
    assert_eq!(
        a.screenshot,
        Some((PathBuf::from("out.png"), Duration::from_millis(1500)))
    );
    assert_eq!(a.debug_actions, vec![Action::SplitRight]);
}

#[test]
fn parses_the_hidden_grid_option() {
    assert_eq!(parse(&["--grid", "103x28"]).unwrap().grid, Some((103, 28)));
    assert_eq!(parse(&[]).unwrap().grid, None);
    for bad in ["103", "x28", "103x", "0x28", "103x0", "1001x5", "axb"] {
        assert!(parse(&["--grid", bad]).is_err(), "{bad}");
    }
    assert!(parse(&["--grid"]).is_err());
}

#[test]
fn parses_maximized() {
    assert!(parse(&["--maximized"]).unwrap().maximized);
    assert!(!parse(&[]).unwrap().maximized);
}

#[test]
fn parses_attach_workspace() {
    assert_eq!(
        parse(&["--attach-workspace", "7"]).unwrap().attach,
        AttachTo::Workspace(7.into())
    );
    assert_eq!(parse(&[]).unwrap().attach, AttachTo::Default);
    for bad in ["0", "x", "-1", ""] {
        assert!(parse(&["--attach-workspace", bad]).is_err(), "{bad:?}");
    }
    assert!(parse(&["--attach-workspace"]).is_err());
}

#[test]
fn parses_new_workspace() {
    assert_eq!(
        parse(&["--new-workspace"]).unwrap().attach,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: None
        }
    );
    assert_eq!(
        parse(&["--new-workspace", "--cwd-from", "9"])
            .unwrap()
            .attach,
        AttachTo::NewWorkspace {
            cwd_from: Some(9.into()),
            name: None,
        }
    );
    assert_eq!(
        parse(&["--cwd-from", "9", "--new-workspace"])
            .unwrap()
            .attach,
        AttachTo::NewWorkspace {
            cwd_from: Some(9.into()),
            name: None,
        }
    );
    for bad in ["0", "x", "-1", ""] {
        assert!(
            parse(&["--new-workspace", "--cwd-from", bad]).is_err(),
            "{bad:?}"
        );
    }
    assert!(parse(&["--new-workspace", "--cwd-from"]).is_err());
    assert!(
        parse(&["--cwd-from", "9"]).is_err(),
        "needs --new-workspace"
    );
    for both in [
        &["--new-workspace", "--attach-workspace", "7"][..],
        &["--attach-workspace", "7", "--new-workspace"][..],
    ] {
        assert!(parse(both).is_err(), "{both:?}");
    }
}

#[test]
fn parses_the_workspace_name() {
    assert_eq!(
        parse(&["--new-workspace", "--name", "release prep"])
            .unwrap()
            .attach,
        AttachTo::NewWorkspace {
            cwd_from: None,
            name: Some(WireName::cut("release prep"))
        }
    );
    assert!(parse(&["--name", "x"]).is_err(), "needs --new-workspace");
    assert!(parse(&["--new-workspace", "--name"]).is_err());
    assert!(parse(&["--overview", "--name", "x"]).is_err());
}

#[test]
fn parses_profile() {
    let a = parse(&["--new-workspace", "--profile", "Claude Code here"]).unwrap();
    assert_eq!(a.profile.as_deref(), Some("Claude Code here"));
    assert_eq!(parse(&["--new-workspace"]).unwrap().profile, None);
    assert_eq!(
        parse(&["--profile", "x"])
            .err()
            .map(|e| e.to_string())
            .as_deref(),
        Some("--profile needs --new-workspace"),
        "the message spells the flags as before"
    );
    assert!(parse(&["--new-workspace", "--profile"]).is_err());
}

#[test]
fn parses_overview() {
    let a = parse(&["--overview"]).unwrap();
    assert_eq!(a.attach, AttachTo::Overview);
    assert_eq!(a.overview, Some(OverviewRequest::Show));
    let a = parse(&["--overview", "--confirm-quit-all"]).unwrap();
    assert_eq!(a.attach, AttachTo::Overview);
    assert_eq!(a.overview, Some(OverviewRequest::ConfirmQuitAll));
    let a = parse(&["--confirm-quit-all", "--overview"]).unwrap();
    assert_eq!(a.overview, Some(OverviewRequest::ConfirmQuitAll));
    assert_eq!(parse(&[]).unwrap().overview, None);
    assert!(
        parse(&["--confirm-quit-all"]).is_err(),
        "--confirm-quit-all needs --overview"
    );
}

#[test]
fn overview_excludes_attach_options() {
    for bad in [
        &["--overview", "--attach-workspace", "7"][..],
        &["--attach-workspace", "7", "--overview"][..],
        &["--overview", "--new-workspace"][..],
        &["--new-workspace", "--overview"][..],
        &["--overview", "--new-workspace", "--cwd-from", "9"][..],
        &["--overview", "--new-workspace", "--profile", "x"][..],
        &["--overview", "--cwd-from", "9"][..],
        &["--cwd-from", "9", "--overview"][..],
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn help_is_a_result_not_an_exit() {
    for ok in [
        &["--help"][..],
        &["-h"][..],
        &["--maximized", "--help"][..],
        &["--screenshot", "x.png", "5", "-h", "--foreground-server"][..],
    ] {
        assert!(parse(ok).expect("parses").help, "{ok:?}");
    }
    assert!(!parse(&["--maximized"]).expect("parses").help);
    // A bad argument before -h is still an error.
    assert!(parse(&["--bogus", "-h"]).is_err());
    assert!(parse(&["--screenshot", "-h"]).is_err());
}

#[test]
fn the_four_session_variables_are_read_by_name() {
    let env = client_env(|name| Some(format!("v-{name}")));
    assert_eq!(env.display.as_deref(), Some("v-DISPLAY"));
    assert_eq!(env.wayland_display.as_deref(), Some("v-WAYLAND_DISPLAY"));
    assert_eq!(env.ssh_auth_sock.as_deref(), Some("v-SSH_AUTH_SOCK"));
    assert_eq!(
        env.session_bus.as_deref(),
        Some("v-DBUS_SESSION_BUS_ADDRESS")
    );
    assert_eq!(client_env(|_| None), ClientEnv::default(), "none set");
}

#[test]
fn empty_and_invalid_session_variables_are_dropped() {
    let long = "a".repeat(jetty_protocol::MAX_ARG + 1);
    for bad in ["", "a\0b", long.as_str()] {
        let env = client_env(|name| (name == "DISPLAY").then(|| bad.to_owned()));
        assert_eq!(env, ClientEnv::default(), "{bad:?}");
    }
    let at_cap = "a".repeat(jetty_protocol::MAX_ARG);
    let env = client_env(|name| (name == "DBUS_SESSION_BUS_ADDRESS").then(|| at_cap.clone()));
    assert_eq!(
        env.session_bus.as_deref(),
        Some(at_cap.as_str()),
        "at the cap"
    );
    // One bad value does not take the good ones with it.
    let env = client_env(|name| match name {
        "DISPLAY" => Some(String::new()),
        "WAYLAND_DISPLAY" => Some("wayland-1".into()),
        _ => None,
    });
    assert_eq!(env.display, None);
    assert_eq!(env.wayland_display.as_deref(), Some("wayland-1"));
}

#[test]
fn only_a_valid_activation_token_is_handed_on() {
    assert_eq!(
        launch_token(Some("jetty-1_2:x".into()), None).as_deref(),
        Some("jetty-1_2:x")
    );
    for bad in [
        None,
        Some(String::new()),
        Some("a b".into()),
        Some("a\n".into()),
    ] {
        assert_eq!(launch_token(bad.clone(), None), None, "{bad:?}");
    }
    assert_eq!(launch_token(Some("a".repeat(257)), None), None, "too long");
}

#[test]
fn the_launch_token_is_the_first_set_valid_one() {
    let xdg = |t: &str| launch_token(Some(t.into()), Some("y".into()));
    assert_eq!(xdg("x").as_deref(), Some("x"), "XDG_ACTIVATION_TOKEN wins");
    assert_eq!(launch_token(None, Some("y".into())).as_deref(), Some("y"));
    assert_eq!(
        xdg("").as_deref(),
        Some("y"),
        "an empty XDG token falls through"
    );
    assert_eq!(
        xdg("a b").as_deref(),
        Some("y"),
        "an invalid XDG token falls through"
    );
    assert_eq!(
        launch_token(Some("a b".into()), None),
        None,
        "no valid token at all"
    );
    assert_eq!(
        launch_token(None, Some(String::new())),
        None,
        "an empty startup ID is dropped"
    );
}

#[test]
fn rejects_bad_arguments() {
    assert!(parse(&["--nope"]).is_err());
    assert!(parse(&["--screenshot", "x.png"]).is_err());
    assert!(parse(&["--screenshot", "x.png", "soon"]).is_err());
    assert!(parse(&["--debug-action", "fly"]).is_err());
}

#[test]
fn parses_the_relaunch_options() {
    let a = parse(&["--overview", "--relaunched", "--clipboard-fd", "7"]).unwrap();
    assert_eq!(
        a.relaunched,
        Some(Relaunched {
            clipboard_fd: Some(7)
        })
    );
    assert_eq!(a.overview, Some(OverviewRequest::Show));
    let bare = parse(&["--attach-workspace", "3", "--relaunched"]).unwrap();
    assert_eq!(bare.relaunched, Some(Relaunched::default()));
    assert_eq!(parse(&[]).unwrap().relaunched, None);
    // Never a standard stream, always a number, and only in a relaunch.
    for bad in [
        &["--relaunched", "--clipboard-fd"][..],
        &["--relaunched", "--clipboard-fd", "x"],
        &["--relaunched", "--clipboard-fd", "2"],
        &["--clipboard-fd", "7"],
    ] {
        assert!(parse(bad).is_err(), "{bad:?}");
    }
}
