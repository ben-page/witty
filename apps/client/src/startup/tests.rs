use std::sync::Arc;
use std::time::Duration;

use witty_protocol::{
    AttachTo, ClientMsg, FrameReader, HandoffRequest, InstalledAgent, PROTO_VERSION, ServerMsg,
    WireName, WireText, WireVec, write_msg,
};
use witty_ui::{ServerStart, first_launch, handoff_request};

use super::*;
use crate::args::tests::parse;

/// A server that answers a profiles-only attach, then hangs up immediately.
fn connector(dir: &Path, start: ServerStart) -> Connect {
    let socket = dir.join("profiles.sock");
    Arc::new(move |req| {
        assert_eq!(req.start, start);
        let listener = witty_platform::listen_at(&socket).expect("listen");
        let conn = witty_ui::connect_or_start_at(
            &socket,
            || panic!("already listening"),
            Duration::ZERO,
            &mut |_| panic!("already listening"),
            req,
        )?;
        let stream = witty_platform::accept(&listener).expect("accept");
        let mut reader = FrameReader::new(&stream);
        let mut read = || reader.read_msg::<ClientMsg>().unwrap().unwrap();
        assert!(matches!(read(), ClientMsg::Hello { .. }));
        write_msg(
            &mut &stream,
            &ServerMsg::Welcome {
                proto: PROTO_VERSION,
                server_version: "0.1.0".into(),
            },
        )
        .unwrap();
        assert!(matches!(
            read(),
            ClientMsg::Attach {
                to: AttachTo::Profiles,
                launch: None,
                ..
            }
        ));
        write_msg(
            &mut &stream,
            &ServerMsg::Installed {
                agents: WireVec::cut(vec![InstalledAgent {
                    id: WireText::cut("codex"),
                    name: WireName::cut("Codex"),
                    command: WireVec::cut(vec![WireText::cut("codex")]),
                }]),
                shells: WireVec::default(),
            },
        )
        .unwrap();
        Ok(conn)
    })
}

#[test]
fn startup_resolves_a_named_builtin_default_before_first_launch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "default_profile = 'Codex here'\n").unwrap();
    let connect = connector(dir.path(), ServerStart::IfNoneAnswers);
    let loaded = launch_settings(&path, &parse(&[]).unwrap(), &connect);
    assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
    let launch = first_launch(&loaded.settings, None, None).unwrap().unwrap();
    assert_eq!(launch.profile, "Codex here");
    assert_eq!(launch.command[0], "codex");
}

#[test]
fn startup_resolves_profile_for_single_window_handoff_and_relaunch() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(&path, "[workspaces]\nwindow_mode = 'single'\n").unwrap();
    for relaunched in [false, true] {
        let mut flags = vec!["--new-workspace", "--profile", "Codex here"];
        let start = if relaunched {
            flags.push("--relaunched");
            ServerStart::Never
        } else {
            ServerStart::IfNoneAnswers
        };
        let args = parse(&flags).unwrap();
        let loaded = launch_settings(&path, &args, &connector(dir.path(), start));
        assert!(loaded.errors.is_empty(), "{:?}", loaded.errors);
        if !relaunched {
            assert_eq!(
                handoff_request(loaded.settings.workspaces.window_mode, &args.attach),
                Some(HandoffRequest::NewWorkspace { cwd_from: None })
            );
        }
        let launch = first_launch(&loaded.settings, args.profile.as_deref(), None)
            .unwrap()
            .unwrap();
        assert_eq!(launch.profile, "Codex here");
        assert_eq!(launch.agent.as_deref(), Some("codex"));
    }
}

#[test]
fn startup_skips_the_query_for_known_or_configured_profiles_and_non_launches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    let (sent, calls) = std::sync::mpsc::channel();
    let connect: Connect = Arc::new(move |_| {
        sent.send(()).unwrap();
        Err(witty_ui::UiError::UntrustedPeer)
    });
    for (file, flags) in [
        ("", &[][..]),
        ("", &["--new-workspace", "--profile", "Shell"]),
        (
            "[[profiles]]\nname = 'Shell'\n",
            &["--new-workspace", "--profile", "Missing"],
        ),
        ("default_profile = 'Zsh'\n", &["--overview"]),
        ("default_profile = 'Zsh'\n", &["--attach-workspace", "1"]),
    ] {
        std::fs::write(&path, file).unwrap();
        let loaded = launch_settings(&path, &parse(flags).unwrap(), &connect);
        assert!(loaded.errors.is_empty(), "{flags:?} {:?}", loaded.errors);
        assert!(calls.try_recv().is_err(), "{file} {flags:?}");
    }
}
