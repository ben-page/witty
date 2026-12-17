use super::*;
use crate::args::tests::parse;
use crate::args::{Args, parse_args};
use crate::handoff::may_hand_off;
use witty_protocol::{AttachTo, WireName};

/// The launch target the parsed command line `a` asks for. Every field of `LaunchTarget` is named (no `..`), so
/// a new one does not compile until it is parsed back here.
fn parsed_target(a: &Args) -> LaunchTarget {
    match (&a.attach, a.overview) {
        (AttachTo::Workspace(ws), None) => LaunchTarget::Workspace(ws.0),
        (AttachTo::NewWorkspace { cwd_from, name }, None) => LaunchTarget::NewWorkspace {
            cwd_from: cwd_from.map(|t| t.0),
            profile: a.profile.clone(),
            name: name.as_ref().map(|n| n.as_str().to_owned()),
        },
        (AttachTo::Overview, Some(request)) => LaunchTarget::Overview {
            confirm_quit_all: request == OverviewRequest::ConfirmQuitAll,
        },
        (attach, overview) => panic!("not a launch target: {attach:?} {overview:?}"),
    }
}

/// How many variants `LaunchTarget` has: [`launch_target_samples`]'s arms number them `0..` this. A new variant's
/// arm needs a new number, which does not compile until this is raised.
const LAUNCH_TARGET_VARIANTS: usize = 3;

/// `i`, checked at compile time (each arm calls it in a `const` block) to be below [`LAUNCH_TARGET_VARIANTS`].
const fn arm(i: usize) -> usize {
    assert!(i < LAUNCH_TARGET_VARIANTS, "raise LAUNCH_TARGET_VARIANTS");
    i
}

/// Samples of every launch target, adversarial ones included. The `match` is exhaustive, so a new variant does not
/// compile until it has an arm; its arm's new number does not compile until [`LAUNCH_TARGET_VARIANTS`] is raised;
/// and the raised count fails the assertion below until the variant is sampled. (An arm that reuses another's
/// number would defeat it; give each its own.)
fn launch_target_samples() -> Vec<LaunchTarget> {
    let new = |cwd_from, profile: Option<&str>, name: Option<&str>| LaunchTarget::NewWorkspace {
        cwd_from,
        profile: profile.map(Into::into),
        name: name.map(Into::into),
    };
    let samples = vec![
        LaunchTarget::Workspace(1),
        LaunchTarget::Workspace(u64::MAX),
        new(None, None, None),
        new(Some(9), Some("Claude Code here"), Some("release prep")),
        new(Some(u64::MAX), Some("--overview"), Some("--overview")),
        new(None, Some(""), Some("")),
        new(None, Some("été  日本 ✓"), Some("  café -- x  ")),
        new(Some(1), Some("-h"), None),
        LaunchTarget::Overview {
            confirm_quit_all: false,
        },
        LaunchTarget::Overview {
            confirm_quit_all: true,
        },
    ];
    let variant = |t: &LaunchTarget| match t {
        LaunchTarget::Workspace(_) => const { arm(0) },
        LaunchTarget::NewWorkspace { .. } => const { arm(1) },
        LaunchTarget::Overview { .. } => const { arm(2) },
    };
    let variants: std::collections::BTreeSet<_> = samples.iter().map(variant).collect();
    assert_eq!(
        variants,
        (0..LAUNCH_TARGET_VARIANTS).collect(),
        "every variant is sampled"
    );
    samples
}

#[test]
fn every_launch_target_round_trips_through_the_parser() {
    for target in launch_target_samples() {
        let args = launch::args(&target);
        let parsed = parse_args(args.clone().into_iter())
            .unwrap_or_else(|e| panic!("{args:?} does not parse: {e}"));
        assert_eq!(parsed_target(&parsed), target, "{args:?}");
        // A launch is never a debugging one, so single window mode may hand it off.
        assert!(may_hand_off(&parsed), "{args:?}");
    }
    // Id 0 is no workspace or terminal: the parser refuses it, and the mapping never produces it.
    assert!(parse(&["--attach-workspace", "0"]).is_err());
    assert!(parse(&["--new-workspace", "--cwd-from", "0"]).is_err());
    assert_eq!(launch_target(&WindowTarget::Workspace(0.into())), None);
    let from_zero = WindowTarget::NewWorkspace {
        cwd_from: Some(0.into()),
        profile: None,
        name: None,
    };
    assert_eq!(launch_target(&from_zero), None);
}

/// Every relaunch line this build's builders make (`launch::args` and `launch::relaunch_command`, ADR-0055) parses: the
/// launch arguments of each kind of target or none, `--relaunched`, and `--clipboard-fd` when it carries clipboard text.
/// An older build's lines are its own builders', which this does not run.
#[test]
fn every_relaunch_line_parses_to_its_target() {
    let exe = std::path::Path::new("/usr/bin/witty");
    let targets = launch_target_samples().into_iter().map(Some).chain([None]);
    for target in targets {
        let server_args = target.as_ref().map_or_else(Vec::new, launch::args);
        for fd in [None, Some(7)] {
            let cmd = launch::relaunch_command(exe, &server_args, None, fd);
            let line: Vec<String> = cmd
                .get_args()
                .map(|a| a.to_string_lossy().into_owned())
                .collect();
            let parsed = parse_args(line.clone().into_iter())
                .unwrap_or_else(|e| panic!("{line:?} does not parse: {e}"));
            assert_eq!(
                parsed.relaunched,
                Some(crate::args::Relaunched { clipboard_fd: fd }),
                "{line:?}"
            );
            if let Some(target) = &target {
                assert_eq!(&parsed_target(&parsed), target, "{line:?}");
            } else {
                assert_eq!(parsed.attach, AttachTo::Default, "{line:?}");
                assert_eq!(parsed.overview, None, "{line:?}");
            }
            // A relaunched window comes back as itself: it is never handed off.
            assert!(!may_hand_off(&parsed), "{line:?}");
        }
    }
}

#[test]
fn window_targets_map_to_launch_targets() {
    assert_eq!(
        launch_target(&WindowTarget::Workspace(7.into())),
        Some(LaunchTarget::Workspace(7))
    );
    assert_eq!(
        launch_target(&WindowTarget::NewWorkspace {
            cwd_from: Some(9.into()),
            profile: Some("Claude Code here".into()),
            name: Some(WireName::cut("release prep")),
        }),
        Some(LaunchTarget::NewWorkspace {
            cwd_from: Some(9),
            profile: Some("Claude Code here".into()),
            name: Some("release prep".into()),
        })
    );
    assert_eq!(
        launch_target(&WindowTarget::NewWorkspace {
            cwd_from: None,
            profile: None,
            name: None,
        }),
        Some(LaunchTarget::NewWorkspace {
            cwd_from: None,
            profile: None,
            name: None,
        })
    );
    for (request, confirm_quit_all) in [
        (OverviewRequest::Show, false),
        (OverviewRequest::ConfirmQuitAll, true),
    ] {
        assert_eq!(
            launch_target(&WindowTarget::Overview { request }),
            Some(LaunchTarget::Overview { confirm_quit_all })
        );
    }
}
